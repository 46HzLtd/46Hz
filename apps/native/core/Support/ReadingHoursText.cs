using System.Globalization;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Core.Support;

/// <summary>
/// When staff read letters and replies, as the server states it (<c>delivery.readingHours</c>), in the reader's language.
/// While nobody reads, it adds that there are helplines that answer now (the EXIT button stands on every screen). Public
/// holidays are not known, so no moment is ever promised.
/// </summary>
public static class ReadingHoursText
{
    private static readonly int[] WorkWeek = [1, 2, 3, 4, 5];

    /// <summary>The text, or <c>null</c> when the server does not say when letters are read.</summary>
    /// <param name="here">The time zone of whoever reads this: when its clock shows another time, the server's zone is named.</param>
    public static string? For(I18nService i18n, ConfigReadingHours? hours, DateTimeOffset now, TimeZoneInfo here)
    {
        ArgumentNullException.ThrowIfNull(i18n);
        ArgumentNullException.ThrowIfNull(here);
        if (hours is not { Days: { Count: > 0 } named } || !TryTime(hours.Start, out var start) || !TryTime(hours.End, out var end))
        {
            return null;
        }
        int[] days = [.. named.Where(day => day is >= 1 and <= 7).Distinct().Order()];
        var dayText = days.Length switch
        {
            0 => null,
            7 => i18n[LocaleKeys.LetterReadingDaysAll],
            _ when days.SequenceEqual(WorkWeek) => i18n[LocaleKeys.LetterReadingDaysWeek],
            _ => i18n.Format(LocaleKeys.LetterReadingDaysSome, ("days", string.Join(i18n[LocaleKeys.LetterReadingDaysSeparator],
                days.Select(day => i18n.Culture.DateTimeFormat.GetDayName((DayOfWeek)(day % 7)))))),
        };
        if (dayText is null)
        {
            return null;
        }

        var there = hours.TimeZone is { Length: > 0 } id && TimeZoneInfo.TryFindSystemTimeZoneById(id, out var zone) ? zone : null;
        var clock = there is null ? now : TimeZoneInfo.ConvertTime(now, there);
        var elsewhere = there is null || clock.Offset != here.GetUtcOffset(now);
        var text = i18n.Format(elsewhere ? LocaleKeys.LetterReadingHoursZone : LocaleKeys.LetterReadingHours,
            ("days", dayText), ("start", start.ToString("t", i18n.Culture)), ("end", end.ToString("t", i18n.Culture)),
            ("zone", there?.StandardName ?? hours.TimeZone ?? string.Empty));

        // A zone this device does not know claims nothing about now.
        var time = TimeOnly.FromDateTime(clock.DateTime);
        var closed = there is not null && !(days.Contains(clock.DayOfWeek is DayOfWeek.Sunday ? 7 : (int)clock.DayOfWeek) && time >= start && time < end);
        return closed ? $"{text} {i18n[LocaleKeys.LetterReadingClosed]}" : text;
    }

    private static bool TryTime(string? value, out TimeOnly time) =>
        TimeOnly.TryParseExact(value, "HH:mm", CultureInfo.InvariantCulture, DateTimeStyles.None, out time);
}
