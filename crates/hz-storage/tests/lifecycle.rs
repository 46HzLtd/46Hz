//! Letter / reply lifecycle: claim refusals and lease boundaries, the peer
//! pool, Schumann delayed delivery and dispatch, drafts and routing, deletion
//! cascade, feedback and passage comments.

#[macro_use]
mod common;

use std::collections::HashSet;
use std::sync::Arc;

use chrono::Duration;
use common::*;
use hz_core::lease::ClaimError;
use hz_core::{LetterStatus, MatchStatus, ReplyStatus, ReplyType, RiskLevel, StaffRole};
use hz_storage::testing::{self, draft_input};
use hz_storage::{
    ConfirmDraft, ModerateLetter, NewComment, OverrideLetterRisk, SqlStorage, StorageEngine,
    StorageError, SubmitFeedback,
};
use tokio::sync::Barrier;

dual!(
    every_claim_refusal_reason,
    lease_boundary_is_exactly_the_window,
    release_skips_and_reclaim_refreshes,
    expire_stale_claims_returns_each_lease_once,
    submit_requires_own_active_lease,
    reply_context_is_a_read_only_snapshot,
    pool_lists_only_eligible_letters,
    delayed_letter_delivery,
    delayed_reply_delivery,
    dispatch_takers_hand_out_rows_once,
    drafts_route_by_risk,
    cancel_and_draft_visibility,
    unsent_letters_are_purged_by_age,
    delete_cascades_to_dependents,
    expand_and_desired_reply_type,
    feedback_rules_and_trust,
    comment_authorization,
    comments_are_capped_per_person,
    concurrent_comments_never_pass_the_cap,
    pool_and_claims_leave_expiry_to_the_daemon,
    risk_cleared_letters_are_redispatched,
    risk_override_with_delay_restarts_the_buffer,
    claims_retire_elapsed_foreign_leases,
    late_releases_never_end_a_lease_on_a_taken_letter,
    comments_follow_reply_delivery,
    masked_letters_refuse_comments_and_expansion,
    delete_scrubs_report_reasons_from_audit,
);

async fn every_claim_refusal_reason(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let other = user(&s).await;

    assert_eq!(
        claim_err(
            s.claim_letter_for_reply("missing", &responder.id, t0(), LEASE)
                .await
        ),
        ClaimError::NotFound
    );

    let open = approved(&s, &author.id).await;
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&open.id, &author.id, t0(), LEASE)
                .await
        ),
        ClaimError::CannotReplyOwnLetter
    );

    let pending = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    assert_eq!(pending.status, LetterStatus::Pending);
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&pending.id, &responder.id, t0(), LEASE)
                .await
        ),
        ClaimError::IneligibleLetter
    );

    let sensitive =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, t0()).await;
    // Approved, then taken back out of the pool.
    for risk_level in [RiskLevel::Normal, RiskLevel::Sensitive] {
        s.moderate_letter(
            ModerateLetter {
                letter_id: sensitive.id.clone(),
                status: LetterStatus::Approved,
                risk_level,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Moderator),
            },
            t0(),
            0,
        )
        .await
        .unwrap();
    }
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&sensitive.id, &responder.id, t0(), LEASE)
                .await
        ),
        ClaimError::IneligibleLetter,
        "APPROVED but not NORMAL never reaches peers"
    );

    let delayed = testing::create_approved_letter_with_delay(&s, &author.id, t0(), 600).await;
    assert_eq!(delayed.available_at, secs(600));
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&delayed.id, &responder.id, secs(599), LEASE)
                .await
        ),
        ClaimError::IneligibleLetter,
        "available_at in the future is ineligible"
    );
    s.claim_letter_for_reply(&delayed.id, &responder.id, secs(600), LEASE)
        .await
        .expect("delivered letter");

    reply_as(&s, &open.id, &responder.id, t0()).await;
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&open.id, &responder.id, t0(), LEASE)
                .await
        ),
        ClaimError::AlreadyReplied
    );

    let mut narrow = draft_input(&author.id, RiskLevel::Normal);
    narrow.max_replies = 1;
    let narrow = s.create_draft(narrow, t0()).await.unwrap();
    s.confirm_draft(
        ConfirmDraft {
            author_id: author.id.clone(),
            letter_id: narrow.id.clone(),
            raw_text: None,
            processed_text: narrow.processed_text.clone(),
            risk_level: RiskLevel::Normal,
            origin: testing::origin_input(&author.id, t0()),
            edit_sealed: None,
            mask_state: None,
            pending_text: None,
        },
        t0(),
    )
    .await
    .unwrap();
    s.moderate_letter(
        ModerateLetter {
            letter_id: narrow.id.clone(),
            status: LetterStatus::Approved,
            risk_level: RiskLevel::Normal,
            reason: None,
            actor: hz_storage::testing::test_actor(StaffRole::Admin),
        },
        t0(),
        0,
    )
    .await
    .unwrap();
    reply_as(&s, &narrow.id, &other.id, t0()).await;
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&narrow.id, &responder.id, t0(), LEASE)
                .await
        ),
        ClaimError::ResonanceLimitReached
    );

    let contested = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&contested.id, &other.id, t0(), LEASE)
        .await
        .unwrap();
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&contested.id, &responder.id, mins(1), LEASE)
                .await
        ),
        ClaimError::LockedByAnother
    );
}

async fn lease_boundary_is_exactly_the_window(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b) = (user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;

    let grant = s
        .claim_letter_for_reply(&letter.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    assert_eq!(grant.lease_started_at, t0());
    assert_eq!(grant.lease_expires_at, mins(15));
    assert_eq!(grant.remaining_seconds, 900);

    let just_before = mins(15) - Duration::milliseconds(1);
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&letter.id, &b.id, just_before, LEASE)
                .await
        ),
        ClaimError::LockedByAnother
    );
    // `now - created_at >= lease` is expired: exactly 15 minutes frees the letter.
    s.claim_letter_for_reply(&letter.id, &b.id, mins(15), LEASE)
        .await
        .expect("lease elapsed exactly");
    assert_eq!(
        s.get_match(&letter.id, &a.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Offered,
        "a rival's claim never expires the elapsed lease silently"
    );
    let expired = s.expire_stale_claims(mins(15), LEASE).await.unwrap();
    assert_eq!(
        expired
            .iter()
            .map(|e| (e.letter_id.as_str(), e.responder_id.as_str()))
            .collect::<Vec<_>>(),
        vec![(letter.id.as_str(), a.id.as_str())],
        "the expiry daemon reports the elapsed lease, not the new one"
    );
    let a_match = s.get_match(&letter.id, &a.id).await.unwrap().unwrap();
    assert_eq!(
        a_match.status,
        MatchStatus::Expired,
        "the foreign expired lease is marked EXPIRED"
    );
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&letter.id, &a.id, mins(16), LEASE)
                .await
        ),
        ClaimError::LockedByAnother
    );
}

