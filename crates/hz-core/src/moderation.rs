//! Moderation state machines, trust scoring and the audit-event vocabulary.
//!
//! Audit `reason` strings are stable English *data* (an immutable trail shown
//! raw to staff and exported in compliance packets), not user-facing copy;
//! clients localize by `action` code.

use crate::domain::{LetterStatus, ReplyStatus};

/// The transitions staff may make. Self-transitions are handled by callers
/// (a staff risk-only change keeps the status). A `DRAFT` belongs to its writer
/// alone: only the writer sends it, and nothing returns to it.
pub const fn can_transition_letter(from: LetterStatus, to: LetterStatus) -> bool {
    use LetterStatus::*;
    matches!(
        (from, to),
        (Pending, Approved | Rejected | RoutedToSupport)
            | (Approved, Rejected)
            | (RoutedToSupport, Approved | Rejected)
    )
}

pub const fn can_transition_reply(from: ReplyStatus, to: ReplyStatus) -> bool {
    use ReplyStatus::*;
    matches!(
        (from, to),
        (Pending, Approved | Rejected) | (Approved, Rejected)
    )
}

/// Feedback flags left by a letter author on an approved reply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FeedbackSignals {
    pub felt_understood: bool,
    pub helpful: bool,
    pub too_judgmental: bool,
    pub too_much_advice: bool,
    pub reported: bool,
}

impl FeedbackSignals {
    /// Trust delta in [-16, +7].
    pub const fn delta(self) -> i32 {
        (if self.felt_understood { 4 } else { 0 }) + (if self.helpful { 3 } else { 0 })
            - (if self.too_judgmental { 5 } else { 0 })
            - (if self.too_much_advice { 3 } else { 0 })
            - (if self.reported { 8 } else { 0 })
    }
}

pub const TRUST_MIN: i32 = 0;
pub const TRUST_MAX: i32 = 100;
pub const TRUST_DEFAULT: i32 = 50;

/// Trust score penalty when a submitted reply is `BLOCKED`. Servers before
/// 2026-12 took it for a letter too.
pub const TRUST_DELTA_BLOCKED_CONTENT: i32 = -15;
/// Trust score penalty when a moderator rejects a letter or reply as spam.
pub const TRUST_DELTA_SPAM_REJECTED: i32 = -8;
/// Trust score penalty when a moderator rejects a letter or reply (non-spam).
pub const TRUST_DELTA_MOD_REJECTED: i32 = -5;
/// Gentle recovery when a letter or reply is approved while the writer's
/// trust score is below the neutral baseline (`TRUST_DEFAULT`).
pub const TRUST_DELTA_APPROVED_RECOVERY: i32 = 1;
/// Trust restoration when a moderator restores what a server rejected on its
/// own (reversing `TRUST_DELTA_BLOCKED_CONTENT`): a reply blocked when it was
/// submitted, or a letter blocked by a server before 2026-12. A letter that a
/// person rejected gets `TRUST_DELTA_MOD_REJECTED` back; a reply the masking
/// queue rejected cost its writer nothing and gets nothing.
pub const TRUST_DELTA_FALSE_POSITIVE_RESTORED: i32 = 15;

/// `clamp(TRUST_MIN, TRUST_MAX, current + delta)`.
pub fn apply_trust_delta(current: i32, delta: i32) -> i32 {
    current.saturating_add(delta).clamp(TRUST_MIN, TRUST_MAX)
}

/// Gently recovers a below-baseline trust score by `+1` on moderator approval,
/// without inflating scores already at or above `TRUST_DEFAULT` (scores above
/// `TRUST_DEFAULT` come only from positive peer feedback).
pub fn recover_trust_on_approval(current: i32) -> i32 {
    if current < TRUST_DEFAULT {
        (current + TRUST_DELTA_APPROVED_RECOVERY).min(TRUST_DEFAULT)
    } else {
        current
    }
}

/// Explicit moderator recovery of an auto-rejected `BLOCKED` letter that turned
/// out to be a false positive (e.g. figurative venting). Normal moderation
/// (`can_transition_letter`) continues to forbid `Rejected -> Approved`; only
/// this explicit action allows `Rejected + Blocked -> Approved + (Normal|Sensitive)`.
pub const fn can_restore_blocked_letter(
    from: LetterStatus,
    current_risk: crate::domain::RiskLevel,
    to: LetterStatus,
    next_risk: crate::domain::RiskLevel,
) -> bool {
    use crate::domain::RiskLevel as R;
    matches!(
        (from, current_risk, to, next_risk),
        (
            LetterStatus::Rejected,
            R::Blocked,
            LetterStatus::Approved,
            R::Normal | R::Sensitive
        )
    )
}

