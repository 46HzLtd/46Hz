using System.Net;
using System.Text.Json;
using System.Text.RegularExpressions;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Core.Discovery;

/// <summary>Why a directory request failed.</summary>
public enum DiscoveryFailure
{
    /// <summary>No pinned key and unsigned directories are not allowed in this build.</summary>
    NotConfigured,
    /// <summary>Connection error, timeout or a non-JSON transport failure.</summary>
    Unreachable,
    /// <summary>Unsigned, malformed, unknown-key or invalid signature on a success response.</summary>
    Untrusted,
    /// <summary><c>generatedAt</c> older than the freshness limit or too far in the future (replay).</summary>
    Stale,
    /// <summary>Signed answer for another id / path than the one requested.</summary>
    Mismatch,
    /// <summary>Signed but not the expected JSON shape.</summary>
    InvalidResponse,
    NotFound,
    NotReady,
    RateLimited,
    ServerError,
}

/// <summary>
/// A directory request failed. <see cref="Authoritative"/> is <c>true</c> only for a signed, fresh error bound to
/// the requested path; anything else is non-authoritative ("retry later") and must never make the client forget
/// a saved server.
/// </summary>
public sealed class DiscoveryException(
    DiscoveryFailure failure,
    bool authoritative = false,
    int? httpStatus = null,
    TimeSpan? retryAfter = null,
    IndexerSignatureError? signatureError = null,
    Exception? inner = null)
    : Exception($"Server directory unavailable: {failure}.", inner)
{
    public DiscoveryFailure Failure { get; } = failure;

    public bool Authoritative { get; } = authoritative;

    public int? HttpStatus { get; } = httpStatus;

    public TimeSpan? RetryAfter { get; } = retryAfter;

    public IndexerSignatureError? SignatureError { get; } = signatureError;
}

/// <summary>
/// Client of the hz-indexer directory (crates/hz-indexer/README.md "Client flow"): reads the exact body bytes,
/// verifies <c>X-Hz-Signature</c> against the pinned keys, then checks freshness and request binding, and only
/// then parses the JSON.
/// </summary>
public sealed partial class IndexerClient
{
    public const string ServersPath = "/api/v1/servers";

    private readonly HttpClient _http;
    private readonly DiscoveryOptions _options;
    private readonly TimeProvider _time;
    private readonly ClientIdentity _identity;

    public IndexerClient(HttpClient http, DiscoveryOptions options, TimeProvider? timeProvider = null, ClientIdentity? identity = null)
    {
        _http = http ?? throw new ArgumentNullException(nameof(http));
        _options = options ?? throw new ArgumentNullException(nameof(options));
        _time = timeProvider ?? TimeProvider.System;
        _identity = identity ?? ClientIdentity.Unknown();
    }

    public DiscoveryOptions Options => _options;

    /// <summary>Server ids as the servers file allows them.</summary>
    public static bool IsValidServerId(string? id) => id is not null && ServerIdPattern().IsMatch(id);

    /// <summary><c>GET {indexer}/api/v1/servers?locale=</c>, verified.</summary>
    public async Task<ServerDirectory> GetServersAsync(string locale, CancellationToken cancellationToken = default)
    {
        var verified = await FetchAsync(ServersPath, locale, cancellationToken).ConfigureAwait(false);
        var wire = Deserialize(verified.Body, DiscoveryJsonContext.Default.IndexerServersWire);
        if (wire.Servers is null)
        {
            throw new DiscoveryException(DiscoveryFailure.InvalidResponse, httpStatus: verified.Status);
        }
        CheckFreshness(wire.GeneratedAt, verified.Status);
        return ToDirectory(wire, wire.Servers, verified);
    }

