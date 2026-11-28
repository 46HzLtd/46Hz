using Hz46.Core.Session;

namespace Hz46.Core.Discovery;

/// <summary>Why connecting to a server failed.</summary>
public enum ServerConnectFailure
{
    /// <summary>The directory lists the server as OFFLINE.</summary>
    Offline,
    /// <summary>The URL typed for a manual server is not an acceptable origin (see <see cref="ServerUrlError"/>).</summary>
    InvalidUrl,
    /// <summary>The health check failed (see <see cref="HealthFailure"/>).</summary>
    HealthCheckFailed,
}

/// <summary>Outcome of <see cref="ServerSelectionService.SelectAsync"/>, <see cref="ServerSelectionService.AddManualServerAsync"/>
/// and <see cref="ServerSelectionService.RetrySavedAsync"/>.</summary>
public sealed record ServerConnectResult
{
    public SavedServer? Server { get; init; }

    public ServerConnectFailure? Failure { get; init; }

    public HealthFailure? HealthFailure { get; init; }

    public ServerUrlError UrlError { get; init; }

    public ServerHealth? Health { get; init; }

    public bool Succeeded => Server is not null && Failure is null;
}

/// <summary>What the server picker shows when the saved server could not be used.</summary>
public sealed record ServerPickerState
{
    /// <summary>The saved server (shown first, with <see cref="SavedServerFailure"/> and a retry action).</summary>
    public SavedServer? SavedServer { get; init; }

    public HealthFailure? SavedServerFailure { get; init; }

    /// <summary>The verified directory, or <c>null</c> when it could not be fetched (<see cref="DirectoryFailure"/>).</summary>
    public ServerDirectory? Directory { get; init; }

    public DiscoveryException? DirectoryFailure { get; init; }
}

/// <summary>Result of <see cref="ServerSelectionService.StartAsync"/>: either connected or the picker state.</summary>
public sealed record ServerStartupResult
{
    public SavedServer? Connected { get; init; }

    public ServerHealth? Health { get; init; }

    public ServerPickerState? Picker { get; init; }

    public bool IsConnected => Connected is not null;
}

/// <summary>
/// Server selection (spec §2): saved server → health → connect directly (the indexer is not contacted);
/// otherwise the verified directory → picker; picks and manual servers are health-checked, then saved in
/// <see cref="IPreferences"/> and made active. Credentials are never moved between origins.
/// </summary>
public sealed class ServerSelectionService
{
    public const string SavedServerPreferenceKey = "hz46.server.saved";

    private readonly IndexerClient _indexer;
    private readonly ServerHealthClient _health;
    private readonly IPreferences _preferences;
    private readonly ActiveServerContext _active;
    private readonly TimeProvider _time;

    public ServerSelectionService(
        IndexerClient indexer,
        ServerHealthClient health,
        IPreferences preferences,
        ActiveServerContext active,
        TimeProvider? timeProvider = null)
    {
        _indexer = indexer ?? throw new ArgumentNullException(nameof(indexer));
        _health = health ?? throw new ArgumentNullException(nameof(health));
        _preferences = preferences ?? throw new ArgumentNullException(nameof(preferences));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _time = timeProvider ?? TimeProvider.System;
    }

    /// <summary>The remembered server, if any.</summary>
    public SavedServer? SavedServer => SavedServer.FromJson(_preferences.Get(SavedServerPreferenceKey));

    /// <summary>
    /// Launch flow. Step 1: a saved server that passes its health check is connected without contacting the
    /// indexer. Step 2: otherwise the directory is fetched for the picker. A saved directory server whose id is
    /// listed under a new URL is moved there (and connected when that URL is healthy); a saved server is dropped
    /// only when a fresh verified directory no longer lists it and its own health check failed.
    /// </summary>
    public async Task<ServerStartupResult> StartAsync(string locale, CancellationToken cancellationToken = default)
    {
        var saved = SavedServer;
        HealthFailure? savedFailure = null;
        if (saved is not null)
        {
            var check = await CheckAsync(saved, cancellationToken).ConfigureAwait(false);
            if (check.Succeeded)
            {
                _active.Connect(saved);
                return new ServerStartupResult { Connected = saved, Health = check.Health };
            }
            savedFailure = check.Failure;
        }

        ServerDirectory? directory = null;
        DiscoveryException? directoryFailure = null;
        try
        {
            directory = await _indexer.GetServersAsync(locale, cancellationToken).ConfigureAwait(false);
        }
        catch (DiscoveryException ex)
        {
            directoryFailure = ex;
        }

        if (saved is not null && !saved.IsManual && saved.Id is not null && directory is not null)
        {
            var listed = directory.Find(saved.Id);
            if (listed is null)
            {
                // Fresh, verified directory without the saved id + failed health check: forget it.
                Forget();
                saved = null;
                savedFailure = null;
            }
            else if (listed.Origin != saved.Origin)
            {
                var moved = FromEntry(listed);
                Save(moved);
                saved = moved;
                if (listed.IsSelectable)
                {
                    var check = await _health.CheckAsync(moved.Origin, moved.Id, cancellationToken).ConfigureAwait(false);
                    if (check.Succeeded)
                    {
                        _active.Connect(moved);
                        return new ServerStartupResult { Connected = moved, Health = check.Health };
                    }
                    savedFailure = check.Failure;
                }
            }
        }

        return new ServerStartupResult
        {
            Picker = new ServerPickerState
            {
                SavedServer = saved,
                SavedServerFailure = savedFailure,
                Directory = directory,
                DirectoryFailure = directoryFailure,
            },
        };
    }