/// The same recovery for a reply: only the automatic screen leaves one at
/// `REJECTED` + `BLOCKED` (a moderator's rejection keeps the screened risk, and
/// a moderator never names `BLOCKED`), so status and risk together tell its
/// decision from a person's. Normal moderation (`can_transition_reply`)
/// continues to forbid `Rejected -> Approved`.
pub const fn can_restore_blocked_reply(
    from: ReplyStatus,
    current_risk: Option<crate::domain::RiskLevel>,
    next_risk: crate::domain::RiskLevel,
) -> bool {
    use crate::domain::RiskLevel as R;
    matches!(
        (from, current_risk, next_risk),
        (
            ReplyStatus::Rejected,
            Some(R::Blocked),
            R::Normal | R::Sensitive
        )
    )
}

/// `clamp(0, 100, current + delta)`.
pub fn next_responder_trust_score(current: i32, signals: FeedbackSignals) -> i32 {
    apply_trust_delta(current, signals.delta())
}

/// Stable audit action codes written to `moderation_events.action`.
pub mod action {
    pub const SUBMITTED: &str = "SUBMITTED";
    pub const SAFETY_ROUTED: &str = "SAFETY_ROUTED";
    pub const ADMIN_MODERATED: &str = "ADMIN_MODERATED";
    pub const MODERATOR_MODERATED: &str = "MODERATOR_MODERATED";
    pub const RISK_OVERRIDDEN: &str = "RISK_OVERRIDDEN";
    pub const MODERATOR_RISK_OVERRIDDEN: &str = "MODERATOR_RISK_OVERRIDDEN";
    pub const RESONANCE_EXPANDED: &str = "RESONANCE_EXPANDED";
    pub const DELETED_BY_AUTHOR: &str = "DELETED_BY_AUTHOR";
    /// The purge daemon deleted the letter because its mailbox had no device
    /// session for `expiredMailboxLetterDays` after the last one ended.
    pub const DELETED_MAILBOX_EXPIRED: &str = "DELETED_MAILBOX_EXPIRED";
    /// A letter or reply went because its writer's whole mailbox was deleted.
    pub const DELETED_WITH_MAILBOX: &str = "DELETED_WITH_MAILBOX";
    /// The mailbox itself (target `USER`): deleted by the person or, after
    /// `mailboxRetentionMonths` without a session, by the purge daemon (both
    /// `SYSTEM`; the reason tells them apart), or by an admin on request.
    pub const MAILBOX_DELETED: &str = "MAILBOX_DELETED";
    pub const DESIRED_REPLY_TYPE_UPDATED: &str = "DESIRED_REPLY_TYPE_UPDATED";
    pub const MIGRATION_CODE_REGENERATED: &str = "MIGRATION_CODE_REGENERATED";
    /// The person agreed to a newer wording of the consent to the processing
    /// of sensitive information (target `USER`; the statuses are the versions
    /// before and after).
    pub const CONSENT_RENEWED: &str = "CONSENT_RENEWED";
    pub const REPORTED: &str = "REPORTED";
    /// The writer of a reported reply deleted it (target: the writer, a
    /// `USER`). The report leaves the staff list with the reply, so this is
    /// what tells staff whose it was.
    pub const REPORTED_REPLY_DELETED: &str = "REPORTED_REPLY_DELETED";
    pub const SUSPENDED: &str = "SUSPENDED";
    pub const UNSUSPENDED: &str = "UNSUSPENDED";
    pub const RESOURCE_SAVED: &str = "RESOURCE_SAVED";
    pub const RESOURCE_DELETED: &str = "RESOURCE_DELETED";
    pub const SYSTEM_SETTINGS_UPDATED: &str = "SYSTEM_SETTINGS_UPDATED";
    pub const SYSTEM_SETTINGS_RESET: &str = "SYSTEM_SETTINGS_RESET";
    /// A counselor answered a counselor-pool letter from the staff console
    /// (on the reply, and on the letter when the reply approved it).
    pub const COUNSELOR_REPLIED: &str = "COUNSELOR_REPLIED";
    /// A moderator explicitly restored a `REJECTED` + `BLOCKED` letter or reply
    /// as a false positive (`APPROVED` with `NORMAL` or `SENSITIVE` risk).
    pub const FALSE_POSITIVE_RESTORED: &str = "FALSE_POSITIVE_RESTORED";
    /// Staff set a person's trust score (target `USER`; the statuses are the
    /// scores before and after). The same score twice means it was reviewed
    /// and kept.
    pub const TRUST_SCORE_CORRECTED: &str = "TRUST_SCORE_CORRECTED";
}

