//! Small text helpers shared by storage read models and the API.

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
    fn tags_and_lengths() {
        assert_eq!(
            clean_tags(vec![" lonely ".into(), "".into(), "  ".into()]),
            vec!["lonely"]
        );
        assert_eq!(js_len("😀a"), 3);
        assert_eq!(js_len("편지"), 2);
    }
}
