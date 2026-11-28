using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;

namespace Hz46.Core.ViewModels;

/// <summary>One server row of the picker (directory entry or the saved server).</summary>
public sealed partial class ServerItemViewModel : LocalizedObject
{
    private readonly IReadOnlyDictionary<string, string> _names;
    private readonly string _fallbackName;

    public ServerItemViewModel(I18nService i18n, ServerDirectoryEntry entry)
        : base(i18n)
    {
        Entry = entry ?? throw new ArgumentNullException(nameof(entry));
        Id = entry.Id;
        Origin = entry.Origin;
        _names = entry.Names;
        _fallbackName = entry.Name;
        Description = entry.Description;
        Region = entry.Region;
        Status = entry.Status;
        LatencyMs = entry.LatencyMs;
        Version = entry.Version;
        Tags = entry.Tags;
    }

    public ServerItemViewModel(I18nService i18n, SavedServer saved)
        : base(i18n)
    {
        Saved = saved ?? throw new ArgumentNullException(nameof(saved));
        Id = saved.Id;
        Origin = saved.Origin;
        _names = saved.Names;
        _fallbackName = saved.Name;
        Region = saved.Region;
        Status = ServerStatus.Online;
        Tags = [];
        IsSaved = true;
    }

    public ServerDirectoryEntry? Entry { get; }

    public SavedServer? Saved { get; }

    public string? Id { get; }

    public ServerOrigin Origin { get; }

    public string Host => Origin.Uri.IdnHost;

    public string Name =>
        _names.TryGetValue(I18n.CurrentLocale, out var name) ? name
        : _names.TryGetValue("ko_KR", out var korean) ? korean
        : _fallbackName;

    public string? Description { get; }

    public CrisisRegion? Region { get; }

    public string? RegionText => Region switch
    {
        CrisisRegion.Kr => T(LocaleKeys.ResourcesRegionKR),
        CrisisRegion.Cn => T(LocaleKeys.ResourcesRegionCN),
        _ => null,
    };

    public ServerStatus Status { get; }

    public string StatusKey => Status switch
    {
        ServerStatus.Online => LocaleKeys.ServerStatusOnline,
        ServerStatus.Degraded => LocaleKeys.ServerStatusDegraded,
        _ => LocaleKeys.ServerStatusOffline,
    };

    public string StatusText => T(StatusKey);

    public bool IsOnline => Status == ServerStatus.Online;

    public bool IsDegraded => Status == ServerStatus.Degraded;

    public bool IsOffline => Status == ServerStatus.Offline;

    public long? LatencyMs { get; }

    public string? LatencyText => LatencyMs is { } ms ? F(LocaleKeys.ServerLatency, ("ms", ms.ToString(CultureInfo.InvariantCulture))) : null;

    public string? Version { get; }

    public IReadOnlyList<string> Tags { get; }

    /// <summary>The remembered server (shown first, with its last error and "retry").</summary>
    public bool IsSaved { get; }

    /// <summary>OFFLINE entries are visible but disabled.</summary>
    public bool IsSelectable => IsSaved || Status != ServerStatus.Offline;

    /// <summary>Screen-reader summary of the row.</summary>
    public string AccessibleDescription => string.Join(", ", new[] { Name, RegionText, StatusText, LatencyText }.Where(s => !string.IsNullOrEmpty(s)));

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ErrorText), nameof(HasError))]
    public partial string? ErrorKey { get; set; }

    public string? ErrorText => ErrorKey is null ? null : T(ErrorKey);

    public bool HasError => ErrorKey is not null;

    [ObservableProperty]
    public partial bool IsConnecting { get; set; }
}

/// <summary>
/// Server picker (spec §2 steps 2–4): the saved server first with its last error and "retry", the verified
/// directory (ONLINE / DEGRADED selectable, OFFLINE disabled), and "add server manually" (https only; http only
/// to loopback in debug builds). A successful pick or retry continues with the session check.
/// </summary>
public sealed partial class ServerPickerViewModel : ViewModelBase
{
    private readonly ServerSelectionService _selection;
    private readonly ActiveServerContext _active;
    private readonly SessionStore _sessions;
    private readonly ISessionRouter _router;
    private readonly TimeProvider _time;
    private DateTimeOffset? _directoryFetchedAt;
    private TimeSpan _directoryTtl;
    private DateTimeOffset? _retryNotBefore;
    private bool _stateApplied;

    /// <summary>Why the saved server's last health check failed (the offline read passes it to the session router).</summary>
    private HealthFailure? _savedFailure;

