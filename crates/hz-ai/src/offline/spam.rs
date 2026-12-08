//! Deterministic offline spam heuristics (Stage 1).
//!
//! Runs before AI calls and DB writes on letter previews, ONLY when the
//! offline crisis screen (`screen_risk_level`) did not classify the text as
//! `HIGH` or `BLOCKED` (crisis safety always overrides spam detection).
//!
//! Tuned strictly for precision so genuine emotional letters — including
//! crying (`ㅠㅠㅠㅠㅠ`), ellipses (`...`), family crisis stories mentioning
//! gambling/debt without links, or public support URLs — are never blocked.

use std::collections::HashSet;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::fold::screen_text;
use super::jsre::{compile, is_match};

/// Stable machine-readable reason codes echoed in `SPAM_DETECTED` `fields`
/// (`field: "rawText"`) so clients can explain *why* a letter was paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineSpamReason {
    /// Excessive identical-character flooding or meaningless repeated pattern.
    Repetitive,
    /// Unsolicited invite links, multiple external URLs, or promotional link.
    PromotionalLinks,
}

impl OfflineSpamReason {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Repetitive => "spam_repetitive",
            Self::PromotionalLinks => "spam_links",
        }
    }
}

/// Public support, crisis, and service domains that never count as spam links.
const SUPPORT_DOMAINS: &[&str] = &[
    "1388.go.kr",
    "kfsp.or.kr",
    "lifeline.or.kr",
    "mohw.go.kr",
    "ncmh.go.kr",
    "mentalhealth.or.kr",
    "988lifeline.org",
    "findahelpline.com",
    "befrienders.org",
    "who.int",
    "46hz.kr",
    "46hz.co.kr",
];

/// Messaging-invite and link-shortener hosts commonly used for unsolicited
/// recruitment or phishing.
const INVITE_PREFIXES: &[&str] = &[
    "open.kakao.com/",
    "t.me/",
    "telegram.me/",
    "discord.gg/",
    "discord.com/invite/",
    "bit.ly/",
    "tinyurl.com/",
    "han.gl/",
    "vo.la/",
    "me2.do/",
    "linktr.ee/",
];

static URL_OR_DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r#"(?<![@\w.])(?:https?://[^\s<>()\[\]"']+|www\.[a-z0-9-]+(?:\.[a-z0-9-]+)+(?:/[^\s<>()\[\]"']*)?|(?:open\.kakao\.com|t\.me|telegram\.me|discord\.gg|discord\.com/invite|bit\.ly|tinyurl\.com|han\.gl|vo\.la|me2\.do|linktr\.ee)/[^\s<>()\[\]"']+|[a-z0-9][a-z0-9-]{1,62}\.(?:com|net|org|io|me|gg|xyz|shop|store|site|cc|tv|co\.kr|kr|info)(?:/[^\s<>()\[\]"']*)?)"#,
        false,
    )
});

/// Commercial / solicitation keywords that ONLY escalate when paired with at
/// least one non-support URL or domain (so genuine stories about family debt
/// or gambling are never flagged).
static PROMO_KEYWORDS: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"무료\s*상담|리딩방|급등주|수익\s*보장|카지노|토토|바카라|대출\s*문의|텔레그램|오픈\s*채팅|쿠폰\s*코드|할인\s*코드|바로\s*가기|클릭\s*하세요|구독\s*좋아요|홍보|광고\s*문의|단톡방|재택\s*알바|고수익|가입\s*코드|첫충|\bfree\s+crypto\b|\bguaranteed\s+profit\b|\bbuy\s+now\b|\bpromo\s+code\b|\bclick\s+here\b|\bjoin\s+my\s+(?:telegram|discord|channel)\b|\bcasino\b|\bgambling\b|\bloan\s+offer\b|\bdm\s+for\s+price\b|免费领|稳赚|加微信|电报群|博彩|贷款|高薪兼职|优惠码|点击链接",
        false,
    )
});

fn strip_scheme(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let no_scheme = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    no_scheme
        .trim_start_matches("www.")
        .trim_end_matches(['.', ',', ')', ']', ';', ':', '!', '?'])
        .to_owned()
}

fn extract_host(stripped: &str) -> &str {
    let host_port = stripped.split(['/', '?', '#']).next().unwrap_or(stripped);
    host_port.split(':').next().unwrap_or(host_port)
}

