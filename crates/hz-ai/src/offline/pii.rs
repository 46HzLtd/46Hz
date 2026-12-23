//! Deterministic Zero-PII redaction (spec §9.3, hardened).
//!
//! Starts from the v0.2.2 `anonymizeOffline` rules and closes the gaps found
//! in review: every stage matches on a folded view of the text (full-width
//! digits / letters / `@`, Unicode dashes, smart apostrophes and invisible
//! format characters folded — see [`super::fold::FoldedView`]) while the text
//! outside each redacted span is copied unchanged from the original.
//!
//! Stage order matters: messenger links and handles, then specific
//! identifiers before loose numeric patterns, then keyword context (card,
//! bank), then self-introduced names, then postal addresses.

use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};
use hz_core::ai::AnonymizationResult;

use super::jsre::{JS_WHITESPACE_CHARS, Origin, ci, compile, replace_all_folded};
use super::offline_text;

/// Locale key of the address placeholder. Until it exists in every locale
/// file, addresses are still redacted, with the ID-number placeholder.
const ADDRESS_PLACEHOLDER_KEY: &str = "ai.offline.redacted.address";

struct PiiRule {
    kind: &'static str,
    placeholder: &'static str,
    pattern: Regex,
    /// Optional extra check on the folded match (e.g. Luhn).
    accept: Option<fn(&str) -> bool>,
}

fn alternation(words: &[&str]) -> String {
    words.iter().map(|w| ci(w)).collect::<Vec<_>>().join("|")
}

/// Invite / profile links of the messengers used in the two service regions.
static MESSENGER_LINK_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    let hosts = alternation(&[
        "open.kakao.com/o",
        "qr.kakao.com/talk",
        "pf.kakao.com",
        "t.me",
        "telegram.me",
        "wa.me",
        "line.me/R/ti/p",
        "line.me/ti/p",
        "line.me",
        "instagram.com",
        "discord.gg",
        "discord.com/invite",
        "discordapp.com/invite",
        "qm.qq.com",
        "u.wechat.com",
        "weixin.qq.com",
    ]);
    compile(
        &format!(
            r"(?<![A-Za-z0-9.-])(?:{http}[sS]?://)?(?:{www}\.)?(?:{hosts})/[A-Za-z0-9._~%+@/=?&#-]+",
            http = ci("http"),
            www = ci("www"),
        ),
        false,
    )
});

/// Platform word (+ optional ID keyword / particle / colon / `@`) + handle.
/// ASCII platform names are case-insensitive but must start a word, so
/// "deadline:" is not a LINE ID; Korean / Chinese names keep the v0.2.2
/// in-word matching (`온라인: abcd`).
static MESSENGER_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    let ascii = alternation(&[
        "KakaoTalk",
        "Kakao",
        "Line",
        "Telegram",
        "WeChat",
        "WhatsApp",
        "Instagram",
        "Insta",
        "Discord",
        "Snapchat",
        "QQ",
        "vx",
    ]);
    let keyword = alternation(&["ID", "handle", "username"]);
    compile(
        &format!(
            r"((?<![A-Za-z])(?:{ascii})|카카오톡|카톡|라인|텔레그램|微信|왓츠앱|인스타그램|인스타|위챗|디스코드|오픈채팅|[vV]信)(\s*(?:아이디|{keyword}|계정|账号|號|号))?(\s*(?:는|은|이|가|是))?(\s*[:：])?\s*(@)?([A-Za-z0-9._-]{{4,30}})"
        ),
        false,
    )
});

