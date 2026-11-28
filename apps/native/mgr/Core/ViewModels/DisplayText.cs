using System.Globalization;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>How the manager words states, durations and sizes (English, invariant numbers).</summary>
public static class DisplayText
{
    public static string ServiceState(IMgrText text, ServiceDisplayState state)
    {
        ArgumentNullException.ThrowIfNull(text);
        return text.Get(state switch
        {
            ServiceDisplayState.Unsupported => TextKeys.StateUnsupported,
            ServiceDisplayState.NotInstalled => TextKeys.StateNotInstalled,
            ServiceDisplayState.Stopped => TextKeys.StateStopped,
            ServiceDisplayState.Starting => TextKeys.StateStarting,
            ServiceDisplayState.Running => TextKeys.StateRunning,
            ServiceDisplayState.Stopping => TextKeys.StateStopping,
            ServiceDisplayState.Paused => TextKeys.StatePaused,
            _ => TextKeys.StateUnknown,
        });
    }

    /// <summary>"3 d 4 h", "5 h 12 min", "12 min", "42 s".</summary>
    public static string Duration(IMgrText text, ulong seconds)
    {
        ArgumentNullException.ThrowIfNull(text);
        // Ten thousand years is the most a TimeSpan holds comfortably; an uptime never comes close.
        var span = TimeSpan.FromSeconds((double)Math.Min(seconds, 315_000_000_000UL));
        if (span.TotalDays >= 1)
        {
            return text.Format(TextKeys.DurationDaysHours, (int)span.TotalDays, span.Hours);
        }
        if (span.TotalHours >= 1)
        {
            return text.Format(TextKeys.DurationHoursMinutes, span.Hours, span.Minutes);
        }
        if (span.TotalMinutes >= 1)
        {
            return text.Format(TextKeys.DurationMinutes, span.Minutes);
        }
        return text.Format(TextKeys.DurationSeconds, span.Seconds);
    }

    /// <summary>"1.5 GB", "320 MB".</summary>
    public static string Bytes(long bytes)
    {
        string[] units = ["B", "KB", "MB", "GB", "TB"];
        double value = Math.Max(0, bytes);
        var unit = 0;
        while (value >= 1024 && unit < units.Length - 1)
        {
            value /= 1024;
            unit++;
        }
        return value.ToString(unit == 0 || value >= 100 ? "0" : "0.#", CultureInfo.InvariantCulture) + " " + units[unit];
    }

    /// <summary>An RFC 3339 time as local date and time (<c>2026-11-16 12:03</c>), or the text as it came.</summary>
    public static string LocalTime(string? rfc3339)
    {
        if (string.IsNullOrEmpty(rfc3339))
        {
            return string.Empty;
        }
        return DateTimeOffset.TryParse(rfc3339, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
            ? at.ToLocalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture)
            : rfc3339;
    }

    /// <summary>A local clock time with seconds (<c>12:03:41</c>).</summary>
    public static string ClockTime(DateTimeOffset at) => at.ToLocalTime().ToString("HH:mm:ss", CultureInfo.InvariantCulture);

    public static string Number(long value) => value.ToString("#,0", CultureInfo.InvariantCulture);

    /// <summary>A key fingerprint in groups of four (<c>AB12 CD34 …</c>), as hz-server and hz-unseal show one; anything else as it came.</summary>
    public static string Fingerprint(string? fingerprint)
    {
        if (string.IsNullOrWhiteSpace(fingerprint))
        {
            return string.Empty;
        }
        var compact = fingerprint.Replace(" ", string.Empty, StringComparison.Ordinal).Trim();
        if (compact.Length % 4 != 0 || !compact.All(char.IsAsciiHexDigit))
        {
            return fingerprint.Trim();
        }
        return string.Join(' ', Enumerable.Range(0, compact.Length / 4).Select(i => compact.Substring(i * 4, 4))).ToUpperInvariant();
    }

    /// <summary>The words for a seal state of <c>origin stats</c>; a state a newer server added shows as it came.</summary>
    public static string SealState(IMgrText text, string sealState)
    {
        ArgumentNullException.ThrowIfNull(text);
        return sealState switch
        {
            OriginStatsReport.Sealed => text.Get(TextKeys.SealStateSealed),
            OriginStatsReport.NoKey => text.Get(TextKeys.SealStateNoKey),
            OriginStatsReport.NoAddress => text.Get(TextKeys.SealStateNoAddress),
            OriginStatsReport.Failed => text.Get(TextKeys.SealStateFailed),
            _ => sealState,
        };
    }
}