fn is_support_domain(host: &str) -> bool {
    SUPPORT_DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn is_invite_link(stripped: &str) -> bool {
    INVITE_PREFIXES
        .iter()
        .any(|prefix| stripped.starts_with(prefix))
}

fn has_promotional_links(folded: &str) -> bool {
    let mut non_support_count = 0usize;
    let mut has_invite = false;
    for found in URL_OR_DOMAIN.find_iter(folded) {
        let Ok(m) = found else {
            continue;
        };
        // Skip email domains (`user@example.com`) defensively.
        if m.start() > 0 && folded.as_bytes()[m.start() - 1] == b'@' {
            continue;
        }
        let stripped = strip_scheme(m.as_str());
        let host = extract_host(&stripped);
        if host.is_empty() || is_support_domain(host) {
            continue;
        }
        non_support_count += 1;
        if is_invite_link(&stripped) {
            has_invite = true;
        }
    }
    if has_invite || non_support_count >= 2 {
        return true;
    }
    non_support_count >= 1 && is_match(&PROMO_KEYWORDS, folded)
}

/// Detects excessive character floods, ultra-low-entropy keyboard mashing, or
/// a short phrase repeated consecutively across most of the message.
fn is_repetitive_flood(folded: &str) -> bool {
    let chars: Vec<char> = folded.chars().filter(|c| !c.is_whitespace()).collect();
    let len = chars.len();
    if len < 30 {
        return false;
    }

    // 1. Single identical character run >= 25 (genuine `ㅠㅠㅠㅠㅠ` or `.....` is far shorter).
    let mut run = 1usize;
    let mut max_run = 1usize;
    for pair in chars.windows(2) {
        if pair[0] == pair[1] {
            run += 1;
            if run > max_run {
                max_run = run;
            }
        } else {
            run = 1;
        }
    }
    if max_run >= 25 {
        return true;
    }

    // 2. Ultra-low character diversity over 30+ non-whitespace chars (e.g. `ㅋㅋㅎㅎㅋㅋㅎㅎ...`).
    let unique: HashSet<char> = chars.iter().copied().collect();
    if unique.len() <= 3 {
        return true;
    }

    // 3. Consecutive short-pattern repetition covering >= 65% of >= 36 non-ws chars
    //    (e.g. `asdfasdf...`, `광고문의 광고문의 ...`).
    if len >= 36 {
        let max_period = 18.min(len / 5);
        for period in 2..=max_period {
            let mut i = 0usize;
            while i + period * 5 <= len {
                let mut repeats = 1usize;
                while i + (repeats + 1) * period <= len
                    && chars[i..i + period]
                        == chars[i + repeats * period..i + (repeats + 1) * period]
                {
                    repeats += 1;
                }
                if repeats >= 5 && repeats * period * 100 >= len * 65 {
                    return true;
                }
                i += if repeats > 1 { repeats * period } else { 1 };
            }
        }
    }

    false
}

/// Offline spam heuristic screen. Returns `Some(reason)` only on clear spam
/// signals; returns `None` for normal emotional text.
pub fn screen_spam_offline(text: &str) -> Option<OfflineSpamReason> {
    let folded = screen_text(text).to_ascii_lowercase();
    if has_promotional_links(&folded) {
        return Some(OfflineSpamReason::PromotionalLinks);
    }
    if is_repetitive_flood(&folded) {
        return Some(OfflineSpamReason::Repetitive);
    }
    None
}

pub(crate) fn warm_up() {
    LazyLock::force(&URL_OR_DOMAIN);
    LazyLock::force(&PROMO_KEYWORDS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genuine_emotional_letters_are_never_flagged() {
        for text in [
            "오늘 회사에서 너무 지치고 힘들어서 누가 내 이야기 좀 들어줬으면 좋겠어요 ㅠㅠㅠㅠㅠ 하루 종일 마음이 무거워요...",
            "아빠가 카지노 도박과 대출 때문에 집안이 너무 힘들어졌어요. 누구한테도 말 못하고 혼자 앓고 있어요.",
            "힘들어요 힘들어요 너무 힘들어요... 그래도 오늘 하루 잘 버텨보려고 해요. 누군가 괜찮다고 말해줬으면 좋겠어요.",
            "I have been feeling lonely at work lately and I do not know who to talk to about it. Write to me@example.com please.",
            "오늘 마음이 무거워서 https://1388.go.kr 하고 https://kfsp.or.kr 를 찾아봤어요. 조금 용기가 필요해요.",
            "오늘 읽은 글 https://example.com 덕분에 조금 위로가 되었어요. 저도 누군가에게 기대고 싶은 밤이에요.",
            "最近工作压力很大，每天晚上都睡不好觉……希望能找个安静的地方说说话。",
            &"😀".repeat(20),
        ] {
            assert_eq!(screen_spam_offline(text), None, "false positive: {text}");
        }
    }

    #[test]
    fn repetitive_floods_and_keyboard_mashing_are_caught() {
        for text in [
            &"ㅋ".repeat(40),
            &"a".repeat(45),
            &"ㅋㅎ".repeat(20),
            &"asdf".repeat(12),
            &"광고문의 ".repeat(10),
            &"도배테스트 ".repeat(9),
        ] {
            assert_eq!(
                screen_spam_offline(text),
                Some(OfflineSpamReason::Repetitive),
                "missed repetitive spam: {text}"
            );
        }
    }

    #[test]
    fn promotional_and_invite_links_are_caught() {
        for text in [
            "오늘 외로우신 분 여기로 들어오세요 open.kakao.com/o/gAbCdEfG 무료로 대화해요",
            "지금 바로 참여하세요 t.me/fast_profit_room 오늘만 특별 안내드립니다",
            "여기랑 저기 둘 다 보세요 https://spam-a.example.com 그리고 https://spam-b.example.net 지금 확인!",
            "무료 주식 리딩방 수익 보장 지금 바로 확인하세요 https://stock-vip.xyz",
            "Guaranteed profit with free crypto signals at https://coin-pump.io join today!",
            "高薪兼职每天稳赚请点击链接 https://promo-job.site 马上加入",
            "ｈｔｔｐｓ：／／ｓｐａｍ１．ｃｏｍ 그리고 ｈｔｔｐｓ：／／ｓｐａｍ２．ｎｅｔ 지금 방문하세요",
        ] {
            assert_eq!(
                screen_spam_offline(text),
                Some(OfflineSpamReason::PromotionalLinks),
                "missed promotional link spam: {text}"
            );
        }
    }
}
