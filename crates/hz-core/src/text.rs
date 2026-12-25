//! Small text helpers shared by storage read models and the API.

use std::borrow::Cow;

/// Line ends as `\n`. A Windows text box ends its lines with `\r` alone:
/// browsers and Android do not break a line there, and the offline safety
/// patterns read `\n` as the end of a line.
pub fn unix_lines(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// v0.2.2 `excerpt`: texts up to `max` UTF-16 code units are returned as-is;
/// longer ones are cut at `max` code units (never splitting a character),
/// trimmed, and suffixed with `...`.
pub fn excerpt(text: &str, max: usize) -> String {
    if text.encode_utf16().count() <= max {
        return text.to_owned();
    }
    let mut units = 0;
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        let next = units + ch.len_utf16();
        if next > max {
            break;
        }
        units = next;
        end = idx + ch.len_utf8();
    }
    format!("{}...", text[..end].trim())
}

/// Drops blank tags and trims the rest (Postgres arrays may hold NULLs).
pub fn clean_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    tags.into_iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Character count as JavaScript `String.length` (UTF-16 units) — the unit the
/// original validators used for min/max lengths.
pub fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Strips `[...]` PII masking placeholders (up to 32 chars inside brackets) so
/// localized placeholders like `[이름]` or `[姓名]` do not skew script detection.
fn strip_redaction_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find(']') {
            let inside = &after_open[..close];
            if !inside.is_empty() && inside.chars().count() <= 32 && !inside.contains('\n') {
                rest = &after_open[close + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

fn is_hangul(ch: char) -> bool {
    matches!(
        ch,
        '\u{AC00}'..='\u{D7A3}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{D7B0}'..='\u{D7FF}'
    )
}

fn is_han(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}'
    )
}

fn is_kana(ch: char) -> bool {
    matches!(ch, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}')
}

fn is_latin_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(
            ch,
            '\u{00C0}'..='\u{00D6}'
                | '\u{00D8}'..='\u{00F6}'
                | '\u{00F8}'..='\u{024F}'
                | '\u{1E00}'..='\u{1EFF}'
        )
}

/// Deterministic script-based locale detector for masked letters and replies.
/// Returns `Some("ko_KR")`, `Some("zh_CN")`, or `Some("en_US")` when the text
/// clearly uses that script, or `None` for other scripts (e.g. Japanese,
/// Cyrillic, Arabic) or text without letters.
pub fn detect_text_locale(text: &str) -> Option<&'static str> {
    let cleaned = strip_redaction_tokens(text);
    let mut hangul = 0usize;
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut latin = 0usize;
    let mut other_alpha = 0usize;

    for ch in cleaned.chars() {
        if is_hangul(ch) {
            hangul += 1;
        } else if is_kana(ch) {
            kana += 1;
        } else if is_han(ch) {
            han += 1;
        } else if is_latin_letter(ch) {
            latin += 1;
        } else if ch.is_alphabetic() {
            other_alpha += 1;
        }
    }

    let total = hangul + han + kana + latin + other_alpha;
    if total == 0 {
        return None;
    }
    if hangul > 0
        && ((hangul * 5 >= total && hangul >= 4)
            || (hangul >= han && hangul >= latin && kana == 0 && other_alpha == 0))
    {
        return Some("ko_KR");
    }
    if kana > 0 || other_alpha > 0 {
        return None;
    }
    if han > 0 && han * 5 >= total {
        return Some("zh_CN");
    }
    if latin > 0 && hangul == 0 && han == 0 {
        return Some("en_US");
    }
    None
}

/// Whether `text` should be translated into `target_locale`.
/// Returns `false` when `target_locale` is unsupported, `text` contains no
/// alphabetic/ideographic characters, or the detected script already matches
/// `target_locale`.
pub fn needs_translation(text: &str, target_locale: &str) -> bool {
    if !crate::domain::is_supported_locale(target_locale) {
        return false;
    }
    let cleaned = strip_redaction_tokens(text);
    let has_letters = cleaned.chars().any(|c| {
        is_hangul(c) || is_han(c) || is_kana(c) || is_latin_letter(c) || c.is_alphabetic()
    });
    if !has_letters {
        return false;
    }
    match detect_text_locale(text) {
        Some(detected) => detected != target_locale,
        None => true,
    }
}

