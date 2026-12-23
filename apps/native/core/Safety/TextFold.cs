using System.Collections.Concurrent;
using System.Text;

namespace Hz46.Core.Safety;

/// <summary>
/// Port of <c>crates/hz-ai/src/offline/fold.rs</c>: matching-only text folding. The lexicon and PII rules only see
/// ASCII digits, <c>'</c>, <c>-</c> and adjacent letters, so text typed with an IME in full-width mode, smart
/// punctuation, Unicode dashes or invisible format characters would slip past every rule. Both the risk screen and
/// the PII redaction therefore match on a folded copy; the redaction maps every match back to the original text.
/// </summary>
internal static class TextFold
{
    private static readonly ConcurrentDictionary<int, string?> CompatibilityAsciiCache = new();

    /// <summary>
    /// Unicode <c>Default_Ignorable_Code_Point</c> (soft hyphen, zero-width space / joiners, word joiner, bidi
    /// controls, BOM, variation selectors, Hangul fillers, tags): they render as nothing and are removed.
    /// </summary>
    internal static bool IsDefaultIgnorable(int c) => c switch
    {
        0x00AD or 0x034F or 0x061C or 0x3164 or 0xFEFF or 0xFFA0 => true,
        >= 0x115F and <= 0x1160 => true,
        >= 0x17B4 and <= 0x17B5 => true,
        >= 0x180B and <= 0x180F => true,
        >= 0x200B and <= 0x200F => true,
        >= 0x202A and <= 0x202E => true,
        >= 0x2060 and <= 0x206F => true,
        >= 0xFE00 and <= 0xFE0F => true,
        >= 0xFFF0 and <= 0xFFF8 => true,
        >= 0x1BCA0 and <= 0x1BCA3 => true,
        >= 0x1D173 and <= 0x1D17A => true,
        >= 0xE0000 and <= 0xE0FFF => true,
        _ => false,
    };

    /// <summary>Apostrophe look-alikes (smart quotes, modifier letter, full-width, backtick, acute, prime).</summary>
    private static bool IsApostropheLike(int c) =>
        c is 0x2018 or 0x2019 or 0x201B or 0x02BC or 0xFF07 or '`' or 0x00B4 or 0x2032;

    /// <summary>Hyphen / dash / minus look-alikes.</summary>
    private static bool IsDashLike(int c) =>
        c is (>= 0x2010 and <= 0x2015) or 0x2043 or 0x2212 or 0xFE58 or 0xFE63 or 0xFF0D;

    /// <summary>Double quotation marks of every kind; the lexicon names one of them, U+201C.</summary>
    private static bool IsQuoteLike(int c) =>
        c is '"' or (>= 0x201C and <= 0x201F) or 0x00AB or 0x00BB or (>= 0x300C and <= 0x300F) or (>= 0x301D and <= 0x301F);

    private static bool IsHan(int c) =>
        c is (>= 0x3400 and <= 0x4DBF) or (>= 0x4E00 and <= 0x9FFF) or (>= 0xF900 and <= 0xFAFF)
            or (>= 0x20000 and <= 0x3134F);

    /// <summary>Rust <c>char::is_whitespace</c> (Unicode <c>White_Space</c>).</summary>
    private static bool IsUnicodeWhiteSpace(int c) =>
        c is (>= 0x09 and <= 0x0D) or 0x20 or 0x85 or 0xA0 or 0x1680 or (>= 0x2000 and <= 0x200A)
            or 0x2028 or 0x2029 or 0x202F or 0x205F or 0x3000;

    private static bool IsAsciiPunctuation(int c) =>
        c is (>= 0x21 and <= 0x2F) or (>= 0x3A and <= 0x40) or (>= 0x5B and <= 0x60) or (>= 0x7B and <= 0x7E);

    /// <summary>Separators a writer can put inside a word to split it.</summary>
    private static bool IsGap(int c) =>
        IsUnicodeWhiteSpace(c) || IsAsciiPunctuation(c)
        || c is 0x00B7 or (>= 0x2010 and <= 0x2027) or (>= 0x2030 and <= 0x205E) or (>= 0x3001 and <= 0x3003)
            or (>= 0x3008 and <= 0x3011) or (>= 0x3014 and <= 0x301F) or 0x30FB or 0xFF65;