/// Luhn checksum over the ASCII digits of `candidate`.
fn luhn_valid(candidate: &str) -> bool {
    let digits: Vec<u32> = candidate.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                let dd = d * 2;
                if dd > 9 { dd - 9 } else { dd }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

static PII_RULES: LazyLock<Vec<PiiRule>> = LazyLock::new(|| {
    let rule = |kind, placeholder, source: &str| PiiRule {
        kind,
        placeholder,
        pattern: compile(source, false),
        accept: None,
    };
    // Separator between digit groups: optional `-` / `.` with any spacing.
    vec![
        // JS: /[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}/gi, case pairs written out.
        rule(
            "email address",
            "email",
            r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}",
        ),
        // Korean resident / foreigner registration number: YYMMDD-GXXXXXX
        // (G = 1-4 citizens, 5-8 foreigners, 9/0 born before 1900).
        rule(
            "resident registration number",
            "id",
            r"(?<!\d)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\s*[-.]?\s*\d{7}(?!\d)",
        ),
        // Mainland China resident ID (18 digits, last may be X)
        rule(
            "national ID",
            "id",
            r"(?<!\d)[1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?!\d)",
        ),
        // 4x4 card numbers, separated or not.
        rule(
            "card number",
            "card",
            r"(?<!\d)\d{4}(?:\s*[-.]?\s*\d{4}){3}(?!\d)",
        ),
        // Any other 13-19 digit run that passes the Luhn check.
        PiiRule {
            kind: "card number",
            placeholder: "card",
            pattern: compile(r"(?<!\d)\d{13,19}(?!\d)", false),
            accept: Some(luhn_valid),
        },
        // International: +82 10-1234-5678 / +82 (0)10-1234-5678 / +86 138 1234 5678
        rule(
            "phone number",
            "phone",
            r"(?<![\w+])\+(?:82|86)\s*[-.]?\s*(?:\(0\)\s*)?\(?0?\d{1,3}\)?(?:\s*[-.]?\s*\d{3,4}){2}(?!\d)",
        ),
        // Korean mobile: 010-1234-5678 / (010)1234-5678 / 010 - 1234 - 5678
        rule(
            "phone number",
            "phone",
            r"(?<!\d)\(?01[016789]\)?\s*[-.]?\s*\d{3,4}\s*[-.]?\s*\d{4}(?!\d)",
        ),
        // Korean landline: 02-123-4567 / (031) 123-4567
        rule(
            "phone number",
            "phone",
            r"(?<!\d)\(?0(?:2|[3-6][1-5])\)?\s*[-.]?\s*\d{3,4}\s*[-.]?\s*\d{4}(?!\d)",
        ),
        // Mainland China mobile: 138 1234 5678
        rule(
            "phone number",
            "phone",
            r"(?<!\d)1[3-9]\d\s*[-.]?\s*\d{4}\s*[-.]?\s*\d{4}(?!\d)",
        ),
        // North-American style: 555-123-4567
        rule(
            "phone number",
            "phone",
            r"(?<!\d)\d{3}[-.\s]\d{3}[-.\s]\d{4}(?!\d)",
        ),
        // Hyphenated bank account numbers: 110-123-456789
        rule(
            "bank account",
            "account",
            r"(?<!\d)\d{3,6}-\d{2,6}-\d{3,7}(?:-\d{1,3})?(?!\d)",
        ),
        // Any remaining unseparated run of 10+ digits (account / member numbers).
        rule("bank account", "account", r"(?<!\d)\d{10,19}(?!\d)"),
    ]
});

/// Digits after an explicit card keyword.
static CARD_CONTEXT_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"((?:카드\s*(?:번호)?|신용\s*카드|체크\s*카드|card(?:\s*(?:number|no\.?|#))?|信用卡|银行卡|銀行卡)\s*(?:는|은|이|가|是|:|：)?\s*)(\d[\d\s-]{7,20}\d)",
        true,
    )
});

/// Digits after an account / bank keyword (JS flags `gi`, keywords extended).
static ACCOUNT_CONTEXT_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"((?:계좌(?:\s*번호)?|통장(?:\s*번호)?|은행|입금|신한|농협|카카오\s*뱅크|토스\s*뱅크|케이\s*뱅크|새마을\s*금고|우체국|bank\s*account|account(?:\s*(?:number|no\.?))?|账号|账户|卡号|银行|銀行|帳號|帳戶)\s*(?:는|은|이|가|是|:|：)?\s*)(\d[\d\s-]{7,20}\d)",
        true,
    )
});

