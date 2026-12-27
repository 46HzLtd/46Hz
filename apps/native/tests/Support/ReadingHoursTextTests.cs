using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Support;

namespace Hz46.Tests.Support;

/// <summary>The sentence that says when staff read letters: the same days, times and wording as on the web
/// (<c>apps/web/tests/views/reading-hours.test.tsx</c>).</summary>
public sealed class ReadingHoursTextTests
{
    private static readonly TimeZoneInfo Seoul = TimeZoneInfo.FindSystemTimeZoneById("Asia/Seoul");
    private static readonly ConfigReadingHours Hours = new() { Days = [1, 2, 3, 4, 5], Start = "09:00", End = "18:00", TimeZone = "Asia/Seoul" };

    /// <summary>28 December 2026 is a Monday.</summary>
    private static DateTimeOffset At(int day, int hour, int minute = 0) => new(2026, 12, day, hour, minute, 0, TimeSpan.FromHours(9));

    private static I18nService Speak(string locale)
    {
        var i18n = new I18nService();
        i18n.SetLocale(locale);
        return i18n;
    }

    private static string Say(ConfigReadingHours hours, string locale = "ko_KR", TimeZoneInfo? here = null) =>
        ReadingHoursText.For(Speak(locale), hours, At(28, 10), here ?? Seoul)!.Replace('\u202f', ' ');

    [Fact]
    public void Names_days_and_times_the_way_each_language_does()
    {
        Assert.Equal("운영진은 평일 오전 9:00부터 오후 6:00까지 편지와 답장을 읽어요.", Say(Hours));
        Assert.StartsWith("운영진은 매일 오전 9:00부터", Say(Hours with { Days = [7, 6, 5, 4, 3, 2, 1] }));
        Assert.StartsWith("운영진은 월요일, 수요일, 금요일 오전 9:30부터", Say(Hours with { Days = [5, 1, 3], Start = "09:30" }));
        Assert.Equal("Staff read letters and replies on weekdays from 9:00 AM to 6:00 PM.", Say(Hours, "en_US"));
        Assert.StartsWith("工作人员星期一、星期六 ", Say(Hours with { Days = [1, 6] }, "zh_CN"));
    }

    [Fact]
    public void Names_the_zone_only_to_someone_whose_clock_shows_another_time()
    {
        Assert.DoesNotContain("(", Say(Hours, here: TimeZoneInfo.FindSystemTimeZoneById("Asia/Tokyo")));
        Assert.Matches(@"까지\(.+\) 편지와", Say(Hours, here: TimeZoneInfo.FindSystemTimeZoneById("America/New_York")));
    }

    [Theory]
    [InlineData(28, 8, 59, true)]
    [InlineData(28, 9, 0, false)]
    [InlineData(28, 17, 59, false)]
    [InlineData(28, 18, 0, true)]
    [InlineData(27, 10, 0, true)] // Sunday
    public void Says_that_nobody_reads_by_the_clock_where_letters_are_read(int day, int hour, int minute, bool closed)
    {
        var i18n = Speak("ko_KR");
        foreach (var here in new[] { Seoul, TimeZoneInfo.FindSystemTimeZoneById("America/New_York") })
        {
            var text = ReadingHoursText.For(i18n, Hours, At(day, hour, minute).ToOffset(here.GetUtcOffset(At(day, hour, minute))), here);
            Assert.Equal(closed, text!.EndsWith(i18n[LocaleKeys.LetterReadingClosed], StringComparison.Ordinal));
        }
    }

    [Fact]
    public void Says_nothing_it_was_not_told()
    {
        var i18n = Speak("ko_KR");
        Assert.Null(ReadingHoursText.For(i18n, null, At(28, 10), Seoul));
        foreach (var broken in new[]
        {
            new ConfigReadingHours(),
            Hours with { Days = [] },
            Hours with { Days = [0, 9] },
            Hours with { Start = "9 o'clock" },
            Hours with { End = null },
        })
        {
            Assert.Null(ReadingHoursText.For(i18n, broken, At(28, 10), Seoul));
        }
        // A zone this device does not know is named as the server wrote it, and nothing is claimed about now.
        var far = ReadingHoursText.For(i18n, Hours with { TimeZone = "Mars/Olympus" }, At(28, 23), Seoul);
        Assert.Contains("(Mars/Olympus)", far, StringComparison.Ordinal);
        Assert.DoesNotContain(i18n[LocaleKeys.LetterReadingClosed], far, StringComparison.Ordinal);
    }
}
