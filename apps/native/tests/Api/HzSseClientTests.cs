using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Threading.Channels;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Tests.Api;

/// <summary>A response body fed by the test: chunks arrive when written; <see cref="End"/> closes it; otherwise reads
/// wait (a silent connection) until cancelled.</summary>
public sealed class ChannelStream : Stream
{
    private readonly Channel<byte[]?> _chunks = Channel.CreateUnbounded<byte[]?>();
    private byte[]? _current;
    private int _offset;
    private bool _ended;
    private int _chunksRead;

    /// <summary>Chunks the reader has taken so far (the reader finished with every earlier chunk).</summary>
    public int ChunksRead => Volatile.Read(ref _chunksRead);

    public void Write(string text) => _chunks.Writer.TryWrite(Encoding.UTF8.GetBytes(text));

    public void End() => _chunks.Writer.TryWrite(null);

    public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
    {
        if (_ended)
        {
            return 0;
        }
        if (_current is null || _offset >= _current.Length)
        {
            var next = await _chunks.Reader.ReadAsync(cancellationToken);
            if (next is null)
            {
                _ended = true;
                return 0;
            }
            _current = next;
            _offset = 0;
            Interlocked.Increment(ref _chunksRead);
        }
        var count = Math.Min(buffer.Length, _current.Length - _offset);
        _current.AsMemory(_offset, count).CopyTo(buffer);
        _offset += count;
        return count;
    }

    public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken) =>
        ReadAsync(buffer.AsMemory(offset, count), cancellationToken).AsTask();

    public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();

    public override bool CanRead => true;
    public override bool CanSeek => false;
    public override bool CanWrite => false;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
    public override void Flush() { }
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}

public sealed class HzSseClientTests
{
    private static readonly ServerOrigin A = ServerOrigin.Parse("https://a.example.com");
    private static readonly ServerOrigin B = ServerOrigin.Parse("https://b.example.com");

    private const string Lease = """{"letterId":"l1","status":"OFFERED","expiresAt":"2026-11-03T01:00:00Z","mine":true}""";
    private const string Available = """{"letterId":"l2","availableAt":"2026-11-03T01:00:00Z"}""";
    private const string Delivered = """{"letterId":"l1","replyId":"r1","deliveredAt":"2026-11-03T01:00:00Z"}""";

    private sealed class Harness
    {
        public Harness(Func<HttpRequestMessage, int, HttpResponseMessage> respond, HzSseOptions? options = null,
            TimeProvider? time = null)
        {
            var calls = 0;
            Handler = new FakeHttpHandler(request => respond(request, Interlocked.Increment(ref calls)));
            Active.Connect(new SavedServer { Id = "a-1", Origin = A, Name = "A" });
            Client = new HzSseClient(new HttpClient(Handler) { Timeout = Timeout.InfiniteTimeSpan }, Active, Sessions,
                options ?? new HzSseOptions { InitialReconnectDelay = TimeSpan.FromMilliseconds(10) }, time, random: () => 1.0);
        }

        public FakeHttpHandler Handler { get; }

        public ActiveServerContext Active { get; } = new();

        public SessionStore Sessions { get; } = new(new InMemorySecureStore());

        public HzSseClient Client { get; }