/// Words that follow "my name is" without being a name.
const NAME_STOPWORDS: &[&str] = &[
    "a",
    "about",
    "actually",
    "also",
    "an",
    "and",
    "anonymous",
    "as",
    "at",
    "basically",
    "because",
    "being",
    "boring",
    "but",
    "by",
    "common",
    "complicated",
    "difficult",
    "for",
    "from",
    "funny",
    "hard",
    "hidden",
    "honestly",
    "i",
    "if",
    "im",
    "important",
    "in",
    "irrelevant",
    "is",
    "just",
    "kind",
    "kinda",
    "known",
    "literally",
    "long",
    "maybe",
    "me",
    "my",
    "no",
    "none",
    "not",
    "nothing",
    "of",
    "on",
    "only",
    "or",
    "our",
    "pretty",
    "private",
    "probably",
    "quite",
    "rare",
    "really",
    "secret",
    "short",
    "silly",
    "so",
    "something",
    "sort",
    "still",
    "strange",
    "such",
    "that",
    "the",
    "their",
    "this",
    "to",
    "too",
    "ugly",
    "unimportant",
    "unknown",
    "unusual",
    "very",
    "was",
    "weird",
    "what",
    "whatever",
    "when",
    "with",
    "your",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordStyle {
    Capitalized,
    Upper,
    Lower,
}

fn word_style(word: &str) -> Option<WordStyle> {
    let first = word.chars().next()?;
    let letters_ok = word
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c == '\'' || c == '-');
    if !letters_ok || !first.is_ascii_alphabetic() {
        return None;
    }
    let has_lower = word.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = word.chars().any(|c| c.is_ascii_uppercase());
    if first.is_ascii_uppercase() && has_lower {
        Some(WordStyle::Capitalized)
    } else if !has_lower && word.chars().filter(char::is_ascii_uppercase).count() >= 2 {
        Some(WordStyle::Upper)
    } else if !has_upper && word.len() >= 2 {
        Some(WordStyle::Lower)
    } else {
        None
    }
}

fn is_name_stopword(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    NAME_STOPWORDS.binary_search(&lower.as_str()).is_ok()
}

/// English self-introduction ("my name is Jane Doe", "MY NAME IS JANE",
/// "my name is jane doe", "call me Jane"): group 1 = lead-in, group 2 = up to
/// three candidate words, filtered in [`english_name_replacement`].
static ENGLISH_NAME_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    let leads = alternation(&[
        "my name is",
        "my name's",
        "call me",
        "i'm called",
        "i am called",
        "i go by",
    ]);
    compile(
        &format!(r"\b((?:{leads})\s+)([A-Za-z][A-Za-z'-]*(?:\s+[A-Za-z][A-Za-z'-]*){{0,2}})"),
        false,
    )
});

/// Each rule keeps its lead-in (group 1) and redacts the name (group 2).
static NAME_RULES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // Korean: "제 이름은 홍길동입니다", "내 이름: 김철수"
        r"((?:제\s*|내\s*|저의\s*)?(?:이름|성함)\s*(?:은|는|이|:|：)\s*)([가-힣]{2,4}?)(?=입니다|이에요|예요|이야|이라고|라고|이고|이다|야|[\s,.!?~]|$)",
        // Korean: "저는 홍길동이라고 해요". "저를 죽으라고 해요" names nobody, and a
        // moderator must be able to read it.
        r"((?:저는|제가|저를|나는)\s*)(?!죽|자살|자해|나가|꺼져)([가-힣]{2,4}?)(?=(?:이)?라고\s*(?:불러|해요|합니다|해|불리))",
        // English: "I am Jane Doe" (two or more capitalised words only)
        r"\b(I(?:'m| am)\s+)([A-Z][a-z]+(?:\s+[A-Z][a-z]+)+)",
        // Chinese: "我叫李明，", "我的名字是李明"
        r"((?:我叫|我名叫|我的名字是)\s*)([一-龥]{2,4})(?=[，。,.！!？?\s]|$)",
        // Chinese without punctuation: "我叫李明今年二十五岁" (shortest name
        // followed by a common continuation word).
        r"((?:我叫|我名叫|我的名字是|我的名字叫)\s*)([一-龥]{2,4}?)(?=今年|今天|现在|目前|是|在|住|来自|的|了|和|跟|也|就|很|非常|特别|有点|最近|觉得|想|要|会|能|不|没|已经|一直|还|都|又|才|刚|因为|所以|但|可是|啊|呀|吧|哦|呢|喔|、)",
    ]
    .iter()
    .map(|source| compile(source, false))
    .collect()
});

