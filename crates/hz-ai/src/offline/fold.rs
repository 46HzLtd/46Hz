//! Matching-only text folding for the offline net.
//!
//! The v0.2.2 lexicon and PII rules only see ASCII digits, `'`, `-` and
//! adjacent letters, so input written with an IME in full-width mode, smart
//! punctuation, Unicode dashes or invisible format characters slipped past
//! every rule. Both the risk screen and the PII redaction therefore match on a
//! folded copy of the text. The PII redaction maps every match back to the
//! original text, so everything outside a redacted span is emitted unchanged.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::decompose_compatible;

/// Unicode `Default_Ignorable_Code_Point` (DerivedCoreProperties): soft hyphen,
/// zero-width space / joiners, word joiner, bidi controls, BOM, variation
/// selectors, Hangul fillers, tags. They render as nothing, so they are
/// removed before matching.
pub(crate) fn is_default_ignorable(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFF8
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
    )
}

/// Apostrophe look-alikes (smart quotes, modifier letter, full-width,
/// backtick, acute accent, prime) → `'`.
fn is_apostrophe_like(c: char) -> bool {
    matches!(
        c,
        '\u{2018}'
            | '\u{2019}'
            | '\u{201B}'
            | '\u{02BC}'
            | '\u{FF07}'
            | '`'
            | '\u{00B4}'
            | '\u{2032}'
    )
}

/// Hyphen / dash / minus look-alikes → `-`.
fn is_dash_like(c: char) -> bool {
    matches!(
        c,
        '\u{2010}'..='\u{2015}' | '\u{2043}' | '\u{2212}' | '\u{FE58}' | '\u{FE63}' | '\u{FF0D}'
    )
}

/// Double quotation marks of every kind → `“`, the one the word lists name.
fn is_quote_like(c: char) -> bool {
    matches!(
        c,
        '"' | '\u{201C}'..='\u{201F}'
            | '\u{00AB}'
            | '\u{00BB}'
            | '\u{300C}'..='\u{300F}'
            | '\u{301D}'..='\u{301F}'
    )
}

/// Text used by the crisis lexicon screen: format characters removed, NFKC
/// (full-width letters, compatibility forms), apostrophes, double quotation
/// marks and dashes folded.
pub(crate) fn screen_text(text: &str) -> String {
    let stripped: String = text.chars().filter(|c| !is_default_ignorable(*c)).collect();
    stripped
        .nfkc()
        .filter(|c| !is_default_ignorable(*c))
        .map(|c| {
            if is_apostrophe_like(c) {
                '\''
            } else if is_quote_like(c) {
                '\u{201C}'
            } else if is_dash_like(c) {
                '-'
            } else {
                c
            }
        })
        .collect()
}

fn is_han(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3134F}'
    )
}

/// Separators a writer can put inside a word to split it.
fn is_gap(c: char) -> bool {
    c.is_whitespace()
        || c.is_ascii_punctuation()
        || matches!(
            c,
            '\u{00B7}'
                | '\u{2010}'..='\u{2027}'
                | '\u{2030}'..='\u{205E}'
                | '\u{3001}'..='\u{3003}'
                | '\u{3008}'..='\u{3011}'
                | '\u{3014}'..='\u{301F}'
                | '\u{30FB}'
                | '\u{FF65}'
        )
}

/// A sign that ends a clause, unlike one put inside a word (`自-杀`). The full
/// stop of full-width input folds to `.`, which writers also use as a splitter.
fn ends_clause(c: char) -> bool {
    matches!(
        c,
        ',' | '!' | '?' | ';' | ':' | '。' | '、' | '…' | '\n' | '\r' | '\u{2028}' | '\u{2029}'
    )
}

/// The mark that keeps two sentences apart in the compacted view.
fn sentence_end(c: char) -> Option<char> {
    match c {
        '.' | '!' | '?' | '\n' => Some(c),
        '。' => Some('.'),
        '\r' | '\u{2028}' | '\u{2029}' => Some('\n'),
        _ => None,
    }
}

/// A second view of [`screen_text`] that closes the gaps writers use to split
/// a word: a gap between two Han characters (Chinese is written without
/// spaces) and a gap between two single-character tokens (`죽 고 싶 어 요`,
/// `자.살`, `s u i c i d e`) are removed; every other gap becomes one space,
/// after the mark of a sentence that ended there, so that a pattern bound to
/// one sentence stays in it. Gaps next to longer tokens are kept, so
/// `피자 살게` does not become `자살`. Between Han characters the end of a clause
/// closes only next to a single character: `我还年轻，生活…` must not read as
/// `轻生`.
pub(crate) fn compact_text(screened: &str) -> String {
    struct Gap {
        clause: bool,
        sentence: Option<char>,
    }
    const NONE: Gap = Gap {
        clause: false,
        sentence: None,
    };
    // Each token with the gap before it.
    let mut tokens: Vec<(&str, Gap)> = Vec::new();
    let mut start: Option<usize> = None;
    let mut gap = NONE;
    for (idx, c) in screened.char_indices() {
        if is_gap(c) {
            if let Some(s) = start.take() {
                tokens.push((&screened[s..idx], std::mem::replace(&mut gap, NONE)));
            }
            gap.clause |= ends_clause(c);
            gap.sentence = sentence_end(c).or(gap.sentence);
        } else if start.is_none() {
            start = Some(idx);
        }
    }
    if let Some(s) = start {
        tokens.push((&screened[s..], std::mem::replace(&mut gap, NONE)));
    }
    let mut out = String::with_capacity(screened.len());
    let mut prev: Option<&str> = None;
    for (token, before) in tokens {
        if let Some(p) = prev {
            let single = |t: &str| t.chars().nth(1).is_none();
            let han =
                p.chars().last().is_some_and(is_han) && token.chars().next().is_some_and(is_han);
            let han_join = han && (!before.clause || single(p) || single(token));
            if !(han_join || (single(p) && single(token))) {
                out.extend(before.sentence);
                out.push(' ');
            }
        }
        out.push_str(token);
        prev = Some(token);
    }
    // The end of the text: `죽이겠어요?` asks in this view too.
    out.extend(gap.sentence);
    out
}
/// Appends the folded form of one character for the PII view (nothing for a
/// format character).
fn fold_pii_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(if c == '`' { '\'' } else { c });
        return;
    }
    if is_default_ignorable(c) {
        return;
    }
    if is_apostrophe_like(c) {
        out.push('\'');
        return;
    }
    if is_dash_like(c) {
        out.push('-');
        return;
    }
    // Compatibility forms that are plain ASCII (full-width digits / letters /
    // `@`, circled digits, ligatures, NBSP ...) fold to that ASCII.
    let mut decomposed = String::new();
    let mut ascii = true;
    decompose_compatible(c, |d| {
        ascii &= d.is_ascii();
        decomposed.push(d);
    });
    if ascii && !decomposed.is_empty() {
        out.push_str(&decomposed);
    } else {
        out.push(c);
    }
}

