//! Reply screening (schema 15): `SubmitReply.risk_level` is stored and
//! `hz_core::routing::reply_routing` decides the status (NORMAL, SENSITIVE and
//! HIGH wait for a moderator, BLOCKED is rejected); HIGH and BLOCKED escalate
//! the reply's origin to troubling and write `SAFETY_ROUTED`. A HIGH reply is
//! approved only with a lower risk. Migration 0015 adds the risk column and
//! drops the clear ASN columns of `origin_records`.

#[macro_use]
mod common;

use chrono::{DateTime, Utc};
use common::*;
use hz_core::lease::ClaimError;
use hz_core::moderation::{action, reason, troubling_reason};
use hz_core::{
    ActorRole, ModerationTargetType, OriginTargetType, OriginTier, Reply, ReplyStatus, RiskLevel,
    StaffRole,
};
use hz_storage::{
    AdminReplyQuery, CompletePendingReply, CorrectTrustScore, CorrectedTrustScore,
    DeleteLetterOutcome, ModerateReply, RestoreBlockedReply, SqlStorage, StorageEngine,
    StorageError, SubmitFeedback, testing,
};

dual!(
    reply_risk_routes_and_is_stored,
    approving_a_high_reply_needs_a_lower_risk,
    a_moderator_only_lowers_a_reply_risk_and_a_rejection_keeps_it,
    an_automatic_reply_escalation_never_keeps_the_letter,
    a_human_decision_on_a_screened_reply_still_keeps_the_letter,
    a_wrongly_blocked_reply_is_restored_with_the_trust_it_took,
    only_an_automatic_block_is_restored,
    a_restore_takes_no_place_from_someone_who_is_writing,
    staff_set_a_trust_score_and_the_audit_log_keeps_both,
    admin_reply_list_and_compliance_show_the_risk,
);

/// Claim + submit at `now` with the screen's result `risk`.
async fn submit_with(
    s: &SqlStorage,
    letter_id: &str,
    responder_id: &str,
    risk: RiskLevel,
    now: DateTime<Utc>,
) -> Reply {
    s.claim_letter_for_reply(letter_id, responder_id, now, LEASE)
        .await
        .expect("claim");
    let mut input = reply_input(letter_id, responder_id);
    input.risk_level = risk;
    input.origin.collected_at = now;
    s.submit_reply(input, now, LEASE)
        .await
        .expect("submit reply")
}

async fn reply_origin_tier(s: &SqlStorage, reply_id: &str) -> (OriginTier, Option<String>) {
    let records = s
        .list_origin_records(OriginTargetType::Reply, reply_id)
        .await
        .unwrap();
    assert_eq!(records.len(), 1, "one origin record per reply");
    (records[0].tier, records[0].troubling_reason.clone())
}

