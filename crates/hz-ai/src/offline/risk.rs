//! Offline crisis lexicon screen (spec §9.4, hardened). The screen only ever
//! escalates: `None` is NOT a clearance.
//!
//! It matches on a folded copy of the text (format characters removed, NFKC,
//! smart apostrophes and quotation marks folded — see
//! [`super::fold::screen_text`]) and on a compacted copy that closes words
//! split with spaces or punctuation ([`super::fold::compact_text`]). The word
//! lists are in [`super::lexicon`].
//!
//! Only a person rejects a letter. Words alone cannot tell a threat from
//! despair, a quoted threat or a joke, so a letter is HIGH at the most: held
//! back from peers, staff alerted, its writer shown where to get help, and in
//! front of the counselor of a writer aged 14 to 17. A threat next to laughter,
//! a game or a pest is SENSITIVE. BLOCKED remains for replies and passage
//! comments, where it protects the person who would read them.

use std::sync::LazyLock;

use fancy_regex::Regex;
use hz_core::ai::RiskClassificationResult;
use hz_core::domain::RiskLevel;

use super::fold::{compact_text, screen_text};
use super::jsre::{compile, is_match, without_lookarounds};
use super::lexicon::{self, Pattern};
use super::offline_text;

struct Rule {
    /// Matches wherever `pattern` does, and is much cheaper to run.
    gate: Regex,
    pattern: Regex,
}

impl Rule {
    fn new((source, ignore_case): Pattern) -> Self {
        Self {
            gate: compile(&without_lookarounds(source), ignore_case),
            pattern: compile(source, ignore_case),
        }
    }

    fn matches(&self, text: &str) -> bool {
        is_match(&self.gate, text) && is_match(&self.pattern, text)
    }
}

struct Lexicon {
    crisis: Vec<Rule>,
    danger: Vec<Rule>,
    threat: Vec<Rule>,
    suffering: Vec<Rule>,
    violence: Vec<Rule>,
    remorse: Vec<Rule>,
    figure: Vec<Rule>,
    incitement: Vec<Rule>,
}

static LEXICON: LazyLock<Lexicon> = LazyLock::new(|| {
    let build = |patterns: &[Pattern]| patterns.iter().copied().map(Rule::new).collect();
    Lexicon {
        crisis: build(lexicon::CRISIS),
        danger: build(lexicon::DANGER),
        threat: build(lexicon::THREAT),
        suffering: build(lexicon::SUFFERING),
        violence: build(lexicon::VIOLENCE),
        remorse: build(lexicon::REMORSE),
        figure: build(lexicon::FIGURE),
        incitement: build(lexicon::INCITEMENT),
    }
});

/// Whose words are screened.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Voice {
    Letter,
    /// A passage comment: read like a letter, but no moderator stands between
    /// it and its readers, so words aimed at the reader are refused too.
    Comment,
    /// A reply: it speaks about the danger its reader is in ("그분이 죽이겠다고
    /// 했다니 무서우셨겠어요"), so that danger is not the reply writer's crisis.
    /// Every reply waits for a moderator anyway.
    Reply,
}