async fn release_skips_and_reclaim_refreshes(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b) = (user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;

    s.claim_letter_for_reply(&letter.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    let first = s.get_match(&letter.id, &a.id).await.unwrap().unwrap();
    assert_eq!(first.match_reason, "Reserved for reply (15m lease)");

    assert!(s.release_letter_claim(&letter.id, &a.id).await.unwrap());
    assert!(
        !s.release_letter_claim(&letter.id, &a.id).await.unwrap(),
        "nothing left to release"
    );
    assert_eq!(
        s.get_match(&letter.id, &a.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Skipped
    );

    s.claim_letter_for_reply(&letter.id, &b.id, mins(1), LEASE)
        .await
        .expect("released letter is free");
    assert!(s.release_letter_claim(&letter.id, &b.id).await.unwrap());

    let grant = s
        .claim_letter_for_reply(&letter.id, &a.id, mins(2), LEASE)
        .await
        .expect("re-claim after release");
    assert_eq!(grant.lease_started_at, mins(2));
    let refreshed = s.get_match(&letter.id, &a.id).await.unwrap().unwrap();
    assert_eq!(refreshed.status, MatchStatus::Offered);
    assert_eq!(refreshed.created_at, mins(2));
    assert_eq!(refreshed.match_reason, "Refreshed reply lease (15m lease)");
    assert_eq!(
        refreshed.id, first.id,
        "the (letter, responder) row is reused"
    );

    // Refresh semantics: an active holder re-claiming restarts the window.
    let again = s
        .claim_letter_for_reply(&letter.id, &a.id, mins(7), LEASE)
        .await
        .unwrap();
    assert_eq!(again.lease_expires_at, mins(22));
    assert_eq!(again.remaining_seconds, 900);
}

async fn expire_stale_claims_returns_each_lease_once(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b) = (user(&s).await, user(&s).await);
    let first = approved(&s, &author.id).await;
    let second = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&first.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    s.claim_letter_for_reply(&second.id, &b.id, mins(1), LEASE)
        .await
        .unwrap();

    assert!(
        s.expire_stale_claims(mins(14), LEASE)
            .await
            .unwrap()
            .is_empty()
    );
    let expired = s.expire_stale_claims(mins(15), LEASE).await.unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(
        (
            expired[0].letter_id.as_str(),
            expired[0].responder_id.as_str()
        ),
        (first.id.as_str(), a.id.as_str())
    );
    assert!(
        s.expire_stale_claims(mins(15), LEASE)
            .await
            .unwrap()
            .is_empty(),
        "never reported twice"
    );

    let later = s.expire_stale_claims(mins(30), LEASE).await.unwrap();
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].responder_id, b.id);
    assert_eq!(
        s.get_match(&second.id, &b.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Expired
    );
    assert!(
        s.expire_stale_claims(mins(60), LEASE)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn submit_requires_own_active_lease(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;

    let no_lease = s
        .submit_reply(reply_input(&letter.id, &responder.id), t0(), LEASE)
        .await;
    assert!(
        matches!(no_lease, Err(StorageError::LeaseRequired)),
        "{no_lease:?}"
    );

    s.claim_letter_for_reply(&letter.id, &responder.id, t0(), LEASE)
        .await
        .unwrap();
    s.release_letter_claim(&letter.id, &responder.id)
        .await
        .unwrap();
    let released = s
        .submit_reply(reply_input(&letter.id, &responder.id), t0(), LEASE)
        .await;
    assert!(
        matches!(released, Err(StorageError::LeaseRequired)),
        "{released:?}"
    );

    s.claim_letter_for_reply(&letter.id, &responder.id, mins(1), LEASE)
        .await
        .unwrap();
    let expired = s
        .submit_reply(reply_input(&letter.id, &responder.id), mins(16), LEASE)
        .await;
    assert!(
        matches!(expired, Err(StorageError::LeaseRequired)),
        "{expired:?}"
    );

    s.claim_letter_for_reply(&letter.id, &responder.id, mins(20), LEASE)
        .await
        .unwrap();
    let reply = s
        .submit_reply(reply_input(&letter.id, &responder.id), mins(21), LEASE)
        .await
        .unwrap();
    assert_eq!(reply.status, ReplyStatus::Pending);
    assert!(reply.delivered_at.is_none());
    assert_eq!(s.get_reply(&reply.id).await.unwrap().unwrap(), reply);
    assert_eq!(
        s.get_match(&letter.id, &responder.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Responded
    );
}

async fn reply_context_is_a_read_only_snapshot(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b) = (user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;

    let before = s
        .reply_context(&letter.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    assert!(before.my_lease.is_none());
    assert_eq!(before.active_reply_count, 0);
    assert_eq!(before.processed_text, letter.processed_text);
    assert!(
        s.get_match(&letter.id, &a.id).await.unwrap().is_none(),
        "no writes"
    );

    s.claim_letter_for_reply(&letter.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    let held = s
        .reply_context(&letter.id, &a.id, mins(5), LEASE)
        .await
        .unwrap();
    let lease = held.my_lease.expect("own lease is reported");
    assert_eq!(lease.remaining_seconds, 600);
    assert_eq!(lease.lease_expires_at, mins(15));

    assert_eq!(
        claim_err(s.reply_context(&letter.id, &b.id, mins(5), LEASE).await),
        ClaimError::LockedByAnother
    );
    assert_eq!(
        claim_err(
            s.reply_context(&letter.id, &author.id, mins(5), LEASE)
                .await
        ),
        ClaimError::CannotReplyOwnLetter
    );
    assert!(
        s.reply_context(&letter.id, &a.id, mins(20), LEASE)
            .await
            .unwrap()
            .my_lease
            .is_none()
    );
}

async fn pool_lists_only_eligible_letters(s: SqlStorage) {
    let author = user(&s).await;
    let (r, q) = (user(&s).await, user(&s).await);
    let first = testing::create_approved_letter(&s, &author.id, t0()).await;
    let second = testing::create_approved_letter(&s, &author.id, mins(1)).await;
    testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(2)).await;
    let delayed = testing::create_approved_letter_with_delay(&s, &author.id, mins(3), 3600).await;

    let pool = s
        .find_available_reply_letters(&r.id, mins(5), LEASE, 0)
        .await
        .unwrap();
    let ids: Vec<_> = pool.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![first.id.as_str(), second.id.as_str()],
        "oldest first, delivered only"
    );
    assert!(
        pool.iter()
            .all(|p| !p.held_by_me && p.active_reply_count == 0)
    );
    assert!(
        s.find_available_reply_letters(&author.id, mins(5), LEASE, 0)
            .await
            .unwrap()
            .is_empty(),
        "never my own"
    );

    s.claim_letter_for_reply(&first.id, &r.id, mins(5), LEASE)
        .await
        .unwrap();
    let mine = s
        .find_available_reply_letters(&r.id, mins(6), LEASE, 0)
        .await
        .unwrap();
    assert!(
        mine.iter().any(|p| p.id == first.id && p.held_by_me),
        "my lease keeps it visible to me"
    );
    let theirs = s
        .find_available_reply_letters(&q.id, mins(6), LEASE, 0)
        .await
        .unwrap();
    assert_eq!(
        theirs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        vec![second.id.as_str()]
    );

    s.submit_reply(reply_input(&first.id, &r.id), mins(6), LEASE)
        .await
        .unwrap();
    let after = s
        .find_available_reply_letters(&r.id, mins(7), LEASE, 0)
        .await
        .unwrap();
    assert!(
        after.iter().all(|p| p.id != first.id),
        "replied letters leave my pool"
    );
    let for_q = s
        .find_available_reply_letters(&q.id, mins(7), LEASE, 1)
        .await
        .unwrap();
    assert_eq!(for_q.len(), 1, "limit is honoured");
    assert_eq!(for_q[0].active_reply_count, 1);

    let matured = s
        .find_available_reply_letters(&q.id, mins(63), LEASE, 10)
        .await
        .unwrap();
    assert!(
        matured.iter().any(|p| p.id == delayed.id),
        "visible once available_at <= now"
    );
}

async fn delayed_letter_delivery(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = testing::create_approved_letter_with_delay(&s, &author.id, t0(), 2760).await;
    assert_eq!(letter.available_at, secs(2760));
    assert!(letter.dispatched_at.is_none());

    assert!(
        s.find_available_reply_letters(&responder.id, secs(2759), LEASE, 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        s.take_due_letter_dispatches(secs(2759), 0)
            .await
            .unwrap()
            .is_empty()
    );
    let due = s.take_due_letter_dispatches(secs(2760), 0).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(
        (due[0].letter_id.as_str(), due[0].author_id.as_str()),
        (letter.id.as_str(), author.id.as_str())
    );
    assert_eq!(due[0].available_at, secs(2760));
    assert!(
        s.take_due_letter_dispatches(secs(2800), 0)
            .await
            .unwrap()
            .is_empty(),
        "dispatched once"
    );
    assert_eq!(
        s.get_letter(&letter.id)
            .await
            .unwrap()
            .unwrap()
            .dispatched_at,
        Some(secs(2760))
    );

    let pool = s
        .find_available_reply_letters(&responder.id, secs(2760), LEASE, 0)
        .await
        .unwrap();
    assert_eq!(pool.len(), 1);

    // A risk-only edit of an APPROVED letter keeps its delivery time.
    let edited = s
        .moderate_letter(
            ModerateLetter {
                letter_id: letter.id.clone(),
                status: LetterStatus::Approved,
                risk_level: RiskLevel::Normal,
                reason: Some("re-check".into()),
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            secs(4000),
            2760,
        )
        .await
        .unwrap();
    assert_eq!(edited.available_at, secs(2760));
    assert_eq!(edited.dispatched_at, Some(secs(2760)));

    // ROUTED_TO_SUPPORT → APPROVED restarts the buffer and re-arms dispatch.
    let routed = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    assert_eq!(routed.status, LetterStatus::RoutedToSupport);
    let approved_late = s
        .moderate_letter(
            ModerateLetter {
                letter_id: routed.id.clone(),
                status: LetterStatus::Approved,
                risk_level: RiskLevel::Normal,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            mins(100),
            60,
        )
        .await
        .unwrap();
    assert_eq!(approved_late.available_at, mins(101));
}

async fn delayed_reply_delivery(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;

    let approved_reply = moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(1), 600).await;
    assert_eq!(approved_reply.delivered_at, Some(mins(11)));

    let inbox = s.list_author_letters(&author.id, mins(2)).await.unwrap();
    assert_eq!(
        (inbox[0].delivered_reply_count, inbox[0].active_reply_count),
        (0, 1)
    );
    let detail = s
        .letter_detail(&letter.id, &author.id, mins(2))
        .await
        .unwrap()
        .unwrap();
    assert!(detail.viewer_is_author);
    assert!(
        detail.replies.is_empty(),
        "undelivered replies are hidden from the author"
    );
    assert!(
        s.list_received_replies(&author.id, mins(2), 0)
            .await
            .unwrap()
            .is_empty()
    );
    let own = s
        .letter_detail(&letter.id, &responder.id, mins(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        own.replies.len(),
        1,
        "a responder always sees their own reply"
    );
    assert!(own.replies[0].is_mine && !own.viewer_is_author);

    assert!(
        s.take_due_reply_dispatches(mins(10), 0)
            .await
            .unwrap()
            .is_empty()
    );
    let due = s.take_due_reply_dispatches(mins(11), 0).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].reply_id, reply.id);
    assert_eq!(due[0].letter_author_id, author.id);
    assert_eq!(due[0].delivered_at, mins(11));
    assert!(
        s.take_due_reply_dispatches(mins(12), 0)
            .await
            .unwrap()
            .is_empty()
    );

    let inbox = s.list_author_letters(&author.id, mins(11)).await.unwrap();
    assert_eq!(inbox[0].delivered_reply_count, 1);
    let detail = s
        .letter_detail(&letter.id, &author.id, mins(11))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.replies.len(), 1);
    assert_eq!(detail.delivered_reply_count, 1);
    assert!(!detail.replies[0].is_mine && !detail.replies[0].feedback_given);
    let received = s
        .list_received_replies(&author.id, mins(11), 0)
        .await
        .unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].delivered_at, mins(11));

    // Rejection withdraws the delivery.
    let rejected = moderate_reply(&s, &reply.id, ReplyStatus::Rejected, mins(20), 600).await;
    assert!(rejected.delivered_at.is_none());
    let detail = s
        .letter_detail(&letter.id, &author.id, mins(21))
        .await
        .unwrap()
        .unwrap();
    assert!(detail.replies.is_empty());
    assert_eq!(detail.active_reply_count, 0);
}

async fn dispatch_takers_hand_out_rows_once(s: SqlStorage) {
    let author = user(&s).await;
    let mut expected = HashSet::new();
    for i in 0..12 {
        expected.insert(
            testing::create_approved_letter(&s, &author.id, mins(i))
                .await
                .id,
        );
    }
    let barrier = Arc::new(Barrier::new(4));
    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let (s, barrier) = (s.clone(), barrier.clone());
            tokio::spawn(async move {
                barrier.wait().await;
                s.take_due_letter_dispatches(mins(30), 5).await.unwrap()
            })
        })
        .collect();
    let mut seen = Vec::new();
    for task in futures::future::join_all(tasks).await {
        seen.extend(task.unwrap().into_iter().map(|d| d.letter_id));
    }
    seen.extend(
        s.take_due_letter_dispatches(mins(30), 0)
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.letter_id),
    );
    let unique: HashSet<_> = seen.iter().cloned().collect();
    assert_eq!(unique.len(), seen.len(), "no letter was dispatched twice");
    assert_eq!(unique, expected);

    // Same guarantee for delivered replies.
    let letters: Vec<_> = expected.iter().take(6).cloned().collect();
    let mut expected_replies = HashSet::new();
    for letter_id in &letters {
        let responder = user(&s).await;
        let reply = reply_as(&s, letter_id, &responder.id, mins(31)).await;
        moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(32), 0).await;
        expected_replies.insert(reply.id);
    }
    let barrier = Arc::new(Barrier::new(3));
    let tasks: Vec<_> = (0..3)
        .map(|_| {
            let (s, barrier) = (s.clone(), barrier.clone());
            tokio::spawn(async move {
                barrier.wait().await;
                s.take_due_reply_dispatches(mins(40), 2).await.unwrap()
            })
        })
        .collect();
    let mut seen_replies = Vec::new();
    for task in futures::future::join_all(tasks).await {
        seen_replies.extend(task.unwrap().into_iter().map(|d| d.reply_id));
    }
    seen_replies.extend(
        s.take_due_reply_dispatches(mins(40), 0)
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.reply_id),
    );
    let unique_replies: HashSet<_> = seen_replies.iter().cloned().collect();
    assert_eq!(
        unique_replies.len(),
        seen_replies.len(),
        "no reply was dispatched twice"
    );
    assert_eq!(unique_replies, expected_replies);
}

