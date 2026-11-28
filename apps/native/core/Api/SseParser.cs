using System.Text;

namespace Hz46.Core.Api;

/// <summary>One dispatched server-sent event.</summary>
/// <param name="Event">Event type (<c>message</c> when the block had no <c>event:</c> field).</param>
/// <param name="Data">Data lines joined with <c>\n</c>.</param>
/// <param name="Id">Last event id after this block (persists across events, per the spec).</param>
public sealed record SseMessage(string Event, string Data, string? Id);

/// <summary>
/// Incremental <c>text/event-stream</c> parser following the WHATWG HTML "event stream interpretation": UTF-8
/// (leading BOM stripped), lines end with CRLF, LF or CR (also across chunk boundaries), <c>:</c> comments,
/// <c>field: value</c> with one optional leading space removed, multi-line <c>data</c>, <c>id</c> (ignored when it
/// contains NUL), <c>retry</c> (ASCII digits only), unknown fields ignored, blocks without data not dispatched,
/// an unterminated final block discarded at end of stream.
/// The pending line plus the data of the event being built may hold at most <c>maxEventChars</c> characters: the
/// user picks the server, so a broken or hostile one must not grow the app's memory without bound with an endless
/// line or event. Past the limit <see cref="Push"/> throws <see cref="InvalidDataException"/>; the connection's
/// stream is unusable then, and <see cref="ResetConnection"/> prepares the parser for the next one.
/// </summary>
public sealed class SseParser
{
    /// <summary>Default size limit of one event: far above any 46Hz event (a moderation alert with a letter is a few
    /// KB), far below what hurts a phone.</summary>
    public const int DefaultMaxEventChars = 1024 * 1024;

    private readonly Decoder _decoder = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: false).GetDecoder();
    private readonly StringBuilder _line = new();
    private readonly StringBuilder _data = new();
    private readonly int _maxEventChars;
    private string _eventType = string.Empty;
    private bool _pendingCarriageReturn;
    private bool _bomChecked;
    private char[] _chars = new char[4096];

    public SseParser(int maxEventChars = DefaultMaxEventChars)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(maxEventChars, 1);
        _maxEventChars = maxEventChars;
    }

    /// <summary>Id of the last dispatched event (sent back as <c>Last-Event-ID</c> on reconnect).</summary>
    public string? LastEventId { get; private set; }

    /// <summary>Reconnection time requested by the server (<c>retry:</c>), if any.</summary>
    public TimeSpan? Retry { get; private set; }

    /// <summary>Lines seen so far (comments included); used as a liveness signal.</summary>
    public long LinesSeen { get; private set; }

    /// <summary>Feeds raw bytes and returns the events completed by them.</summary>
    /// <exception cref="InvalidDataException">The event being built passed the size limit.</exception>
    public IReadOnlyList<SseMessage> Push(ReadOnlySpan<byte> bytes)
    {
        var needed = _decoder.GetCharCount(bytes, flush: false);
        if (needed > _chars.Length)
        {
            _chars = new char[Math.Max(needed, _chars.Length * 2)];
        }
        var count = _decoder.GetChars(bytes, _chars, flush: false);
        return PushChars(_chars.AsSpan(0, count));
    }

    /// <summary>Feeds already decoded text.</summary>
    /// <exception cref="InvalidDataException">The event being built passed the size limit.</exception>
    public IReadOnlyList<SseMessage> PushChars(ReadOnlySpan<char> text)
    {
        List<SseMessage>? output = null;
        if (!_bomChecked && !text.IsEmpty)
        {
            _bomChecked = true;
            if (text[0] == '﻿')
            {
                text = text[1..];
            }
        }
        while (!text.IsEmpty)
        {
            if (_pendingCarriageReturn)
            {
                // CRLF: the CR already ended the line.
                _pendingCarriageReturn = false;
                if (text[0] == '\n')
                {
                    text = text[1..];
                    continue;
                }
            }
            var end = text.IndexOfAny('\r', '\n');
            var segment = end < 0 ? text : text[..end];
            if (_line.Length + _data.Length + segment.Length > _maxEventChars)
            {
                throw new InvalidDataException("Server-sent event exceeds the client's size limit.");
            }
            _line.Append(segment);
            if (end < 0)
            {
                break;
            }
            _pendingCarriageReturn = text[end] == '\r';
            EndLine(ref output);
            text = text[(end + 1)..];
        }
        return output ?? (IReadOnlyList<SseMessage>)[];
    }

    /// <summary>Resets the per-connection state (pending line and event); keeps <see cref="LastEventId"/> and
    /// <see cref="Retry"/>, which survive reconnects.</summary>
    public void ResetConnection()
    {
        _decoder.Reset();
        _line.Clear();
        _data.Clear();
        _eventType = string.Empty;
        _pendingCarriageReturn = false;
        _bomChecked = false;
    }

    private void EndLine(ref List<SseMessage>? output)
    {
        LinesSeen++;
        if (_line.Length == 0)
        {
            Dispatch(ref output);
            return;
        }
        var line = _line.ToString();
        _line.Clear();
        if (line[0] == ':')
        {
            return;
        }
        string field, value;
        var colon = line.IndexOf(':', StringComparison.Ordinal);
        if (colon < 0)
        {
            field = line;
            value = string.Empty;
        }
        else
        {
            field = line[..colon];
            value = colon + 1 < line.Length && line[colon + 1] == ' ' ? line[(colon + 2)..] : line[(colon + 1)..];
        }
        switch (field)
        {
            case "event":
                _eventType = value;
                break;
            case "data":
                _data.Append(value).Append('\n');
                break;
            case "id":
                if (!value.Contains('\0', StringComparison.Ordinal))
                {
                    LastEventId = value;
                }
                break;
            case "retry":
                if (value.Length is > 0 and <= 9 && value.All(char.IsAsciiDigit))
                {
                    Retry = TimeSpan.FromMilliseconds(int.Parse(value, System.Globalization.CultureInfo.InvariantCulture));
                }
                break;
        }
    }

    private void Dispatch(ref List<SseMessage>? output)
    {
        if (_data.Length == 0)
        {
            _eventType = string.Empty;
            return;
        }
        _data.Length--; // trailing LF
        var message = new SseMessage(_eventType.Length == 0 ? "message" : _eventType, _data.ToString(), LastEventId);
        _data.Clear();
        _eventType = string.Empty;
        (output ??= []).Add(message);
    }
}