    /// <summary>The scalar values of <paramref name="text"/> with their UTF-16 offsets (a lone surrogate is U+FFFD).</summary>
    internal static IEnumerable<(int Offset, Rune Rune, int Length)> Runes(string text)
    {
        var offset = 0;
        while (offset < text.Length)
        {
            Rune.DecodeFromUtf16(text.AsSpan(offset), out var rune, out var consumed);
            if (consumed <= 0)
            {
                consumed = 1;
            }
            yield return (offset, rune, consumed);
            offset += consumed;
        }
    }

    /// <summary>
    /// Text used by the crisis lexicon: format characters removed, NFKC (full-width letters, compatibility forms),
    /// apostrophes, double quotation marks and dashes folded.
    /// </summary>
    internal static string ScreenText(string text)
    {
        var stripped = new StringBuilder(text.Length);
        foreach (var (_, rune, _) in Runes(text))
        {
            if (!IsDefaultIgnorable(rune.Value))
            {
                stripped.Append(rune.ToString());
            }
        }
        var normalized = stripped.ToString().Normalize(NormalizationForm.FormKC);
        var output = new StringBuilder(normalized.Length);
        foreach (var (_, rune, _) in Runes(normalized))
        {
            var value = rune.Value;
            if (IsDefaultIgnorable(value))
            {
                continue;
            }
            if (IsApostropheLike(value))
            {
                output.Append('\'');
            }
            else if (IsQuoteLike(value))
            {
                output.Append((char)0x201C);
            }
            else if (IsDashLike(value))
            {
                output.Append('-');
            }
            else
            {
                output.Append(rune.ToString());
            }
        }
        return output.ToString();
    }

    /// <summary>
    /// A sign that ends a clause, unlike one put inside a word (<c>自-杀</c>). The full stop of full-width input folds
    /// to <c>.</c>, which writers also use as a splitter.
    /// </summary>
    private static bool EndsClause(int c) =>
        c is ',' or '!' or '?' or ';' or ':' or '。' or '、' or '…' or '\n' or '\r' or 0x2028 or 0x2029;

    /// <summary>The mark that keeps two sentences apart in the compacted view.</summary>
    private static char? SentenceEnd(int c) => c switch
    {
        '.' or '!' or '?' or '\n' => (char)c,
        '。' => '.',
        '\r' or 0x2028 or 0x2029 => '\n',
        _ => null,
    };

    /// <summary>
    /// A second view of <see cref="ScreenText"/> that closes the gaps writers use to split a word: a gap between
    /// two Han characters and a gap between two single-character tokens are removed; every other gap becomes one
    /// space, after the mark of a sentence that ended there, so that a pattern bound to one sentence stays in it. Gaps
    /// next to longer tokens are kept, so <c>피자 살게</c> does not become <c>자살</c>. Between Han characters the end of a
    /// clause closes only next to a single character: <c>我还年轻，生活…</c> must not read as <c>轻生</c>.
    /// </summary>
    internal static string CompactText(string screened)
    {
        // Each token with the gap before it.
        var tokens = new List<(string Text, bool Clause, char? Sentence)>();
        int? start = null;
        var clause = false;
        char? sentence = null;
        foreach (var (offset, rune, _) in Runes(screened))
        {
            if (IsGap(rune.Value))
            {
                if (start is { } s)
                {
                    tokens.Add((screened[s..offset], clause, sentence));
                    start = null;
                    clause = false;
                    sentence = null;
                }
                clause |= EndsClause(rune.Value);
                sentence = SentenceEnd(rune.Value) ?? sentence;
            }
            else
            {
                start ??= offset;
            }
        }
        if (start is { } tail)
        {
            tokens.Add((screened[tail..], clause, sentence));
            sentence = null;
        }

        var output = new StringBuilder(screened.Length);
        string? previous = null;
        foreach (var (token, clauseBefore, sentenceBefore) in tokens)
        {
            if (previous is not null)
            {
                var hanJoin = IsHan(LastRune(previous)) && IsHan(FirstRune(token))
                    && (!clauseBefore || IsSingleRune(previous) || IsSingleRune(token));
                if (!(hanJoin || (IsSingleRune(previous) && IsSingleRune(token))))
                {
                    if (sentenceBefore is { } mark)
                    {
                        output.Append(mark);
                    }
                    output.Append(' ');
                }
            }
            output.Append(token);
            previous = token;
        }
        // The end of the text: 죽이겠어요? asks in this view too.
        if (sentence is { } last)
        {
            output.Append(last);
        }
        return output.ToString();
    }
    private static bool IsSingleRune(string token) =>
        token.Length == 1 || (token.Length == 2 && char.IsSurrogatePair(token[0], token[1]));

