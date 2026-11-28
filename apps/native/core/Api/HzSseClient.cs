using System.Net;
using System.Net.Http.Headers;
using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Serialization.Metadata;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Core.Api;

/// <summary>A typed event from <c>GET /api/v1/events/stream</c>.</summary>
public abstract record HzEvent;

/// <summary><c>lease.updated</c> (<see cref="LeaseUpdated.Mine"/>: the update concerns the recipient's own lease).</summary>
public sealed record HzLeaseUpdated(LeaseUpdated Data) : HzEvent;

/// <summary><c>letter.available</c>: a letter entered the reply pool.</summary>
public sealed record HzLetterAvailable(LetterAvailable Data) : HzEvent;

/// <summary><c>reply.delivered</c>: a reply to one of the user's letters arrived.</summary>
public sealed record HzReplyDelivered(ReplyDelivered Data) : HzEvent;

/// <summary><c>heartbeat</c> (every 15 s; keeps the watchdog quiet).</summary>
public sealed record HzHeartbeat(DateTimeOffset At) : HzEvent;

/// <summary>Events may have been missed: refetch. <see cref="Synthetic"/> after every reconnect (events are not
/// replayed); otherwise sent by the server when the stream lagged.</summary>
public sealed record HzResync(bool Synthetic) : HzEvent;

public enum HzStreamState
{
    Connected,
    Reconnecting,
}

/// <summary>Connection status of the stream (not a server event).</summary>
public sealed record HzStreamStatus(HzStreamState State, TimeSpan? RetryIn = null) : HzEvent;

public sealed class HzSseOptions
{
    /// <summary>No bytes (events, heartbeats or comments) for this long → reconnect.</summary>
    public TimeSpan HeartbeatTimeout { get; init; } = TimeSpan.FromSeconds(45);

    /// <summary>First reconnect delay when the server sent no <c>retry:</c>.</summary>
    public TimeSpan InitialReconnectDelay { get; init; } = TimeSpan.FromSeconds(1);

    public TimeSpan MaxReconnectDelay { get; init; } = TimeSpan.FromSeconds(60);

    /// <summary>Timeout for the response headers of one connection attempt.</summary>
    public TimeSpan ConnectTimeout { get; init; } = TimeSpan.FromSeconds(20);

    /// <summary>Size limit of one event (<see cref="SseParser"/>). A connection that passes it is dropped and
    /// reconnected like a broken one, with a backoff that grows while the server keeps doing it.</summary>
    public int MaxEventChars { get; init; } = SseParser.DefaultMaxEventChars;
}

/// <summary>
/// Client of the server-sent event stream: the device session's Bearer header, a spec-compliant parser
/// (<see cref="SseParser"/>), reconnect with exponential backoff + jitter (honoring <c>retry:</c> and
/// <c>Retry-After</c>), a synthetic <see cref="HzResync"/> after every reconnect, and a heartbeat watchdog. A change of
/// the active server or of its session reconnects with the new origin's credential. <c>UNAUTHENTICATED</c> /
/// <c>SUSPENDED</c> and other 4xx answers end the enumeration with <see cref="ApiException"/> (after the same session
/// handling as <see cref="HzApiClient"/>). The HttpClient must have no overall timeout and no resilience handler.
/// </summary>
public sealed class HzSseClient
{
    public const string StreamPath = "/api/v1/events/stream";

    private readonly HttpClient _http;
    private readonly ActiveServerContext _active;
    private readonly SessionStore _sessions;
    private readonly HzSseOptions _options;
    private readonly TimeProvider _time;
    private readonly Func<double> _random;

    private readonly ClientIdentity _identity;

    public HzSseClient(HttpClient http, ActiveServerContext active, SessionStore sessions, HzSseOptions? options = null,
        TimeProvider? timeProvider = null, Func<double>? random = null, ClientIdentity? identity = null)
    {
        _http = http ?? throw new ArgumentNullException(nameof(http));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _options = options ?? new HzSseOptions();
        _time = timeProvider ?? TimeProvider.System;
        _random = random ?? Random.Shared.NextDouble;
        _identity = identity ?? ClientIdentity.Unknown();
    }

    /// <summary>Reconnect delay for the <paramref name="failures"/>-th consecutive failure: exponential from
    /// <paramref name="baseDelay"/>, capped, with "equal jitter" (between half and the full delay), never below
    /// <paramref name="retryAfter"/>.</summary>
    public TimeSpan ReconnectDelay(int failures, TimeSpan baseDelay, TimeSpan? retryAfter)
    {
        var exponent = Math.Clamp(failures - 1, 0, 16);
        var ceiling = Math.Min(_options.MaxReconnectDelay.TotalMilliseconds, baseDelay.TotalMilliseconds * Math.Pow(2, exponent));
        var jittered = TimeSpan.FromMilliseconds(ceiling * (0.5 + (0.5 * Math.Clamp(_random(), 0, 1))));
        return retryAfter is { } floor && floor > jittered ? floor : jittered;
    }