async fn moderate(
    s: &SqlStorage,
    reply_id: &str,
    status: ReplyStatus,
    risk_level: Option<RiskLevel>,
) -> Result<Reply, StorageError> {
    s.moderate_reply(
        ModerateReply {
            reply_id: reply_id.to_owned(),
            status,
            risk_level,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(30),
        0,
    )
    .await
}

async fn reply_risk_routes_and_is_stored(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let cases = [
        (RiskLevel::Normal, ReplyStatus::Pending, None),
        (RiskLevel::Sensitive, ReplyStatus::Pending, None),
        (
            RiskLevel::High,
            ReplyStatus::Pending,
            Some(troubling_reason::REPLY_SUBMITTED_HIGH_RISK),
        ),
        (
            RiskLevel::Blocked,
            ReplyStatus::Rejected,
            Some(troubling_reason::REPLY_SUBMITTED_BLOCKED),
        ),
    ];
    for (n, (risk, status, troubling)) in cases.into_iter().enumerate() {
        let responder = user(&s).await;
        let now = mins(n as i64 + 1);
        let reply = submit_with(&s, &letter.id, &responder.id, risk, now).await;
        assert_eq!(reply.status, status, "{risk:?}");
        assert_eq!(reply.risk_level, Some(risk), "{risk:?}");
        assert_eq!(reply.delivered_at, None, "{risk:?}");

        let stored = s.get_reply(&reply.id).await.unwrap().unwrap();
        assert_eq!(stored, reply, "{risk:?}: the answer is what was stored");

        let event = last_event(&s, ModerationTargetType::Reply, &reply.id).await;
        if troubling.is_some() {
            assert_event(
                &event,
                action::SAFETY_ROUTED,
                Some(reason::REPLY_SAFETY_ROUTED),
                None,
                Some(status.as_str()),
                ActorRole::System,
            );
        } else {
            assert_event(
                &event,
                action::SUBMITTED,
                Some(reason::REPLY_SUBMITTED),
                None,
                Some(status.as_str()),
                ActorRole::System,
            );
        }

        let (tier, why) = reply_origin_tier(&s, &reply.id).await;
        match troubling {
            Some(code) => {
                assert_eq!(tier, OriginTier::Troubling, "{risk:?}");
                assert_eq!(why.as_deref(), Some(code), "{risk:?}");
            }
            None => {
                assert_eq!(tier, OriginTier::Ordinary, "{risk:?}");
                assert_eq!(why, None, "{risk:?}");
            }
        }

        // The lease is used up whatever the screen said.
        let lease = s
            .get_match(&letter.id, &responder.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lease.status, hz_core::MatchStatus::Responded, "{risk:?}");
    }
}

async fn approving_a_high_reply_needs_a_lower_risk(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let high = submit_with(&s, &letter.id, &user(&s).await.id, RiskLevel::High, mins(1)).await;
    let blocked = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Blocked,
        mins(2),
    )
    .await;
    let sensitive = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Sensitive,
        mins(3),
    )
    .await;
    let legacy = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Normal,
        mins(4),
    )
    .await;
    // A reply submitted before replies were screened has no risk.
    sqlx::query("UPDATE replies SET risk_level = NULL WHERE id = $1")
        .bind(legacy.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();

    // HIGH: no risk is refused as required, a risk that is not lower as
    // invalid, and neither changes anything.
    for (risk, expected) in [
        (None, "required"),
        (Some(RiskLevel::High), "invalid"),
        (Some(RiskLevel::Blocked), "invalid"),
    ] {
        match moderate(&s, &high.id, ReplyStatus::Approved, risk).await {
            Err(StorageError::Validation { field, code }) => {
                assert_eq!((field.as_str(), code.as_str()), ("riskLevel", expected));
            }
            other => panic!("{risk:?}: expected riskLevel {expected}, got {other:?}"),
        }
    }
    let unchanged = s.get_reply(&high.id).await.unwrap().unwrap();
    assert_eq!(unchanged, high);

    // With a lower risk it is approved, delivered later and the risk recorded.
    let approved_high = moderate(
        &s,
        &high.id,
        ReplyStatus::Approved,
        Some(RiskLevel::Sensitive),
    )
    .await
    .unwrap();
    assert_eq!(approved_high.status, ReplyStatus::Approved);
    assert_eq!(approved_high.risk_level, Some(RiskLevel::Sensitive));
    assert!(approved_high.delivered_at.is_some());
    assert_eq!(s.get_reply(&high.id).await.unwrap().unwrap(), approved_high);
    assert_event(
        &last_event(&s, ModerationTargetType::Reply, &high.id).await,
        action::ADMIN_MODERATED,
        None,
        Some("PENDING/HIGH"),
        Some("APPROVED/SENSITIVE"),
        ActorRole::Admin,
    );

    // BLOCKED replies are already rejected: an ordinary decision has no way back.
    assert!(matches!(
        moderate(
            &s,
            &blocked.id,
            ReplyStatus::Approved,
            Some(RiskLevel::Normal)
        )
        .await,
        Err(StorageError::InvalidTransition { .. })
    ));

    // SENSITIVE (the AI-off fail-safe) and unscreened replies are approved
    // exactly as before: no risk needed, the plain status recorded.
    for reply in [&sensitive, &legacy] {
        let done = moderate(&s, &reply.id, ReplyStatus::Approved, None)
            .await
            .unwrap();
        assert_eq!(done.status, ReplyStatus::Approved);
        assert_eq!(done.risk_level, reply_risk(&s, &reply.id).await);
        assert_event(
            &last_event(&s, ModerationTargetType::Reply, &reply.id).await,
            action::ADMIN_MODERATED,
            None,
            Some("PENDING"),
            Some("APPROVED"),
            ActorRole::Admin,
        );
    }
    assert_eq!(
        reply_risk(&s, &sensitive.id).await,
        Some(RiskLevel::Sensitive)
    );
    assert_eq!(reply_risk(&s, &legacy.id).await, None);
}