    private static int FirstRune(string token)
    {
        Rune.DecodeFromUtf16(token, out var rune, out _);
        return rune.Value;
    }

    private static int LastRune(string token)
    {
        Rune.DecodeLastFromUtf16(token, out var rune, out _);
        return rune.Value;
    }

    /// <summary>Appends the folded form of one scalar for the PII view (nothing for a format character).</summary>
    internal static void FoldPiiRune(Rune rune, StringBuilder output)
    {
        var value = rune.Value;
        if (rune.IsAscii)
        {
            output.Append(value == '`' ? '\'' : (char)value);
            return;
        }
        if (IsDefaultIgnorable(value))
        {
            return;
        }
        if (IsApostropheLike(value))
        {
            output.Append('\'');
            return;
        }
        if (IsDashLike(value))
        {
            output.Append('-');
            return;
        }
        // Compatibility forms that are plain ASCII (full-width digits / letters / @, circled digits, ligatures,
        // NBSP ...) fold to that ASCII.
        var ascii = CompatibilityAscii(rune);
        if (ascii is not null)
        {
            output.Append(ascii);
        }
        else
        {
            output.Append(rune.ToString());
        }
    }

    /// <summary>The compatibility decomposition of <paramref name="rune"/> when it is entirely ASCII, else null.</summary>
    private static string? CompatibilityAscii(Rune rune)
    {
        var value = rune.Value;
        // Hangul syllables decompose to jamo and unified ideographs do not decompose: never ASCII.
        if (value is (>= 0xAC00 and <= 0xD7A3) or (>= 0x4E00 and <= 0x9FFF) || value == 0xFFFD)
        {
            return null;
        }
        return CompatibilityAsciiCache.GetOrAdd(value, static v =>
        {
            var decomposed = new Rune(v).ToString().Normalize(NormalizationForm.FormKD);
            return decomposed.Length > 0 && Ascii.IsValid(decomposed) ? decomposed : null;
        });
    }
}

/// <summary>A folded copy of a text plus the map from folded UTF-16 offsets back to the original text.</summary>
internal sealed class FoldedView
{
    /// <summary><c>origin[i]</c> = original offset of the scalar that produced folded unit <c>i</c>; the last entry
    /// is the original length. <c>null</c> = identity (nothing was folded).</summary>
    private readonly int[]? _origin;

    private FoldedView(string text, int[]? origin)
    {
        Text = text;
        _origin = origin;
    }

    public string Text { get; }

    public static FoldedView Create(string original)
    {
        var needsFold = false;
        foreach (var c in original)
        {
            if (c >= 0x80 || c == '`')
            {
                needsFold = true;
                break;
            }
        }
        if (!needsFold)
        {
            return new FoldedView(original, null);
        }
        var text = new StringBuilder(original.Length);
        var origin = new List<int>(original.Length + 1);
        foreach (var (offset, rune, _) in TextFold.Runes(original))
        {
            TextFold.FoldPiiRune(rune, text);
            while (origin.Count < text.Length)
            {
                origin.Add(offset);
            }
        }
        origin.Add(original.Length);
        return new FoldedView(text.ToString(), [.. origin]);
    }

    /// <summary>Original offset of folded offset <paramref name="folded"/>.</summary>
    public int OriginalOffset(int folded) => _origin is null ? folded : _origin[folded];
}
