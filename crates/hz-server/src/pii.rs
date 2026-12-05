//! Stage 1 local PII masking helper shared by submission routes, AI helpers,
//! MCP diagnostics and `hz-server seal-existing`.
//!
//! Every user-authored text passes through [`mask_text`] before it is written
//! to readable database columns or sent to any external AI provider:
//!
//! 1. Deterministic offline regex redaction ([`anonymize_offline`] or
//!    [`anonymize_reply_offline`] for replies so crisis hotlines stay intact).
//! 2. When a local PII model ([`LocalPiiClient`]) is configured and enabled,
//!    span extraction and validated replacement + deterministic suffix rules +
//!    a second regex pass.
//! 3. When the local model is disabled, deterministic suffix rules + second
//!    regex pass still run.
//! 4. **External AI gate**: if the local model was enabled and failed, OR if
//!    `HZ_AI_PII_REQUIRED=true` while no local model is configured,
//!    [`MaskOutcome::external_ai_allowed`] is `false`. Callers MUST skip all
//!    external AI calls and hold submissions as `SENSITIVE` (at minimum).
//!
//! **Privacy**: user text and detected raw spans are never logged or returned
//! in `flagged_terms` (only localized category names appear there).

use hz_ai::offline::{anonymize_offline, anonymize_reply_offline, offline_locale};
use hz_ai::pii_local::{
    LocalPiiClient, LocalRiskHint, MaskKind, SpanKind, mask_from_ruled_and_spans, rule_mask,
};
use hz_core::ai::{AiMode, CoachedReplyResult, ToneMetrics};

/// Result of running Stage 1 masking over one user-supplied text.
#[derive(Debug, Clone)]
pub struct MaskOutcome {
    /// Masked text safe to store in readable columns and (when
    /// [`Self::external_ai_allowed`] is true) pass to an external AI provider.
    pub text: String,
    /// Localized category labels for what was masked (never the raw values).
    pub flagged_terms: Vec<String>,
    /// Coarse crisis hint from the local model (`NONE` when no model ran).
    pub risk_hint: LocalRiskHint,
    /// Whether callers may invoke the external `AiMiddleware` on `text`.
    /// `false` when the local PII model failed or is required but unavailable.
    pub external_ai_allowed: bool,
    /// `true` when the local PII model is enabled (`HZ_AI_PII_ENABLED=true`)
    /// and the call failed temporarily, so the row must be parked with
    /// `mask_state = PENDING` and encrypted `pending_text` until the drain
    /// worker finishes masking it.
    pub pending_masking: bool,
}

/// Runs Stage 1 masking over `text` (see module docs). Never fails the caller.
pub async fn mask_text(
    local_pii: Option<&LocalPiiClient>,
    required: bool,
    text: &str,
    lang: &str,
    kind: MaskKind,
) -> MaskOutcome {
    let offline = match kind {
        MaskKind::Reply => anonymize_reply_offline(text, lang),
        MaskKind::Letter | MaskKind::Comment => anonymize_offline(text, lang),
    };
    let mut flagged = offline.flagged_terms;

    if let Some(client) = local_pii {
        match client.mask(text, lang, kind).await {
            Ok(result) => {
                for span in result
                    .apply_report
                    .applied
                    .iter()
                    .chain(result.suffix_spans.iter())
                {
                    push_unique(&mut flagged, span_kind_label(span.kind, lang).to_owned());
                }
                return MaskOutcome {
                    text: result.masked_text,
                    flagged_terms: flagged,
                    risk_hint: result.risk_hint,
                    external_ai_allowed: true,
                    pending_masking: false,
                };
            }
            Err(err) => {
                // Never log user text or raw model output.
                tracing::warn!(
                    target: "hz_server::pii",
                    code = %err.code(),
                    "local PII masking failed; blocking external AI and marking submission pending local masking"
                );
                let det = deterministic_after_rules(&offline.text, lang, kind, &mut flagged);
                return MaskOutcome {
                    text: det,
                    flagged_terms: flagged,
                    risk_hint: LocalRiskHint::None,
                    external_ai_allowed: false,
                    pending_masking: true,
                };
            }
        }
    }

    let det = deterministic_after_rules(&offline.text, lang, kind, &mut flagged);
    MaskOutcome {
        text: det,
        flagged_terms: flagged,
        risk_hint: LocalRiskHint::None,
        external_ai_allowed: !required,
        pending_masking: false,
    }
}