    /// <summary><c>GET {indexer}/api/v1/servers/{id}?locale=</c>, verified, and the entry's id must equal
    /// <paramref name="id"/>.</summary>
    public async Task<ServerDirectoryEntry> GetServerAsync(string id, string locale, CancellationToken cancellationToken = default)
    {
        if (!IsValidServerId(id))
        {
            throw new ArgumentException("Not a server id.", nameof(id));
        }
        var verified = await FetchAsync($"{ServersPath}/{id}", locale, cancellationToken).ConfigureAwait(false);
        var wire = Deserialize(verified.Body, DiscoveryJsonContext.Default.IndexerServersWire);
        if (wire.Server is null)
        {
            throw new DiscoveryException(DiscoveryFailure.InvalidResponse, httpStatus: verified.Status);
        }
        CheckFreshness(wire.GeneratedAt, verified.Status);
        if (!string.Equals(wire.Server.Id, id, StringComparison.Ordinal))
        {
            throw new DiscoveryException(DiscoveryFailure.Mismatch, httpStatus: verified.Status);
        }
        var directory = ToDirectory(wire, [wire.Server], verified);
        return directory.Servers.Count == 1
            ? directory.Servers[0]
            : throw new DiscoveryException(DiscoveryFailure.InvalidResponse, httpStatus: verified.Status);
    }

    private sealed record VerifiedResponse(byte[] Body, int Status, string? KeyId, ServerOrigin Indexer);

    private async Task<VerifiedResponse> FetchAsync(string path, string locale, CancellationToken cancellationToken)
    {
        if (_options.PinnedKeys.Count == 0 && !_options.UnsignedDirectoryAccepted)
        {
            throw new DiscoveryException(DiscoveryFailure.NotConfigured);
        }
        DiscoveryException? first = null;
        foreach (var indexer in _options.IndexerUrls)
        {
            try
            {
                return await FetchFromAsync(indexer, path, locale, cancellationToken).ConfigureAwait(false);
            }
            catch (DiscoveryException ex) when (ex.Failure is not DiscoveryFailure.NotConfigured)
            {
                // An authoritative answer is final; otherwise try the next indexer.
                if (ex.Authoritative)
                {
                    throw;
                }
                if (first is null || (first.Failure == DiscoveryFailure.Unreachable && ex.Failure != DiscoveryFailure.Unreachable))
                {
                    first = ex;
                }
            }
        }
        throw first ?? new DiscoveryException(DiscoveryFailure.Unreachable);
    }

