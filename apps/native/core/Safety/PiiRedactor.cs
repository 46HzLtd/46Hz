using System.Collections.Frozen;
using System.Text.RegularExpressions;

namespace Hz46.Core.Safety;

/// <summary>
/// Port of <c>crates/hz-ai/src/offline/pii.rs</c> (deterministic Zero-PII redaction). Every stage matches on a
/// folded view of the text while the text outside each redacted span is copied unchanged. Stage order matters:
/// messenger links and handles, then specific identifiers before loose numeric patterns, then keyword context
/// (card, bank), then self-introduced names, then postal addresses.
/// </summary>
internal static class PiiRedactor
{
    private sealed record Rule(string Kind, string Placeholder, Regex Pattern, Func<string, bool>? Accept = null);

    private sealed class Patterns
    {
        public required Regex MessengerLink { get; init; }
        public required Regex Messenger { get; init; }
        public required Rule[] Rules { get; init; }
        public required Regex CardContext { get; init; }
        public required Regex AccountContext { get; init; }
        public required Regex EnglishName { get; init; }
        public required Regex[] NameRules { get; init; }
        public required (Regex Pattern, bool KeepsLead)[] AddressRules { get; init; }
    }

    private static readonly Lazy<Patterns> Compiled = new(Build, LazyThreadSafetyMode.ExecutionAndPublication);

    /// <summary>Words that follow "my name is" without being a name.</summary>
    private static readonly FrozenSet<string> NameStopwords = FrozenSet.ToFrozenSet(
    [
        "a", "about", "actually", "also", "an", "and", "anonymous", "as", "at", "basically", "because", "being",
        "boring", "but", "by", "common", "complicated", "difficult", "for", "from", "funny", "hard", "hidden",
        "honestly", "i", "if", "im", "important", "in", "irrelevant", "is", "just", "kind", "kinda", "known",
        "literally", "long", "maybe", "me", "my", "no", "none", "not", "nothing", "of", "on", "only", "or", "our",
        "pretty", "private", "probably", "quite", "rare", "really", "secret", "short", "silly", "so", "something",
        "sort", "still", "strange", "such", "that", "the", "their", "this", "to", "too", "ugly", "unimportant",
        "unknown", "unusual", "very", "was", "weird", "what", "whatever", "when", "with", "your",
    ], StringComparer.Ordinal);

