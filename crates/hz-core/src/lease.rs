//! Pillar B — Schumann Resonance harmonic caps and the exclusive reply lease.
//!
//! 46Hz corresponds to the 7th Schumann harmonic of Earth (~7.83Hz × 7 ≈ 46Hz).
//! Each letter receives up to 7 resonant replies by default; its author may
//! consciously expand the space to the 15th harmonic.
//!
//! All functions here are pure so storage engines, the scheduler and clients
//! share one definition of "active", "expired" and "full".

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::MatchStatus;

/// The 46Hz brand resonance (7th harmonic, ~45.9Hz).
pub const BRAND_HARMONIC: u32 = 7;

/// Why a claim attempt was refused. Wire values are stable API error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, thiserror::Error)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClaimError {
    #[error("letter not found")]
    NotFound,
    #[error("authors cannot reply to their own letter")]
    CannotReplyOwnLetter,
    /// The responder said they are 14 to 17 (or is a counselor's row): the
    /// peer pool is not theirs to answer.
    #[error("this responder may not answer peer letters")]
    #[serde(rename = "MINOR_PEER_REPLY")]
    MinorResponder,
    #[error("letter is not eligible for peer replies")]
    IneligibleLetter,
    #[error("responder already replied to this letter")]
    AlreadyReplied,
    #[error("letter reached its harmonic reply cap")]
    ResonanceLimitReached,
    #[error("another peer currently holds the reply lease")]
    LockedByAnother,
}

impl ClaimError {
    pub const fn code(self) -> &'static str {
        match self {
            ClaimError::NotFound => "NOT_FOUND",
            ClaimError::CannotReplyOwnLetter => "CANNOT_REPLY_OWN_LETTER",
            ClaimError::MinorResponder => "MINOR_PEER_REPLY",
            ClaimError::IneligibleLetter => "INELIGIBLE_LETTER",
            ClaimError::AlreadyReplied => "ALREADY_REPLIED",
            ClaimError::ResonanceLimitReached => "RESONANCE_LIMIT_REACHED",
            ClaimError::LockedByAnother => "LOCKED_BY_ANOTHER",
        }
    }
}

/// A granted (or refreshed) lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimGrant {
    pub letter_id: String,
    pub lease_started_at: DateTime<Utc>,
    pub lease_expires_at: DateTime<Utc>,
    pub remaining_seconds: i64,
}

pub fn lease_duration(lease_minutes: u32) -> Duration {
    Duration::minutes(i64::from(lease_minutes))
}

/// A claim is expired once `now - created_at >= lease`.
pub fn is_claim_expired(created_at: DateTime<Utc>, now: DateTime<Utc>, lease_minutes: u32) -> bool {
    now - created_at >= lease_duration(lease_minutes)
}

/// An `OFFERED` match whose lease window is still open.
pub fn is_active_claim(
    status: MatchStatus,
    created_at: DateTime<Utc>,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> bool {
    status == MatchStatus::Offered && !is_claim_expired(created_at, now, lease_minutes)
}

/// Whole seconds left on a lease, floored at zero.
pub fn remaining_lease_seconds(
    created_at: DateTime<Utc>,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> i64 {
    let remaining = lease_duration(lease_minutes) - (now - created_at);
    remaining.num_seconds().max(0)
}

pub fn lease_expires_at(created_at: DateTime<Utc>, lease_minutes: u32) -> DateTime<Utc> {
    created_at + lease_duration(lease_minutes)
}

/// Is the letter's resonance capacity full?
pub fn is_resonance_full(active_reply_count: i64, max_replies: i32) -> bool {
    active_reply_count >= i64::from(max_replies)
}

/// Only the author may expand, and only while below the expanded harmonic.
pub fn can_expand_resonance(
    author_id: &str,
    user_id: &str,
    max_replies: i32,
    expanded_max_replies: i32,
) -> bool {
    author_id == user_id && max_replies < expanded_max_replies
}

/// Resonance meter node labels. Schumann peaks are non-linear standing waves,
/// not `7.83 × n`: mode 7 settles at ~45.9Hz (the 46Hz brand node).
pub const RESONANCE_NODE_LABELS: [&str; 15] = [
    "7.8Hz", "14.3Hz", "20.8Hz", "27.3Hz", "33.8Hz", "39.0Hz", "45.9Hz", "52.4Hz", "58.9Hz",
    "65.4Hz", "71.9Hz", "78.4Hz", "84.9Hz", "91.4Hz", "97.9Hz",
];

/// Label for resonance meter node `n` (1-based), clamped to the 15th harmonic.
pub fn resonance_node_label(node: usize) -> &'static str {
    RESONANCE_NODE_LABELS[node.clamp(1, RESONANCE_NODE_LABELS.len()) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 2, 9, 0, 0).unwrap()
    }

    #[test]
    fn lease_expires_exactly_at_boundary() {
        let start = t0();
        assert!(!is_claim_expired(start, start + Duration::seconds(899), 15));
        assert!(is_claim_expired(start, start + Duration::minutes(15), 15));
        assert!(is_active_claim(
            MatchStatus::Offered,
            start,
            start + Duration::minutes(14),
            15
        ));
        assert!(!is_active_claim(MatchStatus::Skipped, start, start, 15));
    }

    #[test]
    fn remaining_seconds_floor_at_zero() {
        let start = t0();
        assert_eq!(remaining_lease_seconds(start, start, 15), 900);
        assert_eq!(
            remaining_lease_seconds(start, start + Duration::seconds(61), 15),
            839
        );
        assert_eq!(
            remaining_lease_seconds(start, start + Duration::hours(2), 15),
            0
        );
        assert_eq!(lease_expires_at(start, 15), start + Duration::minutes(15));
    }

    #[test]
    fn harmonic_caps() {
        assert!(!is_resonance_full(6, 7));
        assert!(is_resonance_full(7, 7));
        assert!(!is_resonance_full(7, 15));
        assert!(is_resonance_full(15, 15));
        assert!(can_expand_resonance("a", "a", 7, 15));
        assert!(!can_expand_resonance("a", "b", 7, 15));
        assert!(!can_expand_resonance("a", "a", 15, 15));
    }

    #[test]
    fn claim_error_codes_are_stable() {
        assert_eq!(ClaimError::LockedByAnother.code(), "LOCKED_BY_ANOTHER");
        assert_eq!(
            serde_json::to_string(&ClaimError::ResonanceLimitReached).unwrap(),
            "\"RESONANCE_LIMIT_REACHED\""
        );
    }

    #[test]
    fn harmonic_labels() {
        assert_eq!(resonance_node_label(1), "7.8Hz");
        assert_eq!(resonance_node_label(BRAND_HARMONIC as usize), "45.9Hz");
        assert_eq!(resonance_node_label(99), "97.9Hz");
    }
}