async fn reply_risk(s: &SqlStorage, reply_id: &str) -> Option<RiskLevel> {
    s.get_reply(reply_id).await.unwrap().unwrap().risk_level
}

/// For a reply, a moderator names a risk only to lower it (NORMAL or
/// SENSITIVE), and a rejection never overwrites the screen's risk.
async fn a_moderator_only_lowers_a_reply_risk_and_a_rejection_keeps_it(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let high = submit_with(&s, &letter.id, &user(&s).await.id, RiskLevel::High, mins(1)).await;
    let normal = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Normal,
        mins(2),
    )
    .await;
    let blocked = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Blocked,
        mins(3),
    )
    .await;

    // Raising a risk (or naming HIGH / BLOCKED at all) is refused, whatever
    // the status, and changes nothing.
    for (reply, status, risk) in [
        (&normal, ReplyStatus::Pending, RiskLevel::Blocked),
        (&normal, ReplyStatus::Pending, RiskLevel::High),
        (&normal, ReplyStatus::Approved, RiskLevel::High),
        (&high, ReplyStatus::Pending, RiskLevel::Blocked),
        (&high, ReplyStatus::Rejected, RiskLevel::High),
        (&blocked, ReplyStatus::Rejected, RiskLevel::Blocked),
    ] {
        match moderate(&s, &reply.id, status, Some(risk)).await {
            Err(StorageError::Validation { field, code }) => {
                assert_eq!(
                    (field.as_str(), code.as_str()),
                    ("riskLevel", "invalid"),
                    "{status:?} {risk:?}"
                );
            }
            other => panic!("{status:?} {risk:?}: expected riskLevel invalid, got {other:?}"),
        }
        assert_eq!(&s.get_reply(&reply.id).await.unwrap().unwrap(), reply);
    }

    // Rejecting a HIGH reply with a lower risk selected keeps the screen's HIGH,
    // and the audit records the plain decision.
    let rejected = moderate(&s, &high.id, ReplyStatus::Rejected, Some(RiskLevel::Normal))
        .await
        .unwrap();
    assert_eq!(rejected.status, ReplyStatus::Rejected);
    assert_eq!(rejected.risk_level, Some(RiskLevel::High));
    assert_eq!(reply_risk(&s, &high.id).await, Some(RiskLevel::High));
    assert_event(
        &last_event(&s, ModerationTargetType::Reply, &high.id).await,
        action::ADMIN_MODERATED,
        None,
        Some("PENDING"),
        Some("REJECTED"),
        ActorRole::Admin,
    );
    // So the staff filter still finds it.
    let still_high = s
        .admin_list_replies(AdminReplyQuery {
            risk_level: Some(RiskLevel::High),
            ..AdminReplyQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(still_high.rows.len(), 1);
    assert_eq!(still_high.rows[0].reply.id, high.id);

    // A BLOCKED reply confirmed as rejected keeps BLOCKED too.
    let confirmed = moderate(
        &s,
        &blocked.id,
        ReplyStatus::Rejected,
        Some(RiskLevel::Sensitive),
    )
    .await
    .unwrap();
    assert_eq!(confirmed.risk_level, Some(RiskLevel::Blocked));

    // Naming NORMAL or SENSITIVE without changing the status is a risk-only
    // edit: PENDING stays PENDING, now at SENSITIVE.
    let lowered = moderate(
        &s,
        &normal.id,
        ReplyStatus::Pending,
        Some(RiskLevel::Sensitive),
    )
    .await
    .unwrap();
    assert_eq!(lowered.status, ReplyStatus::Pending);
    assert_eq!(lowered.risk_level, Some(RiskLevel::Sensitive));
}

/// Deletes `letter_id` as its author with a seal callback that must never run.
async fn delete_as_ordinary(s: &SqlStorage, author_id: &str, letter_id: &str, now: DateTime<Utc>) {
    let outcome = s
        .delete_letter_with_seal(
            author_id,
            letter_id,
            now,
            Some(Box::new(|_| {
                panic!("an ordinary letter is never sealed on deletion")
            })),
        )
        .await
        .unwrap();
    assert_eq!(outcome, DeleteLetterOutcome::Ordinary);
    assert!(s.get_letter(letter_id).await.unwrap().is_none());
    assert!(
        s.list_sealed_items_for_letter(letter_id)
            .await
            .unwrap()
            .is_empty()
    );
}

/// The screen's own escalation of a reply (HIGH or BLOCKED at submission)
/// never makes the letter's author keep a sealed copy of her letter: a HIGH
/// reply a moderator approved at NORMAL, and a BLOCKED one, leave the letter
/// ordinary.
async fn an_automatic_reply_escalation_never_keeps_the_letter(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let high = submit_with(&s, &letter.id, &user(&s).await.id, RiskLevel::High, mins(1)).await;
    let approved_high = moderate(&s, &high.id, ReplyStatus::Approved, Some(RiskLevel::Normal))
        .await
        .unwrap();
    assert_eq!(approved_high.risk_level, Some(RiskLevel::Normal));
    let blocked = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Blocked,
        mins(2),
    )
    .await;
    // Both reply origins stay troubling for their own retention.
    for reply_id in [&high.id, &blocked.id] {
        assert_eq!(
            reply_origin_tier(&s, reply_id).await.0,
            OriginTier::Troubling
        );
    }

    let info = s.letter_retention_info(&letter.id, 12).await.unwrap();
    assert!(!info.retained_on_delete, "{info:?}");
    assert_eq!(info.troubling_reason, None);
    assert_eq!(info.retained_until, None);
    delete_as_ordinary(&s, &author.id, &letter.id, mins(40)).await;
}

