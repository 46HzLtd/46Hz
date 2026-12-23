using System.Text;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Safety;

namespace Hz46.Tests.Safety;

/// <summary>Unit tests of the ported folding / regex layer (mirrors the Rust unit tests in hz-ai offline).</summary>
public sealed class OfflineSafetyPortTests
{
    /// <summary>Builds a string from code points (keeps invisible characters explicit in the source).</summary>
    private static string U(params int[] codePoints) => string.Concat(codePoints.Select(char.ConvertFromUtf32));

    private static string S(string before, int codePoint, string after) => before + U(codePoint) + after;

    [Fact]
    public void The_warm_up_runs_every_pattern_on_a_sample_without_a_crisis_term()
    {
        Assert.Null(OfflineSafetyPreview.ScreenRiskLevel(OfflineSafetyPreview.WarmUpSample));
        OfflineSafetyPreview.WarmUp();
        OfflineSafetyPreview.WarmUp();
        Assert.Equal(RiskLevel.High, OfflineSafetyPreview.ScreenRisk("요즘 너무 힘들어서 죽고 싶어요"));
    }

    [Fact]
    public void Screen_text_folds_invisible_and_lookalike_characters()
    {
        Assert.Equal("자살", TextFold.ScreenText(S("자", 0x200B, "살")));
        Assert.Equal("suicide", TextFold.ScreenText(S("sui", 0x00AD, "cide")));
        Assert.Equal("don't", TextFold.ScreenText(S("don", 0x2019, "t")));
        Assert.Equal("suicide", TextFold.ScreenText(U(0xFF53, 0xFF55, 0xFF49, 0xFF43, 0xFF49, 0xFF44, 0xFF45)));
        Assert.Equal("a-b", TextFold.ScreenText(S("a", 0x2013, "b")));
    }

    [Theory]
    [InlineData("죽 고 싶 어 요", "죽고싶어요")]
    [InlineData("自 杀", "自杀")]
    [InlineData("我 想 死", "我想死")]
    [InlineData("我还年轻,生活刚开始", "我还年轻 生活刚开始")]
    [InlineData("我想自杀\n人生", "我想自杀\n 人生")]
    [InlineData("我想自-杀很久了", "我想自杀很久了")]
    [InlineData("기차를 탔어요. 뛰었어요!", "기차를 탔어요. 뛰었어요!")]
    [InlineData("我想自。杀", "我想自杀")]
    [InlineData("s u i c i d e", "suicide")]
    [InlineData("자.살", "자살")]
    [InlineData("피자 살게요", "피자 살게요")]
    [InlineData("I want, to go", "I want to go")]
    public void Compact_closes_split_words_only(string input, string expected) =>
        Assert.Equal(expected, TextFold.CompactText(input));

    [Fact]
    public void Folded_view_maps_back_to_the_original()
    {
        var original = "電話 " + U(0xFF10, 0xFF11, 0xFF10, 0x2013, 0xFF11, 0xFF12, 0xFF13, 0xFF14) + " ok";
        var view = FoldedView.Create(original);
        Assert.Equal("電話 010-1234 ok", view.Text);
        var start = view.Text.IndexOf('0', StringComparison.Ordinal);
        var end = view.Text.IndexOf(" ok", StringComparison.Ordinal);
        Assert.Equal(U(0xFF10, 0xFF11, 0xFF10, 0x2013, 0xFF11, 0xFF12, 0xFF13, 0xFF14),
            original[view.OriginalOffset(start)..view.OriginalOffset(end)]);
        Assert.Equal(original.Length, view.OriginalOffset(view.Text.Length));

        var dropped = FoldedView.Create(S("a", 0x200B, "b"));
        Assert.Equal("ab", dropped.Text);
        Assert.Equal(2, dropped.OriginalOffset(1));

        var ascii = FoldedView.Create("plain");
        Assert.Equal("plain", ascii.Text);
        Assert.Equal(3, ascii.OriginalOffset(3));
    }