/// Canonical audit reasons (byte-identical to v0.2.2 where they existed).
pub mod reason {
    use crate::settings::EditableSystemSettings;

    pub const LETTER_SUBMITTED: &str = "Writer confirmed the AI-processed letter.";
    pub const LETTER_SAFETY_ROUTED: &str = "Risk routing kept the letter out of peer matching.";
    pub const LETTER_DELETED_BY_AUTHOR: &str = "Author chose to permanently delete their letter.";
    pub const REPLY_DELETED_BY_WRITER: &str = "The person who wrote the reply deleted it.";
    pub const REPORTED_REPLY_DELETED: &str =
        "A reply this person wrote had been reported when they deleted it.";
    pub const LETTER_DELETED_MAILBOX_EXPIRED: &str = "The mailbox stayed without a device session past the retention period; its letters were deleted.";
    pub const DELETED_WITH_MAILBOX: &str =
        "Deleted together with the mailbox of the person who wrote it.";
    pub const MAILBOX_DELETED_BY_OWNER: &str =
        "The person deleted their mailbox and everything they wrote.";
    pub const MAILBOX_DELETED_UNUSED: &str = "Nothing was left in the mailbox and it stayed without a device session past the retention period.";
    pub const REPLY_SUBMITTED: &str = "Responder confirmed AI-coached reply.";
    pub const REPLY_SAFETY_ROUTED: &str =
        "Risk screening held the reply from delivery and showed its writer support resources.";
    pub const COUNSELOR_REPLIED: &str = "A counselor answered the letter from the staff console; it is delivered after the usual delay.";
    pub const COUNSELOR_APPROVED_LETTER: &str =
        "A counselor's reply approved the pending counselor-pool letter.";
    pub const MIGRATION_CODE_REGENERATED: &str = "User regenerated migration code to prevent credential leakage or unauthorized account transfer.";
    pub const CONSENT_RENEWED: &str =
        "The person agreed to the new wording of the consent to process sensitive information.";
    pub const RISK_OVERRIDE_DEFAULT: &str = "Risk override";
    pub const ADMIN_SUSPENSION_DEFAULT: &str = "Admin suspension";
    pub const SPAM_REJECTION_DEFAULT: &str = "Rejected as spam";
    pub const FALSE_POSITIVE_RESTORED_DEFAULT: &str =
        "Moderator confirmed false positive on blocked letter and restored it.";
    pub const SETTINGS_RESET: &str = "Restored system settings to factory default values";

    pub fn resonance_expanded(expanded_max_replies: i32) -> String {
        format!(
            "Author explicitly consented to expand resonance capacity to {expanded_max_replies} replies."
        )
    }