    /// <summary>Refreshes the directory for the picker (respect <see cref="ServerDirectory.TtlSeconds"/> /
    /// <see cref="DiscoveryException.RetryAfter"/> between calls).</summary>
    public Task<ServerDirectory> LoadDirectoryAsync(string locale, CancellationToken cancellationToken = default) =>
        _indexer.GetServersAsync(locale, cancellationToken);

    /// <summary>Step 3: the user picked a directory entry (ONLINE or DEGRADED).</summary>
    public async Task<ServerConnectResult> SelectAsync(ServerDirectoryEntry entry, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(entry);
        if (!entry.IsSelectable)
        {
            return new ServerConnectResult { Failure = ServerConnectFailure.Offline };
        }
        var check = await _health.CheckAsync(entry.Origin, entry.Id, cancellationToken).ConfigureAwait(false);
        if (!check.Succeeded)
        {
            return new ServerConnectResult { Failure = ServerConnectFailure.HealthCheckFailed, HealthFailure = check.Failure };
        }
        var server = FromEntry(entry);
        Save(server);
        _active.Connect(server);
        return new ServerConnectResult { Server = server, Health = check.Health };
    }

    /// <summary>
    /// Step 4 ("add server manually", advanced): https only (http only for loopback in debug builds), origin only,
    /// health-checked (any <c>serverId</c>), saved as manual.
    /// </summary>
    public async Task<ServerConnectResult> AddManualServerAsync(string url, CancellationToken cancellationToken = default)
    {
        if (!TryNormalizeManualUrl(url, out var origin, out var urlError))
        {
            return new ServerConnectResult { Failure = ServerConnectFailure.InvalidUrl, UrlError = urlError };
        }
        var check = await _health.CheckAsync(origin, null, cancellationToken).ConfigureAwait(false);
        if (!check.Succeeded)
        {
            return new ServerConnectResult { Failure = ServerConnectFailure.HealthCheckFailed, HealthFailure = check.Failure };
        }
        var reportedId = check.Health!.ServerId is { } id && IndexerClient.IsValidServerId(id) ? id : null;
        var server = new SavedServer
        {
            Id = reportedId,
            Origin = origin,
            Name = origin.Uri.IdnHost,
            IsManual = true,
            SavedAt = _time.GetUtcNow(),
        };
        Save(server);
        _active.Connect(server);
        return new ServerConnectResult { Server = server, Health = check.Health };
    }

    /// <summary>"Retry" on the saved server in the picker.</summary>
    public async Task<ServerConnectResult> RetrySavedAsync(CancellationToken cancellationToken = default)
    {
        var saved = SavedServer;
        if (saved is null)
        {
            return new ServerConnectResult { Failure = ServerConnectFailure.HealthCheckFailed, HealthFailure = Discovery.HealthFailure.Unreachable };
        }
        var check = await CheckAsync(saved, cancellationToken).ConfigureAwait(false);
        if (!check.Succeeded)
        {
            return new ServerConnectResult { Failure = ServerConnectFailure.HealthCheckFailed, HealthFailure = check.Failure };
        }
        _active.Connect(saved);
        return new ServerConnectResult { Server = saved, Health = check.Health };
    }

    /// <summary>
    /// The health check a saved server passes before it is used: the health answer of a 46Hz server and, unless it was
    /// added manually, the <c>serverId</c> it was saved with. Connects nothing (the session router checks the active
    /// server again with it before an offline session goes back online).
    /// </summary>
    public Task<ServerHealthResult> CheckAsync(SavedServer server, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return _health.CheckAsync(server.Origin, server.IsManual ? null : server.Id, cancellationToken);
    }

    /// <summary>"Change server": forgets the saved server and disconnects. Credentials stay with their origin.</summary>
    public void Forget()
    {
        _preferences.Remove(SavedServerPreferenceKey);
        _active.Disconnect();
    }

    /// <summary>
    /// Normalizes a typed server address: a missing scheme means https; the result must be an origin whose
    /// transport this build allows (https, or http to a loopback host when <see cref="BuildFlavor.AllowsLoopbackHttp"/>).
    /// </summary>
    public static bool TryNormalizeManualUrl(string? input, [System.Diagnostics.CodeAnalysis.NotNullWhen(true)] out ServerOrigin? origin, out ServerUrlError error)
    {
        origin = null;
        var text = input?.Trim();
        if (string.IsNullOrEmpty(text))
        {
            error = ServerUrlError.Empty;
            return false;
        }
        if (!text.Contains("://", StringComparison.Ordinal))
        {
            text = "https://" + text;
        }
        if (!ServerOrigin.TryParse(text, out var parsed, out error))
        {
            return false;
        }
        if (!parsed.IsAllowedTransport)
        {
            error = ServerUrlError.InsecureTransport;
            return false;
        }
        origin = parsed;
        return true;
    }

    private SavedServer FromEntry(ServerDirectoryEntry entry) => new()
    {
        Id = entry.Id,
        Origin = entry.Origin,
        Name = entry.Name,
        Names = entry.Names,
        Region = entry.Region,
        IsManual = false,
        SavedAt = _time.GetUtcNow(),
    };

    private void Save(SavedServer server) => _preferences.Set(SavedServerPreferenceKey, server.ToJson());
}
