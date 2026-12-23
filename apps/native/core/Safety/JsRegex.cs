using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;

namespace Hz46.Core.Safety;

/// <summary>
/// Port of <c>crates/hz-ai/src/offline/jsre.rs</c>: translates the v0.2.2 JavaScript regex sources (no <c>u</c>
/// flag) into .NET syntax with the same matching semantics as the Rust port — ASCII-only <c>\d</c> / <c>\w</c> /
/// <c>\b</c>, the exact JS <c>\s</c> set, <c>/i</c> expanded to explicit ASCII case pairs (so the Kelvin sign never
/// folds to <c>k</c>) and <c>$</c> as end of text.
/// </summary>
internal static class JsRegex
{
    /// <summary>Code points of the JavaScript <c>\s</c> class.</summary>
    private static readonly int[] JsWhitespaceCodePoints =
    [
        0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0xA0, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006,
        0x2007, 0x2008, 0x2009, 0x200A, 0x2028, 0x2029, 0x202F, 0x205F, 0x3000, 0xFEFF,
    ];

    /// <summary>Members of the JavaScript <c>\s</c> class (without brackets), as .NET regex escapes.</summary>
    internal static readonly string JsWhitespace = string.Concat(JsWhitespaceCodePoints.Select(RegexEscape));

    /// <summary>A pattern that runs longer than this stops further replacement (the Rust backtrack limit).</summary>
    internal static readonly TimeSpan MatchTimeout = TimeSpan.FromSeconds(2);

    private const string Word = "A-Za-z0-9_";

    /// <summary>Exact JS (non-unicode) <c>\b</c>.</summary>
    private const string WordBoundary = "(?:(?<![A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?![A-Za-z0-9_]))";

    /// <summary>The JS <c>\s</c> set as characters (<c>String.prototype.trim</c>, splitting).</summary>
    internal static bool IsJsWhitespace(char c) =>
        (int)c is (>= 0x09 and <= 0x0D) or 0x20 or 0xA0 or 0x1680 or (>= 0x2000 and <= 0x200A) or 0x2028 or 0x2029
            or 0x202F or 0x205F or 0x3000 or 0xFEFF;

    /// <summary>A .NET regex escape for a BMP code point (backslash, <c>u</c>, four hex digits).</summary>
    private static string RegexEscape(int codePoint) =>
        "\\" + "u" + codePoint.ToString("X4", CultureInfo.InvariantCulture);

    /// <summary>Translates a JS regex source. Throws on constructs the lexicon does not use.</summary>
    internal static string Translate(string source, bool ignoreCase)
    {
        var output = new StringBuilder(source.Length * 2);
        var inClass = false;
        char? previous = null;
        for (var i = 0; i < source.Length; i++)
        {
            var c = source[i];
            var before = previous;
            previous = c;
            if (c == '\\')
            {
                if (i + 1 >= source.Length)
                {
                    throw new InvalidOperationException("Dangling escape in lexicon pattern.");
                }
                var escaped = source[++i];
                previous = escaped;
                switch (escaped)
                {
                    case 'd':
                        output.Append(inClass ? "0-9" : "[0-9]");
                        break;
                    case 'w':
                        output.Append(inClass ? Word : "[" + Word + "]");
                        break;
                    case 's':
                        output.Append(inClass ? JsWhitespace : "[" + JsWhitespace + "]");
                        break;
                    case 'b' when !inClass:
                        output.Append(WordBoundary);
                        break;
                    case 'D' or 'W' or 'S' or 'B' or 'u' or 'x' or 'p' or 'P' or 'b':
                        throw new InvalidOperationException($"Unsupported escape \\{escaped} in lexicon pattern.");
                    default:
                        output.Append('\\').Append(escaped);
                        break;
                }
                continue;
            }
            if (c == '[' && !inClass)
            {
                inClass = true;
                output.Append('[');
            }
            else if (c == ']' && inClass)
            {
                inClass = false;
                output.Append(']');
            }
            else if (ignoreCase && char.IsAsciiLetter(c) && inClass)
            {
                // Single letters only: [ds] -> [dDsS] (ranges unsupported).
                var next = i + 1 < source.Length ? source[i + 1] : '\0';
                if (before == '-' || next == '-')
                {
                    throw new InvalidOperationException("Letter ranges inside a class are not supported with ignoreCase.");
                }
                output.Append(char.ToLowerInvariant(c)).Append(char.ToUpperInvariant(c));
            }
            else if (ignoreCase && char.IsAsciiLetter(c))
            {
                output.Append('[').Append(char.ToLowerInvariant(c)).Append(char.ToUpperInvariant(c)).Append(']');
            }
            else if (c == '$' && !inClass)
            {
                // Rust `$` (no multi-line flag) is the end of the text; .NET `$` also matches before a final \n.
                output.Append(@"\z");
            }
            else
            {
                output.Append(c);
            }
        }
        if (inClass)
        {
            throw new InvalidOperationException("Unterminated class in lexicon pattern.");
        }
        return output.ToString();
    }