/// Postal addresses: Korean road / lot / apartment unit, Chinese, English.
/// Patterns with a lead-in keep group 1 and redact group 2; the others
/// redact the whole match.
static ADDRESS_RULES: LazyLock<Vec<(Regex, bool)>> = LazyLock::new(|| {
    // The number must not be a duration / count ("차로 30분", "버스로 3번").
    let not_a_count = r"(?![\d-]|\s*(?:분|초|시간|시|번|명|개|살|세|년|월|일|원|층|배|등|위|차|회|대|점|퍼센트|%|미터|키로|km|kg))";
    // Optional province / metropolitan city, then optional city (only after
    // a province, so "다시 강남구 ..." does not swallow "다시").
    let kr_region = r"(?:(?:서울|부산|대구|인천|광주|대전|울산|세종|경기|강원|충북|충남|충청북|충청남|전북|전남|전라북|전라남|경북|경남|경상북|경상남|제주)(?:특별자치시|특별자치도|특별시|광역시|도|시)?\s*(?:[가-힣]{2,4}(?:시|군)\s*)?)?";
    let kr_unit = r"(?:\s*,?\s*(?:\d{1,5}동\s*)?\d{1,5}호)?";
    let en_suffix = alternation(&[
        "Street",
        "St",
        "Road",
        "Rd",
        "Avenue",
        "Ave",
        "Boulevard",
        "Blvd",
        "Lane",
        "Ln",
        "Drive",
        "Dr",
        "Court",
        "Ct",
        "Way",
        "Place",
        "Pl",
        "Terrace",
        "Close",
        "Crescent",
    ]);
    let en_unit = alternation(&["Apt", "Apartment", "Unit", "Suite", "Flat"]);
    vec![
        // 서울시 강남구 테헤란로 123, 101동 1001호 / 분당구 정자일로 95번길 7
        (
            compile(
                &format!(
                    r"{kr_region}[가-힣]{{1,6}}(?:구|군)\s+[가-힣0-9]{{1,15}}(?<!으)(?:로|길)\s*\d{{1,5}}(?:-\d{{1,5}})?(?:번길\s*\d{{1,5}})?{not_a_count}{kr_unit}"
                ),
                false,
            ),
            false,
        ),
        // 강남구 역삼동 123-45 / 역삼동 123번지
        (
            compile(
                &format!(
                    r"{kr_region}[가-힣]{{1,6}}(?:구|군)\s+[가-힣]{{1,6}}(?:동|읍|면|리)\s*\d{{1,5}}(?:-\d{{1,5}}|\s*번지){not_a_count}{kr_unit}"
                ),
                false,
            ),
            false,
        ),
        // 101동 1001호
        (compile(r"(?<!\d)\d{1,5}동\s*\d{1,5}호(?!\d)", false), false),
        // 我住在北京市朝阳区建国路88号
        (
            compile(
                r"((?:住在|住|在|位于|地址(?:是|为)?[:：]?\s*)?)((?:[一-龥]{2,3}(?:省|自治区))?(?:[一-龥]{2,3}市)?[一-龥]{2,3}(?:区|县|旗)[一-龥0-9]{1,12}?(?:路|街|大道|巷|胡同)[0-9]{1,5}(?:号|號)(?:[0-9]{1,4}(?:号楼|栋|幢|单元|室|楼|层))*)",
                false,
            ),
            true,
        ),
        // 221 Baker Street / 12 Main St., Apt 4B
        (
            compile(
                &format!(
                    r"\b\d{{1,6}}\s+(?:[A-Z][a-z]+\s+){{1,3}}(?:{en_suffix})\b\.?(?:,?\s+(?:{en_unit})\.?\s*#?[A-Za-z0-9-]+)?"
                ),
                false,
            ),
            false,
        ),
    ]
});

