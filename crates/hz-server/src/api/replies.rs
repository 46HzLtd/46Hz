//! Reply coaching, submission and author feedback DTOs (spec-api §7.13–§7.15).

use hz_core::ai::{AiMode, ReplyReframing, ToneMetrics};
use hz_core::{MaskState, ReplyStatus, RiskLevel};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `POST /replies/coach`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CoachRequest {
    pub letter_id: String,
    /// Trimmed, 20..=3000 UTF-16 units.
    pub reply_text: String,
    /// `ko_KR` | `en_US` | `zh_CN` (`debug` for ADMIN staff); defaults to the request locale.
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CoachResponse {
    pub letter_id: String,
    /// The trimmed draft the coaching was computed for.
    pub raw_text: String,
    pub coached_text: String,
    pub flags: Vec<String>,
    pub suggestions: Vec<String>,
    pub reframings: Vec<ReplyReframing>,
    pub metrics: ToneMetrics,
    pub ai_mode: AiMode,
}

/// `POST /replies` (requires the caller's active lease).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SubmitReplyRequest {
    pub letter_id: String,
    /// Trimmed, 20..=3000 UTF-16 units.
    pub raw_text: String,
    /// Trimmed, 20..=3000 UTF-16 units.
    pub coached_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SubmittedReply {
    pub id: String,
    pub letter_id: String,
    /// The stored status: `PENDING` (a moderator reviews every reply that is
    /// not blocked) or `REJECTED` (the automatic screen blocked it). Older
    /// servers always answer `PENDING`.
    pub status: ReplyStatus,
    /// The delivered text as stored (masked by the offline PII scrubber).
    #[serde(serialize_with = "super::text_lines")]
    pub coached_text: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// The automatic screen's result. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<RiskLevel>,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). Absent from
    /// older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SubmitReplyResponse {
    pub reply: SubmittedReply,
    /// `true` when the screen found the reply HIGH or BLOCKED: it is not
    /// delivered (a HIGH one waits for a moderator, a BLOCKED one is
    /// rejected) and the writer should be shown the support resources
    /// instead of "submitted". Absent from older servers, which means `false`.
    #[serde(default)]
    pub routed_to_support: bool,
}

/// `POST /replies/{id}/feedback` (letter author, delivered APPROVED replies).
/// Missing booleans count as `false`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackRequest {
    pub felt_understood: Option<bool>,
    pub helpful: Option<bool>,
    pub too_judgmental: Option<bool>,
    pub too_much_advice: Option<bool>,
    /// Trimmed, at most 800 UTF-16 units; empty means no report.
    pub report_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackResponse {
    pub reply_id: String,
    pub feedback_id: String,
    pub reported: bool,
}

/// `POST /replies/{id}/satisfaction` (letter author, delivered APPROVED replies).
/// Strictly a 1..=5 integer rating with no free-text input; stored only in decoupled
/// UTC-day aggregate buckets with zero link to the letter, reply, or author.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SatisfactionRequest {
    /// Rating from `1` to `5` (inclusive).
    pub score: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SatisfactionResponse {
    pub reply_id: String,
    pub recorded: bool,
}

/// `POST /letters/{id}/comments`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateCommentRequest {
    /// Quoted passage, trimmed, at most 500 UTF-16 units (default empty).
    pub selected_text: Option<String>,
    /// Trimmed, 1..=1000 UTF-16 units.
    pub content: String,
}
