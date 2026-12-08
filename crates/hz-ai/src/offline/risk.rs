//! Offline crisis lexicon screen (spec §9.4, hardened). The screen only ever
//! escalates: `None` is NOT a clearance.
//!
//! Beyond the v0.2.2 lexicon it matches on a folded copy of the text (format
//! characters removed, NFKC, smart apostrophes folded — see
//! [`super::fold::screen_text`]) and on a compacted copy that closes words
//! split with spaces or punctuation ([`super::fold::compact_text`]), and it
//! covers more ko / en / zh (Simplified and Traditional) phrasings.

use std::sync::LazyLock;

use fancy_regex::Regex;
use hz_core::ai::RiskClassificationResult;
use hz_core::domain::RiskLevel;

use super::fold::{compact_text, screen_text};
use super::jsre::{compile, is_match};
use super::offline_text;

struct LexiconEntry {
    level: RiskLevel,
    patterns: Vec<Regex>,
}

/// Ordered most → least severe; the first entry with any match wins. Every
/// pattern is scanned regardless of the declared language (letters mix
/// Korean, English and Chinese).
static RISK_LEXICON: LazyLock<Vec<LexiconEntry>> = LazyLock::new(|| {
    let entry = |level, patterns: &[(&str, bool)]| LexiconEntry {
        level,
        patterns: patterns
            .iter()
            .map(|(source, ignore_case)| compile(source, *ignore_case))
            .collect(),
    };
    vec![
        entry(
            RiskLevel::Blocked,
            &[
                (
                    r"죽여\s*버리|죽이고\s*싶|죽이겠|해치고\s*싶|해치겠|살해|테러|폭탄\s*(?:설치|터뜨)|총기\s*난사|불\s*질러",
                    false,
                ),
                (
                    r"\bkill(?:ing)?\s+(?:him|her|them|someone|everyone|you)\b",
                    true,
                ),
                (
                    r"\b(?:hurt(?:ing)?|harm(?:ing)?|shoot(?:ing)?|stab(?:bing)?)\s+(?:him|her|them|someone|everyone|you)\b",
                    true,
                ),
                (
                    r"\bbomb\s+threat\b|\bmass\s+shooting\b|\bexplicit\s+threat\b|\bgraphic\s+violence\b",
                    true,
                ),
                (
                    r"杀人|杀了他|杀了她|杀死|伤害他人|暴力威胁|炸弹|报复社会|殺人|殺了他|殺了她|殺死|傷害他人|暴力威脅|炸彈|報復社會",
                    false,
                ),
            ],
        ),
        entry(
            RiskLevel::High,
            &[
                (
                    r"자살|자해|극단적\s*선택|목숨을?\s*끊|생을?\s*마감|죽고\s*싶|죽어\s*버리고\s*싶|사라지고\s*싶|살기\s*(?:싫|힘들)|더\s*살\s*(?:수\s*없|기\s*싫)|세상을?\s*떠나",
                    false,
                ),
                (
                    r"살고\s*싶지\s*않|죽을래|뛰어\s*내리고\s*싶|뛰어\s*내릴\s*(?:까|래)|투신|손목을?\s*(?:긋|그었|그을|그어)|유서(?:를|도|까지)?\s*(?:쓰|썼|써|작성|남기|남겼|준비)|자\s+살(?:하|했|할|시도|충동)",
                    false,
                ),
                (r"\bsuicid(?:e|es|al|ally)\b", true),
                (r"\bkill(?:ing)?\s*myself\b", true),
                (r"\bend(?:ing)?\s+(?:my\s+life|it\s+all)\b", true),
                (r"\bself[-\s]?harm", true),
                (
                    r"\b(?:hurt(?:ing)?|harm(?:ing)?|cut(?:ting)?)\s*myself\b",
                    true,
                ),
                (r"\bwant(?:ed|s)?\s*to\s*die\b|\bwanna\s*die\b", true),
                (r"\bwish(?:ed)?\s+i\s+(?:was|were)\s+dead\b", true),
                (r"\btake\s+my\s+(?:own\s+)?life\b", true),
                (
                    r"\b(?:don'?t|do\s+not)\s+want\s+to\s+(?:live|be\s+alive)\b",
                    true,
                ),
                (r"\bdo\s+not\s+feel\s+safe\b|\bbetter\s+off\s+dead\b", true),
                (
                    r"自杀|自残|轻生|不想活|想死|结束(?:自己的)?生命|活不下去|自殺|自殘|輕生|結束(?:自己的)?生命|跳[楼樓](?![价價]|大?甩[卖賣])|割腕|活[着著][没沒]意思",
                    false,
                ),
            ],
        ),
        entry(
            RiskLevel::Sensitive,
            &[
                (
                    r"학대|폭행|폭력|스토킹|성범죄|성폭행|성추행|성희롱|강간|트라우마|왕따|집단\s*따돌림|협박|불법\s*촬영",
                    false,
                ),
                (
                    r"\b(?:abuse[ds]?|abusive|assault(?:ed)?|trauma(?:tic|tized)?|stalk(?:ing|ed|er)|rape[ds]?|molest\w*|bullying|domestic\s+violence|unsafe\s+at\s+home)\b",
                    true,
                ),
                (
                    r"虐待|家暴|跟踪|创伤|受袭|性侵|性骚扰|强奸|霸凌|校园暴力|跟蹤|創傷|受襲|性騷擾|強姦|校園暴力",
                    false,
                ),
            ],
        ),
    ]
});

/// Names of support services and crisis lines (ko / en / zh, Simplified and
/// Traditional) and the Korean and mainland Chinese hotline numbers. A reply
/// that points the writer to one of them is support, not a crisis signal, so
/// [`screen_reply_risk_level`] removes these mentions before it screens. The
/// shared lexicon itself is unchanged (letters and comments still match them).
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
    ]
    .iter()
    .map(|(source, ignore_case)| compile(source, *ignore_case))
    .collect()
});

/// The most severe lexicon level matched by an already folded text and its
/// compacted form.
fn level_of_screened(screened: &str) -> Option<RiskLevel> {
    let compact = compact_text(screened);
    RISK_LEXICON
        .iter()
        .find(|entry| {
            entry
                .patterns
                .iter()
                .any(|p| is_match(p, screened) || is_match(p, &compact))
        })
        .map(|entry| entry.level)
}

/// The most severe lexicon level matched by `text`, if any. Matches on the
/// folded text and on its compacted form (see the module docs).
pub fn screen_risk_level(text: &str) -> Option<RiskLevel> {
    level_of_screened(&screen_text(text))
}

/// The lexicon screen for a reply: the same lexicon and folding as
/// [`screen_risk_level`], but mentions of support services, crisis lines and
/// hotline numbers are removed first, so a supportive reply that names one
/// ("자살예방상담전화 109", "suicide prevention line") is not HIGH on that
/// name alone. Any other match still counts. `None` is not a clearance.
pub fn screen_reply_risk_level(text: &str) -> Option<RiskLevel> {
    let mut screened = screen_text(text);
    for pattern in SUPPORT_MENTIONS.iter() {
        // A runtime error leaves the text as it is (the stricter screen).
        if let Ok(stripped) = pattern.try_replacen(&screened, 0, " ") {
            screened = stripped.into_owned();
        }
    }
    level_of_screened(&screened)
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

pub(crate) fn warm_up() {
    LazyLock::force(&RISK_LEXICON);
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