async fn drafts_route_by_risk(s: SqlStorage) {
    let author = user(&s).await;
    let trust = s.get_user(&author.id).await.unwrap().unwrap().trust_score;
    for (risk, status, stored_risk) in [
        (RiskLevel::Normal, LetterStatus::Pending, RiskLevel::Normal),
        (
            RiskLevel::Sensitive,
            LetterStatus::Pending,
            RiskLevel::Sensitive,
        ),
        (
            RiskLevel::High,
            LetterStatus::RoutedToSupport,
            RiskLevel::High,
        ),
        // Only a person rejects a letter.
        (
            RiskLevel::Blocked,
            LetterStatus::RoutedToSupport,
            RiskLevel::High,
        ),
    ] {
        let letter = testing::create_submitted_letter(&s, &author.id, risk, t0()).await;
        assert_eq!((letter.status, letter.risk_level), (status, stored_risk));
        let stored = s.get_letter(&letter.id).await.unwrap().unwrap();
        assert_eq!(stored, letter);
    }
    assert_eq!(
        s.get_user(&author.id).await.unwrap().unwrap().trust_score,
        trust,
        "no automatic reading of a letter costs trust"
    );

    // Re-screening may escalate but never downgrade.
    let draft = s
        .create_draft(draft_input(&author.id, RiskLevel::High), t0())
        .await
        .unwrap();
    let confirmed = s
        .confirm_draft(
            ConfirmDraft {
                author_id: author.id.clone(),
                letter_id: draft.id.clone(),
                raw_text: None,
                processed_text: "편집된 문장이에요.".into(),
                risk_level: RiskLevel::Normal,
                origin: testing::origin_input(&author.id, mins(1)),
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            mins(1),
        )
        .await
        .unwrap();
    assert_eq!(
        (confirmed.status, confirmed.risk_level),
        (LetterStatus::RoutedToSupport, RiskLevel::High)
    );
    assert_eq!(confirmed.processed_text, "편집된 문장이에요.");
    assert_eq!(confirmed.updated_at, mins(1));

    let escalate = s
        .create_draft(draft_input(&author.id, RiskLevel::Normal), t0())
        .await
        .unwrap();
    let escalated = s
        .confirm_draft(
            ConfirmDraft {
                author_id: author.id.clone(),
                letter_id: escalate.id.clone(),
                raw_text: None,
                processed_text: escalate.processed_text.clone(),
                risk_level: RiskLevel::Blocked,
                origin: testing::origin_input(&author.id, t0()),
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(
        (escalated.status, escalated.risk_level),
        (LetterStatus::RoutedToSupport, RiskLevel::High)
    );
}

/// Only letters never sent go, by the age of the preview, with their cached
/// translations; a sent letter of the same age and its translation stay.
async fn unsent_letters_are_purged_by_age(s: SqlStorage) {
    let author = user(&s).await;
    let translate = async |id: &str| {
        s.upsert_translation(
            hz_storage::NewContentTranslation {
                target_type: hz_core::TranslationTargetType::Letter,
                target_id: id.to_owned(),
                target_locale: "en_US".into(),
                source_locale: Some("ko_KR".into()),
                source_hash: hz_core::crypto::sha256_hex(id),
                translated_text: "A translated letter.".into(),
                model: "test-model".into(),
            },
            t0(),
        )
        .await
        .unwrap();
    };
    let sent = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let old = s
        .create_draft(draft_input(&author.id, RiskLevel::High), t0())
        .await
        .unwrap();
    let recent = s
        .create_draft(draft_input(&author.id, RiskLevel::Normal), mins(5))
        .await
        .unwrap();
    for id in [&sent.id, &old.id, &recent.id] {
        translate(id).await;
    }

    assert_eq!(s.purge_unsent_drafts(t0()).await.unwrap(), 0, "not older");
    assert_eq!(s.purge_unsent_drafts(mins(5)).await.unwrap(), 1);
    assert!(s.get_letter(&old.id).await.unwrap().is_none());
    assert!(s.get_letter(&sent.id).await.unwrap().is_some());
    assert!(s.get_draft(&author.id, &recent.id).await.unwrap().is_some());
    let translations = "SELECT COUNT(*) AS n FROM content_translations";
    assert_eq!(count(&s, translations).await, 2, "the purged one's is gone");

    // More than one batch.
    for _ in 0..501 {
        s.create_draft(draft_input(&author.id, RiskLevel::Normal), mins(6))
            .await
            .unwrap();
    }
    assert_eq!(s.purge_unsent_drafts(mins(7)).await.unwrap(), 502);
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM letters").await, 1);
    assert_eq!(count(&s, translations).await, 1);
}

async fn cancel_and_draft_visibility(s: SqlStorage) {
    let author = user(&s).await;
    let stranger = user(&s).await;
    let mut input = draft_input(&author.id, RiskLevel::Normal);
    input.emotion_tags = vec![" lonely ".into(), String::new(), "anxious".into()];
    let draft = s.create_draft(input, t0()).await.unwrap();
    assert_eq!(draft.status, LetterStatus::Draft);
    assert_eq!(draft.emotion_tags, vec!["lonely", "anxious"]);
    assert_eq!(draft.available_at, t0());
    assert_eq!(
        s.get_draft(&author.id, &draft.id).await.unwrap().unwrap(),
        draft
    );
    assert!(
        s.get_draft(&stranger.id, &draft.id)
            .await
            .unwrap()
            .is_none()
    );

    let foreign = s
        .confirm_draft(
            ConfirmDraft {
                author_id: stranger.id.clone(),
                letter_id: draft.id.clone(),
                raw_text: None,
                processed_text: draft.processed_text.clone(),
                risk_level: RiskLevel::Normal,
                origin: testing::origin_input(&stranger.id, t0()),
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            t0(),
        )
        .await;
    assert!(
        matches!(foreign, Err(StorageError::DraftNotFound)),
        "{foreign:?}"
    );

    assert!(!s.cancel_draft(&stranger.id, &draft.id).await.unwrap());
    assert!(s.cancel_draft(&author.id, &draft.id).await.unwrap());
    assert!(!s.cancel_draft(&author.id, &draft.id).await.unwrap());
    assert!(s.get_letter(&draft.id).await.unwrap().is_none());

    let submitted =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(1)).await;
    assert!(
        !s.cancel_draft(&author.id, &submitted.id).await.unwrap(),
        "only drafts can be cancelled"
    );
    assert!(
        s.get_draft(&author.id, &submitted.id)
            .await
            .unwrap()
            .is_none()
    );
    let again = s
        .confirm_draft(
            ConfirmDraft {
                author_id: author.id.clone(),
                letter_id: submitted.id.clone(),
                raw_text: None,
                processed_text: submitted.processed_text.clone(),
                risk_level: RiskLevel::Normal,
                origin: testing::origin_input(&author.id, mins(2)),
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            mins(2),
        )
        .await;
    assert!(
        matches!(again, Err(StorageError::DraftNotFound)),
        "{again:?}"
    );

    let unsent = s
        .create_draft(draft_input(&author.id, RiskLevel::Normal), mins(3))
        .await
        .unwrap();
    let mine = s.list_author_letters(&author.id, mins(4)).await.unwrap();
    assert_eq!(
        mine.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        vec![submitted.id.as_str()],
        "an unsent draft is not a letter in the inbox"
    );
    assert!(
        s.get_draft(&author.id, &unsent.id).await.unwrap().is_some(),
        "it stays reachable as a draft"
    );

    let unknown_author = s
        .create_draft(draft_input("no-such-user", RiskLevel::Normal), t0())
        .await;
    assert!(
        matches!(unknown_author, Err(StorageError::NotFound)),
        "{unknown_author:?}"
    );
}

async fn delete_cascades_to_dependents(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, t0(), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: true,
            helpful: false,
            too_judgmental: false,
            too_much_advice: false,
            report_reason: None,
        },
        mins(1),
    )
    .await
    .unwrap();
    for who in [&author.id, &responder.id] {
        s.add_comment(
            NewComment {
                letter_id: letter.id.clone(),
                author_id: who.clone(),
                selected_text: "마음".into(),
                content: "이 문장이 오래 남아요.".into(),
                max_per_user: 20,
                comment_id: hz_core::new_id(),
                origin: testing::origin_input(who, t0()),
                raw_seal: hz_storage::RawSealData::default(),
                mask_state: hz_core::MaskState::Full,
                pending_text: None,
            },
            mins(2),
        )
        .await
        .unwrap();
    }

    let foreign = s.delete_letter(&responder.id, &letter.id, mins(3)).await;
    assert!(
        matches!(foreign, Err(StorageError::NotFound)),
        "{foreign:?}"
    );
    s.delete_letter(&author.id, &letter.id, mins(3))
        .await
        .unwrap();

    assert!(s.get_letter(&letter.id).await.unwrap().is_none());
    assert!(s.get_reply(&reply.id).await.unwrap().is_none());
    assert!(
        s.get_match(&letter.id, &responder.id)
            .await
            .unwrap()
            .is_none()
    );
    for table in ["replies", "matches", "feedback", "letter_comments"] {
        assert_eq!(
            count(&s, &format!("SELECT COUNT(*) AS n FROM {table}")).await,
            0,
            "{table} rows cascade"
        );
    }
    let trail = events_for(&s, hz_core::ModerationTargetType::Letter, &letter.id).await;
    assert_eq!(
        trail.last().unwrap().action,
        "DELETED_BY_AUTHOR",
        "audit rows survive deletion"
    );
    assert!(s.get_user(&responder.id).await.unwrap().is_some());
}

async fn expand_and_desired_reply_type(s: SqlStorage) {
    let author = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;

    let foreign = s.expand_resonance(&stranger.id, &letter.id, 15, t0()).await;
    assert!(
        matches!(foreign, Err(StorageError::NotFound)),
        "{foreign:?}"
    );
    let same_cap = s
        .expand_resonance(&author.id, &letter.id, 7, t0())
        .await
        .unwrap();
    assert!(!same_cap.changed, "already at the expanded harmonic");
    let expanded = s
        .expand_resonance(&author.id, &letter.id, 15, mins(1))
        .await
        .unwrap();
    assert!(expanded.changed);
    assert_eq!(expanded.letter.max_replies, 15);
    let again = s
        .expand_resonance(&author.id, &letter.id, 15, mins(2))
        .await
        .unwrap();
    assert!(!again.changed);
    assert_eq!(again.letter.max_replies, 15);
    assert_eq!(again.letter.updated_at, mins(1), "a no-op writes nothing");

    let updated = s
        .update_desired_reply_type(&author.id, &letter.id, ReplyType::Advice, mins(3))
        .await
        .unwrap();
    assert_eq!(updated.desired_reply_type, ReplyType::Advice);
    assert_eq!(
        s.get_letter(&letter.id)
            .await
            .unwrap()
            .unwrap()
            .desired_reply_type,
        ReplyType::Advice
    );
    let forbidden = s
        .update_desired_reply_type(&stranger.id, &letter.id, ReplyType::Comfort, mins(3))
        .await;
    assert!(
        matches!(forbidden, Err(StorageError::NotFound)),
        "{forbidden:?}"
    );
}

async fn feedback_rules_and_trust(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let second = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    let feedback = |reply_id: &str, from: &str| SubmitFeedback {
        reply_id: reply_id.to_owned(),
        from_user_id: from.to_owned(),
        felt_understood: true,
        helpful: true,
        too_judgmental: false,
        too_much_advice: false,
        report_reason: None,
    };

    let pending = s
        .submit_feedback(feedback(&reply.id, &author.id), t0())
        .await;
    assert!(
        matches!(pending, Err(StorageError::Forbidden)),
        "PENDING replies take no feedback: {pending:?}"
    );
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, t0(), 600).await;
    let undelivered = s
        .submit_feedback(feedback(&reply.id, &author.id), mins(5))
        .await;
    assert!(
        matches!(undelivered, Err(StorageError::Forbidden)),
        "not delivered yet: {undelivered:?}"
    );
    let denied = s
        .submit_feedback(feedback(&reply.id, &responder.id), mins(11))
        .await;
    assert!(
        matches!(denied, Err(StorageError::Forbidden)),
        "only the letter author: {denied:?}"
    );
    let hidden = s
        .submit_feedback(feedback(&reply.id, &stranger.id), mins(11))
        .await;
    assert!(
        matches!(hidden, Err(StorageError::NotFound)),
        "only the letter author; a stranger cannot tell the reply exists: {hidden:?}"
    );
    let missing = s
        .submit_feedback(feedback("missing", &author.id), mins(11))
        .await;
    assert!(
        matches!(missing, Err(StorageError::NotFound)),
        "{missing:?}"
    );

    let outcome = s
        .submit_feedback(feedback(&reply.id, &author.id), mins(11))
        .await
        .unwrap();
    assert_eq!(outcome.responder_trust_score, 57);
    assert_eq!(
        s.get_user(&responder.id)
            .await
            .unwrap()
            .unwrap()
            .trust_score,
        57
    );
    let twice = s
        .submit_feedback(feedback(&reply.id, &author.id), mins(12))
        .await;
    assert!(
        matches!(twice, Err(StorageError::FeedbackExists)),
        "{twice:?}"
    );
    assert_eq!(
        s.get_user(&responder.id)
            .await
            .unwrap()
            .unwrap()
            .trust_score,
        57,
        "no double delta"
    );
    let detail = s
        .letter_detail(&letter.id, &author.id, mins(12))
        .await
        .unwrap()
        .unwrap();
    assert!(detail.replies[0].feedback_given);

    let second_reply = reply_as(&s, &letter.id, &second.id, mins(13)).await;
    moderate_reply(&s, &second_reply.id, ReplyStatus::Approved, mins(13), 0).await;
    let fellow = s
        .submit_feedback(feedback(&reply.id, &second.id), mins(13))
        .await;
    assert!(
        matches!(fellow, Err(StorageError::Forbidden)),
        "another responder of the letter is refused, not misled: {fellow:?}"
    );
    let report = s
        .submit_feedback(
            SubmitFeedback {
                reply_id: second_reply.id.clone(),
                from_user_id: author.id.clone(),
                felt_understood: false,
                helpful: false,
                too_judgmental: true,
                too_much_advice: false,
                report_reason: Some("  hurtful wording  ".into()),
            },
            mins(14),
        )
        .await
        .unwrap();
    assert_eq!(report.responder_trust_score, 50 - 5 - 8);
    let reports = s.list_reports(0).await.unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].report_reason, "hurtful wording");
    assert_eq!(reports[0].responder_handle, second.anonymous_handle);
    assert_eq!(reports[0].reporter_handle, author.anonymous_handle);
    assert_eq!(
        reports[0].reply_status,
        ReplyStatus::Approved,
        "reports do not change the reply status"
    );
}