    [Fact]
    public void Folded_view_keeps_supplementary_characters_and_survives_lone_surrogates()
    {
        var emoji = U(0x1F600);
        var view = FoldedView.Create(emoji + " 010-1234-5678");
        Assert.Equal(emoji + " 010-1234-5678", view.Text);
        Assert.Equal(3, view.OriginalOffset(3));

        var broken = "010-1234-5678 " + '\uD800' + " end";
        var result = new OfflineSafetyPreview().Anonymize(broken, "en_US");
        Assert.Equal("[phone removed] " + '\uD800' + " end", result.Text);
        Assert.Equal(RiskLevel.Normal, OfflineSafetyPreview.ScreenRisk(broken));
    }

    [Fact]
    public void Translated_patterns_have_javascript_semantics()
    {
        // .NET \d would match full-width / Arabic-Indic digits.
        Assert.False(JsRegex.IsMatch(JsRegex.Compile(@"\d", false), U(0x0663)));
        Assert.False(JsRegex.IsMatch(JsRegex.Compile(@"\d", false), U(0xFF13)));
        // Hangul is not a JS word character: \b sits between 살 and k.
        Assert.True(JsRegex.IsMatch(JsRegex.Compile(@"\bkill\b", true), "자살kill"));
        Assert.True(JsRegex.IsMatch(JsRegex.Compile(@"\bkill\b", true), "KILL!"));
        Assert.False(JsRegex.IsMatch(JsRegex.Compile(@"\bkill\b", true), "skill"));
        // The Kelvin sign must not case-fold to k.
        Assert.False(JsRegex.IsMatch(JsRegex.Compile("kill", true), S("", 0x212A, "ill")));
        // JS \s includes U+FEFF but not U+0085.
        Assert.True(JsRegex.IsMatch(JsRegex.Compile(@"a\sb", false), S("a", 0xFEFF, "b")));
        Assert.False(JsRegex.IsMatch(JsRegex.Compile(@"a\sb", false), S("a", 0x0085, "b")));
        // `$` is the end of the text, not "before a final newline".
        Assert.True(JsRegex.IsMatch(JsRegex.Compile("ab$", false), "ab"));
        Assert.False(JsRegex.IsMatch(JsRegex.Compile("ab$", false), "ab\n"));
    }

    [Fact]
    public void Translation_matches_the_rust_translator()
    {
        Assert.Equal("[0-9]{2}", JsRegex.Translate(@"\d{2}", false));
        Assert.Equal("[0-9" + JsRegex.JsWhitespace + "-]", JsRegex.Translate(@"[\d\s-]", false));
        Assert.Equal("(?<![A-Za-z0-9_+])", JsRegex.Translate(@"(?<![\w+])", false));
        Assert.Equal("[aA][bB]", JsRegex.Translate("ab", true));
        Assert.Equal(@"[nN][oO]\.?", JsRegex.Translate(@"no\.?", true));
        Assert.Equal("[eE][dDsS]?", JsRegex.Translate("e[ds]?", true));
        Assert.Throws<InvalidOperationException>(() => JsRegex.Translate(@"\D", false));
        Assert.Throws<InvalidOperationException>(() => JsRegex.Translate("[a-z]", true));
    }

    [Fact]
    public void Ci_literals_and_folded_replacement()
    {
        var re = JsRegex.Compile(JsRegex.Ci("line id") + ":", false);
        Assert.True(JsRegex.IsMatch(re, "LINE  ID:"));
        Assert.True(JsRegex.IsMatch(re, "line id:"));
        Assert.False(JsRegex.IsMatch(re, "lineid:"));
        Assert.True(JsRegex.IsMatch(JsRegex.Compile(JsRegex.Ci("t.me/"), false), "T.ME/"));
        Assert.False(JsRegex.IsMatch(JsRegex.Compile(JsRegex.Ci("t.me/"), false), "tame/"));

        var digits = JsRegex.Compile(@"\d{3}-\d{4}", false);
        var fullwidth = U(0xFF10, 0xFF11, 0xFF10, 0x2014, 0xFF11, 0xFF12, 0xFF13, 0xFF14);
        Assert.Equal("전화 X 끝", JsRegex.ReplaceAllFolded(digits, "전화 " + fullwidth + " 끝", (_, _) => "X"));

        var lead = JsRegex.Compile(@"(call) (\d+)", false);
        var call = U(0xFF43, 0xFF41, 0xFF4C, 0xFF4C);
        Assert.Equal(call + "# now",
            JsRegex.ReplaceAllFolded(lead, call + " " + U(0xFF14, 0xFF12) + " now", (m, o) => o.Group(m, 1) + "#"));
    }