    pub fn desired_reply_type_updated(from: &str, to: &str) -> String {
        format!("Author updated desired reply type from {from} to {to}.")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn settings_updated(
        default_max: i32,
        expanded_max: i32,
        lease_minutes: u32,
        provider: &str,
        model: &str,
        cn_support: bool,
        origin_retention_months: u32,
        troubling_retention_months: u32,
        appeal_contact_note: Option<&str>,
    ) -> String {
        let cn = if cn_support { "ON" } else { "OFF" };
        match appeal_contact_note {
            Some(note) => format!(
                "Updated system settings (Replies: {default_max}->{expanded_max}, Lease: {lease_minutes}m, AI: {provider}/{model}, CN Support: {cn}, Origin retention: {origin_retention_months}m, Troubling retention: {troubling_retention_months}m, Appeal contact: {note})"
            ),
            None => format!(
                "Updated system settings (Replies: {default_max}->{expanded_max}, Lease: {lease_minutes}m, AI: {provider}/{model}, CN Support: {cn}, Origin retention: {origin_retention_months}m, Troubling retention: {troubling_retention_months}m)"
            ),
        }
    }

    /// Formats the system-settings audit trail message from the live snapshot,
    /// including both origin retention windows, any change/presence of the
    /// retention appeal contact and a change of the privacy-policy facts,
    /// without echoing free-form text.
    pub fn settings_updated_for(
        previous: Option<&EditableSystemSettings>,
        next: &EditableSystemSettings,
    ) -> String {
        let base = settings_updated_core(previous, next);
        let policy_changed =
            previous.is_some_and(|p| p.privacy_policy_facts() != next.privacy_policy_facts());
        if policy_changed && let Some(open) = base.strip_suffix(')') {
            return format!("{open}, Privacy policy: updated)");
        }
        base
    }

    fn settings_updated_core(
        previous: Option<&EditableSystemSettings>,
        next: &EditableSystemSettings,
    ) -> String {
        let prev_contact = previous.map(|p| p.retention_appeal_contact.trim());
        let next_contact = next.retention_appeal_contact.trim();
        let appeal_note = match prev_contact {
            Some(prev) if prev != next_contact => {
                if next_contact.is_empty() {
                    Some("cleared")
                } else {
                    Some("updated")
                }
            }
            _ if !next_contact.is_empty() => Some("set"),
            _ => None,
        };
        settings_updated(
            next.default_max_replies,
            next.expanded_max_replies,
            next.lease_duration_minutes,
            &next.ai_default_provider,
            &next.ai_model,
            next.enable_china_support_info,
            next.origin_retention_months,
            next.troubling_retention_months,
            appeal_note,
        )
    }
}

/// Stable category codes recorded in `origin_records.troubling_reason` and
/// `sealed_items.troubling_reason` across all §3.3 escalation paths.
pub mod troubling_reason {
    pub const LETTER_CONFIRMED_HIGH_RISK: &str = "LETTER_CONFIRMED_HIGH_RISK";
    pub const LETTER_CONFIRMED_BLOCKED: &str = "LETTER_CONFIRMED_BLOCKED";
    pub const LETTER_REJECTED: &str = "LETTER_REJECTED";
    pub const LETTER_HIGH_RISK: &str = "LETTER_HIGH_RISK";
    pub const LETTER_RISK_OVERRIDDEN: &str = "LETTER_RISK_OVERRIDDEN";
    pub const REPLY_REJECTED: &str = "REPLY_REJECTED";
    pub const REPLY_REPORTED: &str = "REPLY_REPORTED";
    /// The automatic screen found a submitted reply HIGH risk.
    pub const REPLY_SUBMITTED_HIGH_RISK: &str = "REPLY_SUBMITTED_HIGH_RISK";
    /// The automatic screen blocked a submitted reply.
    pub const REPLY_SUBMITTED_BLOCKED: &str = "REPLY_SUBMITTED_BLOCKED";
    /// The reasons the reply screen records on its own when a reply is
    /// submitted, with no human decision. They never make the parent letter
    /// troubling (its author's retention is not lengthened by a third
    /// party's screened text), and a later human decision on the reply (a
    /// rejection, a report, a suspension) records its own reason in their
    /// place.
    pub const AUTOMATIC_REPLY_REASONS: [&str; 2] =
        [REPLY_SUBMITTED_HIGH_RISK, REPLY_SUBMITTED_BLOCKED];
    pub const AUTHOR_SUSPENDED: &str = "AUTHOR_SUSPENDED";
    /// Not an escalation path: the reason stored with a sealed copy that is
    /// kept only because a preservation request covered what was deleted
    /// (`sealed_items.hold_only`). Such a copy is shown to nobody and goes
    /// when the request ends; no origin record ever carries this reason.
    pub const PRESERVATION_HOLD: &str = "PRESERVATION_HOLD";
    /// The same for the copy of one reply: the copy's id is the reply's, and its
    /// time is when the reply was written.
    pub const PRESERVATION_HOLD_REPLY: &str = "PRESERVATION_HOLD_REPLY";
    /// The same for one passage comment.
    pub const PRESERVATION_HOLD_COMMENT: &str = "PRESERVATION_HOLD_COMMENT";
}

/// `Match.match_reason` data strings.
pub mod match_reason {
    pub const RESPONDED: &str = "Matched by approved normal-risk letter availability.";