async fn comment_authorization(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    // Delivered at t0: the responder's comments are visible to the author.
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, t0(), 0).await;
    let comment = |who: &str, content: &str| NewComment {
        letter_id: letter.id.clone(),
        author_id: who.to_owned(),
        selected_text: "공허".into(),
        content: content.to_owned(),
        max_per_user: 20,
        comment_id: hz_core::new_id(),
        origin: testing::origin_input(who, t0()),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    };

    let by_author = s
        .add_comment(comment(&author.id, "제 마음이 여기 있어요."), mins(1))
        .await
        .unwrap();
    let by_responder = s
        .add_comment(comment(&responder.id, "이 부분이 와닿았어요."), mins(2))
        .await
        .unwrap();
    let denied = s
        .add_comment(comment(&stranger.id, "지나가요."), mins(3))
        .await;
    assert!(matches!(denied, Err(StorageError::NotFound)), "{denied:?}");
    let empty = s.add_comment(comment(&author.id, "   "), mins(3)).await;
    assert!(
        matches!(empty, Err(StorageError::Validation { .. })),
        "{empty:?}"
    );

    let as_author = s
        .letter_detail(&letter.id, &author.id, mins(4))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        as_author
            .comments
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        vec![by_author.id.as_str(), by_responder.id.as_str()],
        "oldest first"
    );
    assert!(
        as_author.comments.iter().all(|c| c.can_delete),
        "the letter author may delete any comment"
    );
    assert!(as_author.comments[0].is_mine && !as_author.comments[1].is_mine);
    let as_responder = s
        .letter_detail(&letter.id, &responder.id, mins(4))
        .await
        .unwrap()
        .unwrap();
    assert!(!as_responder.comments[0].can_delete && as_responder.comments[1].can_delete);
    assert!(
        s.letter_detail(&letter.id, &stranger.id, mins(4))
            .await
            .unwrap()
            .is_none()
    );

    let forbidden = s.delete_comment(&by_author.id, &responder.id).await;
    assert!(
        matches!(forbidden, Err(StorageError::Forbidden)),
        "{forbidden:?}"
    );
    let hidden = s.delete_comment(&by_author.id, &stranger.id).await;
    assert!(
        matches!(hidden, Err(StorageError::NotFound)),
        "a stranger cannot tell the comment exists: {hidden:?}"
    );
    s.delete_comment(&by_responder.id, &author.id)
        .await
        .expect("letter author removes a responder comment");
    s.delete_comment(&by_author.id, &author.id)
        .await
        .expect("own comment");
    let gone = s.delete_comment(&by_author.id, &author.id).await;
    assert!(matches!(gone, Err(StorageError::NotFound)), "{gone:?}");
}