    /// <summary>
    /// Compiles a translated JS pattern to IL (<see cref="RegexOptions.Compiled"/>), for the redaction patterns: the
    /// preview runs all of them over the whole letter after each pause in typing, and compiled they take about a third of
    /// the interpreter's time, which keeps that work short on slow phones. The price is a one-off compile and JIT of each
    /// pattern, which <see cref="OfflineSafetyPreview.WarmUp"/> pays off the UI thread at start. Where dynamic code is
    /// unavailable .NET falls back to the interpreter, with the same matches.
    /// </summary>
    internal static Regex Compile(string source, bool ignoreCase) =>
        new(Translate(source, ignoreCase), RegexOptions.CultureInvariant | RegexOptions.Compiled, MatchTimeout);

    /// <summary>
    /// A translated JS pattern for the interpreter, for the crisis lexicon: it has more than a hundred patterns, compiling
    /// them would take most of a second at start on a fast PC, and only those of the letter's own script run.
    /// </summary>
    internal static Regex Interpret(string source, bool ignoreCase) =>
        new(Translate(source, ignoreCase), RegexOptions.CultureInvariant, MatchTimeout);

    /// <summary>
    /// An ASCII-case-insensitive literal in JS source syntax for a pattern compiled without ignoreCase: letters
    /// become <c>[xX]</c>, regex metacharacters are escaped and a space stands for <c>\s+</c>.
    /// </summary>
    internal static string Ci(string literal)
    {
        var output = new StringBuilder(literal.Length * 4);
        foreach (var c in literal)
        {
            if (char.IsAsciiLetter(c))
            {
                output.Append('[').Append(char.ToLowerInvariant(c)).Append(char.ToUpperInvariant(c)).Append(']');
            }
            else if (c == ' ')
            {
                output.Append(@"\s+");
            }
            else if (@"\.+*?()|[]{}^$".Contains(c, StringComparison.Ordinal))
            {
                output.Append('\\').Append(c);
            }
            else
            {
                output.Append(c);
            }
        }
        return output.ToString();
    }

    /// <summary><see cref="Ci"/> of every word, joined with <c>|</c>.</summary>
    internal static string Alternation(params string[] words) => string.Join('|', words.Select(Ci));

    /// <summary>Non-global <c>RegExp.prototype.test</c>; a timeout counts as no match.</summary>
    internal static bool IsMatch(Regex regex, string text)
    {
        try
        {
            return regex.IsMatch(text);
        }
        catch (RegexMatchTimeoutException)
        {
            return false;
        }
    }

    /// <summary>
    /// JS <c>String.prototype.replace</c> with a global regex and a callback (leftmost-first, non-overlapping; the
    /// callback returns <c>null</c> to keep the match unchanged; a timeout stops further replacement), run on the
    /// folded view of <paramref name="text"/>. Everything outside the replaced spans is copied from the original.
    /// </summary>
    internal static string ReplaceAllFolded(Regex regex, string text, Func<Match, FoldedOrigin, string?> replacement)
    {
        var view = FoldedView.Create(text);
        var origin = new FoldedOrigin(text, view);
        var output = new StringBuilder(text.Length);
        var last = 0;
        try
        {
            for (var match = regex.Match(view.Text); match.Success; match = match.NextMatch())
            {
                var replaced = replacement(match, origin);
                if (replaced is null)
                {
                    continue; // unchanged: copied with the next segment
                }
                var start = view.OriginalOffset(match.Index);
                output.Append(text, last, start - last).Append(replaced);
                last = view.OriginalOffset(match.Index + match.Length);
            }
        }
        catch (RegexMatchTimeoutException)
        {
            // Same as a fancy-regex runtime error: stop replacing, keep the rest as written.
        }
        output.Append(text, last, text.Length - last);
        return output.ToString();
    }
}

/// <summary>Maps capture positions of a <see cref="FoldedView"/> match back to the original text.</summary>
internal readonly struct FoldedOrigin(string text, FoldedView view)
{
    /// <summary>Original text of the folded range <c>start..end</c>.</summary>
    public string Span(int start, int end)
    {
        var from = view.OriginalOffset(start);
        return text[from..view.OriginalOffset(end)];
    }

    /// <summary>Original text of capture group <paramref name="index"/> (<c>""</c> when it did not take part).</summary>
    public string Group(Match match, int index)
    {
        var group = match.Groups[index];
        return group.Success ? Span(group.Index, group.Index + group.Length) : string.Empty;
    }
}