    public ServerPickerViewModel(ServerSelectionService selection, ActiveServerContext active, SessionStore sessions, ISessionRouter router,
        I18nService i18n, TimeProvider? timeProvider = null)
        : base(i18n)
    {
        _selection = selection ?? throw new ArgumentNullException(nameof(selection));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _router = router ?? throw new ArgumentNullException(nameof(router));
        _time = timeProvider ?? TimeProvider.System;
    }

    public ObservableCollection<ServerItemViewModel> Servers { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSavedServer))]
    public partial ServerItemViewModel? SavedServer { get; private set; }

    public bool HasSavedServer => SavedServer is not null;

    /// <summary>The saved server failed but this device has a session for it: its letters can be read offline.</summary>
    [ObservableProperty]
    public partial bool CanOpenOffline { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(DirectoryErrorText), nameof(HasDirectoryError))]
    public partial string? DirectoryErrorKey { get; private set; }

    public string? DirectoryErrorText => DirectoryErrorKey is null ? null : T(DirectoryErrorKey);

    public bool HasDirectoryError => DirectoryErrorKey is not null;

    [ObservableProperty]
    public partial bool IsDirectoryEmpty { get; private set; }

    /// <summary>The directory carried a valid signature from a pinned key.</summary>
    [ObservableProperty]
    public partial bool IsDirectoryVerified { get; private set; }

    [ObservableProperty]
    public partial bool IsManualVisible { get; set; }

    [ObservableProperty]
    public partial string ManualUrl { get; set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ManualErrorText), nameof(HasManualError))]
    public partial string? ManualErrorKey { get; private set; }

    public string? ManualErrorText => ManualErrorKey is null ? null : T(ManualErrorKey);

    public bool HasManualError => ManualErrorKey is not null;

    public override void ApplyParameters(IReadOnlyDictionary<string, object> parameters)
    {
        base.ApplyParameters(parameters);
        if (parameters.TryGetValue(NavParams.Picker, out var value) && value is ServerPickerState state)
        {
            Apply(state);
        }
    }

    public override async Task OnAppearingAsync()
    {
        if (!_stateApplied)
        {
            _stateApplied = true;
            if (_selection.SavedServer is { } saved)
            {
                SavedServer = new ServerItemViewModel(I18n, saved);
            }
            await RefreshAsync();
        }
        await UpdateOfflineAsync();
    }

    private async Task UpdateOfflineAsync()
    {
        CanOpenOffline = SavedServer is { HasError: true, Saved: { } saved } && await _sessions.HasTokenAsync(saved.Origin);
    }

    /// <summary>Opens the vault copy of the saved server's letters while it is unreachable.</summary>
    [RelayCommand]
    private async Task ReadOfflineAsync()
    {
        if (SavedServer?.Saved is not { } saved || !await _sessions.HasTokenAsync(saved.Origin))
        {
            return;
        }
        _active.Connect(saved);
        await _router.OpenOfflineAsync(_savedFailure);
    }


    /// <summary>Shows the startup result (saved server failure and/or directory).</summary>
    public void Apply(ServerPickerState state)
    {
        ArgumentNullException.ThrowIfNull(state);
        _stateApplied = true;
        _savedFailure = state.SavedServer is null ? null : state.SavedServerFailure;
        SavedServer = state.SavedServer is { } saved
            ? new ServerItemViewModel(I18n, saved) { ErrorKey = state.SavedServerFailure is { } failure ? HealthKey(failure) : null }
            : null;
        if (state.Directory is { } directory)
        {
            ShowDirectory(directory);
        }
        else if (state.DirectoryFailure is { } error)
        {
            ShowDirectoryError(error);
        }
    }

    [RelayCommand]
    private async Task RefreshAsync()
    {
        var now = _time.GetUtcNow();
        if (_retryNotBefore is { } notBefore && now < notBefore)
        {
            return;
        }
        if (_directoryFetchedAt is { } fetched && Servers.Count > 0 && now < fetched + _directoryTtl)
        {
            return;
        }
        BeginBusy();
        try
        {
            ShowDirectory(await _selection.LoadDirectoryAsync(I18n.CurrentLocale));
        }
        catch (DiscoveryException ex)
        {
            ShowDirectoryError(ex);
        }
        finally
        {
            EndBusy();
        }
    }

    [RelayCommand]
    private async Task SelectAsync(ServerItemViewModel? item)
    {
        if (item?.Entry is not { } entry || !item.IsSelectable || IsBusy)
        {
            return;
        }
        item.ErrorKey = null;
        item.IsConnecting = true;
        BeginBusy();
        ServerConnectResult result;
        try
        {
            result = await _selection.SelectAsync(entry);
        }
        finally
        {
            item.IsConnecting = false;
            EndBusy();
        }
        if (result.Succeeded)
        {
            await _router.RouteAfterConnectAsync();
            return;
        }
        item.ErrorKey = result.Failure == ServerConnectFailure.Offline
            ? LocaleKeys.ServerHealthUnreachable
            : HealthKey(result.HealthFailure ?? HealthFailure.Unreachable);
    }

    [RelayCommand]
    private async Task RetrySavedAsync()
    {
        if (SavedServer is not { } saved || IsBusy)
        {
            return;
        }
        saved.ErrorKey = null;
        saved.IsConnecting = true;
        BeginBusy();
        ServerConnectResult result;
        try
        {
            result = await _selection.RetrySavedAsync();
        }
        finally
        {
            saved.IsConnecting = false;
            EndBusy();
        }
        if (result.Succeeded)
        {
            await _router.RouteAfterConnectAsync();
            return;
        }
        _savedFailure = result.HealthFailure ?? HealthFailure.Unreachable;
        saved.ErrorKey = HealthKey(_savedFailure.Value);
        await UpdateOfflineAsync();
    }

    [RelayCommand]
    private void ToggleManual() => IsManualVisible = !IsManualVisible;

    [RelayCommand]
    private async Task AddManualAsync()
    {
        if (IsBusy)
        {
            return;
        }
        ManualErrorKey = null;
        BeginBusy();
        ServerConnectResult result;
        try
        {
            result = await _selection.AddManualServerAsync(ManualUrl);
        }
        finally
        {
            EndBusy();
        }
        if (result.Succeeded)
        {
            ManualUrl = string.Empty;
            await _router.RouteAfterConnectAsync();
            return;
        }
        ManualErrorKey = result.Failure == ServerConnectFailure.InvalidUrl
            ? UrlKey(result.UrlError)
            : HealthKey(result.HealthFailure ?? HealthFailure.Unreachable);
    }

    private void ShowDirectory(ServerDirectory directory)
    {
        DirectoryErrorKey = null;
        _directoryFetchedAt = _time.GetUtcNow();
        _directoryTtl = TimeSpan.FromSeconds(Math.Clamp(directory.TtlSeconds, 0, 600));
        IsDirectoryVerified = directory.KeyId is not null;
        Servers.Clear();
        foreach (var entry in directory.Servers)
        {
            if (SavedServer?.Saved is { } saved && !saved.IsManual && saved.Id == entry.Id && saved.Origin == entry.Origin)
            {
                // Listed and saved: the saved row (shown first) stands for it.
                continue;
            }
            Servers.Add(new ServerItemViewModel(I18n, entry));
        }
        IsDirectoryEmpty = Servers.Count == 0 && SavedServer is null;
    }

    private void ShowDirectoryError(DiscoveryException error)
    {
        DirectoryErrorKey = DirectoryKey(error.Failure);
        if (error.RetryAfter is { } wait)
        {
            _retryNotBefore = _time.GetUtcNow() + wait;
        }
        IsDirectoryEmpty = Servers.Count == 0 && SavedServer is null;
    }

    public static string DirectoryKey(DiscoveryFailure failure) => failure switch
    {
        DiscoveryFailure.NotConfigured => LocaleKeys.ServerDirectoryNotConfigured,
        DiscoveryFailure.Untrusted or DiscoveryFailure.Stale or DiscoveryFailure.Mismatch or DiscoveryFailure.InvalidResponse
            => LocaleKeys.ServerDirectoryUntrusted,
        DiscoveryFailure.RateLimited => LocaleKeys.ServerDirectoryRateLimited,
        _ => LocaleKeys.ServerDirectoryUnavailable,
    };

    public static string HealthKey(HealthFailure failure) => failure switch
    {
        HealthFailure.InsecureTransport => LocaleKeys.ServerUrlInsecure,
        HealthFailure.Timeout => LocaleKeys.ServerHealthTimeout,
        HealthFailure.WrongService or HealthFailure.InvalidResponse or HealthFailure.HttpError => LocaleKeys.ServerHealthNotHz,
        HealthFailure.ServerIdMismatch => LocaleKeys.ServerHealthMismatch,
        _ => LocaleKeys.ServerHealthUnreachable,
    };

    public static string UrlKey(ServerUrlError error) => error switch
    {
        ServerUrlError.Empty => LocaleKeys.ServerUrlEmpty,
        ServerUrlError.InsecureTransport or ServerUrlError.UnsupportedScheme => LocaleKeys.ServerUrlInsecure,
        _ => LocaleKeys.ServerUrlInvalid,
    };
}
