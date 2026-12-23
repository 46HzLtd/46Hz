//! Translation of the v0.2.2 JavaScript regex sources (no `u` flag) into
//! `fancy-regex` syntax with byte-identical matching semantics (spec §13):
//! ASCII-only `\d` / `\w` / `\b`, the exact JS `\s` set, and `/i` expanded to
//! explicit ASCII case pairs (Rust's Unicode case folding would also match
//! e.g. the Kelvin sign).

use fancy_regex::{Captures, Regex};

use super::fold::FoldedView;

/// Members of the JavaScript `\s` class (without brackets).
pub const JS_WHITESPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// The same JS `\s` set as characters (`String.prototype.trim`, splitting).
pub const JS_WHITESPACE_CHARS: &[char] = &[
    '\t', '\n', '\u{0B}', '\u{0C}', '\r', ' ', '\u{A0}', '\u{1680}', '\u{2000}', '\u{2001}',
    '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}',
    '\u{200A}', '\u{2028}', '\u{2029}', '\u{202F}', '\u{205F}', '\u{3000}', '\u{FEFF}',
];

const WORD: &str = "A-Za-z0-9_";

/// Exact JS (non-unicode) `\b`.
const WORD_BOUNDARY: &str =
    "(?:(?<![A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?![A-Za-z0-9_]))";

/// Translates a JS regex source. Panics on constructs the lexicon does not use
/// (they are compile-time constants, so this surfaces in tests).
pub fn translate(source: &str, ignore_case: bool) -> String {
    let mut out = String::with_capacity(source.len() * 2);
    let mut chars = source.chars().peekable();
    let mut in_class = false;
    let mut prev: Option<char> = None;
    while let Some(c) = chars.next() {
        let before = prev.replace(c);
        match c {
            '\\' => {
                let escaped = chars.next().expect("dangling escape in lexicon pattern");
                prev = Some(escaped);
                match (escaped, in_class) {
                    ('d', false) => out.push_str("[0-9]"),
                    ('d', true) => out.push_str("0-9"),
                    ('w', false) => {
                        out.push('[');
                        out.push_str(WORD);
                        out.push(']');
                    }
                    ('w', true) => out.push_str(WORD),
                    ('s', false) => {
                        out.push('[');
                        out.push_str(JS_WHITESPACE);
                        out.push(']');
                    }
                    ('s', true) => out.push_str(JS_WHITESPACE),
                    ('b', false) => out.push_str(WORD_BOUNDARY),
                    ('D' | 'W' | 'S' | 'B' | 'u' | 'x' | 'p' | 'P', _) | ('b', true) => {
                        panic!("unsupported escape \\{escaped} in lexicon pattern")
                    }
                    (other, _) => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
            '[' if !in_class => {
                in_class = true;
                out.push('[');
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            c if ignore_case && c.is_ascii_alphabetic() && in_class => {
                // Single letters only: `[ds]` -> `[dDsS]` (ranges unsupported).
                assert!(
                    before != Some('-') && chars.peek() != Some(&'-'),
                    "letter ranges inside a class are not supported with ignore_case"
                );
                out.push(c.to_ascii_lowercase());
                out.push(c.to_ascii_uppercase());
            }
            c if ignore_case && c.is_ascii_alphabetic() => {
                out.push('[');
                out.push(c.to_ascii_lowercase());
                out.push(c.to_ascii_uppercase());
                out.push(']');
            }
            c => out.push(c),
        }
    }
    assert!(!in_class, "unterminated class in lexicon pattern");
    out
}

/// Compiles a translated JS pattern.
pub fn compile(source: &str, ignore_case: bool) -> Regex {
    let translated = translate(source, ignore_case);
    Regex::new(&translated)
        .unwrap_or_else(|e| panic!("lexicon pattern failed to compile ({e}): {translated}"))
}

/// The source without its lookarounds and `\b`. It matches every text the
/// source matches, and more. `fancy-regex` hands such a pattern to the
/// linear-time engine, so a test with it first spares the backtracking one on
/// nearly every text.
pub fn without_lookarounds(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut in_class = false;
    // Open groups inside a lookaround that is being skipped (0 = not skipping).
    let mut skipping = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let mut end = i + 1;
        let mut keep = true;
        match c {
            '\\' => {
                end = i + 2;
                keep = in_class || chars.get(i + 1) != Some(&'b');
            }
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '(' if !in_class => {
                let rest: String = chars[i + 1..].iter().take(3).collect();
                let look = ["?=", "?!", "?<=", "?<!"]
                    .iter()
                    .any(|prefix| rest.starts_with(prefix));
                if skipping > 0 || look {
                    skipping += 1;
                }
            }
            ')' if !in_class && skipping > 0 => {
                skipping -= 1;
                keep = false;
            }
            _ => {}
        }
        if keep && skipping == 0 {
            out.extend(&chars[i..end]);
        }
        i = end;
    }
    out
}

/// Writes an ASCII-case-insensitive literal in JS source syntax for a pattern
/// compiled without `ignore_case`: letters become `[xX]`, regex
/// metacharacters are escaped and a space stands for `\s+`.
pub fn ci(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len() * 4);
    for c in literal.chars() {
        if c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_lowercase());
            out.push(c.to_ascii_uppercase());
            out.push(']');
        } else if c == ' ' {
            out.push_str(r"\s+");
        } else if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// Maps capture positions of a [`FoldedView`] match back to the original text.
pub struct Origin<'t, 'v> {
    text: &'t str,
    view: &'v FoldedView,
}

impl<'t> Origin<'t, '_> {
    /// Original text of the folded byte range `start..end`.
    pub fn span(&self, start: usize, end: usize) -> &'t str {
        &self.text[self.view.original_offset(start)..self.view.original_offset(end)]
    }

    /// Original text of capture group `index` (`""` when it did not take part).
    pub fn group(&self, caps: &Captures<'_>, index: usize) -> &'t str {
        caps.get(index)
            .map_or("", |m| self.span(m.start(), m.end()))
    }
}