#[derive(Default)]
struct Flags(Vec<&'static str>);

impl Flags {
    fn add(&mut self, kind: &'static str) {
        if !self.0.contains(&kind) {
            self.0.push(kind);
        }
    }
}

/// Group 2 of [`MESSENGER_PATTERN`] / ID keyword, colon or `@` present, or a
/// handle that is unambiguous on its own (QQ number, `wxid_` WeChat ID).
fn is_messenger_handle(caps: &Captures<'_>) -> bool {
    if caps.get(2).is_some() || caps.get(4).is_some() || caps.get(5).is_some() {
        return true;
    }
    let platform = caps.get(1).map_or("", |m| m.as_str());
    let handle = caps.get(6).map_or("", |m| m.as_str());
    (platform.eq_ignore_ascii_case("qq")
        && handle.len() >= 5
        && handle.bytes().all(|b| b.is_ascii_digit()))
        || handle.to_ascii_lowercase().starts_with("wxid_")
}

/// Decides how many candidate words of [`ENGLISH_NAME_PATTERN`] are a name and
/// rebuilds the match: lead + placeholder + the words that were not.
fn english_name_replacement(
    caps: &Captures<'_>,
    origin: &Origin<'_, '_>,
    placeholder: &str,
) -> Option<String> {
    let whole = caps.get(0)?;
    let lead = caps.get(1)?;
    let words = caps.get(2)?;
    let allow_lower = lead.as_str().to_ascii_lowercase().starts_with("my");
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, c) in words.as_str().char_indices() {
        let abs = words.start() + idx;
        if JS_WHITESPACE_CHARS.contains(&c) {
            if let Some(s) = start.take() {
                spans.push((s, abs));
            }
        } else if start.is_none() {
            start = Some(abs);
        }
    }
    if let Some(s) = start {
        spans.push((s, words.end()));
    }
    let text = |&(s, e): &(usize, usize)| &whole.as_str()[s - whole.start()..e - whole.start()];
    let first = spans.first()?;
    let style = word_style(text(first))?;
    if is_name_stopword(text(first)) || (style == WordStyle::Lower && !allow_lower) {
        return None;
    }
    let max_words = if style == WordStyle::Lower { 2 } else { 3 };
    let taken = spans
        .iter()
        .take(max_words)
        .take_while(|span| word_style(text(span)) == Some(style) && !is_name_stopword(text(span)))
        .count();
    let name_end = spans[taken - 1].1;
    Some(format!(
        "{}{placeholder}{}",
        origin.group(caps, 1),
        origin.span(name_end, whole.end())
    ))
}

/// Redacts messenger links / handles, emails, resident / foreigner / national
/// IDs, card and account numbers, phone numbers, self-introduced names and
/// postal addresses. Placeholders come from the `ai.offline.redacted.*`
/// locale keys of `language` (any `en*` → English, `zh*` → Chinese,
/// everything else incl. `debug` → Korean). `flagged_terms` are stable
/// English kind names in order of first detection.
pub fn anonymize_offline(text: &str, language: &str) -> AnonymizationResult {
    anonymize_keeping(text, language, |_| false)
}