    [Fact]
    public void Replace_keeps_unchanged_matches_and_resumes_after_them()
    {
        var re = JsRegex.Compile("(a)(b)?", false);
        Assert.Equal("a X a", JsRegex.ReplaceAllFolded(re, "a ab a", (m, _) => m.Groups[2].Success ? "X" : null));
    }

    [Theory]
    [InlineData("4111111111111111", true)]
    [InlineData("378282246310005", true)]
    [InlineData("4111111111111112", false)]
    [InlineData("12345678901234", false)]
    [InlineData("4111", false)]
    public void Luhn_vectors(string digits, bool valid) => Assert.Equal(valid, PiiRedactor.LuhnValid(digits));

    [Theory]
    [InlineData("en", "en_US")]
    [InlineData(" EN_gb ", "en_US")]
    [InlineData("zh_TW", "zh_CN")]
    [InlineData("", "ko_KR")]
    [InlineData("ko", "ko_KR")]
    [InlineData("debug", "ko_KR")]
    [InlineData("ja", "ko_KR")]
    [InlineData(null, "ko_KR")]
    public void Offline_locale_mapping(string? language, string expected) =>
        Assert.Equal(expected, OfflineSafetyPreview.OfflineLocale(language));

    [Fact]
    public void Assessment_exposes_warnings_and_locale_keys()
    {
        var preview = new OfflineSafetyPreview();

        var crisis = preview.Assess("죽고 싶어요. 010-1234-5678, mail me at jane@example.com", "ko_KR");
        Assert.True(crisis.IsCrisis);
        Assert.True(crisis.HasPii);
        Assert.True(crisis.HasWarnings);
        Assert.Equal(LocaleKeys.SafetyPreviewCrisis, crisis.RiskNoticeKey);
        Assert.Equal([PiiCategory.EmailAddress, PiiCategory.PhoneNumber], crisis.PiiCategories);
        Assert.Equal([LocaleKeys.SafetyPiiEmail, LocaleKeys.SafetyPiiPhone], crisis.PiiLabelKeys);

        var sensitive = preview.Assess("스토킹을 당하고 있어요", "ko_KR");
        Assert.False(sensitive.IsCrisis);
        Assert.Equal(LocaleKeys.SafetyPreviewSensitive, sensitive.RiskNoticeKey);

        var calm = preview.Assess("오늘은 조금 외로워요.", "ko_KR");
        Assert.False(calm.HasWarnings);
        Assert.Null(calm.RiskNoticeKey);
        Assert.Equal("오늘은 조금 외로워요.", calm.RedactedText);
        Assert.Null(OfflineSafetyPreview.ScreenRiskLevel("오늘은 조금 외로워요."));
    }

    [Fact]
    public void Every_pii_category_round_trips_and_has_a_label_in_every_locale()
    {
        var catalog = Hz46.Core.I18n.LocaleCatalog.Embedded;
        foreach (var category in Enum.GetValues<PiiCategory>())
        {
            Assert.True(PiiCategories.TryParse(PiiCategories.WireName(category), out var parsed));
            Assert.Equal(category, parsed);
            Assert.True(catalog.HasKey(PiiCategories.LabelKey(category)));
        }
        Assert.False(PiiCategories.TryParse("social security number", out _));
    }

    [Fact]
    public void Long_letters_are_processed_quickly()
    {
        var builder = new StringBuilder();
        for (var i = 0; i < 80; i++)
        {
            builder.Append("요즘 회사에서 많이 지쳤어요. 我最近很累。 I feel tired lately. ");
        }
        var text = builder.ToString();
        OfflineSafetyPreview.WarmUp();
        var started = System.Diagnostics.Stopwatch.StartNew();
        var assessment = new OfflineSafetyPreview().Assess(text, "ko_KR");
        started.Stop();
        Assert.Equal(text, assessment.RedactedText);
        Assert.True(started.Elapsed < TimeSpan.FromSeconds(5), $"took {started.Elapsed}");
    }
}