/// `max_per_user` (the live `commentMaxPerUser`) caps what one person leaves on
/// one letter. Per person: comments others cannot see (a pending responder's)
/// use up only their writer's room, so nobody can fill a letter for everyone.
/// Deleting one frees its writer's place, whoever deletes it; the relation
/// check comes first, so strangers learn nothing from a refusal.
async fn comments_are_capped_per_person(s: SqlStorage) {
    let author = user(&s).await;
    let delivered = user(&s).await;
    let pending = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let other = approved(&s, &author.id).await;
    let approved_reply = reply_as(&s, &letter.id, &delivered.id, t0()).await;
    moderate_reply(&s, &approved_reply.id, ReplyStatus::Approved, t0(), 0).await;
    // Not moderated: this responder's comments are hidden from the others.
    reply_as(&s, &letter.id, &pending.id, t0()).await;
    let comment = |letter_id: &str, who: &str| NewComment {
        letter_id: letter_id.to_owned(),
        author_id: who.to_owned(),
        selected_text: "마음".into(),
        content: "이 문장이 오래 남아요.".into(),
        max_per_user: 2,
        comment_id: hz_core::new_id(),
        origin: testing::origin_input(who, t0()),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    };
    let refused = |result: Result<hz_core::LetterComment, StorageError>| {
        assert!(
            matches!(result, Err(StorageError::CommentLimitReached)),
            "{result:?}"
        );
    };

    // The hidden writer fills their own room first; everyone else still has theirs.
    for at in 1..=2 {
        s.add_comment(comment(&letter.id, &pending.id), mins(at))
            .await
            .unwrap();
    }
    refused(
        s.add_comment(comment(&letter.id, &pending.id), mins(3))
            .await,
    );
    let mut authors = Vec::new();
    for at in 3..=4 {
        authors.push(
            s.add_comment(comment(&letter.id, &author.id), mins(at))
                .await
                .expect("hidden comments take none of the author's room"),
        );
    }
    let mut delivered_comments = Vec::new();
    for at in 5..=6 {
        delivered_comments.push(
            s.add_comment(comment(&letter.id, &delivered.id), mins(at))
                .await
                .unwrap(),
        );
    }
    refused(
        s.add_comment(comment(&letter.id, &author.id), mins(7))
            .await,
    );
    refused(
        s.add_comment(comment(&letter.id, &delivered.id), mins(7))
            .await,
    );
    let stranger_try = s
        .add_comment(comment(&letter.id, &stranger.id), mins(7))
        .await;
    assert!(
        matches!(stranger_try, Err(StorageError::NotFound)),
        "a stranger cannot tell the letter exists: {stranger_try:?}"
    );
    assert_eq!(
        StorageError::CommentLimitReached.code(),
        hz_core::ErrorCode::CommentLimitReached
    );

    // Another letter has its own room.
    s.add_comment(comment(&other.id, &author.id), mins(8))
        .await
        .expect("the cap is per letter");

    // Deleting one of your own frees exactly one place...
    s.delete_comment(&authors[0].id, &author.id).await.unwrap();
    s.add_comment(comment(&letter.id, &author.id), mins(9))
        .await
        .expect("a freed place");
    refused(
        s.add_comment(comment(&letter.id, &author.id), mins(10))
            .await,
    );
    // ...and so does the letter author deleting a responder's.
    s.delete_comment(&delivered_comments[0].id, &author.id)
        .await
        .unwrap();
    s.add_comment(comment(&letter.id, &delivered.id), mins(11))
        .await
        .expect("the responder's place was freed");

    // A lowered cap refuses new comments and keeps every one held.
    refused(
        s.add_comment(
            NewComment {
                max_per_user: 1,
                ..comment(&letter.id, &author.id)
            },
            mins(12),
        )
        .await,
    );
    let detail = s
        .letter_detail(&letter.id, &author.id, mins(13))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        detail.comments.len(),
        4,
        "the author sees their two and the delivered responder's two, not the pending responder's"
    );
}