/// JS `String.prototype.replace` with a global regex and a callback
/// (leftmost-first, non-overlapping; the callback returns `None` to keep the
/// match unchanged; a matcher runtime error stops further replacement), run
/// on the folded view of `text` (see [`FoldedView`]). Everything outside the
/// replaced spans is copied from the original. The callback sees the folded
/// captures plus an [`Origin`] to read original group text.
pub fn replace_all_folded(
    re: &Regex,
    text: &str,
    mut replacement: impl FnMut(&Captures<'_>, &Origin<'_, '_>) -> Option<String>,
) -> String {
    let view = FoldedView::new(text);
    let origin = Origin { text, view: &view };
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in re.captures_iter(&view.text) {
        let Ok(caps) = caps else { break };
        let Some(whole) = caps.get(0) else { continue };
        let Some(rep) = replacement(&caps, &origin) else {
            continue; // unchanged: copied with the next segment
        };
        let start = view.original_offset(whole.start());
        out.push_str(&text[last..start]);
        out.push_str(&rep);
        last = view.original_offset(whole.end());
    }
    out.push_str(&text[last..]);
    out
}

/// Non-global `RegExp.prototype.test`. A runtime error counts as no match.
pub fn is_match(re: &Regex, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_classes_and_case_pairs() {
        assert_eq!(translate(r"\d{2}", false), "[0-9]{2}");
        assert_eq!(
            translate(r"[\d\s-]", false),
            format!("[0-9{JS_WHITESPACE}-]")
        );
        assert_eq!(translate(r"(?<![\w+])", false), "(?<![A-Za-z0-9_+])");
        assert_eq!(translate("ab", true), "[aA][bB]");
        assert_eq!(translate(r"no\.?", true), r"[nN][oO]\.?");
        assert_eq!(translate("e[ds]?", true), "[eE][dDsS]?");
    }

    #[test]
    fn lookarounds_are_dropped_and_nothing_else() {
        for (source, relaxed) in [
            (r"(?<!a )(?<![b(])c(?:d|e)(?!f(?:g|h)\))i", r"c(?:d|e)i"),
            (r"\bkill(?:ing)?\s+him\b(?=!)", r"kill(?:ing)?\s+him"),
            (
                r"(?:(?!x\s)[^.!?\n])*[(?!]\(y\)",
                r"(?:[^.!?\n])*[(?!]\(y\)",
            ),
            (r"(?:^|[\s.])z", r"(?:^|[\s.])z"),
        ] {
            assert_eq!(without_lookarounds(source), relaxed);
        }
    }

    #[test]
    fn every_offline_pattern_compiles() {
        crate::offline::warm_up();
    }

    #[test]
    fn semantics_match_javascript() {
        // Rust's Unicode \d would match fullwidth / Arabic-Indic digits.
        assert!(!is_match(&compile(r"\d", false), "٣"));
        assert!(!is_match(&compile(r"\d", false), "３"));
        // Hangul is not a JS word character: \b sits between 살 and k.
        assert!(is_match(&compile(r"\bkill\b", true), "자살kill"));
        assert!(is_match(&compile(r"\bkill\b", true), "KILL!"));
        assert!(!is_match(&compile(r"\bkill\b", true), "skill"));
        // Kelvin sign must not case-fold to k.
        assert!(!is_match(&compile("kill", true), "\u{212A}ill"));
        // JS \s includes U+FEFF but not U+0085.
        assert!(is_match(&compile(r"a\sb", false), "a\u{FEFF}b"));
        assert!(!is_match(&compile(r"a\sb", false), "a\u{0085}b"));
    }

    #[test]
    fn ci_literals_and_folded_replacement() {
        let re = compile(&format!("{}:", ci("line id")), false);
        assert!(is_match(&re, "LINE  ID:"));
        assert!(is_match(&re, "line id:"));
        assert!(!is_match(&re, "lineid:"));
        assert!(is_match(&compile(&ci("t.me/"), false), "T.ME/"));
        assert!(!is_match(&compile(&ci("t.me/"), false), "tame/"));
        let digits = compile(r"\d{3}-\d{4}", false);
        let out = replace_all_folded(&digits, "전화 ０１０—１２３４ 끝", |_, _| {
            Some("X".into())
        });
        assert_eq!(out, "전화 X 끝");
        let lead = compile(r"(call) (\d+)", false);
        let out = replace_all_folded(&lead, "ｃａｌｌ ４２ now", |caps, orig| {
            Some(format!("{}#", orig.group(caps, 1)))
        });
        assert_eq!(out, "ｃａｌｌ# now");
    }

    #[test]
    fn replace_keeps_unchanged_matches_and_resumes_after_them() {
        let re = compile(r"(a)(b)?", false);
        let out = replace_all_folded(&re, "a ab a", |c, _| c.get(2).map(|_| "X".to_owned()));
        assert_eq!(out, "a X a");
    }
}