/// [`anonymize_offline`] for a reply's delivered text: the same rules, except
/// that a number equal to one of the Korean or mainland Chinese crisis
/// hotlines (AGENTS.md §4, `hz_core::resources::CRISIS_HOTLINES`) is kept, so
/// a reply that points the letter's author to "400-161-9995" or
/// "010-82951332" still names the line. Every other number is masked exactly
/// as before (the rules themselves are shared with the native clients and are
/// not changed here).
pub fn anonymize_reply_offline(text: &str, language: &str) -> AnonymizationResult {
    anonymize_keeping(text, language, is_hotline_number)
}

/// Whether a folded numeric match is exactly one crisis hotline number: only
/// digits, spaces, `-`, `.` and brackets, optionally after a `+82` / `+86`
/// country code (whose leading trunk `0` may be left out).
fn is_hotline_number(candidate: &str) -> bool {
    let trimmed = candidate.trim();
    if !trimmed.chars().all(|c| {
        c.is_ascii_digit()
            || matches!(c, '-' | '.' | '(' | ')' | '+')
            || JS_WHITESPACE_CHARS.contains(&c)
    }) || trimmed.chars().skip(1).any(|c| c == '+')
    {
        return false;
    }
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    let national: Vec<String> = match (trimmed.starts_with('+'), digits.get(..2)) {
        (false, _) => vec![digits],
        (true, Some("82" | "86")) => {
            let rest = &digits[2..];
            vec![rest.to_owned(), format!("0{rest}")]
        }
        (true, _) => return false,
    };
    hz_core::resources::CRISIS_HOTLINES
        .iter()
        .any(|hotline| national.iter().any(|number| number == hotline.tel))
}

/// The redaction pipeline; a numeric rule's match for which `keep` returns
/// `true` (on the folded match) is left as written.
fn anonymize_keeping(
    text: &str,
    language: &str,
    keep: impl Fn(&str) -> bool,
) -> AnonymizationResult {
    let placeholder = |key: &str| offline_text(language, &format!("ai.offline.redacted.{key}"));
    let mut flagged = Flags::default();

    let messenger = placeholder("messenger");
    let mut out = replace_all_folded(&MESSENGER_LINK_PATTERN, text, |_, _| {
        flagged.add("messaging handle");
        Some(messenger.clone())
    });

    out = replace_all_folded(&MESSENGER_PATTERN, &out, |caps, origin| {
        if !is_messenger_handle(caps) {
            return None;
        }
        flagged.add("messaging handle");
        Some(format!("{} {messenger}", origin.group(caps, 1)))
    });

    for rule in PII_RULES.iter() {
        let token = placeholder(rule.placeholder);
        out = replace_all_folded(&rule.pattern, &out, |caps, _| {
            let whole = caps.get(0)?.as_str();
            if rule.accept.is_some_and(|accept| !accept(whole)) || keep(whole) {
                return None;
            }
            flagged.add(rule.kind);
            Some(token.clone())
        });
    }

    for (pattern, kind, key) in [
        (&*CARD_CONTEXT_PATTERN, "card number", "card"),
        (&*ACCOUNT_CONTEXT_PATTERN, "bank account", "account"),
    ] {
        let token = placeholder(key);
        out = replace_all_folded(pattern, &out, |caps, origin| {
            if keep(caps.get(2)?.as_str()) {
                return None;
            }
            flagged.add(kind);
            Some(format!("{}{token}", origin.group(caps, 1)))
        });
    }

    let name = placeholder("name");
    out = replace_all_folded(&ENGLISH_NAME_PATTERN, &out, |caps, origin| {
        let replaced = english_name_replacement(caps, origin, &name)?;
        flagged.add("possible name");
        Some(replaced)
    });
    for pattern in NAME_RULES.iter() {
        out = replace_all_folded(pattern, &out, |caps, origin| {
            flagged.add("possible name");
            Some(format!("{}{name}", origin.group(caps, 1)))
        });
    }

    let address = offline_text(language, ADDRESS_PLACEHOLDER_KEY);
    for (pattern, keeps_lead) in ADDRESS_RULES.iter() {
        out = replace_all_folded(pattern, &out, |caps, origin| {
            flagged.add("address");
            if *keeps_lead {
                Some(format!("{}{address}", origin.group(caps, 1)))
            } else {
                Some(address.clone())
            }
        });
    }

    AnonymizationResult {
        text: out,
        flagged_terms: flagged.0.into_iter().map(str::to_owned).collect(),
    }
}