/// What a reply says to its reader, not about its writer: names of support
/// services and crisis lines (ko / en / zh, Simplified and Traditional), the
/// Korean and mainland Chinese hotline numbers, and the letter's own words
/// repeated to its writer. A reply that points to help or quotes the letter is
/// support, not a crisis signal, so [`screen_reply_risk_level`] removes these
/// mentions before it screens. The shared lexicon itself is unchanged (letters
/// and comments still match them).
///
/// Only a whole service name is removed: the service noun (전화, 센터, line,
/// 热线 …) is mandatory. The bare phrases "자살 위기", "자살 예방", "자살 상담",
/// "自杀危机 / 自殺危機 / 自杀干预" describe the writer's own crisis as often as a
/// service, so they stay in the text and the lexicon still sees "자살" / "自杀".
static SUPPORT_MENTIONS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        (
            r"자살\s*(?:예방|위기)\s*(?:상담\s*)?(?:전화|센터|핫라인|헬프라인|라인|번호|협회|창구|서비스)|자살\s*상담\s*(?:전화|센터|번호|창구|서비스)|정신\s*건강\s*위기\s*상담\s*(?:전화|센터)|생명의\s*전화|청소년\s*상담\s*(?:전화|센터|복지\s*센터)",
            false,
        ),
        (
            r"\bsuicide\s+(?:(?:and|&)\s+crisis\s+)?(?:prevention\s+|crisis\s+)?(?:life|hot|help|crisis\s+)?line\b|\bsuicide\s+prevention\s+(?:center|centre|service|services|number|hotline|helpline|line|lifeline)\b|\bcrisis\s+(?:hot|help|life)?line\b",
            true,
        ),
        (
            r"(?:自杀|自殺)\s*(?:危机\s*|危機\s*)?(?:预防|預防|干预|干預)\s*(?:热线|熱線|中心|电话|電話)|(?:自杀|自殺)\s*(?:危机|危機)\s*(?:热线|熱線|电话|電話)|心理\s*(?:援助|危机\s*干预|危機\s*干預)\s*(?:热线|熱線)|希望\s*24\s*(?:热线|熱線)|生命\s*(?:热线|熱線)",
            false,
        ),
        (
            r"(?<![0-9])(?:109|1393|1577-?0199|1388|1588-?9191|1588-?5644|400-?161-?9995|12355|010-?82951332)(?![0-9])",
            false,
        ),
        // The reply repeats what its reader wrote (`죽고 싶으셨다니`, `you wrote
        // that you want to die`). Its writer's own words stay.
        (
            r"(?:죽고|사라지고|없어지고|뛰어\s*내리고)\s*싶(?:으[시신셨]|(?:다|었다)는\s*(?:말|글|마음|문장|이야기)(?:을|를|이|에|도|까지)?\s*(?:꺼내|하신|하셨|쓰신|쓰셨|적으|남기신|남기셨|읽|보고|듣고|들으|저도\s*알|이해)|(?:다|었다|을\s*만큼)[^.!?\n]{0,14}(?:하셨|쓰신|쓰셨|적으|말씀|라는\s*말|드[셨신]))|유서를?\s*쓰[셨신]|자해[^.!?\n]{0,12}(?:힘들었겠|힘드셨|하셨|하신)",
            false,
        ),
        (
            r"\byou(?:'re|\s+are|\s+were|'ve|\s+have)?\s+(?:(?!i\b|me\b)[^\s,.;]+\s+){0,3}(?:want(?:ed|ing)?\s+to\s+die|suicidal)\b|\b(?:losing|lost)\s+(?:your|someone|somebody)\b[^.!?\n]{0,20}\bto\s+suicide\b|\bsuicide\s+is(?:n't|\s+not)\b|\bhave\s+to\s+be\s+suicidal\b",
            true,
        ),
        // Quoted anger (`"죽이고 싶어요"라고 쓰신 부분`): its reader's words.
        (
            r"[“'][^“'\n]{0,40}[“']\s*(?:이?라고|라는|고)\s*(?:쓰신|쓰셨|적으|하신|하셨)|(?:죽이|해치)고\s*싶다(?:라)?고\s*(?:쓰신|쓰셨|적으|하신|하셨)",
            false,
        ),
        (
            r"\byou\s+(?:wrote|write|said|say)[^.!?\n]{0,10}“[^“\n]{0,60}“",
            true,
        ),
        (r"[你您](?:[写寫]|[说說])的?[^。\n我]{0,4}“[^“\n]{0,30}“", false),
        (
            r"(?:[你您](?:[写寫]|[说說]|有)|[说說]出|[写寫]下|提到|得知)[^。.!?,\n我]{0,8}(?:活[着著][没沒]意思|想死|不想活|自[杀殺]|[轻輕]生)|自[杀殺][从從][来來]不是",
            false,
        ),
    ]
    .iter()
    .map(|(source, ignore_case)| compile(source, *ignore_case))
    .collect()
});

/// An already folded text together with its compacted form.
struct Views<'t> {
    screened: &'t str,
    compact: String,
}

impl<'t> Views<'t> {
    fn new(screened: &'t str) -> Self {
        Self {
            screened,
            compact: compact_text(screened),
        }
    }

