//! Counselor console DTOs (`/api/v1/admin/counsel/*`): the letters of people
//! aged 14 to 17 (the counselor pool) and counselors' replies to them.
//!
//! A counselor reads the processed (masked) text of a letter only: never its
//! raw text, its author's handle or trust score, an origin, or any other
//! letter of the same person.

use hz_core::{LetterStatus, Reply, ReplyStatus, ReplyType, RiskLevel};
use hz_storage::{CounselLetterRow, CounselReplyRow};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::translations::ContentTranslationView;
use super::{rfc3339, rfc3339_opt};

/// Characters of the processed text a queue item shows.
pub const EXCERPT_CHARS: usize = 160;

/// The first [`EXCERPT_CHARS`] characters of `text`, with `…` when cut.
pub fn excerpt(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(EXCERPT_CHARS).collect();
    if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CounselQueryParams {
    /// `unanswered` (default: no counselor answered yet), `answered` or `all`.
    pub state: Option<String>,
}

/// One letter of the counselor queue. `unanswered` lists HIGH (a young person
/// in crisis) first, then oldest first; `answered` and `all` newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselLetterItem {
    pub id: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub risk_level: RiskLevel,
    /// PENDING, APPROVED or ROUTED_TO_SUPPORT.
    pub status: LetterStatus,
    pub language: String,
    /// The kind of reply the writer hopes for.
    pub preferred_reply_type: ReplyType,
    /// The beginning of the processed (masked) text.
    #[serde(serialize_with = "super::text_lines")]
    pub excerpt: String,
    /// Replies counselors wrote to it (not rejected ones).
    pub counselor_reply_count: i64,
    /// The signed-in counselor already answered it.
    pub answered_by_me: bool,
}

impl CounselLetterItem {
    pub fn from_row(row: &CounselLetterRow) -> Self {
        Self {
            id: row.id.clone(),
            created_at: rfc3339(row.created_at),
            risk_level: row.risk_level,
            status: row.status,
            language: row.language.clone(),
            preferred_reply_type: row.desired_reply_type,
            excerpt: excerpt(&row.processed_text),
            counselor_reply_count: row.counselor_reply_count,
            answered_by_me: row.answered_by_me,
        }
    }
}

/// `GET /admin/counsel/letters`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselLetterListResponse {
    pub items: Vec<CounselLetterItem>,
}

/// A counselor's reply as the counselor console shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselReplyView {
    pub id: String,
    pub letter_id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub text: String,
    /// APPROVED when sent (a moderator may reject it later).
    pub status: ReplyStatus,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// When it reaches the writer's inbox (`createdAt` + the delivery delay).
    #[schema(format = DateTime, required = true)]
    pub delivered_at: Option<String>,
    /// Written by the signed-in counselor.
    pub mine: bool,
}

impl CounselReplyView {
    pub fn from_row(letter_id: &str, row: &CounselReplyRow) -> Self {
        Self {
            id: row.id.clone(),
            letter_id: letter_id.to_owned(),
            text: row.text.clone(),
            status: row.status,
            created_at: rfc3339(row.created_at),
            delivered_at: rfc3339_opt(row.delivered_at),
            mine: row.mine,
        }
    }

    /// The reply the signed-in counselor just sent.
    pub fn from_reply(reply: &Reply) -> Self {
        Self {
            id: reply.id.clone(),
            letter_id: reply.letter_id.clone(),
            text: reply.coached_text.clone(),
            status: reply.status,
            created_at: rfc3339(reply.created_at),
            delivered_at: rfc3339_opt(reply.delivered_at),
            mine: true,
        }
    }
}

/// `GET /admin/counsel/letters/{id}`: the processed (masked) text only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselLetterDetailResponse {
    pub id: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    pub language: String,
    pub preferred_reply_type: ReplyType,
    /// The processed (masked) text; the raw text is never shown.
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    pub answered_by_me: bool,
    /// Counselors' replies to it, oldest first (never a peer's).
    pub replies: Vec<CounselReplyView>,
    /// Cached Korean translation of `processedText` for non-Korean letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub korean_translation: Option<ContentTranslationView>,
}

/// `POST /admin/counsel/replies`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselReplyRequest {
    pub letter_id: String,
    /// Trimmed, 20..=3000 UTF-16 units (the reply limits). Sent as written:
    /// no coaching, screening or masking.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselReplyResponse {
    pub reply: CounselReplyView,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpts_cut_long_texts_by_characters() {
        assert_eq!(excerpt("  짧은 편지  "), "짧은 편지");
        let long = "가".repeat(EXCERPT_CHARS + 5);
        let cut = excerpt(&long);
        assert_eq!(cut.chars().count(), EXCERPT_CHARS + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(
            excerpt(&"a".repeat(EXCERPT_CHARS)),
            "a".repeat(EXCERPT_CHARS)
        );
    }
}