    private async Task<VerifiedResponse> FetchFromAsync(ServerOrigin indexer, string path, string locale, CancellationToken cancellationToken)
    {
        if (!indexer.IsAllowedTransport)
        {
            throw new DiscoveryException(DiscoveryFailure.Unreachable);
        }
        var query = string.IsNullOrWhiteSpace(locale) ? string.Empty : "?locale=" + Uri.EscapeDataString(locale.Trim());
        using var request = new HttpRequestMessage(HttpMethod.Get, indexer.Combine(path + query));
        request.Headers.Accept.ParseAdd("application/json");
        // The app and its OS only: the device model never goes to an indexer.
        _identity.Apply(request);

        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(_options.IndexerTimeout);
        HttpResponseMessage response;
        byte[] body;
        try
        {
            response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token).ConfigureAwait(false);
        }
        catch (Exception ex) when ((TransportErrors.IsTransport(ex) || ex is OperationCanceledException) && !cancellationToken.IsCancellationRequested)
        {
            throw new DiscoveryException(DiscoveryFailure.Unreachable, inner: ex);
        }
        using (response)
        {
            try
            {
                body = await ReadCappedAsync(response.Content, _options.MaxResponseBytes, timeout.Token).ConfigureAwait(false);
            }
            catch (Exception ex) when ((TransportErrors.IsTransport(ex) || ex is OperationCanceledException) && !cancellationToken.IsCancellationRequested)
            {
                throw new DiscoveryException(DiscoveryFailure.Unreachable, httpStatus: (int)response.StatusCode, inner: ex);
            }
            catch (InvalidDataException ex)
            {
                throw new DiscoveryException(DiscoveryFailure.InvalidResponse, httpStatus: (int)response.StatusCode, inner: ex);
            }

            var status = (int)response.StatusCode;
            var retryAfter = RetryAfterOf(response);
            string? keyId = null;
            IndexerSignatureException? signatureFailure = null;
            if (_options.PinnedKeys.Count > 0)
            {
                try
                {
                    keyId = IndexerSignature.VerifyPinned(_options.PinnedKeys, body, SingleSignatureHeader(response));
                }
                catch (IndexerSignatureException ex)
                {
                    signatureFailure = ex;
                }
            }

            if (response.IsSuccessStatusCode)
            {
                if (signatureFailure is not null)
                {
                    throw new DiscoveryException(DiscoveryFailure.Untrusted, httpStatus: status, signatureError: signatureFailure.Error, inner: signatureFailure);
                }
                return new VerifiedResponse(body, status, keyId, indexer);
            }

            throw ErrorFor(path, status, retryAfter, body, verified: signatureFailure is null);
        }
    }

    /// <summary>
    /// A non-2xx answer. Authoritative only when verified, bound to the requested path and fresh
    /// (README: "for errors a path other than the requested path (or a stale generatedAt)" is rejected).
    /// </summary>
    private DiscoveryException ErrorFor(string path, int status, TimeSpan? retryAfter, byte[] body, bool verified)
    {
        var byStatus = status switch
        {
            404 => DiscoveryFailure.NotFound,
            429 => DiscoveryFailure.RateLimited,
            503 => DiscoveryFailure.NotReady,
            _ => DiscoveryFailure.ServerError,
        };
        if (!verified)
        {
            return new DiscoveryException(byStatus, authoritative: false, httpStatus: status, retryAfter: retryAfter);
        }
        IndexerErrorWire? error = null;
        try
        {
            error = JsonSerializer.Deserialize(body, DiscoveryJsonContext.Default.IndexerErrorWire);
        }
        catch (JsonException)
        {
        }
        if (error?.Error?.Code is not { } code)
        {
            return new DiscoveryException(byStatus, authoritative: false, httpStatus: status, retryAfter: retryAfter);
        }
        if (!string.Equals(error.Path, path, StringComparison.Ordinal))
        {
            return new DiscoveryException(DiscoveryFailure.Mismatch, authoritative: false, httpStatus: status, retryAfter: retryAfter);
        }
        if (!IsFresh(error.GeneratedAt))
        {
            return new DiscoveryException(DiscoveryFailure.Stale, authoritative: false, httpStatus: status, retryAfter: retryAfter);
        }
        var failure = code switch
        {
            "NOT_FOUND" => DiscoveryFailure.NotFound,
            "NOT_READY" => DiscoveryFailure.NotReady,
            "RATE_LIMITED" => DiscoveryFailure.RateLimited,
            _ => DiscoveryFailure.ServerError,
        };
        return new DiscoveryException(failure, authoritative: true, httpStatus: status, retryAfter: retryAfter);
    }

    private static string? SingleSignatureHeader(HttpResponseMessage response)
    {
        if (!response.Headers.TryGetValues(IndexerSignature.HeaderName, out var values))
        {
            return null;
        }
        using var enumerator = values.GetEnumerator();
        if (!enumerator.MoveNext())
        {
            return null;
        }
        var first = enumerator.Current;
        // Two signature headers are ambiguous: treat as unsigned (rejected).
        return enumerator.MoveNext() ? null : first;
    }

    private bool IsFresh(DateTimeOffset? generatedAt)
    {
        if (generatedAt is not { } at)
        {
            return false;
        }
        var now = _time.GetUtcNow();
        return now - at <= _options.MaxDirectoryAge && at - now <= _options.MaxFutureSkew;
    }

    private void CheckFreshness(DateTimeOffset? generatedAt, int status)
    {
        if (!IsFresh(generatedAt))
        {
            throw new DiscoveryException(DiscoveryFailure.Stale, httpStatus: status);
        }
    }

    private static T Deserialize<T>(byte[] body, System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> info) where T : class
    {
        try
        {
            return JsonSerializer.Deserialize(body, info) ?? throw new DiscoveryException(DiscoveryFailure.InvalidResponse);
        }
        catch (JsonException ex)
        {
            throw new DiscoveryException(DiscoveryFailure.InvalidResponse, inner: ex);
        }
    }

    private static ServerDirectory ToDirectory(IndexerServersWire wire, IEnumerable<IndexerServerWire> servers, VerifiedResponse verified)
    {
        var entries = new List<ServerDirectoryEntry>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var server in servers)
        {
            if (ToEntry(server) is { } entry && seen.Add(entry.Id))
            {
                entries.Add(entry);
            }
        }
        return new ServerDirectory
        {
            IndexerName = wire.Indexer?.Name ?? string.Empty,
            IndexerVersion = wire.Indexer?.Version ?? string.Empty,
            GeneratedAt = wire.GeneratedAt ?? default,
            TtlSeconds = (int)Math.Clamp(wire.TtlSeconds ?? 0, 0, 86_400),
            Locale = wire.Locale ?? string.Empty,
            Servers = entries,
            KeyId = verified.KeyId,
            Indexer = verified.Indexer,
        };
    }

    /// <summary>An entry, or <c>null</c> when it does not validate (bad id, url, region or status).</summary>
    internal static ServerDirectoryEntry? ToEntry(IndexerServerWire server)
    {
        if (!IsValidServerId(server.Id)
            || string.IsNullOrWhiteSpace(server.Name)
            || !ServerOrigin.TryParse(server.Url, out var origin, out _))
        {
            return null;
        }
        CrisisRegion? region = server.Region switch
        {
            "KR" => CrisisRegion.Kr,
            "CN" => CrisisRegion.Cn,
            _ => null,
        };
        ServerStatus? status = server.Status switch
        {
            "ONLINE" => ServerStatus.Online,
            "DEGRADED" => ServerStatus.Degraded,
            "OFFLINE" => ServerStatus.Offline,
            _ => null,
        };
        if (region is null || status is null)
        {
            return null;
        }
        var names = server.Names is { Count: > 0 } map
            ? new Dictionary<string, string>(map, StringComparer.Ordinal)
            : new Dictionary<string, string>(StringComparer.Ordinal) { ["ko_KR"] = server.Name };
        return new ServerDirectoryEntry
        {
            Id = server.Id!,
            Name = server.Name,
            Names = names,
            Description = server.Description,
            Origin = origin,
            Region = region.Value,
            Status = status.Value,
            LatencyMs = server.LatencyMs,
            Version = server.Version,
            DbEngine = server.DbEngine,
            SchemaVersion = server.SchemaVersion,
            ServerIdMatches = server.ServerIdMatches,
            Tags = server.Tags is { } tags ? [.. tags] : [],
            LastCheckedAt = server.LastCheckedAt,
            LastOnlineAt = server.LastOnlineAt,
        };
    }

    internal static TimeSpan? RetryAfterOf(HttpResponseMessage response, TimeProvider? time = null)
    {
        var header = response.Headers.RetryAfter;
        if (header?.Delta is { } delta)
        {
            return delta < TimeSpan.Zero ? TimeSpan.Zero : delta;
        }
        if (header?.Date is { } date)
        {
            var wait = date - (time ?? TimeProvider.System).GetUtcNow();
            return wait < TimeSpan.Zero ? TimeSpan.Zero : wait;
        }
        return null;
    }

    internal static async Task<byte[]> ReadCappedAsync(HttpContent content, int maxBytes, CancellationToken cancellationToken)
    {
        if (content.Headers.ContentLength is > 0 and var length && length > maxBytes)
        {
            throw new InvalidDataException("Response too large.");
        }
        await using var stream = await content.ReadAsStreamAsync(cancellationToken).ConfigureAwait(false);
        using var buffer = new MemoryStream();
        var chunk = new byte[16 * 1024];
        int read;
        while ((read = await stream.ReadAsync(chunk, cancellationToken).ConfigureAwait(false)) > 0)
        {
            if (buffer.Length + read > maxBytes)
            {
                throw new InvalidDataException("Response too large.");
            }
            buffer.Write(chunk, 0, read);
        }
        return buffer.ToArray();
    }

    [GeneratedRegex("^[a-z0-9-]{1,64}$", RegexOptions.CultureInvariant)]
    private static partial Regex ServerIdPattern();
}