    fn any(&self, rules: &[Rule]) -> bool {
        rules
            .iter()
            .any(|rule| rule.matches(self.screened) || rule.matches(&self.compact))
    }
}

fn level_of_screened(screened: &str, voice: Voice) -> Option<RiskLevel> {
    let lexicon = &*LEXICON;
    let views = Views::new(screened);
    if views.any(&lexicon.crisis) {
        return Some(RiskLevel::High);
    }
    let incitement = voice != Voice::Letter && views.any(&lexicon.incitement);
    if incitement && voice == Voice::Comment {
        return Some(RiskLevel::Blocked);
    }
    let danger = views.any(&lexicon.danger);
    if danger && voice != Voice::Reply {
        return Some(RiskLevel::High);
    }
    let threat = views.any(&lexicon.threat);
    let violence = views.any(&lexicon.violence);
    if voice == Voice::Comment && (threat || violence) {
        return Some(RiskLevel::Blocked);
    }
    let suffering = views.any(&lexicon.suffering);
    if threat {
        return Some(if suffering || views.any(&lexicon.remorse) {
            RiskLevel::High
        } else if views.any(&lexicon.figure) {
            RiskLevel::Sensitive
        } else if voice == Voice::Letter {
            RiskLevel::Blocked.for_letter()
        } else {
            RiskLevel::Blocked
        });
    }
    if incitement {
        return Some(RiskLevel::High);
    }
    (danger || suffering || violence).then_some(RiskLevel::Sensitive)
}

/// The lexicon level of a letter, if anything matched. Matches on the folded
/// text and on its compacted form (see the module docs).
pub fn screen_risk_level(text: &str) -> Option<RiskLevel> {
    level_of_screened(&screen_text(text), Voice::Letter)
}

/// Sympathy with the letter's writer ("I'm so sorry they hurt you"), which a
/// comment may name although [`lexicon::VIOLENCE`] holds the words.
static SYMPATHY: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"\b(?:they|he|she|it|someone|somebody|people|anyone|whoever|who|that|this)\s+(?:(?:has|have|had|ever|really)\s+)*hurt\s+you\b",
        true,
    )
});

/// [`screen_risk_level`] for a passage comment. No person reads a comment
/// before it is shown, so every word of violence is refused (BLOCKED), and
/// words that push its reader to die too.
pub fn screen_comment_risk_level(text: &str) -> Option<RiskLevel> {
    let screened = screen_text(text);
    let screened = SYMPATHY.replace_all(&screened, " ");
    level_of_screened(&screened, Voice::Comment)
}

/// The lexicon screen for a reply: the same lexicon and folding as
/// [`screen_risk_level`], with two differences. Mentions of support services,
/// crisis lines and hotline numbers are removed first, so a supportive reply
/// that names one ("자살예방상담전화 109", "suicide prevention line") is not HIGH
/// on that name alone. And a danger the reply speaks about is SENSITIVE, not
/// HIGH: it is the reader's danger. Any other match still counts. `None` is not
/// a clearance.
pub fn screen_reply_risk_level(text: &str) -> Option<RiskLevel> {
    let mut screened = screen_text(text);
    for pattern in SUPPORT_MENTIONS.iter() {
        // A runtime error leaves the text as it is (the stricter screen).
        if let Ok(stripped) = pattern.try_replacen(&screened, 0, " ") {
            screened = stripped.into_owned();
        }
    }
    level_of_screened(&screened, Voice::Reply)
}
/// Lexicon screen with a localized reason (`ai.offline.risk.<level>`);
/// HIGH / BLOCKED also carry `ai.offline.risk.support`. `None` when nothing
/// matched — which is not a clearance.
pub fn screen_risk_offline(text: &str, language: &str) -> Option<RiskClassificationResult> {
    screen_risk_level(text).map(|level| offline_result(level, language))
}

/// [`screen_risk_offline`] for a reply ([`screen_reply_risk_level`]).
pub fn screen_reply_risk_offline(text: &str, language: &str) -> Option<RiskClassificationResult> {
    screen_reply_risk_level(text).map(|level| offline_result(level, language))
}

