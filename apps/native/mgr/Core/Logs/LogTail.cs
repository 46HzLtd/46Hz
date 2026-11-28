using System.Globalization;
using System.Text;

namespace Hz46.Mgr.Core.Logs;

/// <summary>The end of one log file, as read.</summary>
public sealed class LogTailResult
{
    public required string Path { get; init; }

    public required IReadOnlyList<LogLine> Lines { get; init; }

    /// <summary>The file's length when it was read (the next read is skipped while it stays the same).</summary>
    public long Length { get; init; }

    public DateTime LastWriteUtc { get; init; }

    /// <summary>Only the end of the file was read (older lines are in the file itself).</summary>
    public bool Truncated { get; init; }
}

/// <summary>
/// Reads the end of a daily log file while the server writes it (shared read, write and delete, as the programs open
/// their files), and finds the newest file of a log folder (<c>&lt;prefix&gt;.&lt;yyyy-MM-dd&gt;.log</c>, UTC dates).
/// </summary>
public static class LogTail
{
    /// <summary>How much of the file's end is read.</summary>
    public const int DefaultMaxBytes = 512 * 1024;

    /// <summary>How many lines are kept from it.</summary>
    public const int DefaultMaxLines = 2000;

    /// <summary>Reads the last lines of <paramref name="path"/>; a missing file throws <see cref="FileNotFoundException"/>.</summary>
    public static async Task<LogTailResult> ReadAsync(string path, int maxBytes = DefaultMaxBytes, int maxLines = DefaultMaxLines,
        CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        var info = new FileInfo(path);
        await using var stream = new FileStream(path, FileMode.Open, FileAccess.Read,
            FileShare.ReadWrite | FileShare.Delete, bufferSize: 64 * 1024, useAsync: true);
        var length = stream.Length;
        var start = Math.Max(0, length - maxBytes);
        stream.Seek(start, SeekOrigin.Begin);
        var buffer = new byte[length - start];
        var read = 0;
        while (read < buffer.Length)
        {
            var n = await stream.ReadAsync(buffer.AsMemory(read), ct).ConfigureAwait(false);
            if (n == 0)
            {
                break;
            }
            read += n;
        }
        var text = Encoding.UTF8.GetString(buffer, 0, read);
        var lines = Split(text, dropFirstPartial: start > 0);
        var truncated = start > 0;
        if (lines.Count > maxLines)
        {
            lines.RemoveRange(0, lines.Count - maxLines);
            truncated = true;
        }
        return new LogTailResult
        {
            Path = path,
            Lines = Parse(lines),
            Length = length,
            LastWriteUtc = info.LastWriteTimeUtc,
            Truncated = truncated,
        };
    }

    /// <summary>Parses lines in order (a continuation takes the level of the line before it).</summary>
    public static IReadOnlyList<LogLine> Parse(IEnumerable<string> lines)
    {
        ArgumentNullException.ThrowIfNull(lines);
        var parsed = new List<LogLine>();
        var previous = LogLevel.None;
        foreach (var line in lines)
        {
            var entry = LogLine.Parse(line, previous);
            previous = entry.Level;
            parsed.Add(entry);
        }
        return parsed;
    }

    /// <summary>
    /// The log file to show: <paramref name="todayLog"/> when it exists, else the newest
    /// <c>&lt;prefix&gt;.&lt;date&gt;.log</c> in <paramref name="logDir"/> (just after midnight UTC today's file may not exist yet);
    /// <c>null</c> when there is none.
    /// </summary>
    public static string? ChooseFile(string? todayLog, string? logDir, string prefix, Func<string, bool>? fileExists = null,
        Func<string, IEnumerable<string>>? listFiles = null)
    {
        fileExists ??= File.Exists;
        listFiles ??= dir => Directory.Exists(dir) ? Directory.EnumerateFiles(dir, prefix + ".*.log") : [];
        if (!string.IsNullOrEmpty(todayLog) && fileExists(todayLog))
        {
            return todayLog;
        }
        if (string.IsNullOrEmpty(logDir))
        {
            return null;
        }
        string? newest = null;
        DateOnly newestDay = default;
        foreach (var file in listFiles(logDir))
        {
            if (DayOf(Path.GetFileName(file), prefix) is { } day && (newest is null || day > newestDay))
            {
                newest = file;
                newestDay = day;
            }
        }
        return newest;
    }

    /// <summary>
    /// Today's log file: <paramref name="todayLog"/> (the name the program gave when it was last asked), or the same
    /// name with <paramref name="today"/>'s date when that name carries an earlier day. The programs start a new file at
    /// midnight UTC, and a status read before then still names the day before, which keeps existing but no longer grows.
    /// </summary>
    public static string? CurrentFile(string? todayLog, string prefix, DateOnly today)
    {
        if (string.IsNullOrEmpty(todayLog))
        {
            return todayLog;
        }
        var name = Path.GetFileName(todayLog);
        if (DayOf(name, prefix) is not { } day || day >= today)
        {
            return todayLog;
        }
        // The name's own spelling of the prefix, then today's date.
        var renamed = name[..(prefix.Length + 1)] + today.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture) + name[^4..];
        return Path.Combine(Path.GetDirectoryName(todayLog) ?? string.Empty, renamed);
    }

    /// <summary>The date in a daily log file name (<c>hz-server.2026-11-16.log</c>), else <c>null</c>.</summary>
    public static DateOnly? DayOf(string fileName, string prefix)
    {
        ArgumentNullException.ThrowIfNull(fileName);
        var head = prefix + ".";
        if (fileName.Length < head.Length + ".log".Length
            || !fileName.StartsWith(head, StringComparison.OrdinalIgnoreCase)
            || !fileName.EndsWith(".log", StringComparison.OrdinalIgnoreCase))
        {
            return null;
        }
        var middle = fileName[head.Length..^4];
        return DateOnly.TryParseExact(middle, "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out var day) ? day : null;
    }

    private static List<string> Split(string text, bool dropFirstPartial)
    {
        var lines = new List<string>(text.Split('\n'));
        if (dropFirstPartial && lines.Count > 0)
        {
            // The read began inside a line.
            lines.RemoveAt(0);
        }
        // The final newline leaves one empty entry.
        if (lines.Count > 0 && lines[^1].Length == 0)
        {
            lines.RemoveAt(lines.Count - 1);
        }
        for (var i = 0; i < lines.Count; i++)
        {
            lines[i] = lines[i].TrimEnd('\r');
        }
        return lines;
    }
}
