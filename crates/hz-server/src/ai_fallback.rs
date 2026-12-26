//! Fail-safe [`AiMiddleware`] used when no AI provider is wired into the
//! binary: nothing is fabricated, every letter is held as `SENSITIVE` for a
//! moderator (never peer-visible without human review), coaching returns the
//! reply unchanged, sparks are empty and resonance matching keeps pool order.

use std::collections::BTreeMap;

use async_trait::async_trait;
use hz_core::RiskLevel;
use hz_core::ai::{
    AiConnectionOverrides, AiConnectionTestResult, AiMiddleware, AiMode, AnonymizationInput,
    AnonymizationResult, CoachReplyInput, CoachedReplyResult, ProcessLetterInput,
    ProcessedLetterResult, ResonanceMatchInput, ResonanceMatchResult, RiskClassificationInput,
    RiskClassificationResult, ToneMetrics, WritingSparksInput, WritingSparksResult,
};

/// Stable reason code recorded on held letters (staff-facing data).
pub const HOLD_REASON: &str = "AI_UNCONFIGURED_HELD_FOR_REVIEW";

#[derive(Debug, Clone, Copy, Default)]
pub struct HoldForReviewAi;

fn held() -> RiskClassificationResult {
    RiskClassificationResult {
        level: RiskLevel::Sensitive,
        reasons: vec![HOLD_REASON.to_owned()],
        peer_safe: false,
        support_message: None,
        spam: false,
    }
}

#[async_trait]
impl AiMiddleware for HoldForReviewAi {
    async fn process_letter(&self, input: ProcessLetterInput) -> ProcessedLetterResult {
        let text = input.text.trim().to_owned();
        ProcessedLetterResult {
            processed_text: text.clone(),
            emotion_tags: Vec::new(),
            situation_tags: Vec::new(),
            desired_reply_type: input.preferred_reply_type,
            anonymization: AnonymizationResult {
                text,
                flagged_terms: Vec::new(),
            },
            risk: held(),
            ai_mode: AiMode::OfflineFallback,
        }
    }

    async fn classify_risk(&self, _input: RiskClassificationInput) -> RiskClassificationResult {
        held()
    }

    async fn anonymize(&self, input: AnonymizationInput) -> AnonymizationResult {
        AnonymizationResult {
            text: input.text,
            flagged_terms: Vec::new(),
        }
    }

    async fn coach_reply(&self, input: CoachReplyInput) -> CoachedReplyResult {
        CoachedReplyResult {
            coached_text: input.reply_text,
            flags: Vec::new(),
            suggestions: Vec::new(),
            reframings: Vec::new(),
            metrics: ToneMetrics::NEUTRAL,
            ai_mode: AiMode::OfflineFallback,
        }
    }

    async fn generate_writing_sparks(&self, _input: WritingSparksInput) -> WritingSparksResult {
        WritingSparksResult {
            sparks: Vec::new(),
            suggested_emotion_tags: Vec::new(),
            ai_mode: AiMode::Disabled,
        }
    }

    async fn match_resonant_letters(&self, _input: ResonanceMatchInput) -> ResonanceMatchResult {
        ResonanceMatchResult {
            recommended_letter_ids: Vec::new(),
            match_reasons: BTreeMap::new(),
            ai_ranked: false,
            ai_mode: AiMode::Disabled,
        }
    }

    async fn test_connection(&self, overrides: AiConnectionOverrides) -> AiConnectionTestResult {
        AiConnectionTestResult {
            ok: false,
            provider: overrides.provider.unwrap_or_else(|| "gemini".to_owned()),
            model: overrides.model.unwrap_or_default(),
            endpoint: String::new(),
            thinking_level: overrides.thinking_level.unwrap_or_default(),
            store_interactions: overrides.store_interactions.unwrap_or(false),
            latency_ms: 0,
            message: "UNCONFIGURED".to_owned(),
            error: None,
            reason: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use hz_core::ReplyType;

    use super::*;

    #[tokio::test]
    async fn letters_are_held_never_peer_safe() {
        let result = HoldForReviewAi
            .process_letter(ProcessLetterInput {
                text: "  a letter  ".into(),
                language: "ko_KR".into(),
                preferred_reply_type: ReplyType::Comfort,
            })
            .await;
        assert_eq!(result.risk.level, RiskLevel::Sensitive);
        assert!(!result.risk.peer_safe);
        assert_eq!(result.processed_text, "a letter");
        assert!(!HoldForReviewAi.test_connection(Default::default()).await.ok);
    }
}