    pub fn reserved(lease_minutes: u32) -> String {
        format!("Reserved for reply ({lease_minutes}m lease)")
    }

    pub fn refreshed(lease_minutes: u32) -> String {
        format!("Refreshed reply lease ({lease_minutes}m lease)")
    }
}

/// `previousStatus`/`newStatus` encoding for letter moderation: `STATUS/RISK`.
pub fn status_risk_label(status: LetterStatus, risk: crate::domain::RiskLevel) -> String {
    format!("{}/{}", status.as_str(), risk.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::EditableSystemSettings;
    use LetterStatus as L;

    #[test]
    fn staff_transitions_of_a_letter() {
        assert!(can_transition_letter(L::Pending, L::Approved));
        assert!(can_transition_letter(L::Pending, L::Rejected));
        assert!(!can_transition_letter(L::Approved, L::Pending));
        assert!(can_transition_letter(L::RoutedToSupport, L::Approved));
        assert!(can_transition_letter(L::RoutedToSupport, L::Rejected));
        assert!(!can_transition_letter(L::RoutedToSupport, L::Pending));
        assert!(!can_transition_letter(L::Rejected, L::Approved));
        assert!(!can_transition_letter(L::Pending, L::Pending));
        for s in LetterStatus::ALL {
            assert!(!can_transition_letter(*s, L::Draft));
            assert!(!can_transition_letter(L::Draft, *s), "a draft is private");
        }
    }

    #[test]
    fn reply_transitions_match_v0_2_2() {
        assert!(can_transition_reply(
            ReplyStatus::Pending,
            ReplyStatus::Approved
        ));
        assert!(can_transition_reply(
            ReplyStatus::Pending,
            ReplyStatus::Rejected
        ));
        assert!(can_transition_reply(
            ReplyStatus::Approved,
            ReplyStatus::Rejected
        ));
        assert!(!can_transition_reply(
            ReplyStatus::Approved,
            ReplyStatus::Pending
        ));
        assert!(!can_transition_reply(
            ReplyStatus::Rejected,
            ReplyStatus::Approved
        ));
    }

    #[test]
    fn trust_score_math() {
        let good = FeedbackSignals {
            felt_understood: true,
            helpful: true,
            ..Default::default()
        };
        assert_eq!(next_responder_trust_score(50, good), 57);
        let bad = FeedbackSignals {
            too_judgmental: true,
            too_much_advice: true,
            reported: true,
            ..Default::default()
        };
        assert_eq!(bad.delta(), -16);
        assert_eq!(next_responder_trust_score(2, bad), 0);
        assert_eq!(next_responder_trust_score(99, good), 100);
        assert_eq!(apply_trust_delta(50, TRUST_DELTA_BLOCKED_CONTENT), 35);
        assert_eq!(apply_trust_delta(5, TRUST_DELTA_BLOCKED_CONTENT), 0);
        assert_eq!(
            apply_trust_delta(95, TRUST_DELTA_FALSE_POSITIVE_RESTORED),
            100
        );
        assert_eq!(recover_trust_on_approval(20), 21);
        assert_eq!(recover_trust_on_approval(49), 50);
        assert_eq!(recover_trust_on_approval(50), 50);
        assert_eq!(recover_trust_on_approval(62), 62);
    }

    #[test]
    fn false_positive_restore_only_allows_rejected_blocked_to_approved_safe() {
        use crate::domain::RiskLevel as R;
        assert!(can_restore_blocked_letter(
            L::Rejected,
            R::Blocked,
            L::Approved,
            R::Normal
        ));
        assert!(can_restore_blocked_letter(
            L::Rejected,
            R::Blocked,
            L::Approved,
            R::Sensitive
        ));
        assert!(!can_restore_blocked_letter(
            L::Rejected,
            R::Blocked,
            L::Approved,
            R::High
        ));
        assert!(!can_restore_blocked_letter(
            L::Rejected,
            R::Blocked,
            L::Approved,
            R::Blocked
        ));
        assert!(!can_restore_blocked_letter(
            L::Rejected,
            R::Normal,
            L::Approved,
            R::Normal
        ));
        assert!(!can_restore_blocked_letter(
            L::Pending,
            R::Blocked,
            L::Approved,
            R::Normal
        ));
        assert!(!can_restore_blocked_letter(
            L::Rejected,
            R::Blocked,
            L::Pending,
            R::Normal
        ));
    }

    #[test]
    fn only_an_automatic_block_of_a_reply_is_restored() {
        use crate::domain::RiskLevel as R;
        use ReplyStatus as S;
        for next in [R::Normal, R::Sensitive] {
            assert!(can_restore_blocked_reply(
                S::Rejected,
                Some(R::Blocked),
                next
            ));
        }
        for next in [R::High, R::Blocked] {
            assert!(!can_restore_blocked_reply(
                S::Rejected,
                Some(R::Blocked),
                next
            ));
        }
        // A person's rejection keeps the screened risk, which is never BLOCKED.
        for risk in [None, Some(R::Normal), Some(R::Sensitive), Some(R::High)] {
            assert!(!can_restore_blocked_reply(S::Rejected, risk, R::Normal));
        }
        for from in [S::Pending, S::Approved] {
            assert!(!can_restore_blocked_reply(
                from,
                Some(R::Blocked),
                R::Normal
            ));
        }
        assert!(
            !can_transition_reply(S::Rejected, S::Approved),
            "the ordinary decision still cannot undo a rejection"
        );
    }

    #[test]
    fn audit_strings_are_stable() {
        assert_eq!(
            reason::resonance_expanded(15),
            "Author explicitly consented to expand resonance capacity to 15 replies."
        );
        assert_eq!(match_reason::reserved(15), "Reserved for reply (15m lease)");
        assert_eq!(
            status_risk_label(L::Approved, crate::domain::RiskLevel::Normal),
            "APPROVED/NORMAL"
        );
        let base = EditableSystemSettings::factory();
        assert_eq!(
            reason::settings_updated_for(Some(&base), &base),
            "Updated system settings (Replies: 7->15, Lease: 15m, AI: gemini/gemini-3.8-flash, CN Support: OFF, Origin retention: 3m, Troubling retention: 12m)"
        );
        let mut with_appeal = base.clone();
        with_appeal.origin_retention_months = 6;
        with_appeal.troubling_retention_months = 24;
        with_appeal.retention_appeal_contact = "privacy@46hz.kr".into();
        assert_eq!(
            reason::settings_updated_for(Some(&base), &with_appeal),
            "Updated system settings (Replies: 7->15, Lease: 15m, AI: gemini/gemini-3.8-flash, CN Support: OFF, Origin retention: 6m, Troubling retention: 24m, Appeal contact: updated)"
        );
        assert_eq!(
            reason::settings_updated_for(Some(&with_appeal), &base),
            "Updated system settings (Replies: 7->15, Lease: 15m, AI: gemini/gemini-3.8-flash, CN Support: OFF, Origin retention: 3m, Troubling retention: 12m, Appeal contact: cleared)"
        );
        // A change of the privacy-policy facts is noted, never their text.
        let mut with_policy = base.clone();
        with_policy.privacy_operator_name = "46Hz LLC".into();
        with_policy.privacy_ai_processing_region = "domestic".into();
        let note = reason::settings_updated_for(Some(&base), &with_policy);
        assert_eq!(
            note,
            "Updated system settings (Replies: 7->15, Lease: 15m, AI: gemini/gemini-3.8-flash, CN Support: OFF, Origin retention: 3m, Troubling retention: 12m, Privacy policy: updated)"
        );
        assert!(!note.contains("46Hz LLC"));
        let both = {
            let mut s = with_policy.clone();
            s.retention_appeal_contact = "privacy@46hz.kr".into();
            s
        };
        assert_eq!(
            reason::settings_updated_for(Some(&base), &both),
            "Updated system settings (Replies: 7->15, Lease: 15m, AI: gemini/gemini-3.8-flash, CN Support: OFF, Origin retention: 3m, Troubling retention: 12m, Appeal contact: updated, Privacy policy: updated)"
        );
        // Saving the same facts again, or a first snapshot, notes nothing.
        assert_eq!(
            reason::settings_updated_for(Some(&with_policy), &with_policy),
            reason::settings_updated_for(Some(&base), &base)
        );
        assert!(!reason::settings_updated_for(None, &with_policy).contains("Privacy policy"));
    }
}
