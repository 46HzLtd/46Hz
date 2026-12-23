//! Safety routing: where a confirmed letter or a submitted reply goes based on
//! its risk level.

use crate::domain::{LetterPool, LetterStatus, ReplyStatus, RiskLevel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LetterRouting {
    pub submit_status: LetterStatus,
    pub can_enter_peer_pool: bool,
    pub show_support_resources: bool,
}

/// Every confirmed letter waits for a human moderator: as `PENDING`, or as
/// `ROUTED_TO_SUPPORT` when the risk screen shows its writer the support
/// resources first. Only a person rejects a letter, so BLOCKED routes like HIGH
/// ([`RiskLevel::for_letter`]).
pub const fn letter_routing(risk: RiskLevel) -> LetterRouting {
    match risk {
        RiskLevel::Normal => LetterRouting {
            submit_status: LetterStatus::Pending,
            can_enter_peer_pool: true,
            show_support_resources: false,
        },
        RiskLevel::Sensitive => LetterRouting {
            submit_status: LetterStatus::Pending,
            can_enter_peer_pool: false,
            show_support_resources: false,
        },
        RiskLevel::High | RiskLevel::Blocked => LetterRouting {
            submit_status: LetterStatus::RoutedToSupport,
            can_enter_peer_pool: false,
            show_support_resources: true,
        },
    }
}

/// Where a submitted reply goes after the automatic screen. Replies have no
/// support status of their own: a NORMAL, SENSITIVE or HIGH reply waits for a
/// moderator (`PENDING`), and a BLOCKED one is rejected outright. A HIGH reply
/// is delivered only when a moderator approves it with a lower risk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyRouting {
    pub submit_status: ReplyStatus,
    /// The writer is shown the support resources instead of "submitted".
    pub show_support_resources: bool,
    /// Staff get a `moderation.alert` and the origin becomes troubling.
    pub alert: bool,
}

pub const fn reply_routing(risk: RiskLevel) -> ReplyRouting {
    match risk {
        RiskLevel::Normal | RiskLevel::Sensitive => ReplyRouting {
            submit_status: ReplyStatus::Pending,
            show_support_resources: false,
            alert: false,
        },
        RiskLevel::High => ReplyRouting {
            submit_status: ReplyStatus::Pending,
            show_support_resources: true,
            alert: true,
        },
        RiskLevel::Blocked => ReplyRouting {
            submit_status: ReplyStatus::Rejected,
            show_support_resources: true,
            alert: true,
        },
    }
}

/// Whether approving a reply at `risk` needs the moderator to name a lower
/// risk (NORMAL or SENSITIVE): no reply is delivered at HIGH or BLOCKED.
/// (A BLOCKED reply is already rejected, so in practice it is the HIGH ones;
/// replies from before screening have no risk.) The storage layer refuses
/// such an approval with this same rule.
pub const fn reply_approval_needs_lower_risk(risk: Option<RiskLevel>) -> bool {
    matches!(risk, Some(RiskLevel::High | RiskLevel::Blocked))
}

/// Whether approving a letter needs the moderator to name NORMAL: a peer-pool
/// letter reaches the people who reply only at NORMAL ([`is_peer_matchable`]),
/// so an approval at any other risk would leave it approved and seen by
/// nobody. A counselor-pool letter is answered at every risk. The storage
/// layer refuses such an approval with this same rule; taking an approved
/// letter back out of the pool (a risk-only change) stays possible.
pub const fn letter_approval_needs_normal_risk(pool: LetterPool, risk: RiskLevel) -> bool {
    matches!(pool, LetterPool::Peer) && !matches!(risk, RiskLevel::Normal)
}

/// Only approved, normal-risk letters ever reach peers.
pub const fn is_peer_matchable(status: LetterStatus, risk: RiskLevel) -> bool {
    matches!(status, LetterStatus::Approved) && matches!(risk, RiskLevel::Normal)
}

