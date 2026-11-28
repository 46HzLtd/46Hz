//! SSE frame payloads (contract §5, spec-api §7.19). The `LetterAvailable`,
//! `ReplyDelivered` and `ModerationAlert` payload schemas come from
//! `hz_core::events`; `lease.updated` is built per recipient
//! ([`LeaseUpdatedFrame`]).

use chrono::{DateTime, Utc};
use hz_core::MatchStatus;
use hz_core::events::{Audience, LeaseUpdated};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `event: heartbeat` every 15 s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatEvent {
    #[schema(format = DateTime)]
    pub at: String,
}

/// `event: resync` (`{}`) when the stream lagged: clients refetch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ResyncEvent {}

/// `event: lease.updated`: a reply lease on the letter changed (claimed or
/// refreshed `OFFERED`, released `SKIPPED`, `EXPIRED`, `RESPONDED`), or the
/// letter left the peer pool (`EXPIRED`: moderated away or deleted, which
/// ends every lease on it). It never names the holder; `mine` tells each
/// recipient whether the update concerns its own lease. A composer holding
/// a lease treats a non-`OFFERED` update with `mine: true` as the end of its
/// lease; any other update only says the letter's availability changed
/// (pools refetch).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = LeaseUpdated)]
pub struct LeaseUpdatedFrame {
    pub letter_id: String,
    pub status: MatchStatus,
    /// Set while the lease is `OFFERED`, else `null`.
    #[schema(required = true)]
    pub expires_at: Option<DateTime<Utc>>,
    /// The update concerns the recipient's own lease (its holder, or every
    /// user for a letter-wide change). Always `false` on staff streams.
    pub mine: bool,
}

impl LeaseUpdatedFrame {
    /// Letter-wide updates are published without a holder (`responder_id`
    /// empty) and concern every lease on the letter.
    pub fn for_audience(lease: &LeaseUpdated, audience: &Audience) -> Self {
        let mine = matches!(audience, Audience::User { user_id }
            if lease.responder_id.is_empty() || *user_id == lease.responder_id);
        Self {
            letter_id: lease.letter_id.clone(),
            status: lease.status,
            expires_at: lease.expires_at,
            mine,
        }
    }
}

/// SSE `event:` names.
pub mod names {
    pub const HEARTBEAT: &str = "heartbeat";
    pub const RESYNC: &str = "resync";
    pub const DIAGNOSIS: &str = "diagnosis";
}
