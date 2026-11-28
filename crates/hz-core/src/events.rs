//! Real-time events fanned out over Server-Sent Events to Web and MAUI.
//!
//! Producers (claim handlers, the scheduler daemons, moderation) publish
//! [`HzEvent`]s on an [`EventBus`]; the SSE layer filters each event per
//! subscriber with [`HzEvent::is_visible_to`]. Payloads never carry letter
//! text or another user's identifiers.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use utoipa::ToSchema;

use crate::domain::{MatchStatus, RiskLevel, StaffRole};

/// Who is listening on a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Audience {
    User {
        user_id: String,
    },
    /// An ADMIN: every event, the counselor pool's included.
    Admin,
    /// A MODERATOR: every event except the counselor pool's.
    Moderator,
    /// A COUNSELOR: only the counselor pool's events (`counsel.letter`); no
    /// moderation alert, lease or arrival of peer letters.
    Counselor,
}

impl Audience {
    /// The audience of a staff account with this role.
    pub const fn staff(role: StaffRole) -> Self {
        match role {
            StaffRole::Admin => Audience::Admin,
            StaffRole::Moderator => Audience::Moderator,
            StaffRole::Counselor => Audience::Counselor,
        }
    }

    pub const fn is_staff(&self) -> bool {
        !matches!(self, Audience::User { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", content = "data")]
pub enum HzEvent {
    /// A reply lease changed (claimed, refreshed, released, expired, responded).
    #[serde(rename = "lease.updated")]
    LeaseUpdated(LeaseUpdated),
    /// A letter's Schumann delivery buffer matured: it is now visible in the peer pool.
    #[serde(rename = "letter.available")]
    LetterAvailable(LetterAvailable),
    /// An approved reply matured and arrived in its letter author's inbox.
    #[serde(rename = "reply.delivered")]
    ReplyDelivered(ReplyDelivered),
    /// Staff-only alert (e.g. a HIGH/BLOCKED letter was just routed).
    #[serde(rename = "moderation.alert")]
    ModerationAlert(ModerationAlert),
    /// Counselors (and ADMIN) only: a letter of someone aged 14 to 17 was
    /// confirmed into the counselor pool.
    #[serde(rename = "counsel.letter")]
    CounselLetter(CounselLetter),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LeaseUpdated {
    pub letter_id: String,
    pub status: MatchStatus,
    /// Present while the lease is `OFFERED`.
    pub expires_at: Option<DateTime<Utc>>,
    /// The lease holder; used only for routing, never serialized to others.
    #[serde(skip)]
    pub responder_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LetterAvailable {
    pub letter_id: String,
    pub available_at: DateTime<Utc>,
    #[serde(skip)]
    pub author_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyDelivered {
    pub letter_id: String,
    pub reply_id: String,
    pub delivered_at: DateTime<Utc>,
    #[serde(skip)]
    pub letter_author_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModerationAlert {
    pub target_type: String,
    pub target_id: String,
    pub risk_level: RiskLevel,
    pub action: String,
    pub at: DateTime<Utc>,
}

/// `counsel.letter`: carries no text and nothing about the author.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounselLetter {
    pub letter_id: String,
    pub risk_level: RiskLevel,
    pub at: DateTime<Utc>,
}

impl HzEvent {
    /// SSE `event:` name.
    pub const fn name(&self) -> &'static str {
        match self {
            HzEvent::LeaseUpdated(_) => "lease.updated",
            HzEvent::LetterAvailable(_) => "letter.available",
            HzEvent::ReplyDelivered(_) => "reply.delivered",
            HzEvent::ModerationAlert(_) => "moderation.alert",
            HzEvent::CounselLetter(_) => "counsel.letter",
        }
    }

    /// Letter this event concerns (for `/api/v1/events/letters/{id}` streams).
    pub fn letter_id(&self) -> Option<&str> {
        match self {
            HzEvent::LeaseUpdated(e) => Some(&e.letter_id),
            HzEvent::LetterAvailable(e) => Some(&e.letter_id),
            HzEvent::ReplyDelivered(e) => Some(&e.letter_id),
            HzEvent::ModerationAlert(e) if e.target_type == "LETTER" => Some(&e.target_id),
            HzEvent::ModerationAlert(_) => None,
            HzEvent::CounselLetter(e) => Some(&e.letter_id),
        }
    }

    /// Visibility rules: lease updates go to every user (peers need to know a
    /// letter became free or locked) but carry no responder identity; arrivals
    /// go to the owning author; moderation alerts go to ADMIN and MODERATOR
    /// only; the counselor pool's events go to ADMIN and COUNSELOR only.
    pub fn is_visible_to(&self, audience: &Audience) -> bool {
        match (self, audience) {
            (_, Audience::Admin) => true,
            (HzEvent::CounselLetter(_), Audience::Counselor) => true,
            (_, Audience::Counselor) => false,
            (HzEvent::CounselLetter(_), _) => false,
            (_, Audience::Moderator) => true,
            (HzEvent::ModerationAlert(_), Audience::User { .. }) => false,
            (HzEvent::LeaseUpdated(_), Audience::User { .. }) => true,
            (HzEvent::LetterAvailable(_), Audience::User { .. }) => true,
            (HzEvent::ReplyDelivered(e), Audience::User { user_id }) => {
                &e.letter_author_id == user_id
            }
        }
    }

    /// JSON payload for the SSE `data:` line.
    pub fn data_json(&self) -> String {
        let value = match self {
            HzEvent::LeaseUpdated(e) => serde_json::to_value(e),
            HzEvent::LetterAvailable(e) => serde_json::to_value(e),
            HzEvent::ReplyDelivered(e) => serde_json::to_value(e),
            HzEvent::ModerationAlert(e) => serde_json::to_value(e),
            HzEvent::CounselLetter(e) => serde_json::to_value(e),
        };
        value.map(|v| v.to_string()).unwrap_or_else(|_| "{}".into())
    }
}

/// Process-wide broadcast bus. Cloning is cheap; slow subscribers lag (and
/// should resync) instead of blocking producers.
#[derive(Debug, Clone)]
pub struct EventBus {
    sender: broadcast::Sender<HzEvent>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(16));
        Self { sender }
    }

    /// Publishes to current subscribers; returns how many received it.
    pub fn publish(&self, event: HzEvent) -> usize {
        self.sender.send(event).unwrap_or(0)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HzEvent> {
        self.sender.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delivered(author: &str) -> HzEvent {
        HzEvent::ReplyDelivered(ReplyDelivered {
            letter_id: "l1".into(),
            reply_id: "r1".into(),
            delivered_at: Utc::now(),
            letter_author_id: author.into(),
        })
    }

    #[test]
    fn visibility_rules() {
        let me = Audience::User {
            user_id: "u1".into(),
        };
        let other = Audience::User {
            user_id: "u2".into(),
        };
        assert!(delivered("u1").is_visible_to(&me));
        assert!(!delivered("u1").is_visible_to(&other));
        assert!(delivered("u1").is_visible_to(&Audience::Admin));
        assert!(delivered("u1").is_visible_to(&Audience::Moderator));
        assert!(!delivered("u1").is_visible_to(&Audience::Counselor));
        let alert = HzEvent::ModerationAlert(ModerationAlert {
            target_type: "LETTER".into(),
            target_id: "l1".into(),
            risk_level: RiskLevel::High,
            action: "SAFETY_ROUTED".into(),
            at: Utc::now(),
        });
        assert!(!alert.is_visible_to(&me));
        assert!(alert.is_visible_to(&Audience::Admin));
        assert!(alert.is_visible_to(&Audience::Moderator));
        assert!(!alert.is_visible_to(&Audience::Counselor));
        assert_eq!(alert.letter_id(), Some("l1"));
        let lease = HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: "l1".into(),
            status: MatchStatus::Offered,
            expires_at: None,
            responder_id: "u2".into(),
        });
        assert!(lease.is_visible_to(&me));
        assert!(!lease.is_visible_to(&Audience::Counselor));
    }

    #[test]
    fn counsel_letters_reach_counselors_and_admins_only() {
        let counsel = HzEvent::CounselLetter(CounselLetter {
            letter_id: "l9".into(),
            risk_level: RiskLevel::High,
            at: Utc::now(),
        });
        assert_eq!(counsel.name(), "counsel.letter");
        assert_eq!(counsel.letter_id(), Some("l9"));
        assert!(counsel.is_visible_to(&Audience::Admin));
        assert!(counsel.is_visible_to(&Audience::Counselor));
        assert!(!counsel.is_visible_to(&Audience::Moderator));
        assert!(!counsel.is_visible_to(&Audience::User {
            user_id: "u1".into()
        }));
        let json: serde_json::Value = serde_json::from_str(&counsel.data_json()).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["at", "letterId", "riskLevel"]);
        for (role, audience) in [
            (StaffRole::Admin, Audience::Admin),
            (StaffRole::Moderator, Audience::Moderator),
            (StaffRole::Counselor, Audience::Counselor),
        ] {
            assert_eq!(Audience::staff(role), audience);
            assert!(audience.is_staff());
        }
        assert!(
            !Audience::User {
                user_id: "u".into()
            }
            .is_staff()
        );
    }

    #[test]
    fn payloads_never_leak_user_ids() {
        let lease = HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: "l1".into(),
            status: MatchStatus::Offered,
            expires_at: Some(Utc::now()),
            responder_id: "secret-user".into(),
        });
        let json = lease.data_json();
        assert!(json.contains("\"letterId\":\"l1\""));
        assert!(json.contains("\"status\":\"OFFERED\""));
        assert!(!json.contains("secret-user"));
        assert!(
            !delivered("secret-author")
                .data_json()
                .contains("secret-author")
        );
        assert_eq!(lease.name(), "lease.updated");
    }

    #[tokio::test]
    async fn bus_fans_out() {
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        assert_eq!(bus.publish(delivered("u1")), 1);
        assert_eq!(rx.recv().await.unwrap().name(), "reply.delivered");
    }
}