/// A folded copy of a text plus the map from folded byte offsets back to the
/// original text.
pub(crate) struct FoldedView {
    pub(crate) text: String,
    /// `origin[i]` = original byte offset of the character that produced
    /// folded byte `i` (meaningful at char boundaries and at `text.len()`).
    /// `None` = identity (nothing was folded).
    origin: Option<Vec<usize>>,
}

impl FoldedView {
    pub(crate) fn new(original: &str) -> Self {
        let needs_fold = original.bytes().any(|b| b >= 0x80 || b == b'`');
        if !needs_fold {
            return Self {
                text: original.to_owned(),
                origin: None,
            };
        }
        let mut text = String::with_capacity(original.len());
        let mut origin = Vec::with_capacity(original.len() + 1);
        for (offset, c) in original.char_indices() {
            fold_pii_char(c, &mut text);
            origin.resize(text.len(), offset);
        }
        origin.push(original.len());
        Self {
            text,
            origin: Some(origin),
        }
    }

    /// Original byte offset of folded byte offset `folded`.
    pub(crate) fn original_offset(&self, folded: usize) -> usize {
        match &self.origin {
            None => folded,
            Some(map) => map[folded],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_text_folds_invisible_and_lookalike_characters() {
        assert_eq!(screen_text("자\u{200B}살"), "자살");
        assert_eq!(screen_text("sui\u{00AD}cide"), "suicide");
        assert_eq!(screen_text("don\u{2019}t"), "don't");
        assert_eq!(screen_text("ｓｕｉｃｉｄｅ"), "suicide");
        assert_eq!(screen_text("a\u{2013}b"), "a-b");
        assert_eq!(
            screen_text("\u{300C}a\u{300D} \"b\u{201D}"),
            "\u{201C}a\u{201C} \u{201C}b\u{201C}"
        );
    }

    #[test]
    fn compact_closes_split_words_only() {
        assert_eq!(compact_text("죽 고 싶 어 요"), "죽고싶어요");
        assert_eq!(compact_text("自 杀"), "自杀");
        assert_eq!(compact_text("我 想 死"), "我想死");
        assert_eq!(compact_text("s u i c i d e"), "suicide");
        assert_eq!(compact_text("자.살"), "자살");
        assert_eq!(compact_text("피자 살게요"), "피자 살게요");
        assert_eq!(compact_text("I want, to go"), "I want to go");
    }

    #[test]
    fn compact_keeps_chinese_clauses_apart() {
        assert_eq!(compact_text("我还年轻,生活刚开始"), "我还年轻 生活刚开始");
        assert_eq!(compact_text("我想自杀。人生"), "我想自杀. 人生");
        assert_eq!(compact_text("我想自杀\n人生"), "我想自杀\n 人生");
        // One character cut off, or a sign inside a word, is still a split word.
        assert_eq!(compact_text("我想自。杀"), "我想自杀");
        assert_eq!(compact_text("我想 自杀"), "我想自杀");
        assert_eq!(compact_text("我想自-杀很久了"), "我想自杀很久了");
        assert_eq!(compact_text("我想自.杀了"), "我想自杀了");
    }

    #[test]
    fn compact_keeps_sentences_apart() {
        assert_eq!(
            compact_text("기차를 탔어요. 뛰었어요!"),
            "기차를 탔어요. 뛰었어요!"
        );
        assert_eq!(compact_text("해치겠어요?"), "해치겠어요?");
    }

    #[test]
    fn folded_view_maps_back_to_the_original() {
        let original = "電話 ０１０–１２３４ ok";
        let view = FoldedView::new(original);
        assert_eq!(view.text, "電話 010-1234 ok");
        let start = view.text.find('0').unwrap();
        let end = view.text.find(" ok").unwrap();
        assert_eq!(
            &original[view.original_offset(start)..view.original_offset(end)],
            "０１０–１２３４"
        );
        assert_eq!(view.original_offset(view.text.len()), original.len());
        let dropped = FoldedView::new("a\u{200B}b");
        assert_eq!(dropped.text, "ab");
        assert_eq!(dropped.original_offset(1), 4);
        let ascii = FoldedView::new("plain");
        assert_eq!(ascii.text, "plain");
        assert_eq!(ascii.original_offset(3), 3);
    }
}
