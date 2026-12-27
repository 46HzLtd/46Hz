//! AI middleware contract: wire types and the [`AiMiddleware`] trait.
//!
//! Lives in hz-core so the API server depends only on this contract; the
//! provider implementation (Gemini / OpenAI-compatible + offline safety net)
//! is in `hz-ai`. Every method is infallible: failures map to the fail-safe
//! results documented on each type, never to mock content.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize, Serializer};
use utoipa::ToSchema;

use crate::domain::{ReplyType, RiskLevel, redacted_presence};
use crate::settings::EditableSystemSettings;

/// How a result was produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiMode {
    /// A configured LLM answered and its output passed validation.
    Online,
    /// The LLM was unconfigured, failed or timed out: the deterministic
    /// offline safety net produced the result (risk held for review).
    OfflineFallback,
    /// The feature is switched off in settings.
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReframingTone {
    Warm,
    Listening,
    Grounding,
}

// ───────────────────────────── inputs ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessLetterInput {
    pub text: String,
    /// Free-form locale (`ko_KR`, `en_US`, `zh_CN`, `debug`, `ko`, ...).
    pub language: String,
    pub preferred_reply_type: ReplyType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RiskClassificationInput {
    pub text: String,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnonymizationInput {
    pub text: String,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CoachReplyInput {
    pub letter_text: String,
    pub reply_text: String,
    pub desired_reply_type: ReplyType,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WritingSparksInput {
    pub mood: Option<String>,
    pub seed_text: Option<String>,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResonanceCandidate {
    pub id: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResonanceMatchInput {
    pub responder_preference: ReplyType,
    pub language: Option<String>,
    pub available_letters: Vec<ResonanceCandidate>,
}

/// Request to translate already-masked text (`mask_state = FULL`) into one
/// of the supported locales (`ko_KR`, `en_US`, `zh_CN`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranslateTextInput {
    pub text: String,
    pub target_locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_locale: Option<String>,
}

/// Optional overrides for an admin "test connection" probe (test unsaved
/// settings). `None` fields use the live settings / environment. A blank
/// `base_url` is an address field left empty: the environment's or the
/// provider's own address, not the live one.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct AiConnectionOverrides {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub thinking_level: Option<String>,
    pub store_interactions: Option<bool>,
    pub max_tokens: Option<u32>,
    pub timeout_ms: Option<u32>,
}

// Written by hand: shows whether a key was typed, never the key.
impl std::fmt::Debug for AiConnectionOverrides {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiConnectionOverrides")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("api_key", &redacted_presence(&self.api_key))
            // A base URL may carry credentials (`user:pass@`, `?key=`).
            .field("base_url", &redacted_presence(&self.base_url))
            .field("thinking_level", &self.thinking_level)
            .field("store_interactions", &self.store_interactions)
            .field("max_tokens", &self.max_tokens)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

// ───────────────────────────── outputs ─────────────────────────────

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RiskClassificationResult {
    pub level: RiskLevel,
    pub reasons: Vec<String>,
    pub peer_safe: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_message: Option<String>,
    /// True only when the classifier clearly identifies unsolicited
    /// commercial/promotional spam or meaningless filler. Always `false` when
    /// `level` is `HIGH` or `BLOCKED` (crisis safety always overrides spam).
    #[serde(default, skip_serializing_if = "is_false")]
    pub spam: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnonymizationResult {
    pub text: String,
    pub flagged_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedLetterResult {
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub anonymization: AnonymizationResult,
    pub risk: RiskClassificationResult,
    pub ai_mode: AiMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyReframing {
    pub label: String,
    pub text: String,
    pub tone: ReframingTone,
}

/// 0–100 tone radar. Integral values serialize without a fraction (`85`, not
/// `85.0`) for byte-parity with v0.2.2 clients.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToneMetrics {
    pub empathy: f64,
    pub gentleness: f64,
    pub non_judgmental: f64,
}

impl ToneMetrics {
    /// Reply-coach fallback when the LLM is unavailable.
    pub const NEUTRAL: ToneMetrics = ToneMetrics {
        empathy: 85.0,
        gentleness: 85.0,
        non_judgmental: 85.0,
    };
}

fn serialize_score<S: Serializer>(value: f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
        serializer.serialize_i64(value as i64)
    } else {
        serializer.serialize_f64(value)
    }
}

impl Serialize for ToneMetrics {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        struct Score(f64);
        impl Serialize for Score {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                serialize_score(self.0, s)
            }
        }
        let mut st = serializer.serialize_struct("ToneMetrics", 3)?;
        st.serialize_field("empathy", &Score(self.empathy))?;
        st.serialize_field("gentleness", &Score(self.gentleness))?;
        st.serialize_field("nonJudgmental", &Score(self.non_judgmental))?;
        st.end()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CoachedReplyResult {
    pub coached_text: String,
    pub flags: Vec<String>,
    pub suggestions: Vec<String>,
    pub reframings: Vec<ReplyReframing>,
    pub metrics: ToneMetrics,
    pub ai_mode: AiMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WritingSpark {
    pub id: String,
    pub text: String,
    pub prompt: String,
}

/// Empty `sparks` when AI is off or failing — never fabricated content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WritingSparksResult {
    pub sparks: Vec<WritingSpark>,
    pub suggested_emotion_tags: Vec<String>,
    pub ai_mode: AiMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResonanceMatchResult {
    pub recommended_letter_ids: Vec<String>,
    pub match_reasons: BTreeMap<String, String>,
    /// False when the order is the plain pool order (AI off or failing), so
    /// clients must not show "AI recommended" badges.
    pub ai_ranked: bool,
    pub ai_mode: AiMode,
}

/// Translation result. `translated_text` is `None` when AI translation is
/// disabled, unconfigured, or fails — never fabricated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranslateTextResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translated_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub ai_mode: AiMode,
}

/// What the server's environment decides about the AI, for the settings page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiEnvironment {
    /// The provider `AI_PROVIDER` names: it beats the setting, whose key,
    /// address and model are then left alone unless they are this provider's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Provider → the address it is asked at while the address setting is
    /// empty (`*_BASE_URL`, `BEDROCK_REGION` or its own), without credentials.
    pub base_urls: BTreeMap<String, String>,
}

/// Why an AI service turned a call down, as far as its answer tells. Only this
/// code leaves the server: the service's own words may echo a key, or carry
/// whatever a custom endpoint chose to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiRefusal {
    /// The key is wrong or has expired.
    KeyRefused,
    /// The key is fine, but its account may not use this model.
    ModelNotAllowed,
    /// The account must first say what it will use the model for (the form for
    /// Anthropic's models on Amazon Bedrock).
    UseCaseNeeded,
    /// The account has no valid payment method, or no credit left.
    PaymentNeeded,
    /// The service is still opening the model for this account.
    ModelPending,
    /// No model can be called by this id here: a typing error, another region,
    /// or a model that has ended.
    ModelNotFound,
    /// Amazon Bedrock takes this model in this region only by the id of an
    /// inference profile (`apac....`, `global....`).
    ProfileNeeded,
    /// The model does not take one of the values this server sends.
    SettingRefused,
    /// Too many calls, or a quota is used up.
    LimitReached,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiConnectionTestResult {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    /// Endpoint URL without credentials.
    pub endpoint: String,
    pub thinking_level: String,
    pub store_interactions: bool,
    pub latency_ms: u64,
    /// Stable status code for clients to localize (e.g. `OK`, `UNCONFIGURED`, `HTTP_401`, `TIMEOUT`).
    pub message: String,
    /// Failure detail: the stable code plus, for HTTP failures, the status
    /// (e.g. `HTTP_401 (HTTP status 401)`). Never provider response text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Why the service turned the call down, when its answer tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AiRefusal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiModelOption {
    /// Model identifier sent to the provider (e.g. `gemini-3.8-flash`, `amazon.nova-lite-v1:0`).
    pub id: String,
    /// Human-readable display name.
    pub label: String,
    /// Optional tier tag (`fast`, `balanced`, `flagship`, `live`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// Where this entry came from (`curated` or `live`).
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiModelsListResult {
    pub ok: bool,
    pub provider: String,
    pub models: Vec<AiModelOption>,
    /// True when the provider's live model-list API answered cleanly.
    pub live_fetched: bool,
    /// Stable status code (`OK`, `UNCONFIGURED`, `HTTP_401`, `TIMEOUT`, ...).
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ───────────────────────────── trait ─────────────────────────────

/// What one call to an external provider used, as the provider counts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AiUsage {
    pub input_tokens: u64,
    /// With what the model thought: providers bill it as output.
    pub output_tokens: u64,
}

impl AiUsage {
    /// What it cost at the prices of `settings`, in millionths of a US
    /// dollar, rounded up. A price per million tokens is a price in
    /// millionths per token.
    pub fn cost_micro_usd(self, settings: &EditableSystemSettings) -> u64 {
        #[allow(clippy::cast_precision_loss)] // far below 2^53 tokens
        let cost = self.input_tokens as f64 * settings.ai_input_price_usd
            + self.output_tokens as f64 * settings.ai_output_price_usd;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped, not negative
        let micro = cost.ceil().clamp(0.0, 1e15) as u64;
        micro
    }
}

/// The account of a month's calls to the external provider
/// (`aiMonthlyBudgetUsd`). `hz-ai` asks it before a call and tells it what
/// every call used; `hz-server` keeps it.
#[async_trait]
pub trait AiMeter: Send + Sync + 'static {
    /// The budget of this month is used up: no further call until the next.
    fn is_spent(&self, settings: &EditableSystemSettings) -> bool;
    async fn record(&self, usage: AiUsage);
}

/// The AI middleware. Implementations must:
/// - read live settings at the start of every call;
/// - never return `RiskLevel::Normal` unless a real LLM classification
///   succeeded with a valid level, and even then never below the offline
///   lexicon screen (`max(llm, offline)`);
/// - on any failure, unconfigured provider, timeout or disabled feature, use the
///   offline anonymizer + risk screen and hold the letter (`Sensitive`
///   minimum, `peer_safe: false`);
/// - never log letter text or API keys.
#[async_trait]
pub trait AiMiddleware: Send + Sync + 'static {
    async fn process_letter(&self, input: ProcessLetterInput) -> ProcessedLetterResult;
    async fn classify_risk(&self, input: RiskClassificationInput) -> RiskClassificationResult;
    /// [`Self::classify_risk`] for a submitted reply. The same rules, except
    /// that the offline screen it merges with (and falls back to) does not
    /// count a mention of a support service or crisis line as a crisis signal
    /// (a reply that points the writer to a hotline is support). The default
    /// is [`Self::classify_risk`].
    async fn classify_reply_risk(
        &self,
        input: RiskClassificationInput,
    ) -> RiskClassificationResult {
        self.classify_risk(input).await
    }
    async fn anonymize(&self, input: AnonymizationInput) -> AnonymizationResult;
    async fn coach_reply(&self, input: CoachReplyInput) -> CoachedReplyResult;
    async fn generate_writing_sparks(&self, input: WritingSparksInput) -> WritingSparksResult;
    async fn match_resonant_letters(&self, input: ResonanceMatchInput) -> ResonanceMatchResult;
    /// Translates already-masked text into a supported target locale (`ko_KR`,
    /// `en_US`, `zh_CN`). Never fabricates output when disabled or failing.
    async fn translate_text(&self, _input: TranslateTextInput) -> TranslateTextResult {
        TranslateTextResult {
            translated_text: None,
            detected_locale: None,
            model: None,
            ai_mode: AiMode::Disabled,
        }
    }
    /// What the server's environment decides about the AI.
    fn environment(&self) -> AiEnvironment {
        AiEnvironment::default()
    }
    /// Admin probe; works even when AI is disabled (v0.2.2 parity).
    async fn test_connection(&self, overrides: AiConnectionOverrides) -> AiConnectionTestResult;
    /// Lists curated and (when configured) live provider models for the admin selector.
    async fn list_models(&self, overrides: AiConnectionOverrides) -> AiModelsListResult {
        AiModelsListResult {
            ok: true,
            provider: overrides.provider.unwrap_or_else(|| "gemini".to_owned()),
            models: Vec::new(),
            live_fetched: false,
            message: "UNCONFIGURED".to_owned(),
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_costs_what_the_price_list_says_rounded_up() {
        let mut settings = EditableSystemSettings::factory();
        let usage = AiUsage {
            input_tokens: 1_500,
            output_tokens: 801,
        };
        assert_eq!(usage.cost_micro_usd(&settings), 0, "no price, no cost");
        settings.ai_input_price_usd = 3.3;
        settings.ai_output_price_usd = 16.5;
        // 1,500 x 3.3 + 801 x 16.5 = 18,166.5 millionths of a dollar.
        assert_eq!(usage.cost_micro_usd(&settings), 18_167);
        let huge = AiUsage {
            input_tokens: u64::MAX,
            output_tokens: u64::MAX,
        };
        assert_eq!(huge.cost_micro_usd(&settings), 1_000_000_000_000_000);
    }

    #[test]
    fn metrics_serialize_integers_without_fraction() {
        let json = serde_json::to_string(&ToneMetrics::NEUTRAL).unwrap();
        assert_eq!(json, r#"{"empathy":85,"gentleness":85,"nonJudgmental":85}"#);
        let m = ToneMetrics {
            empathy: 92.5,
            gentleness: 0.0,
            non_judgmental: 100.0,
        };
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"empathy":92.5,"gentleness":0,"nonJudgmental":100}"#
        );
        let back: ToneMetrics =
            serde_json::from_str(r#"{"empathy":85,"gentleness":85,"nonJudgmental":85}"#).unwrap();
        assert_eq!(back, ToneMetrics::NEUTRAL);
    }

    #[test]
    fn connection_overrides_debug_hides_the_key_and_the_url() {
        let overrides = AiConnectionOverrides {
            provider: Some("openai".into()),
            api_key: Some("AQ.typed-secret-key".into()),
            base_url: Some("https://user:pass@proxy.example/v1?key=abc".into()),
            ..AiConnectionOverrides::default()
        };
        let printed = format!("{overrides:?} {overrides:#?}");
        for secret in ["typed-secret-key", "user:pass", "key=abc", "proxy.example"] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("openai") && printed.contains("<redacted>"));
        assert!(format!("{:?}", AiConnectionOverrides::default()).contains("<none>"));
    }

    #[test]
    fn wire_names_match_v022() {
        let risk = RiskClassificationResult {
            level: RiskLevel::Sensitive,
            reasons: vec!["held".into()],
            peer_safe: false,
            support_message: None,
            spam: false,
        };
        let json = serde_json::to_value(&risk).unwrap();
        assert_eq!(json["peerSafe"], false);
        assert!(json.get("supportMessage").is_none());
        assert!(json.get("spam").is_none());
        let spam_risk = RiskClassificationResult {
            spam: true,
            ..risk.clone()
        };
        let spam_json = serde_json::to_value(&spam_risk).unwrap();
        assert_eq!(spam_json["spam"], true);
        assert_eq!(
            serde_json::from_value::<RiskClassificationResult>(json).unwrap(),
            risk
        );
        assert_eq!(
            serde_json::to_string(&ReframingTone::Grounding).unwrap(),
            "\"grounding\""
        );
        assert_eq!(
            serde_json::to_string(&AiMode::OfflineFallback).unwrap(),
            "\"OFFLINE_FALLBACK\""
        );
    }
}