pub const fn should_show_support_resources(risk: RiskLevel) -> bool {
    matches!(risk, RiskLevel::High | RiskLevel::Blocked)
}

pub const fn should_mask_letter_content(status: LetterStatus, risk: RiskLevel) -> bool {
    !matches!(risk, RiskLevel::Normal)
        || matches!(
            status,
            LetterStatus::RoutedToSupport | LetterStatus::Rejected
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_letter_is_rejected_by_its_risk() {
        assert_eq!(
            letter_routing(RiskLevel::Normal).submit_status,
            LetterStatus::Pending
        );
        assert!(letter_routing(RiskLevel::Normal).can_enter_peer_pool);
        assert_eq!(
            letter_routing(RiskLevel::Sensitive).submit_status,
            LetterStatus::Pending
        );
        assert!(!letter_routing(RiskLevel::Sensitive).can_enter_peer_pool);
        assert_eq!(
            letter_routing(RiskLevel::High).submit_status,
            LetterStatus::RoutedToSupport
        );
        assert!(letter_routing(RiskLevel::High).show_support_resources);
        assert_eq!(
            letter_routing(RiskLevel::Blocked),
            letter_routing(RiskLevel::High)
        );
        for risk in RiskLevel::ALL.iter().copied() {
            assert_ne!(letter_routing(risk).submit_status, LetterStatus::Rejected);
        }
    }

    #[test]
    fn reply_routing_matrix() {
        let normal = reply_routing(RiskLevel::Normal);
        assert_eq!(normal.submit_status, ReplyStatus::Pending);
        assert!(!normal.show_support_resources && !normal.alert);
        let sensitive = reply_routing(RiskLevel::Sensitive);
        assert_eq!(sensitive.submit_status, ReplyStatus::Pending);
        assert!(!sensitive.show_support_resources && !sensitive.alert);
        let high = reply_routing(RiskLevel::High);
        assert_eq!(high.submit_status, ReplyStatus::Pending);
        assert!(high.show_support_resources && high.alert);
        let blocked = reply_routing(RiskLevel::Blocked);
        assert_eq!(blocked.submit_status, ReplyStatus::Rejected);
        assert!(blocked.show_support_resources && blocked.alert);

        assert!(reply_approval_needs_lower_risk(Some(RiskLevel::High)));
        assert!(reply_approval_needs_lower_risk(Some(RiskLevel::Blocked)));
        for risk in [None, Some(RiskLevel::Normal), Some(RiskLevel::Sensitive)] {
            assert!(!reply_approval_needs_lower_risk(risk), "{risk:?}");
        }
    }

    #[test]
    fn a_peer_letter_is_approved_only_at_normal() {
        for risk in RiskLevel::ALL.iter().copied() {
            // Whatever the rule lets through is what peers can see.
            assert_eq!(
                letter_approval_needs_normal_risk(LetterPool::Peer, risk),
                !is_peer_matchable(LetterStatus::Approved, risk),
                "{risk:?}"
            );
            assert!(
                !letter_approval_needs_normal_risk(LetterPool::Counselor, risk),
                "counselors answer at {risk:?}"
            );
        }
    }

    #[test]
    fn peer_matching_requires_approved_normal() {
        assert!(is_peer_matchable(LetterStatus::Approved, RiskLevel::Normal));
        assert!(!is_peer_matchable(
            LetterStatus::Approved,
            RiskLevel::Sensitive
        ));
        assert!(!is_peer_matchable(LetterStatus::Pending, RiskLevel::Normal));
    }

    #[test]
    fn masking_rules() {
        assert!(should_mask_letter_content(
            LetterStatus::Approved,
            RiskLevel::High
        ));
        assert!(should_mask_letter_content(
            LetterStatus::Rejected,
            RiskLevel::Normal
        ));
        assert!(!should_mask_letter_content(
            LetterStatus::Approved,
            RiskLevel::Normal
        ));
        assert!(should_show_support_resources(RiskLevel::Blocked));
        assert!(!should_show_support_resources(RiskLevel::Sensitive));
    }
}
