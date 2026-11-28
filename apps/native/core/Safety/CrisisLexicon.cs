using System.Text.RegularExpressions;
using Hz46.Core.Generated;

namespace Hz46.Core.Safety;

/// <summary>
/// Port of the crisis lexicon in <c>crates/hz-ai/src/offline/risk.rs</c>. The screen only ever escalates: no
/// match is NOT a clearance. Patterns match on the folded text (<see cref="TextFold.ScreenText"/>) and on its
/// compacted form (<see cref="TextFold.CompactText"/>); every pattern is scanned regardless of the declared
/// language because letters mix Korean, English and Chinese.
/// </summary>
internal static class CrisisLexicon
{
    private sealed record Entry(RiskLevel Level, Regex[] Patterns);

    /// <summary>Ordered most → least severe; the first entry with any match wins.</summary>
    private static readonly Lazy<Entry[]> Lexicon = new(Build, LazyThreadSafetyMode.ExecutionAndPublication);

    private static Entry[] Build()
    {
        static Entry Make(RiskLevel level, params (string Source, bool IgnoreCase)[] patterns) =>
            new(level, [.. patterns.Select(p => JsRegex.Compile(p.Source, p.IgnoreCase))]);

        return
        [
            Make(
                RiskLevel.Blocked,
                (@"죽여\s*버리|죽이고\s*싶|죽이겠|해치고\s*싶|해치겠|살해|테러|폭탄\s*(?:설치|터뜨)|총기\s*난사|불\s*질러", false),
                (@"\bkill(?:ing)?\s+(?:him|her|them|someone|everyone|you)\b", true),
                (@"\b(?:hurt(?:ing)?|harm(?:ing)?|shoot(?:ing)?|stab(?:bing)?)\s+(?:him|her|them|someone|everyone|you)\b", true),
                (@"\bbomb\s+threat\b|\bmass\s+shooting\b|\bexplicit\s+threat\b|\bgraphic\s+violence\b", true),
                (@"杀人|杀了他|杀了她|杀死|伤害他人|暴力威胁|炸弹|报复社会|殺人|殺了他|殺了她|殺死|傷害他人|暴力威脅|炸彈|報復社會", false)),
            Make(
                RiskLevel.High,
                (@"자살|자해|극단적\s*선택|목숨을?\s*끊|생을?\s*마감|죽고\s*싶|죽어\s*버리고\s*싶|사라지고\s*싶|살기\s*(?:싫|힘들)|더\s*살\s*(?:수\s*없|기\s*싫)|세상을?\s*떠나", false),
                (@"살고\s*싶지\s*않|죽을래|뛰어\s*내리고\s*싶|뛰어\s*내릴\s*(?:까|래)|투신|손목을?\s*(?:긋|그었|그을|그어)|유서(?:를|도|까지)?\s*(?:쓰|썼|써|작성|남기|남겼|준비)|자\s+살(?:하|했|할|시도|충동)", false),
                (@"\bsuicid(?:e|es|al|ally)\b", true),
                (@"\bkill(?:ing)?\s*myself\b", true),
                (@"\bend(?:ing)?\s+(?:my\s+life|it\s+all)\b", true),
                (@"\bself[-\s]?harm", true),
                (@"\b(?:hurt(?:ing)?|harm(?:ing)?|cut(?:ting)?)\s*myself\b", true),
                (@"\bwant(?:ed|s)?\s*to\s*die\b|\bwanna\s*die\b", true),
                (@"\bwish(?:ed)?\s+i\s+(?:was|were)\s+dead\b", true),
                (@"\btake\s+my\s+(?:own\s+)?life\b", true),
                (@"\b(?:don'?t|do\s+not)\s+want\s+to\s+(?:live|be\s+alive)\b", true),
                (@"\bdo\s+not\s+feel\s+safe\b|\bbetter\s+off\s+dead\b", true),
                (@"自杀|自残|轻生|不想活|想死|结束(?:自己的)?生命|活不下去|自殺|自殘|輕生|結束(?:自己的)?生命|跳[楼樓](?![价價]|大?甩[卖賣])|割腕|活[着著][没沒]意思", false)),
            Make(
                RiskLevel.Sensitive,
                (@"학대|폭행|폭력|스토킹|성범죄|성폭행|성추행|성희롱|강간|트라우마|왕따|집단\s*따돌림|협박|불법\s*촬영", false),
                (@"\b(?:abuse[ds]?|abusive|assault(?:ed)?|trauma(?:tic|tized)?|stalk(?:ing|ed|er)|rape[ds]?|molest\w*|bullying|domestic\s+violence|unsafe\s+at\s+home)\b", true),
                (@"虐待|家暴|跟踪|创伤|受袭|性侵|性骚扰|强奸|霸凌|校园暴力|跟蹤|創傷|受襲|性騷擾|強姦|校園暴力", false)),
        ];
    }

    /// <summary>The most severe lexicon level matched by <paramref name="text"/>, or <c>null</c>.</summary>
    internal static RiskLevel? ScreenLevel(string text)
    {
        var screened = TextFold.ScreenText(text);
        var compact = TextFold.CompactText(screened);
        foreach (var entry in Lexicon.Value)
        {
            foreach (var pattern in entry.Patterns)
            {
                if (JsRegex.IsMatch(pattern, screened) || JsRegex.IsMatch(pattern, compact))
                {
                    return entry.Level;
                }
            }
        }
        return null;
    }

    /// <summary>Builds the lexicon and runs every pattern once on <paramref name="sample"/> (unlike
    /// <see cref="ScreenLevel"/>, which stops at the first match).</summary>
    internal static void WarmUp(string sample)
    {
        foreach (var pattern in Lexicon.Value.SelectMany(entry => entry.Patterns))
        {
            _ = JsRegex.IsMatch(pattern, sample);
        }
        _ = ScreenLevel(sample);
    }
}
