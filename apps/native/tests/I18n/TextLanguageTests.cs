using Hz46.Core.I18n;

namespace Hz46.Tests.I18n;

/// <summary>The rules of <c>hz_core::text::detect_text_locale</c>, on which the web and the apps offer a translation.</summary>
public sealed class TextLanguageTests
{
    [Theory]
    [InlineData("오늘 하루가 너무 길고 힘들었어요.", "ko_KR")]
    [InlineData("Today was genuinely exhausting.", "en_US")]
    [InlineData("今天心里很乱，不知道该怎么说。", "zh_CN")]
    [InlineData("[이름], thank you for writing to me tonight.", "en_US")]
    [InlineData("요즘 burnout이 와서 아무것도 하기 싫어요", "ko_KR")]
    [InlineData("今日はとても疲れました。", null)]
    [InlineData("Сегодня был тяжёлый день.", null)]
    [InlineData("... 109!", null)]
    public void Names_the_language_by_its_script(string text, string? expected) => Assert.Equal(expected, TextLanguage.Detect(text));

    [Fact]
    public void Offers_a_translation_only_for_another_language()
    {
        Assert.False(TextLanguage.NeedsTranslation("오늘 하루가 너무 길고 힘들었어요.", "ko_KR"));
        Assert.True(TextLanguage.NeedsTranslation("오늘 하루가 너무 길고 힘들었어요.", "en_US"));
        Assert.True(TextLanguage.NeedsTranslation("今日はとても疲れました。", "ko_KR"));
        Assert.False(TextLanguage.NeedsTranslation("[이름]", "en_US"));
        Assert.False(TextLanguage.NeedsTranslation("109", "en_US"));
    }
}