/// A human decision on a reply the screen had already escalated still counts
/// for the letter, as before replies were screened: a moderator's rejection,
/// the author's report and the responder's suspension record their own
/// reason in place of the automatic one (keeping the first timestamp).
async fn a_human_decision_on_a_screened_reply_still_keeps_the_letter(s: SqlStorage) {
    // Rejected by a moderator.
    let author = user(&s).await;
    let rejected_letter = approved(&s, &author.id).await;
    let high = submit_with(
        &s,
        &rejected_letter.id,
        &user(&s).await.id,
        RiskLevel::High,
        mins(1),
    )
    .await;
    moderate(&s, &high.id, ReplyStatus::Rejected, None)
        .await
        .unwrap();
    let origin = s
        .list_origin_records(OriginTargetType::Reply, &high.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        origin.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REJECTED)
    );
    assert_eq!(
        origin.troubling_since,
        Some(mins(1)),
        "first timestamp kept"
    );
    let info = s
        .letter_retention_info(&rejected_letter.id, 12)
        .await
        .unwrap();
    assert!(info.retained_on_delete);
    assert_eq!(
        info.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REJECTED)
    );

    // Approved at a lower risk, then reported by the letter's author.
    let reported_letter = approved(&s, &author.id).await;
    let reported = submit_with(
        &s,
        &reported_letter.id,
        &user(&s).await.id,
        RiskLevel::High,
        mins(2),
    )
    .await;
    moderate(
        &s,
        &reported.id,
        ReplyStatus::Approved,
        Some(RiskLevel::Sensitive),
    )
    .await
    .unwrap();
    assert!(
        !s.letter_retention_info(&reported_letter.id, 12)
            .await
            .unwrap()
            .retained_on_delete
    );
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reported.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some("this reply hurt".into()),
        },
        mins(31),
    )
    .await
    .unwrap();
    let info = s
        .letter_retention_info(&reported_letter.id, 12)
        .await
        .unwrap();
    assert!(info.retained_on_delete);
    assert_eq!(
        info.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REPORTED)
    );

    // The responder of a held reply is suspended.
    let suspended_letter = approved(&s, &author.id).await;
    let responder = user(&s).await;
    submit_with(
        &s,
        &suspended_letter.id,
        &responder.id,
        RiskLevel::High,
        mins(3),
    )
    .await;
    assert!(
        !s.letter_retention_info(&suspended_letter.id, 12)
            .await
            .unwrap()
            .retained_on_delete
    );
    s.suspend_user(
        &responder.id,
        Some("abusive responder".into()),
        &testing::test_actor(StaffRole::Admin),
        mins(32),
    )
    .await
    .unwrap();
    let info = s
        .letter_retention_info(&suspended_letter.id, 12)
        .await
        .unwrap();
    assert!(info.retained_on_delete);
    assert_eq!(
        info.troubling_reason.as_deref(),
        Some(troubling_reason::AUTHOR_SUSPENDED)
    );
}

