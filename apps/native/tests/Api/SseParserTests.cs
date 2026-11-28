using System.Text;
using Hz46.Core.Api;

namespace Hz46.Tests.Api;

public sealed class SseParserTests
{
    private static List<SseMessage> ParseAll(SseParser parser, params string[] chunks)
    {
        var messages = new List<SseMessage>();
        foreach (var chunk in chunks)
        {
            messages.AddRange(parser.Push(Encoding.UTF8.GetBytes(chunk)));
        }
        return messages;
    }

    [Fact]
    public void Parses_named_events_comments_and_multi_line_data()
    {
        var parser = new SseParser();
        var messages = ParseAll(parser,
            ": connected\n\n",
            "event: lease.updated\ndata: {\"a\":1}\n\n",
            "data: line one\ndata: line two\n\n",
            "event:heartbeat\ndata:{}\n\n");
        Assert.Equal(
            [
                new SseMessage("lease.updated", "{\"a\":1}", null),
                new SseMessage("message", "line one\nline two", null),
                new SseMessage("heartbeat", "{}", null),
            ],
            messages);
        Assert.Equal(11, parser.LinesSeen);
    }

    [Fact]
    public void Handles_every_line_ending_and_chunk_boundary()
    {
        var parser = new SseParser();
        var messages = ParseAll(parser,
            "event: a\r\ndata: 1\r\n\r\n",
            "event: b\rdata: 2\r\r",
            "event: c\r", "\ndata: 3\r", "\n\r", "\n",
            "ev", "ent: d\nda", "ta: 4", "\n", "\n");
        Assert.Equal(["a:1", "b:2", "c:3", "d:4"], messages.Select(m => $"{m.Event}:{m.Data}"));
    }

    [Fact]
    public void Splits_utf8_sequences_and_strips_one_bom()
    {
        var parser = new SseParser();
        var bytes = Encoding.UTF8.GetBytes("﻿data: 편지 ﻿\n\n");
        var messages = new List<SseMessage>();
        foreach (var b in bytes)
        {
            messages.AddRange(parser.Push([b]));
        }
        Assert.Equal("편지 ﻿", Assert.Single(messages).Data);
    }

    [Fact]
    public void Id_retry_and_field_rules()
    {
        var parser = new SseParser();
        var messages = ParseAll(parser,
            "id: 7\nretry: 2500\ndata: x\n\n",
            "data: y\n\n",
            "id: bad\0id\nretry: 12a\ndata\n\n",
            "unknown: z\ndata:  two spaces\n\n",
            "event: lonely\n\n",
            "data: never finished");
        Assert.Equal(
            [
                new SseMessage("message", "x", "7"),
                new SseMessage("message", "y", "7"),
                new SseMessage("message", "", "7"),
                new SseMessage("message", " two spaces", "7"),
            ],
            messages);
        Assert.Equal(TimeSpan.FromMilliseconds(2500), parser.Retry);
        Assert.Equal("7", parser.LastEventId);

        // A new connection drops the unterminated block but keeps id and retry.
        parser.ResetConnection();
        Assert.Empty(ParseAll(parser, "\n"));
        Assert.Equal("7", parser.LastEventId);
        Assert.Equal(TimeSpan.FromMilliseconds(2500), parser.Retry);
    }

    [Fact]
    public void An_event_may_fill_the_limit_but_not_pass_it()
    {
        // 16 characters: the pending line plus the data built so far.
        var parser = new SseParser(maxEventChars: 16);
        Assert.Equal("0123456789", Assert.Single(ParseAll(parser, "data: 0123456789\n\n")).Data);

        // One endless line, in one chunk or across many.
        Assert.Throws<InvalidDataException>(() => ParseAll(new SseParser(16), "data: 01234567890\n"));
        var split = new SseParser(16);
        ParseAll(split, "data: 0123", "4567", "89");
        Assert.Throws<InvalidDataException>(() => ParseAll(split, "0\r"));
        Assert.Throws<InvalidDataException>(() => ParseAll(new SseParser(16), ": a comment that never ends"));

        // Many short data lines add up, empty ones included.
        Assert.Throws<InvalidDataException>(() => ParseAll(new SseParser(16), "data: 1234\n", "data: 5678\n", "data: 9\n"));
        Assert.Throws<InvalidDataException>(() => ParseAll(new SseParser(16), string.Concat(Enumerable.Repeat("data\n", 32))));

        // A new connection starts clean (the half-built event of the dropped one is gone) and keeps the last id.
        var reused = new SseParser(16);
        ParseAll(reused, "id: 9\ndata: x\n\n", "event: old\ndata: abc\n");
        Assert.Throws<InvalidDataException>(() => ParseAll(reused, "data: 01234567890123"));
        reused.ResetConnection();
        Assert.Equal(new SseMessage("message", "ok", "9"), Assert.Single(ParseAll(reused, "data: ok\n\n")));

        Assert.Throws<ArgumentOutOfRangeException>(() => new SseParser(0));
        Assert.Equal(1024 * 1024, SseParser.DefaultMaxEventChars);
    }

    [Fact]
    public void Server_frames_map_to_typed_events()
    {
        Assert.Equal(new HzResync(Synthetic: false), HzSseClient.ToEvent(new SseMessage("resync", "{}", null)));
        var lease = Assert.IsType<HzLeaseUpdated>(HzSseClient.ToEvent(new SseMessage("lease.updated",
            """{"letterId":"l1","status":"OFFERED","expiresAt":"2026-11-03T01:00:00Z","mine":true}""", null)));
        Assert.True(lease.Data.Mine);
        Assert.Equal("l1", lease.Data.LetterId);
        Assert.Equal(Hz46.Core.Generated.MatchStatus.Offered, lease.Data.Status);
        Assert.IsType<HzLetterAvailable>(HzSseClient.ToEvent(new SseMessage("letter.available",
            """{"letterId":"l1","availableAt":"2026-11-03T01:00:00Z"}""", null)));
        Assert.IsType<HzReplyDelivered>(HzSseClient.ToEvent(new SseMessage("reply.delivered",
            """{"letterId":"l1","replyId":"r1","deliveredAt":"2026-11-03T01:00:00Z"}""", null)));
        // Staff streams only, which the apps never open (staff work in the web console): skipped like an unknown name.
        Assert.Null(HzSseClient.ToEvent(new SseMessage("moderation.alert",
            """{"action":"ROUTED","at":"2026-11-03T01:00:00Z","riskLevel":"HIGH","targetId":"l1","targetType":"LETTER"}""", null)));
        Assert.Equal(new HzHeartbeat(new DateTimeOffset(2026, 11, 3, 1, 2, 3, TimeSpan.Zero)),
            HzSseClient.ToEvent(new SseMessage("heartbeat", """{"at":"2026-11-03T01:02:03.000Z"}""", null)));
        Assert.Null(HzSseClient.ToEvent(new SseMessage("lease.updated", "{broken", null)));
        Assert.Null(HzSseClient.ToEvent(new SseMessage("message", "{}", null)));
        Assert.Null(HzSseClient.ToEvent(new SseMessage("future.event", "{}", null)));
    }
}