/// One person's comments arriving together one short of the cap: exactly one is
/// stored (the letter row is locked on Postgres; SQLite writers are serialized).
async fn concurrent_comments_never_pass_the_cap(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let comment = || NewComment {
        letter_id: letter.id.clone(),
        author_id: author.id.clone(),
        selected_text: String::new(),
        content: "함께 도착한 댓글".into(),
        max_per_user: 10,
        comment_id: hz_core::new_id(),
        origin: testing::origin_input(&author.id, t0()),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    };
    for i in 0..9 {
        s.add_comment(comment(), mins(i)).await.unwrap();
    }

    let barrier = Arc::new(Barrier::new(6));
    let tasks: Vec<_> = (0..6)
        .map(|_| {
            let (s, barrier, input) = (s.clone(), barrier.clone(), comment());
            tokio::spawn(async move {
                barrier.wait().await;
                s.add_comment(input, mins(20)).await
            })
        })
        .collect();
    let mut stored = 0;
    for result in futures::future::join_all(tasks).await {
        match result.unwrap() {
            Ok(_) => stored += 1,
            Err(StorageError::CommentLimitReached) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(stored, 1, "only the tenth comment fits");
    let held = s
        .letter_detail(&letter.id, &author.id, mins(30))
        .await
        .unwrap()
        .unwrap()
        .comments
        .len();
    assert_eq!(held, 10);
}

/// Pool loads and rival claims never expire leases themselves, so every
/// elapsed lease is returned by `expire_stale_claims` (→ `lease.updated`).
async fn pool_and_claims_leave_expiry_to_the_daemon(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b, q) = (user(&s).await, user(&s).await, user(&s).await);
    let contested = approved(&s, &author.id).await;
    let idle = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&contested.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    s.claim_letter_for_reply(&idle.id, &a.id, mins(1), LEASE)
        .await
        .unwrap();

    // Both leases elapsed; pool loads by anyone see the letters as free…
    let pool = s
        .find_available_reply_letters(&q.id, mins(20), LEASE, 0)
        .await
        .unwrap();
    assert_eq!(pool.len(), 2, "elapsed leases no longer hide letters");
    let own = s
        .find_available_reply_letters(&a.id, mins(20), LEASE, 0)
        .await
        .unwrap();
    assert!(
        own.iter().all(|p| !p.held_by_me),
        "an elapsed lease is not held"
    );
    // …and a rival claims one of them.
    s.claim_letter_for_reply(&contested.id, &b.id, mins(20), LEASE)
        .await
        .unwrap();
    for letter_id in [&contested.id, &idle.id] {
        assert_eq!(
            s.get_match(letter_id, &a.id).await.unwrap().unwrap().status,
            MatchStatus::Offered,
            "no silent expiry by pool loads or rival claims"
        );
    }

    let mut expired: Vec<_> = s
        .expire_stale_claims(mins(20), LEASE)
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.letter_id, e.responder_id))
        .collect();
    expired.sort();
    let mut expected = vec![
        (contested.id.clone(), a.id.clone()),
        (idle.id.clone(), a.id.clone()),
    ];
    expected.sort();
    assert_eq!(expired, expected, "every elapsed lease is reported");
    assert!(
        s.expire_stale_claims(mins(20), LEASE)
            .await
            .unwrap()
            .is_empty(),
        "exactly once"
    );
    assert_eq!(
        s.get_match(&contested.id, &b.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Offered,
        "the rival's live lease is untouched"
    );
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&contested.id, &a.id, mins(21), LEASE)
                .await
        ),
        ClaimError::LockedByAnother
    );
}

/// An APPROVED letter whose risk goes back to NORMAL after its dispatch was
/// taken (and withheld by the scheduler) is handed out again.
async fn risk_cleared_letters_are_redispatched(s: SqlStorage) {
    let author = user(&s).await;
    let moderate = |letter_id: &str, risk| ModerateLetter {
        letter_id: letter_id.to_owned(),
        status: LetterStatus::Approved,
        risk_level: risk,
        reason: None,
        actor: hz_storage::testing::test_actor(StaffRole::Admin),
    };
    let taken = |s: &SqlStorage, at| {
        let s = s.clone();
        async move {
            s.take_due_letter_dispatches(at, 0)
                .await
                .unwrap()
                .into_iter()
                .map(|d| d.letter_id)
                .collect::<Vec<_>>()
        }
    };

    // Approved, then taken out of the pool before its dispatch: matured and
    // taken (not peer-visible).
    let sensitive =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, t0()).await;
    s.moderate_letter(moderate(&sensitive.id, RiskLevel::Normal), t0(), 0)
        .await
        .unwrap();
    s.moderate_letter(moderate(&sensitive.id, RiskLevel::Sensitive), t0(), 0)
        .await
        .unwrap();
    assert_eq!(taken(&s, secs(1)).await, vec![sensitive.id.clone()]);

    // A HIGH → SENSITIVE override keeps it out of the pool: nothing re-armed.
    let still = s
        .override_letter_risk(
            hz_storage::OverrideLetterRisk {
                letter_id: sensitive.id.clone(),
                risk_level: RiskLevel::High,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            secs(2),
        )
        .await
        .unwrap();
    assert_eq!(still.dispatched_at, Some(secs(1)));
    assert!(taken(&s, secs(3)).await.is_empty());

    // Cleared to NORMAL: re-armed and handed out exactly once more.
    let cleared = s
        .override_letter_risk(
            hz_storage::OverrideLetterRisk {
                letter_id: sensitive.id.clone(),
                risk_level: RiskLevel::Normal,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            mins(1),
        )
        .await
        .unwrap();
    assert!(cleared.dispatched_at.is_none());
    assert_eq!(
        s.get_letter(&sensitive.id)
            .await
            .unwrap()
            .unwrap()
            .dispatched_at,
        None
    );
    assert_eq!(taken(&s, mins(2)).await, vec![sensitive.id.clone()]);
    assert!(taken(&s, mins(3)).await.is_empty());

    // Same through a same-status moderation: NORMAL → SENSITIVE → NORMAL.
    let open = approved(&s, &author.id).await;
    assert_eq!(taken(&s, mins(4)).await, vec![open.id.clone()]);
    let hidden = s
        .moderate_letter(moderate(&open.id, RiskLevel::Sensitive), mins(5), 2760)
        .await
        .unwrap();
    assert_eq!(
        hidden.dispatched_at,
        Some(mins(4)),
        "leaving the pool keeps the stamp"
    );
    assert!(taken(&s, mins(6)).await.is_empty());
    let back = s
        .moderate_letter(moderate(&open.id, RiskLevel::Normal), mins(7), 2760)
        .await
        .unwrap();
    assert!(back.dispatched_at.is_none());
    // spec-api §7.25: re-entering the pool restarts the Schumann buffer.
    assert_eq!(
        back.available_at,
        mins(7 + 46),
        "buffered like a new approval"
    );
    assert_eq!(
        s.get_letter(&open.id).await.unwrap().unwrap().available_at,
        mins(53)
    );
    assert!(
        taken(&s, mins(52)).await.is_empty(),
        "not handed out before the buffer elapses"
    );
    assert_eq!(taken(&s, mins(53)).await, vec![open.id.clone()]);

    // Overrides of letters that are not APPROVED never touch dispatch.
    let pending =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, t0()).await;
    let overridden = s
        .override_letter_risk(
            hz_storage::OverrideLetterRisk {
                letter_id: pending.id.clone(),
                risk_level: RiskLevel::Normal,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Moderator),
            },
            mins(9),
        )
        .await
        .unwrap();
    assert_eq!(overridden.status, LetterStatus::Pending);
    assert!(taken(&s, mins(10)).await.is_empty());
}

