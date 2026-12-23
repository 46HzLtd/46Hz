//! Deterministic offline safety net: Zero-PII redaction and a crisis lexicon
//! screen that work without any network or model. User-visible strings come
//! only from the `ai.offline.redacted.*` / `ai.offline.risk.*` locale keys.

pub(crate) mod fold;
mod jsre;
mod lexicon;
mod pii;
mod risk;
mod spam;

use hz_core::ai::{AiMode, ProcessLetterInput, ProcessedLetterResult};

pub use jsre::{JS_WHITESPACE, JS_WHITESPACE_CHARS};
pub use pii::{anonymize_offline, anonymize_reply_offline};
pub use risk::{
    assess_risk_offline, fail_safe_reply_risk, fail_safe_risk, held_for_review_risk,
    merge_letter_with_screen, merge_with_screen, screen_comment_risk_level,
    screen_reply_risk_level, screen_reply_risk_offline, screen_risk_level, screen_risk_offline,
};
pub use spam::{OfflineSpamReason, screen_spam_offline};

/// v0.2.2 `toOfflineLocale`: `en*` → `en_US`, `zh*` → `zh_CN`, anything else
/// (including empty, `ko`, `debug`, `ja`) → `ko_KR`.
pub fn offline_locale(language: &str) -> &'static str {
    let lower = language.trim().to_lowercase();
    if lower.starts_with("en") {
        "en_US"
    } else if lower.starts_with("zh") {
        "zh_CN"
    } else {
        "ko_KR"
    }
}

pub(crate) fn offline_text(language: &str, key: &str) -> String {
    hz_core::i18n::t(offline_locale(language), key)
}

/// The full offline result for a letter: offline redaction, fail-safe risk
/// hold, empty tags, the writer's preferred reply type.
pub fn offline_processed_letter(input: &ProcessLetterInput, mode: AiMode) -> ProcessedLetterResult {
    let anonymization = anonymize_offline(&input.text, &input.language);
    ProcessedLetterResult {
        processed_text: anonymization.text.clone(),
        emotion_tags: Vec::new(),
        situation_tags: Vec::new(),
        desired_reply_type: input.preferred_reply_type,
        anonymization,
        risk: fail_safe_risk(&input.text, &input.language),
        ai_mode: mode,
    }
}

/// Compiles every offline pattern now (they are lazy otherwise).
pub fn warm_up() {
    pii::warm_up();
    risk::warm_up();
    spam::warm_up();
}