/// <summary>Accepted health answer of a 46Hz server.</summary>
public sealed record ServerHealth(string Status, string? ServerId, string? Version, string? DbEngine, long? SchemaVersion)
{
    /// <summary><c>status == "ok"</c> (a <c>degraded</c> server is reachable but its database is not).</summary>
    public bool IsOk => string.Equals(Status, "ok", StringComparison.Ordinal);
}

/// <summary>Why a server health check failed.</summary>
public enum HealthFailure
{
    /// <summary>http:// outside a debug build or for a non-loopback host.</summary>
    InsecureTransport,
    Unreachable,
    Timeout,
    /// <summary>Non-2xx (redirects included: they are not followed).</summary>
    HttpError,
    /// <summary>Not JSON or not the health shape.</summary>
    InvalidResponse,
    /// <summary><c>service</c> is not <c>46hz-server</c>.</summary>
    WrongService,
    /// <summary>The server reports a different (non-null) <c>serverId</c> than the saved / listed one.</summary>
    ServerIdMismatch,
}

/// <summary>Result of <see cref="ServerHealthClient.CheckAsync"/>.</summary>
public sealed record ServerHealthResult(ServerHealth? Health, HealthFailure? Failure, int? HttpStatus = null)
{
    public bool Succeeded => Health is not null && Failure is null;
}