/// Best supported locale to translate replies into for a letter's author:
/// prefers the script actually used in the letter body, falling back to the
/// letter's stored UI locale (or `ko_KR`).
pub fn effective_letter_locale(letter_text: &str, declared_locale: &str) -> String {
    if let Some(detected) = detect_text_locale(letter_text) {
        return detected.to_owned();
    }
    if crate::domain::is_supported_locale(declared_locale) {
        return declared_locale.to_owned();
    }
    "ko_KR".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_matches_js_semantics() {
        assert_eq!(excerpt("short", 160), "short");
        let long = "가".repeat(200);
        let e = excerpt(&long, 160);
        assert_eq!(e.chars().count(), 163);
        assert!(e.ends_with("..."));
        assert_eq!(excerpt("abc def ghi", 4), "abc...");
        // astral characters count as two UTF-16 units and are never split
        assert_eq!(excerpt("😀😀😀", 3), "😀...");
    }

    #[test]
    fn line_ends_become_one_kind() {
        assert_eq!(unix_lines("a\rb\r\nc\n\r\rd"), "a\nb\nc\n\n\nd");
        assert!(matches!(unix_lines("a\nb"), Cow::Borrowed("a\nb")));
    }

    #[test]
    fn tags_and_lengths() {
        assert_eq!(
            clean_tags(vec![" lonely ".into(), "".into(), "  ".into()]),
            vec!["lonely"]
        );
        assert_eq!(js_len("😀a"), 3);
        assert_eq!(js_len("편지"), 2);
    }

    #[test]
    fn detects_text_locales_and_ignores_redaction_placeholders() {
        assert_eq!(
            detect_text_locale("오늘 하루가 정말 길고 지쳐서 누군가에게 기대고 싶었어요."),
            Some("ko_KR")
        );
        assert_eq!(
            detect_text_locale("React와 TypeScript로 AWS 배포하다가 너무 지쳤어요."),
            Some("ko_KR")
        );
        assert_eq!(
            detect_text_locale(
                "I talked to [이름] today and felt completely overwhelmed at [학교]."
            ),
            Some("en_US")
        );
        assert_eq!(
            detect_text_locale("今天在[学校]觉得非常孤单，很想找个人聊聊。"),
            Some("zh_CN")
        );
        // Japanese contains kana -> None so it still translates to ko_KR.
        assert_eq!(
            detect_text_locale("今日はとても疲れてしまって、誰かに話を聞いてほしいです。"),
            None
        );
        assert_eq!(detect_text_locale("12345 ... 😊"), None);

        assert!(!needs_translation("오늘 많이 힘들었어요.", "ko_KR"));
        assert!(needs_translation("오늘 많이 힘들었어요.", "en_US"));
        assert!(needs_translation(
            "I feel so lonely tonight after talking to [이름].",
            "ko_KR"
        ));
        assert!(!needs_translation(
            "I feel so lonely tonight after talking to [이름].",
            "en_US"
        ));
        assert!(needs_translation(
            "今天心情很低落，不知道该怎么办。",
            "ko_KR"
        ));
        assert!(needs_translation("今日は本当に辛かったです。", "ko_KR"));
        assert!(!needs_translation("12345 !!!", "ko_KR"));
        assert!(!needs_translation("Hello world", "debug"));

        assert_eq!(
            effective_letter_locale("I feel tired tonight.", "ko_KR"),
            "en_US"
        );
        assert_eq!(
            effective_letter_locale("오늘 너무 힘들었어요.", "en_US"),
            "ko_KR"
        );
        assert_eq!(
            effective_letter_locale("今日は辛かったです。", "en_US"),
            "en_US"
        );
    }
}