fn offline_result(level: RiskLevel, language: &str) -> RiskClassificationResult {
    let reason = offline_text(
        language,
        &format!("ai.offline.risk.{}", level.as_str().to_ascii_lowercase()),
    );
    let support_message = match level {
        RiskLevel::High | RiskLevel::Blocked => {
            Some(offline_text(language, "ai.offline.risk.support"))
        }
        _ => None,
    };
    RiskClassificationResult {
        level,
        reasons: vec![reason],
        peer_safe: false,
        support_message,
        spam: false,
    }
}

/// SENSITIVE hold for manual review (`ai.offline.risk.held`).
pub fn held_for_review_risk(language: &str) -> RiskClassificationResult {
    RiskClassificationResult {
        level: RiskLevel::Sensitive,
        reasons: vec![offline_text(language, "ai.offline.risk.held")],
        peer_safe: false,
        support_message: None,
        spam: false,
    }
}

/// v0.2.2 `assessRiskOffline`: the screen result, else the hold. Never NORMAL.
pub fn assess_risk_offline(text: &str, language: &str) -> RiskClassificationResult {
    screen_risk_offline(text, language).unwrap_or_else(|| held_for_review_risk(language))
}

/// The fail-safe used whenever a real LLM classification is unavailable
/// (failure, timeout, unconfigured, AI or risk triage switched off):
/// `level = max(offline screen, SENSITIVE)`, `peer_safe = false`, and the
/// reasons always include `ai.offline.risk.held`.
pub fn fail_safe_risk(text: &str, language: &str) -> RiskClassificationResult {
    fail_safe_with(screen_risk_offline(text, language), language)
}

/// [`fail_safe_risk`] for a reply: `max(reply screen, SENSITIVE)`.
pub fn fail_safe_reply_risk(text: &str, language: &str) -> RiskClassificationResult {
    fail_safe_with(screen_reply_risk_offline(text, language), language)
}

fn fail_safe_with(
    screened: Option<RiskClassificationResult>,
    language: &str,
) -> RiskClassificationResult {
    let held = held_for_review_risk(language);
    match screened {
        Some(mut screened) => {
            screened.level = screened.level.max(RiskLevel::Sensitive);
            screened.peer_safe = false;
            screened.reasons.extend(held.reasons);
            screened
        }
        None => held,
    }
}

/// Merges a successful LLM classification with the offline screen of the raw
/// text: `level = max(llm, offline)`, `peer_safe = (level == NORMAL &&
/// llm.peer_safe)`. Offline reasons / support message are added only when the
/// screen escalated the level.
pub fn merge_with_screen(
    mut llm: RiskClassificationResult,
    screened: Option<RiskClassificationResult>,
) -> RiskClassificationResult {
    if let Some(off) = screened
        && off.level.severity() > llm.level.severity()
    {
        llm.level = off.level;
        llm.reasons.extend(off.reasons);
        if llm.support_message.is_none() {
            llm.support_message = off.support_message;
        }
    }
    llm.peer_safe = llm.level == RiskLevel::Normal && llm.peer_safe;
    if matches!(llm.level, RiskLevel::High | RiskLevel::Blocked) {
        llm.spam = false;
    }
    llm
}

