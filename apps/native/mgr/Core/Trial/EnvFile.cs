namespace Hz46.Mgr.Core.Trial;

/// <summary>
/// Reads a <c>KEY=VALUE</c> environment file exactly as hz-platform's <c>env_file::parse</c> does (one pair per line;
/// blank lines and <c>#</c> lines ignored; the value is everything after the first <c>=</c>, trimmed, with one pair of
/// matching <c>"</c> or <c>'</c> removed; no escapes, no expansion; a UTF-8 byte order mark ignored; a duplicate key is an
/// error). It exists only for the trial run, which hands the values to a child process; the manager never shows, logs
/// or keeps them. Errors name the line, never a value.
/// </summary>
public static class EnvFile
{
    public static IReadOnlyList<KeyValuePair<string, string>> Parse(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (text.Length > 0 && text[0] == '﻿')
        {
            text = text[1..];
        }
        var entries = new List<KeyValuePair<string, string>>();
        var lines = new Dictionary<string, int>(StringComparer.Ordinal);
        var number = 0;
        foreach (var raw in Lines(text))
        {
            number++;
            var trimmed = raw.Trim();
            if (trimmed.Length == 0 || trimmed[0] == '#')
            {
                continue;
            }
            var equals = trimmed.IndexOf('=', StringComparison.Ordinal);
            if (equals < 0)
            {
                throw new EnvFileException($"line {number}: expected KEY=VALUE");
            }
            var key = trimmed[..equals].Trim();
            if (!IsValidKey(key))
            {
                throw new EnvFileException($"line {number}: `{key}` is not a valid variable name");
            }
            if (lines.TryGetValue(key, out var first))
            {
                throw new EnvFileException($"line {number}: `{key}` is set twice (first on line {first})");
            }
            var value = Unquote(trimmed[(equals + 1)..].Trim());
            if (value.Contains('\0', StringComparison.Ordinal))
            {
                throw new EnvFileException($"line {number}: the value of `{key}` contains a NUL character");
            }
            lines[key] = number;
            entries.Add(new(key, value));
        }
        return entries;
    }

    /// <summary><c>[A-Za-z_][A-Za-z0-9_]*</c>.</summary>
    public static bool IsValidKey(string key)
    {
        if (string.IsNullOrEmpty(key) || !(key[0] == '_' || char.IsAsciiLetter(key[0])))
        {
            return false;
        }
        foreach (var c in key)
        {
            if (!(c == '_' || char.IsAsciiLetterOrDigit(c)))
            {
                return false;
            }
        }
        return true;
    }

    /// <summary>Rust's <c>str::lines</c>: split on <c>\n</c>, a trailing <c>\r</c> removed, no final empty line.</summary>
    private static IEnumerable<string> Lines(string text)
    {
        var start = 0;
        while (start < text.Length)
        {
            var end = text.IndexOf('\n', start);
            var line = end < 0 ? text[start..] : text[start..end];
            if (line.EndsWith('\r'))
            {
                line = line[..^1];
            }
            yield return line;
            if (end < 0)
            {
                yield break;
            }
            start = end + 1;
        }
    }

    private static string Unquote(string value)
    {
        foreach (var quote in new[] { '"', '\'' })
        {
            if (value.Length >= 2 && value[0] == quote && value[^1] == quote)
            {
                return value[1..^1];
            }
        }
        return value;
    }
}

/// <summary>An environment file that cannot be read; the message names a line, never a value.</summary>
public sealed class EnvFileException : Exception
{
    public EnvFileException(string message)
        : base(message)
    {
    }

    public EnvFileException()
    {
    }

    public EnvFileException(string message, Exception innerException)
        : base(message, innerException)
    {
    }
}