        /// <summary>Collects events until <paramref name="stop"/> says so (or 10 s pass).</summary>
        public async Task<List<HzEvent>> CollectAsync(Func<List<HzEvent>, bool> stop)
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
            var events = new List<HzEvent>();
            await foreach (var hzEvent in Client.ReadEventsAsync(cancellationToken: timeout.Token))
            {
                events.Add(hzEvent);
                if (stop(events))
                {
                    break;
                }
            }
            Assert.False(timeout.IsCancellationRequested, "timed out: " + string.Join(", ", events));
            return events;
        }
    }

    /// <summary>Waits (real time, at most 10 s) until <paramref name="condition"/> holds.</summary>
    private static async Task WaitUntilAsync(Func<bool> condition)
    {
        var deadline = Environment.TickCount64 + 10_000;
        while (!condition())
        {
            Assert.True(Environment.TickCount64 < deadline, "condition not met within 10 s");
            await Task.Delay(5);
        }
    }

    private static HttpResponseMessage EventStream(ChannelStream stream)
    {
        var content = new StreamContent(stream);
        content.Headers.ContentType = new MediaTypeHeaderValue("text/event-stream");
        return new HttpResponseMessage(HttpStatusCode.OK) { Content = content };
    }

    private static HttpResponseMessage EventStream(string text, bool end)
    {
        var stream = new ChannelStream();
        stream.Write(text);
        if (end)
        {
            stream.End();
        }
        return EventStream(stream);
    }

    private static IEnumerable<HzEvent> ServerEvents(IEnumerable<HzEvent> events) => events.Where(e => e is not HzStreamStatus);

    [Fact]
    public async Task Streams_typed_events_with_the_bearer_and_client_headers()
    {
        var h = new Harness((_, _) => EventStream(
            ": connected\n\n" +
            $"event: lease.updated\ndata: {Lease}\n\n" +
            $"event: letter.available\ndata: {Available}\n\n" +
            $"event: reply.delivered\r\ndata: {Delivered}\r\n\r\n" +
            "event: heartbeat\ndata: {\"at\":\"2026-11-03T01:02:03.000Z\"}\n\n" +
            "event: resync\ndata: {}\n\n" +
            "event: future.thing\ndata: {}\n\n" +
            "event: moderation.alert\ndata: {broken\n\n" +
            $"event: letter.available\ndata: {Available}\n\n", end: false));
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var events = await h.CollectAsync(e => ServerEvents(e).Count() == 6);

        Assert.Equal(new HzStreamStatus(HzStreamState.Connected), events[0]);
        var typed = ServerEvents(events).ToList();
        Assert.True(Assert.IsType<HzLeaseUpdated>(typed[0]).Data.Mine);
        Assert.Equal("l2", Assert.IsType<HzLetterAvailable>(typed[1]).Data.LetterId);
        Assert.Equal("r1", Assert.IsType<HzReplyDelivered>(typed[2]).Data.ReplyId);
        Assert.IsType<HzHeartbeat>(typed[3]);
        Assert.Equal(new HzResync(Synthetic: false), typed[4]);
        Assert.IsType<HzLetterAvailable>(typed[5]);

        var request = Assert.Single(h.Handler.Requests);
        Assert.Equal("https://a.example.com/api/v1/events/stream", request.Uri.ToString());
        Assert.Equal("Bearer tok-a", request.Header("Authorization"));
        Assert.Equal("maui", request.Header("X-Hz-Client"));
        Assert.StartsWith("46Hz-MAUI/", request.Header("User-Agent"));
        Assert.Null(request.Header("X-Hz-Device-Model"));
        Assert.Equal("text/event-stream", request.Header("Accept"));
        Assert.Null(request.Header("X-Hz-Staff-Token"));
    }

    [Fact]
    public async Task Reconnects_with_backoff_and_emits_a_synthetic_resync()
    {
        var h = new Harness((_, call) => call == 1
            ? EventStream($"id: 5\nevent: letter.available\ndata: {Available}\n\n", end: true)
            : EventStream($"event: reply.delivered\ndata: {Delivered}\n\n", end: false));
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var events = await h.CollectAsync(e => e.OfType<HzReplyDelivered>().Any());

        Assert.Collection(events,
            e => Assert.Equal(new HzStreamStatus(HzStreamState.Connected), e),
            e => Assert.IsType<HzLetterAvailable>(e),
            e => Assert.Equal(new HzStreamStatus(HzStreamState.Reconnecting, TimeSpan.FromMilliseconds(10)), e),
            e => Assert.Equal(new HzStreamStatus(HzStreamState.Connected), e),
            e => Assert.Equal(new HzResync(Synthetic: true), e),
            e => Assert.IsType<HzReplyDelivered>(e));
        Assert.Equal(2, h.Handler.Requests.Count);
        Assert.Null(h.Handler.Requests[0].Header("Last-Event-ID"));
        Assert.Equal("5", h.Handler.Requests[1].Header("Last-Event-ID"));
    }

    [Fact]
    public async Task Failures_back_off_exponentially_honoring_retry_and_retry_after()
    {
        var h = new Harness((_, call) => call switch
        {
            1 => EventStream("retry: 40\n: hello\n\n", end: true),
            2 => throw new HttpRequestException("refused"),
            3 => Responses.Error(HttpStatusCode.BadGateway, "INTERNAL"),
            4 => Responses.Json(HttpStatusCode.OK, "{}"),
            _ => Responses.Json((HttpStatusCode)429, """{"error":{"code":"RATE_LIMITED"}}""", ("Retry-After", "15")),
        });
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var events = await h.CollectAsync(e => e.OfType<HzStreamStatus>().Count(s => s.State == HzStreamState.Reconnecting) == 5);
        var delays = events.OfType<HzStreamStatus>().Where(s => s.State == HzStreamState.Reconnecting).Select(s => s.RetryIn!.Value.TotalMilliseconds);
        // retry: 40 → 40, 80, 160, 320 ms; then Retry-After 15 s is the floor.
        Assert.Equal([40, 80, 160, 320, 15_000], delays);

        var jitter = new HzSseClient(new HttpClient(), new ActiveServerContext(), h.Sessions,
            new HzSseOptions { MaxReconnectDelay = TimeSpan.FromSeconds(60) }, random: () => 0.0);
        Assert.Equal(TimeSpan.FromMilliseconds(500), jitter.ReconnectDelay(1, TimeSpan.FromSeconds(1), null));
        Assert.Equal(TimeSpan.FromSeconds(30), jitter.ReconnectDelay(30, TimeSpan.FromSeconds(1), null));
        Assert.Equal(TimeSpan.FromSeconds(9), jitter.ReconnectDelay(1, TimeSpan.FromSeconds(1), TimeSpan.FromSeconds(9)));
    }

    [Fact]
    public async Task A_broken_connection_reconnects_instead_of_failing()
    {
        // Android's AndroidMessageHandler throws WebException for some broken connections.
        var h = new Harness((_, call) => call == 1
                ? throw new WebException("unexpected end of stream on com.android.okhttp.Address@1b96478b")
                : EventStream($"event: letter.available\ndata: {Available}\n\n", end: false),
            new HzSseOptions { InitialReconnectDelay = TimeSpan.FromMilliseconds(10) });
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var events = await h.CollectAsync(e => e.OfType<HzLetterAvailable>().Any());

        Assert.Contains(events, e => e is HzStreamStatus { State: HzStreamState.Reconnecting });
        Assert.Equal(2, h.Handler.Requests.Count);
    }

    [Fact]
    public async Task Oversized_events_drop_the_connection_with_a_growing_backoff()
    {
        // The stream stays open after the oversized line: the client hangs up by itself.
        var h = new Harness((_, call) => call <= 3
                ? EventStream($"event: letter.available\ndata: {new string('x', 200)}", end: false)
                : EventStream($"event: letter.available\ndata: {Available}\n\n", end: false),
            new HzSseOptions { InitialReconnectDelay = TimeSpan.FromMilliseconds(10), MaxEventChars = 128 });
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var events = await h.CollectAsync(e => e.OfType<HzLetterAvailable>().Any());

        var delays = events.OfType<HzStreamStatus>().Where(s => s.State == HzStreamState.Reconnecting).Select(s => s.RetryIn!.Value.TotalMilliseconds);
        Assert.Equal([10, 20, 40], delays);
        Assert.Equal("l2", events.OfType<HzLetterAvailable>().Single().Data.LetterId);
        Assert.Equal(4, h.Handler.Requests.Count);
    }

    [Fact]
    public async Task Silent_connections_are_dropped_by_the_heartbeat_watchdog()
    {
        var silent = new ChannelStream();
        silent.Write(": connected\n\n");
        var h = new Harness((_, call) => call == 1 ? EventStream(silent) : EventStream($"event: letter.available\ndata: {Available}\n\n", end: false),
            new HzSseOptions { HeartbeatTimeout = TimeSpan.FromMilliseconds(300), InitialReconnectDelay = TimeSpan.FromMilliseconds(10) });
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var started = DateTime.UtcNow;
        var events = await h.CollectAsync(e => e.OfType<HzLetterAvailable>().Any());
        Assert.True(DateTime.UtcNow - started >= TimeSpan.FromMilliseconds(250));
        Assert.Contains(new HzStreamStatus(HzStreamState.Reconnecting, TimeSpan.FromMilliseconds(10)), events);
        Assert.Contains(new HzResync(Synthetic: true), events);
        Assert.Equal(2, h.Handler.Requests.Count);
    }

    [Fact]
    public async Task Regular_traffic_keeps_the_watchdog_quiet()
    {
        // A manual clock keeps this independent of runner speed: each keep-alive is read before the clock
        // moves 400 ms, so 3.2 s pass against a 1 s watchdog without any 1 s gap between reads.
        var time = new Hz46.Tests.Support.ManualTimeProvider();
        var stream = new ChannelStream();
        var h = new Harness((_, _) => EventStream(stream),
            new HzSseOptions { HeartbeatTimeout = TimeSpan.FromSeconds(1), InitialReconnectDelay = TimeSpan.FromMilliseconds(10) },
            time);
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var collecting = h.CollectAsync(e => e.OfType<HzLetterAvailable>().Any());

        for (var i = 1; i <= 8; i++)
        {
            stream.Write(": keep-alive\n\n");
            await WaitUntilAsync(() => stream.ChunksRead >= i);
            time.Advance(TimeSpan.FromMilliseconds(400));
        }
        stream.Write($"event: letter.available\ndata: {Available}\n\n");

        var events = await collecting;
        Assert.DoesNotContain(events, e => e is HzStreamStatus { State: HzStreamState.Reconnecting });
        Assert.Single(h.Handler.Requests);
    }

    [Fact]
    public async Task Unauthenticated_ends_the_stream_and_clears_the_session()
    {
        var h = new Harness((_, _) => Responses.Error(HttpStatusCode.Unauthorized, "UNAUTHENTICATED"));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var expired = 0;
        h.Sessions.SessionExpired += (_, _) => expired++;

        var ex = await Assert.ThrowsAsync<ApiException>(() => h.CollectAsync(_ => false));
        Assert.Equal(ErrorCode.Unauthenticated, ex.Code);
        Assert.Equal(1, expired);
        Assert.Null(await h.Sessions.GetTokenAsync(A));
        Assert.Single(h.Handler.Requests);

        // No token at all: nothing is sent.
        var none = new Harness((_, _) => EventStream("", end: false));
        Assert.Equal(ErrorCode.Unauthenticated, (await Assert.ThrowsAsync<ApiException>(() => none.CollectAsync(_ => false))).Code);
        Assert.Empty(none.Handler.Requests);
    }

    [Fact]
    public async Task A_late_401_for_a_replaced_token_reconnects_with_the_new_session()
    {
        Harness? h = null;
        h = new Harness((request, call) =>
        {
            if (call == 1)
            {
                // Recovery finished while the old stream request was in flight.
                var stored = h!.Sessions.SetTokenAsync(A, "tok-new");
                Assert.True(stored.IsCompletedSuccessfully);
                return Responses.Error(HttpStatusCode.Unauthorized, "UNAUTHENTICATED");
            }
            return EventStream($"event: letter.available\ndata: {Available}\n\n", end: false);
        });
        await h.Sessions.SetTokenAsync(A, "tok-old");
        var expired = 0;
        h.Sessions.SessionExpired += (_, _) => expired++;

        var events = await h.CollectAsync(e => e.OfType<HzLetterAvailable>().Any());

        Assert.Contains(new HzStreamStatus(HzStreamState.Reconnecting, TimeSpan.Zero), events);
        Assert.Equal("Bearer tok-old", h.Handler.Requests[0].Header("Authorization"));
        Assert.Equal("Bearer tok-new", h.Handler.Requests[1].Header("Authorization"));
        Assert.Equal("tok-new", await h.Sessions.GetTokenAsync(A));
        Assert.Equal(0, expired);
    }

    [Fact]
    public async Task Suspended_and_forbidden_are_terminal()
    {
        var h = new Harness((_, _) => Responses.Error(HttpStatusCode.Forbidden, "SUSPENDED"));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var suspended = 0;
        h.Sessions.AccountSuspended += (_, _) => suspended++;
        Assert.Equal(ErrorCode.Suspended, (await Assert.ThrowsAsync<ApiException>(() => h.CollectAsync(_ => false))).Code);
        Assert.Equal(1, suspended);
        Assert.Equal("tok-a", await h.Sessions.GetTokenAsync(A));
    }

    [Fact]
    public async Task A_staff_moderation_alert_is_not_an_event_of_the_apps()
    {
        // Only staff streams carry it, and the apps open none (staff work in the web console): a well-formed one that
        // reached a device stream anyway is skipped like any name this build does not know.
        var h = new Harness((_, _) => EventStream(
            """event: moderation.alert""" + "\n" +
            """data: {"action":"ROUTED","at":"2026-11-03T01:00:00Z","riskLevel":"HIGH","targetId":"l1","targetType":"LETTER"}""" + "\n\n" +
            $"event: letter.available\ndata: {Available}\n\n", end: false));
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var events = await h.CollectAsync(e => e.OfType<HzLetterAvailable>().Any());

        Assert.Single(ServerEvents(events));
        var request = Assert.Single(h.Handler.Requests);
        Assert.Equal("Bearer tok-a", request.Header("Authorization"));
        Assert.Null(request.Header("X-Hz-Staff-Token"));
    }

    [Fact]
    public async Task Switching_servers_reconnects_at_once_with_the_new_origins_token()
    {
        var first = new ChannelStream();
        first.Write($": connected\n\nevent: letter.available\ndata: {Available}\n\n");
        var h = new Harness((request, _) => request.RequestUri!.Host == "a.example.com"
            ? EventStream(first)
            : EventStream($"event: reply.delivered\ndata: {Delivered}\n\n", end: false));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        await h.Sessions.SetTokenAsync(B, "tok-b");

        var events = await h.CollectAsync(e =>
        {
            if (e[^1] is HzLetterAvailable)
            {
                h.Active.Connect(new SavedServer { Id = "b-1", Origin = B, Name = "B" });
            }
            return e.OfType<HzReplyDelivered>().Any();
        });

        Assert.Contains(new HzStreamStatus(HzStreamState.Reconnecting, TimeSpan.Zero), events);
        Assert.Equal(2, h.Handler.Requests.Count);
        Assert.Equal("Bearer tok-a", h.Handler.Requests[0].Header("Authorization"));
        Assert.Equal("https://b.example.com/api/v1/events/stream", h.Handler.Requests[1].Uri.ToString());
        Assert.Equal("Bearer tok-b", h.Handler.Requests[1].Header("Authorization"));
    }
}