fn restore(reply_id: &str, risk_level: RiskLevel, reason: &str) -> RestoreBlockedReply {
    RestoreBlockedReply {
        reply_id: reply_id.to_owned(),
        risk_level,
        reason: reason.to_owned(),
        actor: testing::test_actor(StaffRole::Moderator),
    }
}

async fn trust(s: &SqlStorage, user_id: &str) -> i32 {
    s.get_user(user_id).await.unwrap().unwrap().trust_score
}

async fn a_wrongly_blocked_reply_is_restored_with_the_trust_it_took(s: SqlStorage) {
    const DELAY: u32 = 600;
    let author = user(&s).await;
    let writer = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let blocked = submit_with(&s, &letter.id, &writer.id, RiskLevel::Blocked, mins(1)).await;
    assert_eq!(trust(&s, &writer.id).await, 35);
    // A moderator who confirms it first changes nothing about what is given back.
    moderate(&s, &blocked.id, ReplyStatus::Rejected, None)
        .await
        .unwrap();

    let input = restore(&blocked.id, RiskLevel::Normal, " a figure of speech ");
    let restored = s
        .restore_blocked_reply(input, mins(40), DELAY)
        .await
        .unwrap();
    assert_eq!(restored.status, ReplyStatus::Approved);
    assert_eq!(restored.risk_level, Some(RiskLevel::Normal));
    assert_eq!(restored.delivered_at, Some(mins(50)), "the usual delay");
    assert_eq!(restored.dispatched_at, None);
    assert_eq!(s.get_reply(&blocked.id).await.unwrap().unwrap(), restored);
    assert_eq!(trust(&s, &writer.id).await, 50);
    assert_event(
        &last_event(&s, ModerationTargetType::Reply, &blocked.id).await,
        action::FALSE_POSITIVE_RESTORED,
        Some("a figure of speech"),
        Some("REJECTED/BLOCKED"),
        Some("APPROVED/NORMAL"),
        ActorRole::Moderator,
    );

    // Its author reads it when the delay is over.
    let received = async |now| {
        s.list_received_replies(&author.id, now, 10)
            .await
            .unwrap()
            .len()
    };
    assert_eq!((received(mins(49)).await, received(mins(50)).await), (0, 1));
    // What stays: the one reply is used up, the sealed origin keeps its longer
    // period, and the letter is none the more troubling for it.
    let lease = s.get_match(&letter.id, &writer.id).await.unwrap().unwrap();
    assert_eq!(lease.status, hz_core::MatchStatus::Responded);
    assert_eq!(
        reply_origin_tier(&s, &blocked.id).await,
        (
            OriginTier::Troubling,
            Some(troubling_reason::REPLY_SUBMITTED_BLOCKED.to_owned())
        )
    );
    let info = s.letter_retention_info(&letter.id, 12).await.unwrap();
    assert!(!info.retained_on_delete, "{info:?}");

    // Once is enough.
    let again = restore(&blocked.id, RiskLevel::Normal, "again");
    assert!(matches!(
        s.restore_blocked_reply(again, mins(41), DELAY).await,
        Err(StorageError::InvalidTransition { .. })
    ));
    assert_eq!(trust(&s, &writer.id).await, 50);
}

