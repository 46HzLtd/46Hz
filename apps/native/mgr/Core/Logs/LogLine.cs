using System.Globalization;
using System.Text;
using System.Text.Json;

namespace Hz46.Mgr.Core.Logs;

/// <summary>The level of a log line (tracing's levels; <see cref="None"/> for a line that carries none).</summary>
public enum LogLevel
{
    None = 0,
    Trace = 1,
    Debug = 2,
    Info = 3,
    Warn = 4,
    Error = 5,
}

/// <summary>
/// One line of an hz-server or hz-indexer log, in either format the programs write: tracing's JSON lines
/// (<c>{"timestamp":…,"level":"INFO","fields":{"message":…},"target":…}</c>, the production default) or its plain
/// format (<c>2026-11-16T03:00:00.123456Z  INFO hz_server::serve: message key=value</c>). A line in neither format
/// (a panic's continuation, a start-up message) keeps its text and takes the level of the line before it.
/// </summary>
public sealed class LogLine
{
    public LogLine(DateTimeOffset? timestamp, LogLevel level, string? target, string message, string raw, bool isContinuation = false)
    {
        Timestamp = timestamp;
        Level = level;
        Target = target;
        Message = message;
        Raw = raw;
        IsContinuation = isContinuation;
    }

    public DateTimeOffset? Timestamp { get; }

    public LogLevel Level { get; }

    /// <summary>The module that wrote it (<c>hz_server::serve</c>).</summary>
    public string? Target { get; }

    /// <summary>The message with its fields (<c>listening addr=127.0.0.1:8787</c>).</summary>
    public string Message { get; }

    /// <summary>The line as written.</summary>
    public string Raw { get; }

    /// <summary>The line carried no level of its own (it continues the line before).</summary>
    public bool IsContinuation { get; }

    /// <summary>Parses one line; <paramref name="previousLevel"/> is the level a continuation line takes.</summary>
    public static LogLine Parse(string raw, LogLevel previousLevel = LogLevel.None)
    {
        ArgumentNullException.ThrowIfNull(raw);
        var line = raw.TrimEnd('\r');
        var trimmed = line.TrimStart();
        if (trimmed.StartsWith('{') && TryParseJson(trimmed, line) is { } json)
        {
            return json;
        }
        if (TryParsePlain(line) is { } plain)
        {
            return plain;
        }
        return new LogLine(null, previousLevel, null, line, line, isContinuation: true);
    }

    /// <summary>The level named by tracing's spelling (<c>INFO</c>, <c>WARN</c>, also <c>WARNING</c>), else <see cref="LogLevel.None"/>.</summary>
    public static LogLevel ParseLevel(string? text) => text?.Trim().ToUpperInvariant() switch
    {
        "TRACE" => LogLevel.Trace,
        "DEBUG" => LogLevel.Debug,
        "INFO" => LogLevel.Info,
        "WARN" or "WARNING" => LogLevel.Warn,
        "ERROR" => LogLevel.Error,
        _ => LogLevel.None,
    };

    private static LogLine? TryParseJson(string json, string raw)
    {
        try
        {
            using var document = JsonDocument.Parse(json);
            var root = document.RootElement;
            if (root.ValueKind != JsonValueKind.Object)
            {
                return null;
            }
            var level = root.TryGetProperty("level", out var l) && l.ValueKind == JsonValueKind.String ? ParseLevel(l.GetString()) : LogLevel.None;
            if (level == LogLevel.None)
            {
                return null;
            }
            DateTimeOffset? timestamp = root.TryGetProperty("timestamp", out var t) && t.ValueKind == JsonValueKind.String
                && DateTimeOffset.TryParse(t.GetString(), CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
                ? at
                : null;
            var target = root.TryGetProperty("target", out var g) && g.ValueKind == JsonValueKind.String ? g.GetString() : null;
            var message = new StringBuilder();
            if (root.TryGetProperty("fields", out var fields) && fields.ValueKind == JsonValueKind.Object)
            {
                if (fields.TryGetProperty("message", out var m))
                {
                    message.Append(m.ValueKind == JsonValueKind.String ? m.GetString() : m.GetRawText());
                }
                foreach (var field in fields.EnumerateObject())
                {
                    if (field.NameEquals("message"))
                    {
                        continue;
                    }
                    if (message.Length > 0)
                    {
                        message.Append(' ');
                    }
                    message.Append(field.Name).Append('=')
                        .Append(field.Value.ValueKind == JsonValueKind.String ? field.Value.GetString() : field.Value.GetRawText());
                }
            }
            return new LogLine(timestamp, level, target, message.ToString(), raw);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    private static LogLine? TryParsePlain(string line)
    {
        // "<timestamp> <LEVEL> <target>: <message>", the level padded to five characters.
        var span = line.AsSpan().TrimStart();
        var firstSpace = span.IndexOf(' ');
        if (firstSpace <= 0)
        {
            return null;
        }
        if (!DateTimeOffset.TryParse(span[..firstSpace], CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var timestamp))
        {
            return null;
        }
        var rest = span[firstSpace..].TrimStart();
        var levelEnd = rest.IndexOf(' ');
        var levelText = levelEnd < 0 ? rest : rest[..levelEnd];
        var level = ParseLevel(levelText.ToString());
        if (level == LogLevel.None)
        {
            return null;
        }
        var body = levelEnd < 0 ? ReadOnlySpan<char>.Empty : rest[levelEnd..].TrimStart();
        string? target = null;
        var colon = body.IndexOf(": ");
        // A target is a module path (letters, digits, '_' and "::"), possibly with span context before it.
        if (colon > 0 && IsTarget(body[..colon]))
        {
            target = body[..colon].ToString();
            body = body[(colon + 2)..];
        }
        return new LogLine(timestamp, level, target, body.ToString(), line);
    }

    private static bool IsTarget(ReadOnlySpan<char> text)
    {
        foreach (var c in text)
        {
            if (!(char.IsAsciiLetterOrDigit(c) || c is '_' or ':'))
            {
                return false;
            }
        }
        return text.Length > 0;
    }
}
