using System.Globalization;
using System.Text.RegularExpressions;
using Hz46.Mgr.Core.Processes;

namespace Hz46.Mgr.Core.Machine;

/// <summary>Whether Windows keeps this PC's clock synchronised.</summary>
public enum ClockSyncState
{
    /// <summary>It could not be told (w32tm missing or an output this parser does not know).</summary>
    Unknown,

    Synchronized,

    /// <summary>Not synchronised: no time source, a free-running clock, or the Windows Time service is stopped.</summary>
    NotSynchronized,
}

public sealed class ClockSyncReport
{
    public required ClockSyncState State { get; init; }

    /// <summary>The time source w32tm names (<c>time.windows.com,0x9</c>, a domain controller), when it named one.</summary>
    public string? Source { get; init; }

    /// <summary>Why it is not synchronised or unknown (English, or w32tm's own words).</summary>
    public string? Detail { get; init; }

    /// <summary>w32tm could not ask: the Windows Time service is not running at the moment.</summary>
    public bool ServiceStopped { get; init; }
}

/// <summary>What Windows records about its time service when the service is not running (the registry, read only).</summary>
public sealed class W32TimeRecord
{
    /// <summary>The service's start type: 2 automatic, 3 manual or trigger start, 4 disabled; null when unknown.</summary>
    public int? StartType { get; init; }

    /// <summary>The last moment the service knew the time to be good (<c>W32Time\Config\LastKnownGoodTime</c>).</summary>
    public DateTimeOffset? LastKnownGoodTime { get; init; }
}

/// <summary>Reads <see cref="W32TimeRecord"/>; replaced in tests.</summary>
public interface IW32TimeRecordReader
{
    W32TimeRecord Read();
}

public sealed class RegistryW32TimeRecordReader : IW32TimeRecordReader
{
    private const string ServiceKey = @"SYSTEM\CurrentControlSet\Services\W32Time";

    public W32TimeRecord Read()
    {
        if (!OperatingSystem.IsWindows())
        {
            return new W32TimeRecord();
        }
        try
        {
            using var service = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(ServiceKey);
            using var config = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(ServiceKey + @"\Config");
            var start = service?.GetValue("Start") is int s ? s : (int?)null;
            DateTimeOffset? lastGood = config?.GetValue("LastKnownGoodTime") is long ticks && ticks > 0
                ? DateTimeOffset.FromFileTime(ticks).ToUniversalTime()
                : null;
            return new W32TimeRecord { StartType = start, LastKnownGoodTime = lastGood };
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException or IOException or ArgumentOutOfRangeException)
        {
            return new W32TimeRecord();
        }
    }
}

/// <summary>
/// Reads <c>w32tm /query /status</c>. Its labels follow the Windows display language, so the parser reads values by
/// position as well as by the English label: line 1 is the leap indicator (3 = not synchronised), line 2 the stratum
/// (0 = unspecified, 16 = unreachable), line 8 the source.
/// </summary>
public static partial class W32tmParser
{
    public static ClockSyncReport Parse(ProcessResult result)
    {
        ArgumentNullException.ThrowIfNull(result);
        if (result.FailedToStart)
        {
            return new ClockSyncReport { State = ClockSyncState.Unknown, Detail = result.StandardError.Trim() };
        }
        if (result.TimedOut)
        {
            return new ClockSyncReport { State = ClockSyncState.Unknown, Detail = "w32tm did not answer" };
        }
        var output = (result.StandardOutput + "\n" + result.StandardError).Trim();
        if (result.ExitCode != 0)
        {
            // 0x80070426: the Windows Time service is not running right now (WhenStopped tells whether it still keeps
            // the clock in step: on a PC that is not in a domain Windows starts it only now and then).
            return output.Contains("0x80070426", StringComparison.OrdinalIgnoreCase)
                ? new ClockSyncReport { State = ClockSyncState.NotSynchronized, Detail = "the Windows Time service (w32time) is not running", ServiceStopped = true }
                : new ClockSyncReport { State = ClockSyncState.Unknown, Detail = FirstLine(output) };
        }
        return ParseStatus(result.StandardOutput);
    }