    /// <summary>Streams events until <paramref name="cancellationToken"/> is cancelled or a terminal error.</summary>
    /// <param name="letterId">Only events concerning one letter (<c>/events/letters/{id}</c>).</param>
    public async IAsyncEnumerable<HzEvent> ReadEventsAsync(
        string? letterId = null,
        [EnumeratorCancellation] CancellationToken cancellationToken = default)
    {
        var path = letterId is null ? StreamPath : "/api/v1/events/letters/" + Uri.EscapeDataString(letterId);
        var parser = new SseParser(_options.MaxEventChars);
        var failures = 0;
        var oversized = 0;
        var connectedBefore = false;
        var buffer = new byte[8192];

        while (!cancellationToken.IsCancellationRequested)
        {
            if (_active.Origin is not { } origin)
            {
                // No server selected (e.g. "change server"): nothing to stream from.
                yield break;
            }
            var token = await _sessions.GetTokenAsync(origin, cancellationToken).ConfigureAwait(false);
            if (token is null)
            {
                throw new ApiException(ErrorCode.Unauthenticated, 401);
            }

            using var connection = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            var credentialChanged = false;
            void OnServerChanged(object? sender, ActiveServerChangedEventArgs e)
            {
                credentialChanged = true;
                TryCancel(connection);
            }
            void OnSessionChanged(object? sender, SessionEventArgs e)
            {
                if (e.Origin == origin)
                {
                    credentialChanged = true;
                    TryCancel(connection);
                }
            }
            _active.Changed += OnServerChanged;
            _sessions.SessionChanged += OnSessionChanged;
            TimeSpan? retryAfter = null;
            var tooLarge = false;
            try
            {
                var opened = await OpenAsync(origin, path, token, parser.LastEventId, connection.Token, cancellationToken).ConfigureAwait(false);
                retryAfter = opened.RetryAfter;
                if (opened.Response is { } response)
                {
                    using (response)
                    {
                        var stream = await ReadStreamAsync(response, connection.Token).ConfigureAwait(false);
                        if (stream is not null)
                        {
                            await using (stream.ConfigureAwait(false))
                            {
                                parser.ResetConnection();
                                yield return new HzStreamStatus(HzStreamState.Connected);
                                if (connectedBefore)
                                {
                                    yield return new HzResync(Synthetic: true);
                                }
                                connectedBefore = true;

                                using var watchdog = _time.CreateTimer(static state => TryCancel((CancellationTokenSource)state!), connection,
                                    _options.HeartbeatTimeout, Timeout.InfiniteTimeSpan);
                                while (true)
                                {
                                    var read = await ReadChunkAsync(stream, buffer, connection.Token).ConfigureAwait(false);
                                    if (read <= 0)
                                    {
                                        break;
                                    }
                                    watchdog.Change(_options.HeartbeatTimeout, Timeout.InfiniteTimeSpan);
                                    failures = 0;
                                    if (Push(parser, buffer.AsSpan(0, read)) is not { } messages)
                                    {
                                        tooLarge = true;
                                        break;
                                    }
                                    foreach (var message in messages)
                                    {
                                        if (ToEvent(message) is { } hzEvent)
                                        {
                                            yield return hzEvent;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            finally
            {
                _active.Changed -= OnServerChanged;
                _sessions.SessionChanged -= OnSessionChanged;
            }

            if (cancellationToken.IsCancellationRequested)
            {
                yield break;
            }
            TimeSpan delay;
            if (credentialChanged)
            {
                // Another server or a new session: reconnect right away with the current credential.
                failures = 0;
                oversized = 0;
                delay = TimeSpan.Zero;
            }
            else
            {
                // End of stream, error, refused or silent (watchdog) connection: back off.
                failures++;
                if (tooLarge)
                {
                    // Bytes arrived, so failures restarted at 0; a server that keeps sending oversized events still
                    // backs off further each time instead of being re-downloaded every second.
                    failures = Math.Max(failures, ++oversized);
                }
                delay = ReconnectDelay(failures, parser.Retry ?? _options.InitialReconnectDelay, retryAfter);
            }
            yield return new HzStreamStatus(HzStreamState.Reconnecting, delay);
            if (!await DelayAsync(delay, cancellationToken).ConfigureAwait(false))
            {
                yield break;
            }
        }
    }

    private sealed record OpenResult(HttpResponseMessage? Response, TimeSpan? RetryAfter);

    /// <summary>Opens one connection. Returns the 200 event-stream response, or a retryable failure; throws
    /// <see cref="ApiException"/> for terminal answers.</summary>
    private async Task<OpenResult> OpenAsync(ServerOrigin origin, string path, string token, string? lastEventId,
        CancellationToken connectionToken, CancellationToken outerToken)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, origin.Combine(path));
        request.Headers.Accept.ParseAdd("text/event-stream");
        request.Headers.CacheControl = new CacheControlHeaderValue { NoCache = true };
        _identity.Apply(request);
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        if (!string.IsNullOrEmpty(lastEventId))
        {
            request.Headers.TryAddWithoutValidation("Last-Event-ID", lastEventId);
        }

        using var connect = CancellationTokenSource.CreateLinkedTokenSource(connectionToken);
        connect.CancelAfter(_options.ConnectTimeout);
        HttpResponseMessage response;
        try
        {
            response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, connect.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!outerToken.IsCancellationRequested)
        {
            return new OpenResult(null, null);
        }
        catch (Exception ex) when (TransportErrors.IsTransport(ex))
        {
            return new OpenResult(null, null);
        }

        var status = (int)response.StatusCode;
        if (status == 200)
        {
            if (response.Content.Headers.ContentType?.MediaType is "text/event-stream")
            {
                return new OpenResult(response, null);
            }
            response.Dispose();
            return new OpenResult(null, null);
        }

        var retryAfter = IndexerClient.RetryAfterOf(response, _time);
        if (status >= 500 || status is 408 or 429)
        {
            response.Dispose();
            return new OpenResult(null, retryAfter);
        }

        ApiException error;
        using (response)
        {
            error = await ToApiExceptionAsync(response, outerToken).ConfigureAwait(false);
        }
        if (error.Code == ErrorCode.Unauthenticated)
        {
            await _sessions.HandleUnauthenticatedAsync(origin, token, CancellationToken.None).ConfigureAwait(false);
            if (await _sessions.GetTokenAsync(origin, CancellationToken.None).ConfigureAwait(false) is { } current
                && !string.Equals(current, token, StringComparison.Ordinal))
            {
                // The 401 belonged to a token replaced meanwhile (recovery finished): reconnect with the new one.
                return new OpenResult(null, TimeSpan.Zero);
            }
        }
        else if (error.Code == ErrorCode.Suspended)
        {
            _sessions.NotifySuspended(origin);
        }
        throw error;
    }

    private Task<ApiException> ToApiExceptionAsync(HttpResponseMessage response, CancellationToken ct) =>
        ApiException.FromResponseAsync(response, _time, ct);

    private static async Task<Stream?> ReadStreamAsync(HttpResponseMessage response, CancellationToken ct)
    {
        try
        {
            return await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
        }
        catch (Exception ex) when (TransportErrors.IsTransport(ex) || ex is OperationCanceledException)
        {
            return null;
        }
    }

    /// <summary>The events completed by <paramref name="bytes"/>, or <c>null</c> when one passed the size limit.</summary>
    private static IReadOnlyList<SseMessage>? Push(SseParser parser, ReadOnlySpan<byte> bytes)
    {
        try
        {
            return parser.Push(bytes);
        }
        catch (InvalidDataException)
        {
            return null;
        }
    }

    /// <summary>Bytes read, 0 at end of stream, -1 on failure / watchdog / cancellation.</summary>
    private static async Task<int> ReadChunkAsync(Stream stream, byte[] buffer, CancellationToken ct)
    {
        try
        {
            return await stream.ReadAsync(buffer, ct).ConfigureAwait(false);
        }
        catch (Exception ex) when (TransportErrors.IsTransport(ex) || ex is OperationCanceledException or ObjectDisposedException)
        {
            return -1;
        }
    }

    private async Task<bool> DelayAsync(TimeSpan delay, CancellationToken ct)
    {
        try
        {
            await Task.Delay(delay, _time, ct).ConfigureAwait(false);
            return true;
        }
        catch (OperationCanceledException)
        {
            return false;
        }
    }

    private static void TryCancel(CancellationTokenSource source)
    {
        try
        {
            source.Cancel();
        }
        catch (ObjectDisposedException)
        {
        }
    }

    /// <summary>Maps a parsed message to a typed event; unknown names and malformed data are skipped.</summary>
    public static HzEvent? ToEvent(SseMessage message)
    {
        ArgumentNullException.ThrowIfNull(message);
        return message.Event switch
        {
            "lease.updated" => Parse(message.Data, HzJsonContext.Default.LeaseUpdated) is { } lease ? new HzLeaseUpdated(lease) : null,
            "letter.available" => Parse(message.Data, HzJsonContext.Default.LetterAvailable) is { } letter ? new HzLetterAvailable(letter) : null,
            "reply.delivered" => Parse(message.Data, HzJsonContext.Default.ReplyDelivered) is { } reply ? new HzReplyDelivered(reply) : null,
            "heartbeat" => Parse(message.Data, HzJsonContext.Default.HeartbeatEvent) is { } beat ? new HzHeartbeat(beat.At) : null,
            "resync" => new HzResync(Synthetic: false),
            _ => null,
        };
    }

    private static T? Parse<T>(string data, JsonTypeInfo<T> info) where T : class
    {
        try
        {
            return JsonSerializer.Deserialize(data, info);
        }
        catch (JsonException)
        {
            return null;
        }
    }
}