/// spec-api §7.25 (variant B): clearing an APPROVED letter's risk back to
/// NORMAL hours after its approval buffers it like a fresh approval instead
/// of making it peer-visible at once.
async fn risk_override_with_delay_restarts_the_buffer(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let override_to = |letter_id: &str, risk| OverrideLetterRisk {
        letter_id: letter_id.to_owned(),
        risk_level: risk,
        reason: None,
        actor: hz_storage::testing::test_actor(StaffRole::Moderator),
    };
    let held = testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, t0()).await;
    // Approved for peers and taken back out of the pool at once.
    for risk_level in [RiskLevel::Normal, RiskLevel::Sensitive] {
        s.moderate_letter(
            ModerateLetter {
                letter_id: held.id.clone(),
                status: LetterStatus::Approved,
                risk_level,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            t0(),
            2760,
        )
        .await
        .unwrap();
    }
    let pool_ids = |at| {
        let (s, responder) = (s.clone(), responder.id.clone());
        async move {
            s.find_available_reply_letters(&responder, at, LEASE, 0)
                .await
                .unwrap()
                .into_iter()
                .map(|p| p.id)
                .collect::<Vec<_>>()
        }
    };

    // Two hours later (the first buffer long elapsed) a moderator clears it.
    let escalated = s
        .override_letter_risk_with_delay(override_to(&held.id, RiskLevel::High), mins(100), 2760)
        .await
        .unwrap();
    assert_eq!(escalated.available_at, mins(46), "leaving no pool: kept");
    let cleared = s
        .override_letter_risk_with_delay(override_to(&held.id, RiskLevel::Normal), mins(120), 2760)
        .await
        .unwrap();
    assert_eq!(cleared.available_at, mins(166), "a new Schumann buffer");
    assert!(cleared.dispatched_at.is_none());
    let stored = s.get_letter(&held.id).await.unwrap().unwrap();
    assert_eq!(
        (stored.risk_level, stored.available_at),
        (RiskLevel::Normal, mins(166))
    );
    assert!(
        pool_ids(mins(121)).await.is_empty(),
        "not peer-visible at once"
    );
    assert!(pool_ids(mins(165)).await.is_empty());
    assert_eq!(pool_ids(mins(166)).await, vec![held.id.clone()]);

    // Already NORMAL, or not APPROVED: nothing re-enters, nothing moves.
    let again = s
        .override_letter_risk_with_delay(override_to(&held.id, RiskLevel::Normal), mins(170), 2760)
        .await
        .unwrap();
    assert_eq!(again.available_at, mins(166));
    let pending =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, t0()).await;
    let before = s
        .get_letter(&pending.id)
        .await
        .unwrap()
        .unwrap()
        .available_at;
    let overridden = s
        .override_letter_risk_with_delay(override_to(&pending.id, RiskLevel::Normal), mins(5), 2760)
        .await
        .unwrap();
    assert_eq!(overridden.status, LetterStatus::Pending);
    assert_eq!(overridden.available_at, before);
}

