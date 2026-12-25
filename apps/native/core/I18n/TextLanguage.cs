using System.Text;
using System.Text.RegularExpressions;

namespace Hz46.Core.I18n;

/// <summary>
/// Which of the three languages a letter or a reply is written in, by its script: the rules of
/// <c>hz_core::text::detect_text_locale</c>, as on the web. It decides only whether a translation is offered; the server
/// stays the authority.
/// </summary>
public static partial class TextLanguage
{
    /// <summary>A masked detail ("[이름]") is in the language of the server's rules, not of the letter.</summary>
    [GeneratedRegex(@"\[[^\]\n]{1,32}\]", RegexOptions.CultureInvariant)]
    private static partial Regex MaskedDetail();

    /// <summary>The locale whose script the text clearly uses, or <c>null</c> for another script or no letters.</summary>
    public static string? Detect(string text)
    {
        var letters = Count(text);
        if (letters.Total == 0)
        {
            return null;
        }
        if (letters.Hangul > 0
            && ((letters.Hangul * 5 >= letters.Total && letters.Hangul >= 4)
                || (letters.Hangul >= letters.Han && letters.Hangul >= letters.Latin && letters.Kana == 0 && letters.Other == 0)))
        {
            return "ko_KR";
        }
        if (letters.Kana > 0 || letters.Other > 0)
        {
            return null;
        }
        if (letters.Han > 0 && letters.Han * 5 >= letters.Total)
        {
            return "zh_CN";
        }
        return letters is { Latin: > 0, Hangul: 0, Han: 0 } ? "en_US" : null;
    }

    /// <summary>Whether someone who reads <paramref name="locale"/> would want the text translated.</summary>
    public static bool NeedsTranslation(string text, string locale) =>
        Count(text).Total > 0 && !string.Equals(Detect(text), locale, StringComparison.Ordinal);

    private readonly record struct Letters(int Hangul, int Han, int Kana, int Latin, int Other)
    {
        public int Total => Hangul + Han + Kana + Latin + Other;
    }

    private static Letters Count(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        int hangul = 0, han = 0, kana = 0, latin = 0, other = 0;
        foreach (var rune in MaskedDetail().Replace(text, string.Empty).EnumerateRunes())
        {
            switch (rune.Value)
            {
                case (>= 0xAC00 and <= 0xD7A3) or (>= 0x1100 and <= 0x11FF) or (>= 0x3130 and <= 0x318F)
                    or (>= 0xA960 and <= 0xA97F) or (>= 0xD7B0 and <= 0xD7FF):
                    hangul++;
                    break;
                case (>= 0x3040 and <= 0x30FF) or (>= 0x31F0 and <= 0x31FF):
                    kana++;
                    break;
                case (>= 0x4E00 and <= 0x9FFF) or (>= 0x3400 and <= 0x4DBF) or (>= 0xF900 and <= 0xFAFF):
                    han++;
                    break;
                case (>= 'A' and <= 'Z') or (>= 'a' and <= 'z') or (>= 0xC0 and <= 0xD6) or (>= 0xD8 and <= 0xF6)
                    or (>= 0xF8 and <= 0x24F) or (>= 0x1E00 and <= 0x1EFF):
                    latin++;
                    break;
                default:
                    if (Rune.IsLetter(rune))
                    {
                        other++;
                    }
                    break;
            }
        }
        return new Letters(hangul, han, kana, latin, other);
    }
}
