//! Peer pool and reply-lease DTOs (spec-api §7.10–§7.12). Pool cards never
//! carry `rawText` or any user id.

use std::collections::BTreeMap;

use hz_core::lease::ClaimGrant;
use hz_core::{Letter, LetterStatus, MatchStatus, ReplyType, RiskLevel};
use hz_storage::{PoolLetter, ReplyContext};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::rfc3339;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PoolLetterDto {
    pub id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    /// Always `NORMAL` (only approved, normal-risk letters reach peers).
    pub risk_level: RiskLevel,
    /// Always `APPROVED`.
    pub status: LetterStatus,
    pub language: String,
    pub max_replies: i32,
    /// Replies consuming capacity (`status != REJECTED`).
    pub reply_count: i64,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub available_at: String,
    /// The caller currently holds the reply lease.
    pub held_by_me: bool,
    /// AI-recommended for the caller (only when `aiRanked`).
    pub recommended: bool,
    #[schema(required = true)]
    pub match_reason: Option<String>,
}

impl PoolLetterDto {
    pub fn from_pool(p: &PoolLetter, recommended: bool, match_reason: Option<String>) -> Self {
        Self {
            id: p.id.clone(),
            processed_text: p.processed_text.clone(),
            emotion_tags: p.emotion_tags.clone(),
            situation_tags: p.situation_tags.clone(),
            desired_reply_type: p.desired_reply_type,
            risk_level: RiskLevel::Normal,
            status: LetterStatus::Approved,
            language: p.language.clone(),
            max_replies: p.max_replies,
            reply_count: p.active_reply_count,
            created_at: rfc3339(p.created_at),
            available_at: rfc3339(p.available_at),
            held_by_me: p.held_by_me,
            recommended,
            match_reason,
        }
    }
}

/// `GET /reply-pool`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PoolResponse {
    /// Recommended letters first, otherwise oldest first (FIFO fairness).
    pub letters: Vec<PoolLetterDto>,
    /// Subset of `letters` ids; empty unless `aiRanked`.
    pub recommended_ids: Vec<String>,
    /// AI text in the request language, keyed by letter id.
    pub match_reasons: BTreeMap<String, String>,
    /// False when AI ranking is off, failed or timed out (1200 ms): hide "recommended" badges.
    pub ai_ranked: bool,
    pub lease_duration_minutes: u32,
    /// `true` for someone who said they are 14 to 17: the peer pool is not
    /// theirs (`letters` is always empty, a claim answers `403
    /// MINOR_PEER_REPLY`), and counselors answer their own letters. Absent
    /// from older servers, which means `false`.
    #[serde(default)]
    pub counselor_only: bool,
    /// `true` when the account's internal safety trust score is below
    /// `trustReplyBlockThreshold`: peer reply pool access is paused (`letters`
    /// is empty, claiming/replying returns `403 TRUST_RESTRICTED`), while own
    /// letters, inbox and EXIT support remain open. Absent from older servers,
    /// which means `false`.
    #[serde(default)]
    pub trust_restricted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PoolQuery {
    /// 1..=20, default 8.
    pub limit: Option<u32>,
    /// Language of the match reasons (default: request locale).
    pub language: Option<String>,
}

/// The caller's reply lease.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LeaseState {
    pub letter_id: String,
    /// Always `OFFERED`.
    pub status: MatchStatus,
    #[schema(format = DateTime)]
    pub lease_started_at: String,
    #[schema(format = DateTime)]
    pub lease_expires_at: String,
    pub remaining_seconds: i64,
    pub lease_duration_minutes: u32,
    /// An earlier lease of the caller on this letter was renewed.
    pub refreshed: bool,
}

impl LeaseState {
    pub fn from_grant(grant: &ClaimGrant, lease_duration_minutes: u32, refreshed: bool) -> Self {
        Self {
            letter_id: grant.letter_id.clone(),
            status: MatchStatus::Offered,
            lease_started_at: rfc3339(grant.lease_started_at),
            lease_expires_at: rfc3339(grant.lease_expires_at),
            remaining_seconds: grant.remaining_seconds,
            lease_duration_minutes,
            refreshed,
        }
    }
}

/// What a responder sees while composing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimLetter {
    pub id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub language: String,
    pub max_replies: i32,
}

impl ClaimLetter {
    pub fn from_letter(l: &Letter) -> Self {
        Self {
            id: l.id.clone(),
            processed_text: l.processed_text.clone(),
            emotion_tags: l.emotion_tags.clone(),
            situation_tags: l.situation_tags.clone(),
            desired_reply_type: l.desired_reply_type,
            language: l.language.clone(),
            max_replies: l.max_replies,
        }
    }

    pub fn from_context(c: &ReplyContext) -> Self {
        Self {
            id: c.letter_id.clone(),
            processed_text: c.processed_text.clone(),
            emotion_tags: c.emotion_tags.clone(),
            situation_tags: c.situation_tags.clone(),
            desired_reply_type: c.desired_reply_type,
            language: c.language.clone(),
            max_replies: c.max_replies,
        }
    }
}

/// `POST /letters/{id}/claim`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimResponse {
    pub lease: LeaseState,
    pub letter: ClaimLetter,
}

/// `GET /letters/{id}/reply-context`: the composer snapshot without touching the lease.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyContextResponse {
    pub letter: ClaimLetter,
    /// Replies consuming capacity (`status != REJECTED`).
    pub reply_count: i64,
    /// The caller's active lease, `null` when none (claim before submitting).
    #[schema(required = true)]
    pub lease: Option<LeaseState>,
    pub lease_duration_minutes: u32,
}

impl ReplyContextResponse {
    pub fn from_context(c: &ReplyContext, lease_duration_minutes: u32) -> Self {
        Self {
            letter: ClaimLetter::from_context(c),
            reply_count: c.active_reply_count,
            lease: c
                .my_lease
                .as_ref()
                .map(|g| LeaseState::from_grant(g, lease_duration_minutes, false)),
            lease_duration_minutes,
        }
    }
}