    private static Patterns Build()
    {
        static Regex C(string source, bool ignoreCase = false) => JsRegex.Compile(source, ignoreCase);
        static Rule R(string kind, string placeholder, string source) => new(kind, placeholder, C(source));

        var hosts = JsRegex.Alternation(
            "open.kakao.com/o", "qr.kakao.com/talk", "pf.kakao.com", "t.me", "telegram.me", "wa.me",
            "line.me/R/ti/p", "line.me/ti/p", "line.me", "instagram.com", "discord.gg", "discord.com/invite",
            "discordapp.com/invite", "qm.qq.com", "u.wechat.com", "weixin.qq.com");
        var messengerLink =
            $@"(?<![A-Za-z0-9.-])(?:{JsRegex.Ci("http")}[sS]?://)?(?:{JsRegex.Ci("www")}\.)?(?:{hosts})/[A-Za-z0-9._~%+@/=?&#-]+";

        // ASCII platform names are case-insensitive but must start a word ("deadline:" is not a LINE ID); Korean /
        // Chinese names keep the v0.2.2 in-word matching (온라인: abcd).
        var ascii = JsRegex.Alternation(
            "KakaoTalk", "Kakao", "Line", "Telegram", "WeChat", "WhatsApp", "Instagram", "Insta", "Discord",
            "Snapchat", "QQ", "vx");
        var keyword = JsRegex.Alternation("ID", "handle", "username");
        var messenger =
            $@"((?<![A-Za-z])(?:{ascii})|카카오톡|카톡|라인|텔레그램|微信|왓츠앱|인스타그램|인스타|위챗|디스코드|오픈채팅|[vV]信)(\s*(?:아이디|{keyword}|계정|账号|號|号))?(\s*(?:는|은|이|가|是))?(\s*[:：])?\s*(@)?([A-Za-z0-9._-]{{4,30}})";

        var leads = JsRegex.Alternation("my name is", "my name's", "call me", "i'm called", "i am called", "i go by");
        var englishName = $@"\b((?:{leads})\s+)([A-Za-z][A-Za-z'-]*(?:\s+[A-Za-z][A-Za-z'-]*){{0,2}})";

        // The number must not be a duration / count ("차로 30분", "버스로 3번").
        const string notACount =
            @"(?![\d-]|\s*(?:분|초|시간|시|번|명|개|살|세|년|월|일|원|층|배|등|위|차|회|대|점|퍼센트|%|미터|키로|km|kg))";
        // Optional province / metropolitan city, then optional city (only after a province).
        const string krRegion =
            @"(?:(?:서울|부산|대구|인천|광주|대전|울산|세종|경기|강원|충북|충남|충청북|충청남|전북|전남|전라북|전라남|경북|경남|경상북|경상남|제주)(?:특별자치시|특별자치도|특별시|광역시|도|시)?\s*(?:[가-힣]{2,4}(?:시|군)\s*)?)?";
        const string krUnit = @"(?:\s*,?\s*(?:\d{1,5}동\s*)?\d{1,5}호)?";
        var enSuffix = JsRegex.Alternation(
            "Street", "St", "Road", "Rd", "Avenue", "Ave", "Boulevard", "Blvd", "Lane", "Ln", "Drive", "Dr", "Court",
            "Ct", "Way", "Place", "Pl", "Terrace", "Close", "Crescent");
        var enUnit = JsRegex.Alternation("Apt", "Apartment", "Unit", "Suite", "Flat");

        return new Patterns
        {
            MessengerLink = C(messengerLink),
            Messenger = C(messenger),
            Rules =
            [
                R("email address", "email", @"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
                // Korean resident / foreigner registration number: YYMMDD-GXXXXXX.
                R("resident registration number", "id",
                    @"(?<!\d)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\s*[-.]?\s*\d{7}(?!\d)"),
                // Mainland China resident ID (18 digits, last may be X).
                R("national ID", "id",
                    @"(?<!\d)[1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?!\d)"),
                // 4x4 card numbers, separated or not.
                R("card number", "card", @"(?<!\d)\d{4}(?:\s*[-.]?\s*\d{4}){3}(?!\d)"),
                // Any other 13-19 digit run that passes the Luhn check.
                new Rule("card number", "card", C(@"(?<!\d)\d{13,19}(?!\d)"), LuhnValid),
                // International: +82 10-1234-5678 / +82 (0)10-1234-5678 / +86 138 1234 5678.
                R("phone number", "phone",
                    @"(?<![\w+])\+(?:82|86)\s*[-.]?\s*(?:\(0\)\s*)?\(?0?\d{1,3}\)?(?:\s*[-.]?\s*\d{3,4}){2}(?!\d)"),
                // Korean mobile.
                R("phone number", "phone", @"(?<!\d)\(?01[016789]\)?\s*[-.]?\s*\d{3,4}\s*[-.]?\s*\d{4}(?!\d)"),
                // Korean landline.
                R("phone number", "phone", @"(?<!\d)\(?0(?:2|[3-6][1-5])\)?\s*[-.]?\s*\d{3,4}\s*[-.]?\s*\d{4}(?!\d)"),
                // Mainland China mobile.
                R("phone number", "phone", @"(?<!\d)1[3-9]\d\s*[-.]?\s*\d{4}\s*[-.]?\s*\d{4}(?!\d)"),
                // North-American style.
                R("phone number", "phone", @"(?<!\d)\d{3}[-.\s]\d{3}[-.\s]\d{4}(?!\d)"),
                // Hyphenated bank account numbers.
                R("bank account", "account", @"(?<!\d)\d{3,6}-\d{2,6}-\d{3,7}(?:-\d{1,3})?(?!\d)"),
                // Any remaining unseparated run of 10+ digits.
                R("bank account", "account", @"(?<!\d)\d{10,19}(?!\d)"),
            ],
            CardContext = C(
                @"((?:카드\s*(?:번호)?|신용\s*카드|체크\s*카드|card(?:\s*(?:number|no\.?|#))?|信用卡|银行卡|銀行卡)\s*(?:는|은|이|가|是|:|：)?\s*)(\d[\d\s-]{7,20}\d)",
                ignoreCase: true),
            AccountContext = C(
                @"((?:계좌(?:\s*번호)?|통장(?:\s*번호)?|은행|입금|신한|농협|카카오\s*뱅크|토스\s*뱅크|케이\s*뱅크|새마을\s*금고|우체국|bank\s*account|account(?:\s*(?:number|no\.?))?|账号|账户|卡号|银行|銀行|帳號|帳戶)\s*(?:는|은|이|가|是|:|：)?\s*)(\d[\d\s-]{7,20}\d)",
                ignoreCase: true),
            EnglishName = C(englishName),
            NameRules =
            [
                C(@"((?:제\s*|내\s*|저의\s*)?(?:이름|성함)\s*(?:은|는|이|:|：)\s*)([가-힣]{2,4}?)(?=입니다|이에요|예요|이야|이라고|라고|이고|이다|야|[\s,.!?~]|$)"),
                C(@"((?:저는|제가|저를|나는)\s*)(?!죽|자살|자해|나가|꺼져)([가-힣]{2,4}?)(?=(?:이)?라고\s*(?:불러|해요|합니다|해|불리))"),
                C(@"\b(I(?:'m| am)\s+)([A-Z][a-z]+(?:\s+[A-Z][a-z]+)+)"),
                C(@"((?:我叫|我名叫|我的名字是)\s*)([一-龥]{2,4})(?=[，。,.！!？?\s]|$)"),
                C(@"((?:我叫|我名叫|我的名字是|我的名字叫)\s*)([一-龥]{2,4}?)(?=今年|今天|现在|目前|是|在|住|来自|的|了|和|跟|也|就|很|非常|特别|有点|最近|觉得|想|要|会|能|不|没|已经|一直|还|都|又|才|刚|因为|所以|但|可是|啊|呀|吧|哦|呢|喔|、)"),
            ],
            AddressRules =
            [
                (C($@"{krRegion}[가-힣]{{1,6}}(?:구|군)\s+[가-힣0-9]{{1,15}}(?<!으)(?:로|길)\s*\d{{1,5}}(?:-\d{{1,5}})?(?:번길\s*\d{{1,5}})?{notACount}{krUnit}"), false),
                (C($@"{krRegion}[가-힣]{{1,6}}(?:구|군)\s+[가-힣]{{1,6}}(?:동|읍|면|리)\s*\d{{1,5}}(?:-\d{{1,5}}|\s*번지){notACount}{krUnit}"), false),
                (C(@"(?<!\d)\d{1,5}동\s*\d{1,5}호(?!\d)"), false),
                (C(@"((?:住在|住|在|位于|地址(?:是|为)?[:：]?\s*)?)((?:[一-龥]{2,3}(?:省|自治区))?(?:[一-龥]{2,3}市)?[一-龥]{2,3}(?:区|县|旗)[一-龥0-9]{1,12}?(?:路|街|大道|巷|胡同)[0-9]{1,5}(?:号|號)(?:[0-9]{1,4}(?:号楼|栋|幢|单元|室|楼|层))*)"), true),
                (C($@"\b\d{{1,6}}\s+(?:[A-Z][a-z]+\s+){{1,3}}(?:{enSuffix})\b\.?(?:,?\s+(?:{enUnit})\.?\s*#?[A-Za-z0-9-]+)?"), false),
            ],
        };
    }

    /// <summary>Luhn checksum over the ASCII digits of <paramref name="candidate"/> (13-19 digits).</summary>
    internal static bool LuhnValid(string candidate)
    {
        var digits = candidate.Where(char.IsAsciiDigit).Select(c => c - '0').ToArray();
        if (digits.Length is < 13 or > 19)
        {
            return false;
        }
        var sum = 0;
        for (var i = 0; i < digits.Length; i++)
        {
            var d = digits[digits.Length - 1 - i];
            if (i % 2 == 1)
            {
                d *= 2;
                if (d > 9)
                {
                    d -= 9;
                }
            }
            sum += d;
        }
        return sum % 10 == 0;
    }

    private enum WordStyle
    {
        Capitalized,
        Upper,
        Lower,
    }

    private static WordStyle? GetWordStyle(string word)
    {
        if (word.Length == 0)
        {
            return null;
        }
        var first = word[0];
        var lettersOk = word.All(c => char.IsAsciiLetter(c) || c == '\'' || c == '-');
        if (!lettersOk || !char.IsAsciiLetter(first))
        {
            return null;
        }
        var hasLower = word.Any(char.IsAsciiLetterLower);
        var hasUpper = word.Any(char.IsAsciiLetterUpper);
        if (char.IsAsciiLetterUpper(first) && hasLower)
        {
            return WordStyle.Capitalized;
        }
        if (!hasLower && word.Count(char.IsAsciiLetterUpper) >= 2)
        {
            return WordStyle.Upper;
        }
        if (!hasUpper && word.Length >= 2)
        {
            return WordStyle.Lower;
        }
        return null;
    }

    private static bool IsNameStopword(string word) => NameStopwords.Contains(AsciiLower(word));

    private static string AsciiLower(string value) =>
        string.Create(value.Length, value, static (span, source) =>
        {
            for (var i = 0; i < source.Length; i++)
            {
                span[i] = char.IsAsciiLetterUpper(source[i]) ? (char)(source[i] | 0x20) : source[i];
            }
        });

    /// <summary>Group 2 (ID keyword), colon or <c>@</c> present, or a handle that is unambiguous on its own (QQ
    /// number, <c>wxid_</c> WeChat ID).</summary>
    private static bool IsMessengerHandle(Match match)
    {
        if (match.Groups[2].Success || match.Groups[4].Success || match.Groups[5].Success)
        {
            return true;
        }
        var platform = match.Groups[1].Success ? match.Groups[1].Value : string.Empty;
        var handle = match.Groups[6].Success ? match.Groups[6].Value : string.Empty;
        return (string.Equals(AsciiLower(platform), "qq", StringComparison.Ordinal)
                && handle.Length >= 5
                && handle.All(char.IsAsciiDigit))
            || AsciiLower(handle).StartsWith("wxid_", StringComparison.Ordinal);
    }

    /// <summary>Decides how many candidate words of the English self-introduction are a name and rebuilds the
    /// match: lead + placeholder + the words that were not.</summary>
    private static string? EnglishNameReplacement(Match match, FoldedOrigin origin, string placeholder)
    {
        var lead = match.Groups[1];
        var words = match.Groups[2];
        if (!lead.Success || !words.Success)
        {
            return null;
        }
        var allowLower = AsciiLower(lead.Value).StartsWith("my", StringComparison.Ordinal);
        var spans = new List<(int Start, int End)>();
        int? start = null;
        var wordText = words.Value;
        for (var i = 0; i < wordText.Length; i++)
        {
            var absolute = words.Index + i;
            if (JsRegex.IsJsWhitespace(wordText[i]))
            {
                if (start is { } s)
                {
                    spans.Add((s, absolute));
                    start = null;
                }
            }
            else
            {
                start ??= absolute;
            }
        }
        if (start is { } tail)
        {
            spans.Add((tail, words.Index + words.Length));
        }
        if (spans.Count == 0)
        {
            return null;
        }
        string Text((int Start, int End) span) => match.Value[(span.Start - match.Index)..(span.End - match.Index)];

        var style = GetWordStyle(Text(spans[0]));
        if (style is null || IsNameStopword(Text(spans[0])) || (style == WordStyle.Lower && !allowLower))
        {
            return null;
        }
        var maxWords = style == WordStyle.Lower ? 2 : 3;
        var taken = spans
            .Take(maxWords)
            .TakeWhile(span => GetWordStyle(Text(span)) == style && !IsNameStopword(Text(span)))
            .Count();
        var nameEnd = spans[taken - 1].End;
        return origin.Group(match, 1) + placeholder + origin.Span(nameEnd, match.Index + match.Length);
    }

    /// <summary>
    /// Redacts messenger links / handles, emails, resident / foreigner / national IDs, card and account numbers,
    /// phone numbers, self-introduced names and postal addresses. <paramref name="placeholder"/> resolves an
    /// <c>ai.offline.redacted.*</c> suffix (e.g. <c>phone</c>) to its localized text. Flagged terms are stable
    /// English kind names in order of first detection.
    /// </summary>
    internal static (string Text, IReadOnlyList<string> FlaggedTerms) Anonymize(string text, Func<string, string> placeholder)
    {
        var patterns = Compiled.Value;
        var flagged = new List<string>();
        void Flag(string kind)
        {
            if (!flagged.Contains(kind))
            {
                flagged.Add(kind);
            }
        }

        var messenger = placeholder("messenger");
        var output = JsRegex.ReplaceAllFolded(patterns.MessengerLink, text, (_, _) =>
        {
            Flag("messaging handle");
            return messenger;
        });

        output = JsRegex.ReplaceAllFolded(patterns.Messenger, output, (match, origin) =>
        {
            if (!IsMessengerHandle(match))
            {
                return null;
            }
            Flag("messaging handle");
            return origin.Group(match, 1) + " " + messenger;
        });

        foreach (var rule in patterns.Rules)
        {
            var token = placeholder(rule.Placeholder);
            output = JsRegex.ReplaceAllFolded(rule.Pattern, output, (match, _) =>
            {
                if (rule.Accept is not null && !rule.Accept(match.Value))
                {
                    return null;
                }
                Flag(rule.Kind);
                return token;
            });
        }

        foreach (var (pattern, kind, key) in new[]
                 {
                     (patterns.CardContext, "card number", "card"),
                     (patterns.AccountContext, "bank account", "account"),
                 })
        {
            var token = placeholder(key);
            output = JsRegex.ReplaceAllFolded(pattern, output, (match, origin) =>
            {
                Flag(kind);
                return origin.Group(match, 1) + token;
            });
        }

        var name = placeholder("name");
        output = JsRegex.ReplaceAllFolded(patterns.EnglishName, output, (match, origin) =>
        {
            var replaced = EnglishNameReplacement(match, origin, name);
            if (replaced is not null)
            {
                Flag("possible name");
            }
            return replaced;
        });
        foreach (var pattern in patterns.NameRules)
        {
            output = JsRegex.ReplaceAllFolded(pattern, output, (match, origin) =>
            {
                Flag("possible name");
                return origin.Group(match, 1) + name;
            });
        }

        var address = placeholder("address");
        foreach (var (pattern, keepsLead) in patterns.AddressRules)
        {
            output = JsRegex.ReplaceAllFolded(pattern, output, (match, origin) =>
            {
                Flag("address");
                return keepsLead ? origin.Group(match, 1) + address : address;
            });
        }

        return (output, flagged);
    }

    internal static void WarmUp() => _ = Compiled.Value;
}