async fn only_an_automatic_block_is_restored(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let waiting = submit_with(&s, &letter.id, &user(&s).await.id, RiskLevel::High, mins(1)).await;
    let refused = submit_with(&s, &letter.id, &user(&s).await.id, RiskLevel::High, mins(2)).await;
    moderate(&s, &refused.id, ReplyStatus::Rejected, None)
        .await
        .unwrap();
    for reply in [&waiting, &refused] {
        let before = s.get_reply(&reply.id).await.unwrap().unwrap();
        assert!(matches!(
            s.restore_blocked_reply(restore(&reply.id, RiskLevel::Normal, "why"), mins(31), 0)
                .await,
            Err(StorageError::InvalidTransition { .. })
        ));
        assert_eq!(s.get_reply(&reply.id).await.unwrap().unwrap(), before);
    }

    // The masking queue takes no trust when it blocks a waiting reply, so
    // nothing is given back for one. Until it is masked staff cannot act on it.
    let writer = user(&s).await;
    s.claim_letter_for_reply(&letter.id, &writer.id, mins(3), LEASE)
        .await
        .unwrap();
    let mut input = reply_input(&letter.id, &writer.id);
    input.mask_state = hz_core::MaskState::Pending;
    input.pending_text = Some("sealed for the queue".into());
    let queued = s.submit_reply(input, mins(3), LEASE).await.unwrap();
    assert!(matches!(
        s.restore_blocked_reply(restore(&queued.id, RiskLevel::Normal, "why"), mins(4), 0)
            .await,
        Err(StorageError::NotFound)
    ));
    let update = CompletePendingReply {
        id: queued.id.clone(),
        raw_text: "masked".into(),
        coached_text: "masked".into(),
        risk_level: RiskLevel::Blocked,
    };
    s.complete_pending_reply_masking(update, mins(5))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(trust(&s, &writer.id).await, 50);

    // A risk it cannot come back with, and no reason: refused, nothing changed.
    for (input, field, code) in [
        (
            restore(&queued.id, RiskLevel::High, "why"),
            "riskLevel",
            "invalid",
        ),
        (
            restore(&queued.id, RiskLevel::Normal, "  "),
            "reason",
            "required",
        ),
    ] {
        match s.restore_blocked_reply(input, mins(6), 0).await {
            Err(StorageError::Validation { field: f, code: c }) => {
                assert_eq!((f.as_str(), c.as_str()), (field, code));
            }
            other => panic!("expected {field} {code}, got {other:?}"),
        }
    }
    let input = restore(&queued.id, RiskLevel::Sensitive, "why");
    let restored = s.restore_blocked_reply(input, mins(6), 0).await.unwrap();
    assert_eq!(restored.risk_level, Some(RiskLevel::Sensitive));
    assert_eq!(trust(&s, &writer.id).await, 50, "nothing was taken");
}