/// Runs the deterministic suffix pass and second regex pass over already
/// rule-masked text. Never fails because no model spans are passed.
fn deterministic_after_rules(
    ruled: &str,
    lang: &str,
    kind: MaskKind,
    flagged: &mut Vec<String>,
) -> String {
    match mask_from_ruled_and_spans(
        ruled,
        &[],
        LocalRiskHint::None,
        lang,
        kind,
        None,
        None,
        None,
        false,
    ) {
        Ok(res) => {
            for span in &res.suffix_spans {
                push_unique(flagged, span_kind_label(span.kind, lang).to_owned());
            }
            res.masked_text
        }
        Err(_) => rule_mask(ruled, lang, kind),
    }
}

/// Re-applies deterministic structured PII redaction to text returned by an
/// external AI provider so structured identifiers cannot reappear in its output.
pub fn scrub_ai_output(text: &str, lang: &str, kind: MaskKind) -> String {
    rule_mask(text, lang, kind)
}

/// Merges two category-label lists preserving order and removing duplicates.
pub fn merge_flagged_terms(mut first: Vec<String>, second: Vec<String>) -> Vec<String> {
    for term in second {
        push_unique(&mut first, term);
    }
    first
}

/// Fail-safe reply coaching result used when external AI is gated off.
pub fn offline_coach_fallback(masked_reply: String) -> CoachedReplyResult {
    CoachedReplyResult {
        coached_text: masked_reply,
        flags: Vec::new(),
        suggestions: Vec::new(),
        reframings: Vec::new(),
        metrics: ToneMetrics::NEUTRAL,
        ai_mode: AiMode::OfflineFallback,
    }
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !value.is_empty() && !list.iter().any(|existing| existing == &value) {
        list.push(value);
    }
}

/// Localized non-PII category name for a [`SpanKind`].
fn span_kind_label(kind: SpanKind, lang: &str) -> &'static str {
    let (ko, en, zh) = match kind {
        SpanKind::Person => ("이름", "name", "姓名"),
        SpanKind::School => ("학교", "school", "学校"),
        SpanKind::Place => ("장소", "place", "地点"),
        SpanKind::Org => ("소속", "organization", "单位"),
        SpanKind::Account => ("계정", "account", "账号"),
        SpanKind::Contact => ("연락처", "contact", "联系方式"),
        SpanKind::Id => ("식별정보", "ID", "身份信息"),
    };
    match offline_locale(lang) {
        "en_US" => en,
        "zh_CN" => zh,
        _ => ko,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn deterministic_mask_redacts_structured_and_suffix_pii() {
        let out = mask_text(
            None,
            false,
            "연락처는 010-1234-5678이고 해솔중학교에 다녀요.",
            "ko_KR",
            MaskKind::Letter,
        )
        .await;
        assert!(out.external_ai_allowed);
        assert_eq!(out.risk_hint, LocalRiskHint::None);
        assert!(!out.text.contains("010-1234-5678"), "{}", out.text);
        assert!(!out.text.contains("해솔중학교"), "{}", out.text);
        assert!(out.text.contains("[학교]"), "{}", out.text);
        assert!(
            out.flagged_terms
                .iter()
                .all(|t| !t.contains("1234") && !t.contains("해솔")),
            "flagged_terms must contain category names only: {:?}",
            out.flagged_terms
        );
    }

    #[tokio::test]
    async fn required_without_client_blocks_external_ai() {
        let out = mask_text(None, true, "hello there", "en_US", MaskKind::Letter).await;
        assert!(!out.external_ai_allowed);
        assert_eq!(out.text, "hello there");
    }

    #[tokio::test]
    async fn reply_mask_keeps_crisis_hotline() {
        let out = mask_text(
            None,
            false,
            "제 번호는 010-9876-5432예요. 힘들면 109나 1577-0199에 전화해요.",
            "ko_KR",
            MaskKind::Reply,
        )
        .await;
        assert!(!out.text.contains("010-9876-5432"), "{}", out.text);
        assert!(out.text.contains("109"), "{}", out.text);
        assert!(out.text.contains("1577-0199"), "{}", out.text);
    }
}
