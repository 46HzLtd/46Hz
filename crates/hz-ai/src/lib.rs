//! # hz-ai
//!
//! The 46Hz AI middleware engine, [`LlmMiddleware`], implementing
//! [`hz_core::ai::AiMiddleware`]:
//!
//! - **Transports**: the Native Gemini Interactions API (`POST
//!   {base}/interactions`, `Api-Revision: 2026-05-20`), any OpenAI-compatible
//!   `chat/completions` endpoint, and the Native Amazon Bedrock Converse API
//!   (`POST {base}/model/{modelId}/converse`, authenticated with an Amazon
//!   Bedrock API key via `Authorization: Bearer`). One request per call, no
//!   retries, timeout = `aiTimeoutMs`.
//! - **Configuration**: live settings are read at the start of every call;
//!   key / base URL / model resolve settings → provider env → `AI_*` env →
//!   default ([`AiEnv`], [`ResolvedConfig`]).
//! - **Fail-safe**: on any failure, timeout, missing key or disabled switch the
//!   deterministic [`offline`] net redacts PII and holds the letter for review
//!   (`SENSITIVE` minimum, `peerSafe: false`). `NORMAL` is only possible when a
//!   real LLM classification succeeded, and never below the offline lexicon
//!   screen. Writing sparks are never fabricated.
//! - **Privacy**: letter text, model output and API keys are never logged.

pub mod config;
mod middleware;
pub mod offline;
pub mod pii_local;
pub mod prompts;
pub mod transport;

pub use config::{AiEnv, Provider, ResolvedConfig, is_loopback_url};
pub use middleware::{DEFAULT_SPARK_PROMPT_KEY, LlmMiddleware};
pub use offline::{
    OfflineSpamReason, anonymize_offline, anonymize_reply_offline, assess_risk_offline,
    fail_safe_risk, held_for_review_risk, offline_processed_letter, screen_reply_risk_level,
    screen_risk_level, screen_risk_offline, screen_spam_offline,
};
pub use pii_local::{
    ApplyReport, LOCAL_PII_GRAMMAR, LOCAL_PII_SYSTEM_PROMPT, LocalPiiClient, LocalPiiConfig,
    LocalPiiResult, LocalPiiWireFormat, LocalRiskHint, MaskKind, PiiSpan, SpanKind,
};
pub use transport::AiError;