    public static ClockSyncReport ParseStatus(string output)
    {
        var values = new List<(string Label, string Value)>();
        foreach (var raw in (output ?? string.Empty).Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n'))
        {
            var line = raw.Trim();
            var colon = line.IndexOf(':', StringComparison.Ordinal);
            if (colon <= 0)
            {
                continue;
            }
            values.Add((line[..colon].Trim(), line[(colon + 1)..].Trim()));
        }
        if (values.Count < 2)
        {
            return new ClockSyncReport { State = ClockSyncState.Unknown, Detail = "w32tm printed no status" };
        }

        var leapText = Find(values, "Leap Indicator") ?? values[0].Value;
        var stratumText = Find(values, "Stratum") ?? values[1].Value;
        var source = Find(values, "Source") ?? (values.Count >= 8 ? values[7].Value : null);
        var leap = LeadingNumber(leapText);
        var stratum = LeadingNumber(stratumText);

        if (leap is null && stratum is null)
        {
            return new ClockSyncReport { State = ClockSyncState.Unknown, Source = source, Detail = "w32tm printed an unknown status" };
        }
        if (leap == 3)
        {
            return new ClockSyncReport { State = ClockSyncState.NotSynchronized, Source = source, Detail = "the leap indicator says not synchronised" };
        }
        if (stratum is 0 or >= 16)
        {
            return new ClockSyncReport { State = ClockSyncState.NotSynchronized, Source = source, Detail = "no reachable time source" };
        }
        if (source is not null && (source.Contains("Local CMOS Clock", StringComparison.OrdinalIgnoreCase)
            || source.Contains("Free-running System Clock", StringComparison.OrdinalIgnoreCase)))
        {
            return new ClockSyncReport { State = ClockSyncState.NotSynchronized, Source = source, Detail = "the clock runs on its own (no time server)" };
        }
        return new ClockSyncReport { State = ClockSyncState.Synchronized, Source = source };
    }

    /// <summary>
    /// The Windows Time service is a trigger-start service on a PC outside a domain: Windows starts it to synchronise
    /// now and then (by default once a week) and it stops again, so "not running" alone does not mean "not in step".
    /// The clock counts as synchronised when the service is not disabled and last knew good time within
    /// <see cref="RecentSync"/>.
    /// </summary>
    public static readonly TimeSpan RecentSync = TimeSpan.FromDays(8);

    public static ClockSyncReport WhenStopped(W32TimeRecord record, DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(record);
        if (record.StartType == 4)
        {
            return new ClockSyncReport { State = ClockSyncState.NotSynchronized, Detail = "the Windows Time service (w32time) is disabled", ServiceStopped = true };
        }
        if (record.LastKnownGoodTime is { } good && good <= now.AddMinutes(5) && now - good <= RecentSync)
        {
            return new ClockSyncReport
            {
                State = ClockSyncState.Synchronized,
                Detail = "the Windows Time service starts when needed; it last had good time at "
                    + good.ToUniversalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture) + " UTC",
                ServiceStopped = true,
            };
        }
        var since = record.LastKnownGoodTime is { } last
            ? " and last had good time at " + last.ToUniversalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture) + " UTC"
            : string.Empty;
        return new ClockSyncReport { State = ClockSyncState.NotSynchronized, Detail = "the Windows Time service (w32time) is not running" + since, ServiceStopped = true };
    }

    private static string? Find(List<(string Label, string Value)> values, string label) =>
        values.FirstOrDefault(v => string.Equals(v.Label, label, StringComparison.OrdinalIgnoreCase)) is { Label: not null } found
            ? found.Value
            : null;

    private static int? LeadingNumber(string text)
    {
        var match = LeadingNumberRegex().Match(text);
        return match.Success && int.TryParse(match.Value, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var n) ? n : null;
    }

    private static string FirstLine(string text)
    {
        var newline = text.IndexOf('\n', StringComparison.Ordinal);
        return (newline < 0 ? text : text[..newline]).Trim();
    }

    [GeneratedRegex(@"^-?\d+", RegexOptions.CultureInvariant)]
    private static partial Regex LeadingNumberRegex();
}

/// <summary>Asks Windows whether the clock is synchronised (<c>w32tm /query /status</c>; reads only).</summary>
public interface IClockSyncChecker
{
    Task<ClockSyncReport> CheckAsync(CancellationToken ct = default);
}

public sealed class W32tmClockSyncChecker : IClockSyncChecker
{
    private readonly IProcessRunner _runner;
    private readonly IW32TimeRecordReader _record;
    private readonly TimeProvider _time;

    public W32tmClockSyncChecker(IProcessRunner runner, IW32TimeRecordReader? record = null, TimeProvider? time = null)
    {
        _runner = runner ?? throw new ArgumentNullException(nameof(runner));
        _record = record ?? new RegistryW32TimeRecordReader();
        _time = time ?? TimeProvider.System;
    }

    public async Task<ClockSyncReport> CheckAsync(CancellationToken ct = default)
    {
        if (!OperatingSystem.IsWindows())
        {
            return new ClockSyncReport { State = ClockSyncState.Unknown, Detail = "w32tm exists on Windows only" };
        }
        // System32's own copy, never one found on PATH (the manager runs elevated).
        var w32tm = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "w32tm.exe");
        var result = await _runner.RunAsync(new ProcessRequest(w32tm, ["/query", "/status"]) { Timeout = TimeSpan.FromSeconds(20) }, ct)
            .ConfigureAwait(false);
        var report = W32tmParser.Parse(result);
        return report.ServiceStopped ? W32tmParser.WhenStopped(_record.Read(), _time.GetUtcNow()) : report;
    }
}