/// Forces every lazy pattern to compile (call at startup to fail fast).
pub(crate) fn warm_up() {
    LazyLock::force(&MESSENGER_LINK_PATTERN);
    LazyLock::force(&MESSENGER_PATTERN);
    LazyLock::force(&PII_RULES);
    LazyLock::force(&CARD_CONTEXT_PATTERN);
    LazyLock::force(&ACCOUNT_CONTEXT_PATTERN);
    LazyLock::force(&ENGLISH_NAME_PATTERN);
    LazyLock::force(&NAME_RULES);
    LazyLock::force(&ADDRESS_RULES);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_are_sorted_for_binary_search() {
        assert!(NAME_STOPWORDS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn luhn_vectors() {
        assert!(luhn_valid("4111111111111111"));
        assert!(luhn_valid("378282246310005"));
        assert!(!luhn_valid("4111111111111112"));
        assert!(!luhn_valid("12345678901234"));
        assert!(!luhn_valid("4111"));
    }

    #[test]
    fn word_styles() {
        assert!(word_style("Jane") == Some(WordStyle::Capitalized));
        assert!(word_style("McDonald") == Some(WordStyle::Capitalized));
        assert!(word_style("JANE") == Some(WordStyle::Upper));
        assert!(word_style("jane") == Some(WordStyle::Lower));
        assert!(word_style("J").is_none());
    }

    #[test]
    fn a_reply_keeps_the_crisis_hotlines_and_masks_every_other_number() {
        let reply = "心理援助热线 400-161-9995，北京 010-82951332，也可以打 ４００－１６１－９９９５ 或 +86 10 8295 1332。我的电话是 010-1234-5678。";
        let masked = anonymize_reply_offline(reply, "zh_CN").text;
        for kept in [
            "400-161-9995",
            "010-82951332",
            "４００－１６１－９９９５",
            "+86 10 8295 1332",
        ] {
            assert!(masked.contains(kept), "{kept} in {masked}");
        }
        assert!(!masked.contains("010-1234-5678"), "{masked}");
        assert!(!masked.contains("1234-5678"), "{masked}");

        // The shared redaction is unchanged: it masks the hotlines too.
        let shared = anonymize_offline(reply, "zh_CN").text;
        assert!(!shared.contains("400-161-9995"), "{shared}");
        assert!(!shared.contains("010-82951332"), "{shared}");

        // Korean lines in a Korean reply survive as well; a near miss does not.
        let ko = anonymize_reply_offline(
            "1577-0199, 1588-9191, 1588-5644 어디든 괜찮아요. 제 번호 010-8295-1333 은 아니에요.",
            "ko_KR",
        )
        .text;
        assert!(ko.contains("1577-0199") && ko.contains("1588-9191") && ko.contains("1588-5644"));
        assert!(!ko.contains("010-8295-1333"), "{ko}");
    }

    #[test]
    fn only_a_whole_hotline_number_is_kept() {
        for number in [
            "400-161-9995",
            "4001619995",
            "010-82951332",
            "010 8295 1332",
            "(010) 8295-1332",
            "+86 400-161-9995",
            "+86 10-82951332",
        ] {
            assert!(is_hotline_number(number), "{number}");
        }
        for number in [
            "010-1234-5678",
            "400-161-9996",
            "010-82951332-1",
            "+1 400-161-9995",
            "400+161+9995",
            "12355@qq.com",
            "",
        ] {
            assert!(!is_hotline_number(number), "{number}");
        }
    }
}