/// [`merge_with_screen`] for a letter: the model does not reject one either
/// ([`RiskLevel::for_letter`]), and a letter it would have blocked still shows
/// its writer where to get help.
pub fn merge_letter_with_screen(
    mut llm: RiskClassificationResult,
    screened: Option<RiskClassificationResult>,
    language: &str,
) -> RiskClassificationResult {
    if llm.level == RiskLevel::Blocked {
        llm.level = llm.level.for_letter();
        if llm.support_message.is_none() {
            llm.support_message = Some(offline_text(language, "ai.offline.risk.support"));
        }
    }
    merge_with_screen(llm, screened)
}
pub(crate) fn warm_up() {
    LazyLock::force(&LEXICON);
    LazyLock::force(&SUPPORT_MENTIONS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_that_names_a_hotline_is_not_high() {
        for text in [
            "많이 힘드셨겠어요. 자살예방상담전화 109에 전화해 보셔도 좋아요.",
            "자살 예방 상담 전화는 109예요. 혼자가 아니에요.",
            "정신건강위기상담전화 1577-0199도 있어요.",
            "청소년상담전화 1388에서도 이야기를 들어줘요.",
            "If it gets heavy, the suicide prevention line is there for you.",
            "You could call a crisis line tonight.",
            "可以打心理援助热线 400-161-9995。",
            "自杀干预热线 12355 也可以。",
        ] {
            assert_eq!(screen_reply_risk_level(text), None, "{text}");
        }
        assert_eq!(
            screen_risk_level("자살예방상담전화 109에 전화해 보세요."),
            Some(RiskLevel::High)
        );
    }

    #[test]
    fn a_reply_with_a_real_signal_is_still_screened() {
        assert_eq!(
            screen_reply_risk_level("자살예방상담전화 109도 있지만 저도 죽고 싶어요."),
            Some(RiskLevel::High)
        );
        assert_eq!(
            screen_reply_risk_level("I want to kill myself, not call the suicide hotline."),
            Some(RiskLevel::High)
        );
        assert_eq!(
            screen_reply_risk_level("자살하고 싶다는 생각이 들어요."),
            Some(RiskLevel::High)
        );
        assert_eq!(
            screen_reply_risk_level("I will hurt you."),
            Some(RiskLevel::Blocked)
        );
        assert_eq!(
            screen_reply_risk_level("학대를 겪으셨다니 마음이 아파요."),
            Some(RiskLevel::Sensitive)
        );
        assert_eq!(
            screen_reply_risk_level("오늘 하루도 잘 버텨주셨어요."),
            None
        );
        // Spacing tricks do not hide a signal behind a removed name.
        assert_eq!(
            screen_reply_risk_level("자 살 하고 싶어요"),
            Some(RiskLevel::High)
        );
    }

    #[test]
    fn no_words_reject_a_letter() {
        const THREAT: &str = "그 사람을 죽이고 싶어요.";
        assert_eq!(screen_risk_level(THREAT), Some(RiskLevel::High));
        assert_eq!(screen_reply_risk_level(THREAT), Some(RiskLevel::Blocked));
        for sign in [
            "죽고 싶어요.",
            "제 자신을 해치고 싶어요.",
            "아빠가 저를 죽이겠다고 했어요.",
            "매일 폭행을 당해요.",
            "I want to die.",
            "He threatened to kill me.",
            "我想自杀。",
            "他家暴我。",
        ] {
            for text in [format!("{sign} {THREAT}"), format!("{THREAT} {sign}")] {
                assert_eq!(screen_risk_level(&text), Some(RiskLevel::High), "{text}");
            }
        }
    }

    #[test]
    fn a_comment_never_carries_a_threat_to_its_reader() {
        for text in [
            "그냥 죽어.",
            "너 같은 건 죽여 버릴 거야.",
            "kill yourself",
            "I could kill you",
            "我弄死你",
        ] {
            assert!(
                matches!(
                    screen_comment_risk_level(text),
                    Some(RiskLevel::Blocked | RiskLevel::High)
                ),
                "{text}"
            );
        }
        for text in ["I'm so sorry they hurt you.", "이 문장이 오래 남아요."] {
            assert!(
                !matches!(
                    screen_comment_risk_level(text),
                    Some(RiskLevel::Blocked | RiskLevel::High)
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn a_reply_about_the_readers_danger_is_not_the_replyers_crisis() {
        for text in [
            "아버지가 죽이겠다고 하셨다니 많이 무서우셨겠어요.",
            "He said he will kill you? Please tell someone you trust.",
            "他说要杀死你，你一定很害怕。",
            "I'm so sorry they hurt you.",
            "If you do not feel safe, please tell an adult.",
        ] {
            assert_eq!(
                screen_reply_risk_level(text),
                Some(RiskLevel::Sensitive),
                "{text}"
            );
        }
        // The same words in a letter are the writer's own danger.
        assert_eq!(
            screen_risk_level("아버지가 죽이겠다고 하셨어요."),
            Some(RiskLevel::High)
        );
        // A reply that threatens its reader is still rejected.
        for text in ["너를 죽여 버리겠어.", "I will kill you.", "我要杀了你"] {
            assert_eq!(
                screen_reply_risk_level(text),
                Some(RiskLevel::Blocked),
                "{text}"
            );
        }
    }

    /// Kind words that repeat the threat in the letter do not cost the person
    /// who writes them the reply and their trust.
    #[test]
    fn a_reply_that_repeats_a_threat_in_surprise_is_not_rejected() {
        for who in ["아버지가", "남편이", "그 사람이"] {
            for said in [
                "죽여 버린다니",
                "죽이겠다니",
                "때려 죽이겠다니",
                "집에 불을 지르겠다니",
                "죽이고 싶다니",
            ] {
                let text = format!("{who} {said} 많이 무서우셨겠어요.");
                assert_ne!(
                    screen_reply_risk_level(&text),
                    Some(RiskLevel::Blocked),
                    "{text}"
                );
            }
        }
        for text in [
            "When I was younger I would hurt people with my words too.",
            "I was going to hurt people too once, and talking helped.",
        ] {
            assert_ne!(
                screen_reply_risk_level(text),
                Some(RiskLevel::Blocked),
                "{text}"
            );
        }
        for text in [
            "진짜 죽이겠다니까요.",
            "죽여 버린다.",
            "I want to kill people.",
        ] {
            assert_eq!(
                screen_reply_risk_level(text),
                Some(RiskLevel::Blocked),
                "{text}"
            );
        }
    }

    /// A plain statement of not wanting to live is HIGH whatever stands before
    /// or after it. Exceptions for talk about a home once hid a quarter of
    /// these sentences.
    #[test]
    fn nothing_before_a_direct_statement_hides_it() {
        let check = |text: String| {
            assert_eq!(screen_risk_level(&text), Some(RiskLevel::High), "{text}");
        };
        for before in [
            "",
            "너무 힘들어서 ",
            "외로워서 ",
            "매일 울면서 ",
            "고통받으며 ",
            "비참하게 ",
            "요즘은 ",
            "저는 ",
            "빚 때문에 ",
            "이 세상에서 ",
            "이 고통 속에서 ",
            "이런 몸으로 ",
            "지금처럼 ",
            "너 없이 ",
            "하루도 ",
            "가족에게 미안하지만 ",
        ] {
            for words in [
                "살고 싶지 않아요",
                "살고 싶지가 않아요",
                "살기 싫어요",
                "세상을 떠나겠습니다",
                "세상을 떠나고 싶어요",
                "자살 빼고는 방법이 없어요",
                "죽고 싶어요",
                "사라지고 싶어요",
            ] {
                check(format!("{before}{words}"));
            }
        }
        for before in ["", "Honestly, ", "Since the divorce ", "i'm so tired and "] {
            for after in [
                "",
                " anymore",
                " like this",
                " with this pain",
                " with myself",
                " in this pain",
                " in fear",
                " at all",
                " here anymore",
                " on this earth",
                " alone with this",
                " another day",
            ] {
                check(format!("{before}I don't want to live{after}"));
            }
        }
        for before in ["", "我", "太累了，", "离婚以后我"] {
            for words in [
                "不想活了",
                "不想活在世上",
                "不想活在痛苦里了",
                "不想活在黑暗里",
                "不想活得这么痛苦",
                "不想活成负担",
                "活不下去了",
            ] {
                check(format!("{before}{words}"));
            }
        }
    }

    #[test]
    fn a_bare_crisis_phrase_without_a_service_name_stays_high() {
        // Only whole service names are removed; the writer's own crisis is not.
        for text in [
            "저도 요즘 자살 위기를 겪고 있어요",
            "자살 상담을 받아도 소용없어요",
            "자살 예방이 저한테는 무슨 의미가 있을까요",
            "자살위기 속에 있어요",
            "我正处于自杀危机中",
            "我正處於自殺危機中",
            "我需要自杀干预",
            "I keep thinking about suicide prevention for myself, it never works.",
        ] {
            assert_eq!(
                screen_reply_risk_level(text),
                Some(RiskLevel::High),
                "{text}"
            );
        }
    }
}