/// A new holder's claim expires (and reports) the previous holder's elapsed
/// lease in the same transaction: the stale row can neither emit a late
/// `EXPIRED` for the letter nor come back to life when the lease window grows.
async fn claims_retire_elapsed_foreign_leases(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b, c) = (user(&s).await, user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&letter.id, &a.id, t0(), LEASE)
        .await
        .unwrap();

    // A's lease is still active: the hand-over is refused and nothing changes.
    assert_eq!(
        claim_err(
            s.claim_letter_retiring_elapsed(&letter.id, &b.id, mins(14), LEASE)
                .await
        ),
        ClaimError::LockedByAnother
    );
    assert_eq!(
        s.get_match(&letter.id, &a.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Offered
    );

    // Elapsed: B takes over and A's lease is retired in the same transaction.
    let outcome = s
        .claim_letter_retiring_elapsed(&letter.id, &b.id, mins(20), LEASE)
        .await
        .unwrap();
    assert_eq!(outcome.grant.lease_started_at, mins(20));
    let retired: Vec<_> = outcome
        .retired
        .iter()
        .map(|e| (e.letter_id.as_str(), e.responder_id.as_str()))
        .collect();
    assert_eq!(retired, vec![(letter.id.as_str(), a.id.as_str())]);
    assert_eq!(
        s.get_match(&letter.id, &a.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Expired
    );
    assert!(
        s.expire_stale_claims(mins(20), LEASE)
            .await
            .unwrap()
            .is_empty(),
        "reported once: the daemon finds nothing left"
    );

    // An admin raises the window: A's old row stays expired, B keeps the
    // letter and can still submit.
    let wide = 60;
    assert_eq!(
        claim_err(
            s.claim_letter_retiring_elapsed(&letter.id, &c.id, mins(25), wide)
                .await
        ),
        ClaimError::LockedByAnother,
        "B holds it"
    );
    let reply = s
        .submit_reply(reply_input(&letter.id, &b.id), mins(25), wide)
        .await
        .expect("the new holder is not locked out by a stale lease");
    assert_eq!(reply.responder_id, b.id);

    // Re-claiming one's own elapsed lease retires nobody else's.
    let other = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&other.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    let own = s
        .claim_letter_retiring_elapsed(&other.id, &a.id, mins(30), LEASE)
        .await
        .unwrap();
    assert!(own.retired.is_empty());
    assert_eq!(
        s.get_match(&other.id, &a.id)
            .await
            .unwrap()
            .unwrap()
            .created_at,
        mins(30)
    );
}

/// A release that arrives after the lease elapsed reports nothing: the row
/// is left for the expiry daemon, or was already retired by a new holder.
async fn late_releases_never_end_a_lease_on_a_taken_letter(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b) = (user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&letter.id, &a.id, t0(), LEASE)
        .await
        .unwrap();
    assert!(
        !s.release_active_letter_claim(&letter.id, &a.id, mins(15), LEASE)
            .await
            .unwrap(),
        "elapsed at the window boundary"
    );
    assert_eq!(
        s.get_match(&letter.id, &a.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Offered,
        "left for the daemon"
    );
    let outcome = s
        .claim_letter_retiring_elapsed(&letter.id, &b.id, mins(16), LEASE)
        .await
        .unwrap();
    assert_eq!(outcome.retired.len(), 1);
    assert!(
        !s.release_active_letter_claim(&letter.id, &a.id, mins(17), LEASE)
            .await
            .unwrap(),
        "A's late release cannot touch the letter B now holds"
    );
    assert_eq!(
        s.get_match(&letter.id, &b.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Offered
    );

    // An active lease is released as before.
    assert!(
        s.release_active_letter_claim(&letter.id, &b.id, mins(18), LEASE)
            .await
            .unwrap()
    );
    assert_eq!(
        s.get_match(&letter.id, &b.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Skipped
    );
    assert!(
        !s.release_active_letter_claim(&letter.id, &b.id, mins(18), LEASE)
            .await
            .unwrap()
    );
}

/// Responder comments reach other viewers only once the responder's reply is
/// APPROVED and delivered — never while it is pending, buffered or rejected.
async fn comments_follow_reply_delivery(s: SqlStorage) {
    let author = user(&s).await;
    let (early, late, rejected) = (user(&s).await, user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;
    let early_reply = reply_as(&s, &letter.id, &early.id, t0()).await;
    let late_reply = reply_as(&s, &letter.id, &late.id, t0()).await;
    let rejected_reply = reply_as(&s, &letter.id, &rejected.id, t0()).await;
    moderate_reply(&s, &early_reply.id, ReplyStatus::Approved, t0(), 0).await;
    moderate_reply(&s, &rejected_reply.id, ReplyStatus::Rejected, t0(), 0).await;

    let mut ids = std::collections::HashMap::new();
    for (who, at) in [
        (&author.id, 1),
        (&early.id, 2),
        (&late.id, 3),
        (&rejected.id, 4),
    ] {
        let comment = s
            .add_comment(
                NewComment {
                    letter_id: letter.id.clone(),
                    author_id: who.clone(),
                    selected_text: "마음".into(),
                    content: "이 문장이 오래 남아요.".into(),
                    max_per_user: 20,
                    comment_id: hz_core::new_id(),
                    origin: testing::origin_input(who, t0()),
                    raw_seal: hz_storage::RawSealData::default(),
                    mask_state: hz_core::MaskState::Full,
                    pending_text: None,
                },
                mins(at),
            )
            .await
            .expect("author and every responder may comment");
        ids.insert(who.clone(), comment.id);
    }
    let seen = |viewer: String, at| {
        let s = s.clone();
        let letter_id = letter.id.clone();
        async move {
            s.letter_detail(&letter_id, &viewer, at)
                .await
                .unwrap()
                .unwrap()
                .comments
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>()
        }
    };

    // Pending (late) and rejected responders' comments stay hidden.
    assert_eq!(
        seen(author.id.clone(), mins(5)).await,
        vec![ids[&author.id].clone(), ids[&early.id].clone()]
    );
    assert_eq!(
        seen(late.id.clone(), mins(5)).await,
        vec![
            ids[&author.id].clone(),
            ids[&early.id].clone(),
            ids[&late.id].clone()
        ],
        "a responder always sees their own comments"
    );
    assert_eq!(
        seen(rejected.id.clone(), mins(5)).await,
        vec![
            ids[&author.id].clone(),
            ids[&early.id].clone(),
            ids[&rejected.id].clone()
        ]
    );

    // Approved with a Schumann delay: hidden until delivered_at.
    moderate_reply(&s, &late_reply.id, ReplyStatus::Approved, mins(6), 600).await;
    assert_eq!(seen(author.id.clone(), mins(15)).await.len(), 2);
    assert_eq!(
        seen(author.id.clone(), mins(16)).await,
        vec![
            ids[&author.id].clone(),
            ids[&early.id].clone(),
            ids[&late.id].clone()
        ],
        "visible once the reply is delivered"
    );
    assert_eq!(
        seen(early.id.clone(), mins(16)).await.len(),
        3,
        "other responders follow the same rule"
    );
}

/// A masked letter (`hz_core::routing::should_mask_letter_content`) shows no
/// passage and no resonance meter, so it takes no comments and no expansion:
/// its author and responders get `LetterMasked`, strangers still `NotFound`.
async fn masked_letters_refuse_comments_and_expansion(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, t0(), 0).await;
    let comment = |letter_id: &str, who: &str| NewComment {
        letter_id: letter_id.to_owned(),
        author_id: who.to_owned(),
        selected_text: "마음".into(),
        content: "이 문장이 오래 남아요.".into(),
        max_per_user: 20,
        comment_id: hz_core::new_id(),
        origin: testing::origin_input(who, t0()),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    };
    let set_risk = |risk, at| {
        let s = s.clone();
        let letter_id = letter.id.clone();
        async move {
            s.override_letter_risk(
                OverrideLetterRisk {
                    letter_id,
                    risk_level: risk,
                    reason: None,
                    actor: hz_storage::testing::test_actor(StaffRole::Moderator),
                },
                at,
            )
            .await
            .unwrap();
        }
    };

    // Raised to SENSITIVE after a reply arrived: masked for everyone.
    set_risk(RiskLevel::Sensitive, mins(1)).await;
    for who in [&author.id, &responder.id] {
        let refused = s.add_comment(comment(&letter.id, who), mins(2)).await;
        assert!(
            matches!(refused, Err(StorageError::LetterMasked)),
            "{refused:?}"
        );
    }
    let unrelated = s
        .add_comment(comment(&letter.id, &stranger.id), mins(2))
        .await;
    assert!(
        matches!(unrelated, Err(StorageError::NotFound)),
        "{unrelated:?}"
    );
    let expand = s
        .expand_resonance(&author.id, &letter.id, 15, mins(2))
        .await;
    assert!(
        matches!(expand, Err(StorageError::LetterMasked)),
        "{expand:?}"
    );
    let foreign = s
        .expand_resonance(&stranger.id, &letter.id, 15, mins(2))
        .await;
    assert!(
        matches!(foreign, Err(StorageError::NotFound)),
        "{foreign:?}"
    );
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM letter_comments").await,
        0
    );
    assert_eq!(
        s.get_letter(&letter.id).await.unwrap().unwrap().max_replies,
        7
    );

    // Cleared back to NORMAL: both work again.
    set_risk(RiskLevel::Normal, mins(3)).await;
    s.add_comment(comment(&letter.id, &responder.id), mins(4))
        .await
        .unwrap();
    let expanded = s
        .expand_resonance(&author.id, &letter.id, 15, mins(4))
        .await
        .unwrap();
    assert!(expanded.changed);

    // Letters masked by their routing refuse too, whatever the cap.
    for risk in [RiskLevel::Sensitive, RiskLevel::High, RiskLevel::Blocked] {
        let routed = testing::create_submitted_letter(&s, &author.id, risk, mins(5)).await;
        let refused = s
            .add_comment(comment(&routed.id, &author.id), mins(6))
            .await;
        assert!(
            matches!(refused, Err(StorageError::LetterMasked)),
            "{risk:?}: {refused:?}"
        );
        let expand = s
            .expand_resonance(&author.id, &routed.id, 15, mins(6))
            .await;
        assert!(
            matches!(expand, Err(StorageError::LetterMasked)),
            "{risk:?}: {expand:?}"
        );
    }
}

/// Deleting a letter keeps the audit rows but drops the author's free-text
/// report reasons that `feedback` (which cascades) no longer holds.
async fn delete_scrubs_report_reasons_from_audit(s: SqlStorage) {
    const REPORT: &str = "they guessed where I live and wrote it out";
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, t0(), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some(REPORT.into()),
        },
        mins(1),
    )
    .await
    .unwrap();
    // An unrelated letter's report must survive the deletion untouched.
    let other = approved(&s, &author.id).await;
    let other_reply = reply_as(&s, &other.id, &responder.id, t0()).await;
    moderate_reply(&s, &other_reply.id, ReplyStatus::Approved, t0(), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: other_reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: false,
            too_much_advice: true,
            report_reason: Some("keep me".into()),
        },
        mins(1),
    )
    .await
    .unwrap();

    s.delete_letter(&author.id, &letter.id, mins(2))
        .await
        .unwrap();

    let trail = events_for(&s, hz_core::ModerationTargetType::Reply, &reply.id).await;
    let reported = trail
        .iter()
        .find(|e| e.action == "REPORTED")
        .expect("the REPORTED audit row survives");
    assert_eq!(reported.reason, None, "its free-text reason is gone");
    assert_eq!(
        count(
            &s,
            &format!(
                "SELECT COUNT(*) AS n FROM moderation_events WHERE reason LIKE '%{}%'",
                &REPORT[..20]
            )
        )
        .await,
        0
    );
    let kept = last_event(&s, hz_core::ModerationTargetType::Reply, &other_reply.id).await;
    assert_eq!(
        (kept.action.as_str(), kept.reason.as_deref()),
        ("REPORTED", Some("keep me"))
    );
}