/// A blocked reply frees its place. When it comes back while somebody else
/// holds the last one, they still finish; nobody new gets in.
async fn a_restore_takes_no_place_from_someone_who_is_writing(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    sqlx::query("UPDATE letters SET max_replies = 1 WHERE id = $1")
        .bind(letter.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();
    let blocked = user(&s).await;
    let blocked = submit_with(&s, &letter.id, &blocked.id, RiskLevel::Blocked, mins(1)).await;
    let writing = user(&s).await;
    s.claim_letter_for_reply(&letter.id, &writing.id, mins(2), LEASE)
        .await
        .unwrap();
    let input = restore(&blocked.id, RiskLevel::Normal, "a joke");
    s.restore_blocked_reply(input, mins(3), 0).await.unwrap();

    let late = user(&s).await;
    assert!(matches!(
        s.claim_letter_for_reply(&letter.id, &late.id, mins(4), LEASE)
            .await,
        Err(StorageError::Claim(ClaimError::ResonanceLimitReached))
    ));
    let written = s
        .submit_reply(reply_input(&letter.id, &writing.id), mins(5), LEASE)
        .await
        .unwrap();
    assert_eq!(written.status, ReplyStatus::Pending);
    // Without a lease, or with one that ran out, the cap holds as before.
    assert!(matches!(
        s.submit_reply(reply_input(&letter.id, &late.id), mins(6), LEASE)
            .await,
        Err(StorageError::Claim(ClaimError::ResonanceLimitReached))
    ));
}

async fn staff_set_a_trust_score_and_the_audit_log_keeps_both(s: SqlStorage) {
    let person = user(&s).await;
    let correct = |user_id: &str, trust_score, reason: &str| CorrectTrustScore {
        user_id: user_id.to_owned(),
        trust_score,
        reason: reason.to_owned(),
        actor: testing::test_actor(StaffRole::Moderator),
    };
    for (score, previous) in [(5, 50), (100, 5), (0, 100), (0, 0)] {
        assert_eq!(
            s.correct_trust_score(correct(&person.id, score, "checked"), mins(1))
                .await
                .unwrap(),
            CorrectedTrustScore {
                previous,
                current: score
            }
        );
        assert_eq!(trust(&s, &person.id).await, score);
        assert_event(
            &last_event(&s, ModerationTargetType::User, &person.id).await,
            action::TRUST_SCORE_CORRECTED,
            Some("checked"),
            Some(&previous.to_string()),
            Some(&score.to_string()),
            ActorRole::Moderator,
        );
    }

    let events = events_for(&s, ModerationTargetType::User, &person.id)
        .await
        .len();
    for (input, field) in [
        (correct(&person.id, -1, "checked"), "trustScore"),
        (correct(&person.id, 101, "checked"), "trustScore"),
        (correct(&person.id, 50, " "), "reason"),
    ] {
        match s.correct_trust_score(input, mins(2)).await {
            Err(StorageError::Validation { field: f, .. }) => assert_eq!(f, field),
            other => panic!("expected {field}, got {other:?}"),
        }
    }
    assert!(matches!(
        s.correct_trust_score(correct("nobody", 50, "checked"), mins(2))
            .await,
        Err(StorageError::NotFound)
    ));
    assert_eq!(trust(&s, &person.id).await, 0);
    assert_eq!(
        events_for(&s, ModerationTargetType::User, &person.id)
            .await
            .len(),
        events
    );

    // A counselor's row holds no score.
    sqlx::query("UPDATE users SET kind = 'COUNSELOR' WHERE id = $1")
        .bind(person.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();
    match s
        .correct_trust_score(correct(&person.id, 50, "checked"), mins(3))
        .await
    {
        Err(StorageError::Validation { field, code }) => {
            assert_eq!(
                (field.as_str(), code.as_str()),
                ("trustScore", "not_applicable")
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

async fn admin_reply_list_and_compliance_show_the_risk(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let normal = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Normal,
        mins(1),
    )
    .await;
    let high = submit_with(&s, &letter.id, &user(&s).await.id, RiskLevel::High, mins(2)).await;
    let blocked = submit_with(
        &s,
        &letter.id,
        &user(&s).await.id,
        RiskLevel::Blocked,
        mins(3),
    )
    .await;

    let all = s
        .admin_list_replies(AdminReplyQuery::default())
        .await
        .unwrap();
    assert_eq!(all.total_filtered, 3);
    let risk_of = |id: &str| {
        all.rows
            .iter()
            .find(|row| row.reply.id == id)
            .map(|row| row.reply.risk_level)
    };
    assert_eq!(risk_of(&normal.id), Some(Some(RiskLevel::Normal)));
    assert_eq!(risk_of(&high.id), Some(Some(RiskLevel::High)));
    assert_eq!(risk_of(&blocked.id), Some(Some(RiskLevel::Blocked)));

    let only_high = s
        .admin_list_replies(AdminReplyQuery {
            risk_level: Some(RiskLevel::High),
            ..AdminReplyQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(only_high.total_filtered, 1);
    assert_eq!(only_high.rows.len(), 1);
    assert_eq!(only_high.rows[0].reply.id, high.id);
    // The status counts stay over every reply.
    assert_eq!(only_high.status_counts.get("ALL"), Some(&3));

    let detail = s.admin_reply_detail(&high.id).await.unwrap().unwrap();
    assert_eq!(detail.reply.risk_level, Some(RiskLevel::High));

    // The compliance overview lists the held HIGH reply and the blocked one.
    let candidates = s.compliance_candidates(50).await.unwrap();
    let mut reply_ids: Vec<&str> = candidates
        .iter()
        .filter(|c| c.target_type == hz_core::compliance::IncidentTargetType::Reply)
        .map(|c| c.id.as_str())
        .collect();
    reply_ids.sort_unstable();
    let mut expected = vec![high.id.as_str(), blocked.id.as_str()];
    expected.sort_unstable();
    assert_eq!(reply_ids, expected);
}

/// Migration 0015 adds `replies.risk_level` (NULL for every reply that
/// existed) and drops `origin_records.asn` / `asn_name` after emptying them;
/// every other origin column survives.
async fn upgrade_to_v15_adds_reply_risk_and_drops_asn(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 14);
    // This build also writes the letter pool, user kind (schema 16), and raw seal columns (schema 18).
    testing::add_v16_columns(&s).await;
    testing::add_v18_columns(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    let pooled = approved(&s, &author.id).await;
    // This build writes `replies.risk_level`; a v14 database has the column
    // only for this setup write.
    sqlx::raw_sql("ALTER TABLE replies ADD COLUMN risk_level TEXT")
        .execute(s.pool())
        .await
        .unwrap();
    let reply = reply_as(&s, &pooled.id, &responder.id, mins(1)).await;
    sqlx::raw_sql("ALTER TABLE replies DROP COLUMN risk_level")
        .execute(s.pool())
        .await
        .unwrap();
    // The network a v14 server kept in clear.
    sqlx::query("UPDATE origin_records SET asn = $1, asn_name = $2")
        .bind(64_512_i64)
        .bind("EXAMPLE-AS")
        .execute(s.pool())
        .await
        .unwrap();
    let origins_before = [
        s.list_origin_records(OriginTargetType::Letter, &letter.id)
            .await
            .unwrap(),
        s.list_origin_records(OriginTargetType::Letter, &pooled.id)
            .await
            .unwrap(),
        s.list_origin_records(OriginTargetType::Reply, &reply.id)
            .await
            .unwrap(),
    ];
    assert!(origins_before.iter().all(|records| records.len() == 1));
    assert_eq!(origins_before[0][0].tier, OriginTier::Troubling);

    testing::drop_v18_columns(&s).await;
    testing::drop_v16_columns(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 22);
    assert!(s.verify_data_contract().await.unwrap().ok);

    // The clear network columns are gone on both engines.
    for column in ["asn", "asn_name"] {
        assert!(
            sqlx::query(&format!("SELECT {column} FROM origin_records"))
                .fetch_all(s.pool())
                .await
                .is_err(),
            "origin_records.{column} still exists"
        );
    }
    // Every other origin field is intact.
    let origins_after = [
        s.list_origin_records(OriginTargetType::Letter, &letter.id)
            .await
            .unwrap(),
        s.list_origin_records(OriginTargetType::Letter, &pooled.id)
            .await
            .unwrap(),
        s.list_origin_records(OriginTargetType::Reply, &reply.id)
            .await
            .unwrap(),
    ];
    assert_eq!(origins_after, origins_before);

    // The existing reply was never screened: its risk is NULL, and it is
    // approved as before.
    let old = s.get_reply(&reply.id).await.unwrap().unwrap();
    assert_eq!(old.risk_level, None);
    assert_eq!(old.status, ReplyStatus::Pending);
    assert_eq!(old.coached_text, reply.coached_text);
    let approved_old = moderate(&s, &reply.id, ReplyStatus::Approved, None)
        .await
        .unwrap();
    assert_eq!(approved_old.risk_level, None);

    // The CHECK lists exactly the risk levels.
    assert!(
        sqlx::query("UPDATE replies SET risk_level = 'BOGUS' WHERE id = $1")
            .bind(reply.id.as_str())
            .execute(s.pool())
            .await
            .is_err()
    );
    // New replies are screened and stored with their risk.
    let fresh = submit_with(&s, &pooled.id, &user(&s).await.id, RiskLevel::High, mins(5)).await;
    assert_eq!(reply_risk(&s, &fresh.id).await, Some(RiskLevel::High));
}

mod upgrade_to_v15_adds_reply_risk_and_drops_asn {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(14).await;
        super::upgrade_to_v15_adds_reply_risk_and_drops_asn(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(14).await {
            Some(storage) => {
                super::upgrade_to_v15_adds_reply_risk_and_drops_asn(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v15_adds_reply_risk_and_drops_asn::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