/// <summary><c>GET {server}/api/v1/health</c> with a short timeout (spec §2: 5 s).</summary>
public sealed class ServerHealthClient(HttpClient http, DiscoveryOptions options, ClientIdentity? identity = null)
{
    public const string HealthPath = "/api/v1/health";
    public const string ServiceName = "46hz-server";

    private readonly HttpClient _http = http ?? throw new ArgumentNullException(nameof(http));
    private readonly DiscoveryOptions _options = options ?? throw new ArgumentNullException(nameof(options));
    private readonly ClientIdentity _identity = identity ?? ClientIdentity.Unknown();

    /// <summary>
    /// Checks <paramref name="origin"/>. With <paramref name="expectedServerId"/> set, a non-null
    /// <c>serverId</c> must equal it (README client flow: "serverId, when non-null, equals the saved id");
    /// manual servers pass <c>null</c>.
    /// </summary>
    public async Task<ServerHealthResult> CheckAsync(ServerOrigin origin, string? expectedServerId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        if (!origin.IsAllowedTransport)
        {
            return new ServerHealthResult(null, HealthFailure.InsecureTransport);
        }
        using var request = new HttpRequestMessage(HttpMethod.Get, origin.Combine(HealthPath));
        request.Headers.Accept.ParseAdd("application/json");
        _identity.Apply(request);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(_options.HealthTimeout);
        try
        {
            using var response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token).ConfigureAwait(false);
            var status = (int)response.StatusCode;
            if (!response.IsSuccessStatusCode)
            {
                return new ServerHealthResult(null, HealthFailure.HttpError, status);
            }
            byte[] body;
            try
            {
                body = await IndexerClient.ReadCappedAsync(response.Content, 64 * 1024, timeout.Token).ConfigureAwait(false);
            }
            catch (InvalidDataException)
            {
                return new ServerHealthResult(null, HealthFailure.InvalidResponse, status);
            }
            ServerHealthWire? wire;
            try
            {
                wire = JsonSerializer.Deserialize(body, DiscoveryJsonContext.Default.ServerHealthWire);
            }
            catch (JsonException)
            {
                return new ServerHealthResult(null, HealthFailure.InvalidResponse, status);
            }
            if (wire?.Service is null || wire.Status is null)
            {
                return new ServerHealthResult(null, HealthFailure.InvalidResponse, status);
            }
            if (!string.Equals(wire.Service, ServiceName, StringComparison.Ordinal))
            {
                return new ServerHealthResult(null, HealthFailure.WrongService, status);
            }
            var health = new ServerHealth(wire.Status, wire.ServerId, wire.Version, wire.DbEngine, wire.SchemaVersion);
            if (expectedServerId is not null && wire.ServerId is not null
                && !string.Equals(wire.ServerId, expectedServerId, StringComparison.Ordinal))
            {
                return new ServerHealthResult(health, HealthFailure.ServerIdMismatch, status);
            }
            return new ServerHealthResult(health, null, status);
        }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
        {
            return new ServerHealthResult(null, HealthFailure.Timeout);
        }
        catch (Exception ex) when (TransportErrors.IsTransport(ex))
        {
            return new ServerHealthResult(null, HealthFailure.Unreachable);
        }
    }
}
