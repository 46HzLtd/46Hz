//! AI helper DTOs (spec-api §7.17). Results come from the injected
//! `AiMiddleware`; disabled or failing AI yields empty results, never
//! fabricated content.

use hz_core::ai::{AiMode, WritingSpark};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `POST /ai/writing-sparks`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WritingSparksRequest {
    /// Trimmed, at most 100 UTF-16 units (UI: `burnout`, `anxious`, `lonely`, `ashamed`).
    pub mood: Option<String>,
    /// Trimmed, at most 1000 UTF-16 units.
    pub seed_text: Option<String>,
    /// `ko_KR` | `en_US` | `zh_CN` (`debug` for ADMIN staff); defaults to the request locale.
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WritingSparksResponse {
    pub sparks: Vec<WritingSpark>,
    pub suggested_emotion_tags: Vec<String>,
    pub ai_mode: AiMode,
}

/// `POST /ai/anonymize` (online privacy preview).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnonymizeRequest {
    /// Trimmed, 1..=5000 UTF-16 units.
    pub text: String,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnonymizeResponse {
    pub text: String,
    pub flagged_terms: Vec<String>,
}
