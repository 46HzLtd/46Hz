//! Daemon behaviour against a real database (embedded SQLite always, Postgres
//! when `HZ_TEST_DATABASE_URL` is set): Schumann dispatch of letters and
//! replies, lease expiry with the live lease window, origin purge with the
//! live retention setting, batch draining, and recovery after storage failures.

#[macro_use]
mod common;

use std::panic::AssertUnwindSafe;
use std::time::Duration as StdDuration;

use chrono::{Duration, Months, Utc};
use common::*;
use futures::FutureExt;
use hz_core::events::{Audience, EventBus, HzEvent, LeaseUpdated, LetterAvailable, ReplyDelivered};
use hz_core::{
    AccessLogOutcome, AgeRange, HoldEnd, HoldTargetType, LetterPool, LetterStatus, MatchStatus,
    ModerationTargetType, OriginTargetType, RegisterEntryKind, RiskLevel, StaffRole,
};
use hz_scheduler::kept_time::START_GAP;
use hz_scheduler::{DispatchCounts, Scheduler, SchedulerIntervals};
use hz_storage::testing;
use hz_storage::{
    DeleteLetterOutcome, HoldItem, ModerateLetter, ModerationLogQuery, NewPreservationHold,
    NewStaffAccessLog, NewStaffAccessLogReview, NewStaffAccount, NewUser, OverrideLetterRisk,
    SealedCopyPayload, SqlStorage, StaffAccessLogQuery, StaffCodeLimits, StaffCodeTry,
    StaffPassphrase, StorageEngine,
};
use tokio::sync::watch;

dual!(
    letter_available_after_delivery_delay,
    reply_delivered_after_delivery_delay,
    non_peer_visible_letters_are_withheld,
    failing_letter_reads_never_cost_an_announcement,
    risk_cleared_right_after_the_take_is_announced_once,
    replies_are_delivered_when_the_letter_stage_panics,
    dispatch_drains_in_batches,
    lease_expiry_honours_live_lease_window,
    origin_purge_honours_live_retention,
    troubling_retention_purge_honours_live_retention,
    preservation_requests_hold_back_the_purge_until_they_run_out,
    a_clock_jump_never_purges_or_ends_anything_early,
    the_first_pass_waits_for_the_kept_time,
    staff_access_log_purge_honours_live_retention,
    staff_revocations_are_purged_once_their_token_expired,
    a_purge_pass_forgets_old_wrong_codes_and_browsers_of_the_staff_sign_in,
    expired_mailbox_letters_go_after_the_live_period,
    unused_mailboxes_and_old_review_history_go_after_the_live_periods,
    unsent_letters_go_after_the_live_period,
    an_expired_counselor_pool_letter_is_never_announced,
    daemons_recover_after_storage_failures,
);

/// A letter left on the review screen goes after the live
/// `draftRetentionDays`; a sent one stays, and nothing is announced.
async fn unsent_letters_go_after_the_live_period(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let draft = s
        .create_draft(testing::draft_input(&author.id, RiskLevel::High), t0())
        .await
        .unwrap();
    let sent = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) =
        scheduler_at(dyn_storage(&s), &settings, &bus, t0() + Duration::days(7));
    assert_eq!(scheduler.run_unsent_draft_purge_once().await.unwrap(), 0);
    clock.set(t0() + Duration::days(7) + Duration::seconds(1));
    settings.write().unwrap().draft_retention_days = 8;
    assert_eq!(scheduler.run_unsent_draft_purge_once().await.unwrap(), 0);
    settings.write().unwrap().draft_retention_days = 7;
    assert_eq!(scheduler.run_unsent_draft_purge_once().await.unwrap(), 1);
    assert!(s.get_letter(&draft.id).await.unwrap().is_none());
    assert!(s.get_letter(&sent.id).await.unwrap().is_some());
    assert!(drain(&mut rx).is_empty());
}

/// The letter of someone aged 14 to 17 (the counselor pool, APPROVED once a
/// counselor answered) goes with its expired mailbox like any other, but its
/// id never reaches a peer's stream: only a letter that was in the peer pool
/// is announced.
async fn an_expired_counselor_pool_letter_is_never_announced(s: SqlStorage) {
    let young = s
        .create_user(
            NewUser {
                age_range: AgeRange::Under18,
                ..testing::new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    let adult = testing::create_user(&s, t0()).await;
    let theirs = testing::create_approved_letter(&s, &young.id, t0()).await;
    assert_eq!(
        (theirs.pool, theirs.status),
        (LetterPool::Counselor, LetterStatus::Approved)
    );
    let peer = testing::create_approved_letter(&s, &adult.id, t0()).await;
    s.revoke_all_sessions(&young.id).await.unwrap();
    s.revoke_all_sessions(&adult.id).await.unwrap();

    let start = t0() + Duration::days(10);
    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, start);
    settings.write().unwrap().expired_mailbox_letter_days = 1;
    // Stamped now, deleted once the period is over.
    assert!(
        scheduler
            .run_expired_mailbox_purge_once()
            .await
            .unwrap()
            .deleted
            .is_empty()
    );
    clock.set(start + Duration::days(2));
    let run = scheduler.run_expired_mailbox_purge_once().await.unwrap();
    let flag = |id: &str| {
        run.deleted
            .iter()
            .find(|d| d.letter_id == id)
            .map(|d| d.was_in_peer_pool)
    };
    assert_eq!(flag(&theirs.id), Some(false), "{run:?}");
    assert_eq!(flag(&peer.id), Some(true), "{run:?}");
    assert!(s.get_letter(&theirs.id).await.unwrap().is_none());

    // Only the peer letter is announced; no user stream hears of the other.
    let events = drain(&mut rx);
    assert_eq!(
        events,
        vec![HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: peer.id.clone(),
            status: MatchStatus::Expired,
            expires_at: None,
            responder_id: String::new(),
        })]
    );
    let peer_stream = Audience::User {
        user_id: "any-peer".into(),
    };
    assert!(
        !events
            .iter()
            .any(|e| e.is_visible_to(&peer_stream) && e.data_json().contains(&theirs.id))
    );
}

/// A mailbox left without any session is stamped at the first pass; its
/// letters go once the stamp is older than the live `expiredMailboxLetterDays`,
/// and peers' views drop a deleted letter that was in the pool.
async fn expired_mailbox_letters_go_after_the_live_period(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let active = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &author.id, t0()).await;
    let kept = testing::create_approved_letter(&s, &active.id, t0()).await;
    s.revoke_all_sessions(&author.id).await.unwrap();

    let start = t0() + Duration::days(10);
    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, start);
    settings.write().unwrap().expired_mailbox_letter_days = 30;

    // Stamped now: nothing is deleted yet.
    let run = scheduler.run_expired_mailbox_purge_once().await.unwrap();
    assert!(run.deleted.is_empty() && run.kept_for_seal == 0, "{run:?}");
    assert!(drain(&mut rx).is_empty());

    // A day before the period ends: still kept.
    clock.set(start + Duration::days(29));
    assert!(
        scheduler
            .run_expired_mailbox_purge_once()
            .await
            .unwrap()
            .deleted
            .is_empty()
    );

    // A live change applies at the next run: 20 days are already over.
    settings.write().unwrap().expired_mailbox_letter_days = 20;
    let run = scheduler.run_expired_mailbox_purge_once().await.unwrap();
    assert_eq!(
        run.deleted
            .iter()
            .map(|d| d.letter_id.as_str())
            .collect::<Vec<_>>(),
        vec![letter.id.as_str()]
    );
    assert_eq!(
        drain(&mut rx),
        vec![HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: letter.id.clone(),
            status: MatchStatus::Expired,
            expires_at: None,
            responder_id: String::new(),
        })]
    );
    assert!(s.get_letter(&letter.id).await.unwrap().is_none());
    assert!(s.get_letter(&kept.id).await.unwrap().is_some());
    assert!(
        s.get_user(&author.id).await.unwrap().is_some(),
        "the mailbox stays"
    );

    // The hourly pass of daemon 3 runs it too, by the time it keeps.
    let other = testing::create_user(&s, t0()).await;
    let gone = testing::create_approved_letter(&s, &other.id, t0()).await;
    s.revoke_all_sessions(&other.id).await.unwrap();
    let (pass_scheduler, pass_clock) = scheduler_at(dyn_storage(&s), &settings, &bus, start);
    assert!(pass_scheduler.run_origin_purge_pass_once().await.is_some());
    assert!(
        s.get_letter(&gone.id).await.unwrap().is_some(),
        "stamped, not yet deleted"
    );
    pass_clock.advance(Duration::days(21));
    assert!(pass_scheduler.run_origin_purge_pass_once().await.is_some());
    assert!(
        s.get_letter(&gone.id).await.unwrap().is_none(),
        "deleted by the pass"
    );
}

/// The mailbox itself goes after the live `mailboxRetentionMonths` once it is
/// empty, the review history after the live `moderationLogRetentionMonths`
/// (calendar months, the cutoff itself kept).
async fn unused_mailboxes_and_old_review_history_go_after_the_live_periods(s: SqlStorage) {
    let gone = testing::create_user(&s, t0()).await;
    let writer = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &writer.id, t0()).await;
    s.revoke_all_sessions(&gone.id).await.unwrap();
    s.mark_sessionless_mailboxes(t0()).await.unwrap();
    let after = |months: u32| t0().checked_add_months(Months::new(months)).unwrap();
    let history = async |s: &SqlStorage| {
        s.list_moderation_events(ModerationLogQuery {
            target_type: Some(ModerationTargetType::Letter),
            target_id: Some(letter.id.clone()),
            limit: 0,
        })
        .await
        .unwrap()
        .len()
    };
    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, after(12));

    settings.write().unwrap().mailbox_retention_months = 13;
    assert_eq!(scheduler.run_unused_mailbox_purge_once().await.unwrap(), 0);
    settings.write().unwrap().mailbox_retention_months = 12;
    assert_eq!(scheduler.run_unused_mailbox_purge_once().await.unwrap(), 1);
    assert!(s.get_user(&gone.id).await.unwrap().is_none());
    assert!(s.get_user(&writer.id).await.unwrap().is_some());

    clock.set(after(24));
    let written = history(&s).await;
    assert!(written > 0);
    scheduler.run_moderation_log_purge_once().await.unwrap();
    assert_eq!(history(&s).await, written, "the cutoff itself is kept");
    settings.write().unwrap().moderation_log_retention_months = 23;
    scheduler.run_moderation_log_purge_once().await.unwrap();
    assert_eq!(history(&s).await, 0);
    assert!(drain(&mut rx).is_empty(), "nothing is announced");

    // A value below the bounds (a damaged row) deletes nothing.
    settings.write().unwrap().mailbox_retention_months = 0;
    settings.write().unwrap().moderation_log_retention_months = 0;
    assert_eq!(scheduler.run_unused_mailbox_purge_once().await.unwrap(), 0);
    assert_eq!(scheduler.run_moderation_log_purge_once().await.unwrap(), 0);

    // The hourly pass of daemon 3 runs both, by the time it keeps.
    let empty = testing::create_user(&s, t0()).await;
    s.revoke_all_sessions(&empty.id).await.unwrap();
    settings.write().unwrap().mailbox_retention_months = 6;
    settings.write().unwrap().moderation_log_retention_months = 12;
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, after(24));
    assert!(scheduler.run_origin_purge_pass_once().await.is_some());
    assert!(s.get_user(&empty.id).await.unwrap().is_some(), "stamped");
    clock.advance(Duration::days(190));
    assert!(scheduler.run_origin_purge_pass_once().await.is_some());
    assert!(s.get_user(&empty.id).await.unwrap().is_none());
}

async fn letter_available_after_delivery_delay(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter_with_delay(&s, &author.id, t0(), 60).await;
    assert_eq!(letter.available_at, secs(60));

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, secs(30));

    // Still inside the Schumann buffer.
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts::default()
    );
    assert!(drain(&mut rx).is_empty());

    clock.set(secs(61));
    let counts = scheduler.run_dispatch_once().await.unwrap();
    assert_eq!(
        counts,
        DispatchCounts {
            letters: 1,
            ..Default::default()
        }
    );
    let events = drain(&mut rx);
    assert_eq!(
        events,
        vec![HzEvent::LetterAvailable(LetterAvailable {
            letter_id: letter.id.clone(),
            available_at: secs(60),
            author_id: author.id.clone(),
        })]
    );
    assert!(events[0].is_visible_to(&Audience::User {
        user_id: "any-peer".into()
    }));
    assert!(
        !events[0].data_json().contains(&author.id),
        "payload must not carry the author id"
    );

    // Handed out exactly once.
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts::default()
    );
    assert!(drain(&mut rx).is_empty());
    let stored = s.get_letter(&letter.id).await.unwrap().unwrap();
    assert_eq!(stored.dispatched_at, Some(secs(61)));
}

async fn reply_delivered_after_delivery_delay(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let responder = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &author.id, t0()).await;
    let reply = reply_as(&s, &letter.id, &responder.id, secs(10), secs(20)).await;
    let approved = approve_reply(&s, &reply.id, secs(100), 60).await;
    assert_eq!(approved.delivered_at, Some(secs(160)));

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, secs(130));

    // The letter itself matured at t0; the reply is still buffered.
    let counts = scheduler.run_dispatch_once().await.unwrap();
    assert_eq!(
        counts,
        DispatchCounts {
            letters: 1,
            ..Default::default()
        }
    );
    let events = drain(&mut rx);
    assert_eq!(events.len(), 1);
    assert!(matches!(&events[0], HzEvent::LetterAvailable(e) if e.letter_id == letter.id));

    clock.set(secs(161));
    let counts = scheduler.run_dispatch_once().await.unwrap();
    assert_eq!(
        counts,
        DispatchCounts {
            replies: 1,
            ..Default::default()
        }
    );
    let events = drain(&mut rx);
    assert_eq!(
        events,
        vec![HzEvent::ReplyDelivered(ReplyDelivered {
            letter_id: letter.id.clone(),
            reply_id: reply.id.clone(),
            delivered_at: secs(160),
            letter_author_id: author.id.clone(),
        })]
    );
    let delivered = &events[0];
    assert!(delivered.is_visible_to(&Audience::User {
        user_id: author.id.clone()
    }));
    assert!(!delivered.is_visible_to(&Audience::User {
        user_id: responder.id.clone()
    }));
    assert!(delivered.is_visible_to(&Audience::Admin));
    assert!(!delivered.data_json().contains(&author.id));

    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts::default()
    );
    assert!(drain(&mut rx).is_empty());

    // The inbox read model agrees with the event.
    let inbox = s
        .list_received_replies(&author.id, secs(161), 10)
        .await
        .unwrap();
    assert_eq!(
        inbox.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec![reply.id.as_str()]
    );
}

/// An APPROVED letter staff raised to HIGH before its dispatch.
async fn approved_then_raised(s: &SqlStorage, author_id: &str) -> hz_core::Letter {
    let letter = testing::create_approved_letter(s, author_id, t0()).await;
    s.moderate_letter(
        ModerateLetter {
            letter_id: letter.id,
            status: LetterStatus::Approved,
            risk_level: RiskLevel::High,
            reason: None,
            actor: hz_storage::testing::test_actor(StaffRole::Admin),
        },
        t0(),
        0,
    )
    .await
    .unwrap()
}

async fn non_peer_visible_letters_are_withheld(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let visible = testing::create_approved_letter(&s, &author.id, t0()).await;
    // APPROVED, then raised to HIGH risk by staff: leaves the peer pool.
    let high = approved_then_raised(&s, &author.id).await;
    assert_eq!(
        (high.status, high.risk_level),
        (LetterStatus::Approved, RiskLevel::High)
    );

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, secs(1));

    let counts = scheduler.run_dispatch_once().await.unwrap();
    assert_eq!(
        counts,
        DispatchCounts {
            letters: 1,
            replies: 0,
            letters_withheld: 1
        }
    );
    let events = drain(&mut rx);
    assert_eq!(events.len(), 1);
    assert!(matches!(&events[0], HzEvent::LetterAvailable(e) if e.letter_id == visible.id));
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts::default()
    );
}

fn letter_ids(events: &[HzEvent]) -> Vec<&str> {
    events
        .iter()
        .map(|event| match event {
            HzEvent::LetterAvailable(e) => e.letter_id.as_str(),
            other => panic!("unexpected event {other:?}"),
        })
        .collect()
}

/// Peer visibility comes from the take itself: a letter read failing right
/// after the take (pool timeout, SQLITE_BUSY) used to withhold the event for
/// good, since the row was already stamped as dispatched.
async fn failing_letter_reads_never_cost_an_announcement(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &author.id, t0()).await;
    let double = TestStorage::wrapping(dyn_storage(&s), Mode::Delegate);
    double.fail_letter_reads(true);

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(double.clone(), &settings, &bus, secs(1));

    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts {
            letters: 1,
            ..Default::default()
        }
    );
    clock.set(secs(2));
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts::default()
    );
    assert_eq!(
        letter_ids(&drain(&mut rx)),
        vec![letter.id.as_str()],
        "exactly one letter.available"
    );
    assert_eq!(
        double.letter_reads(),
        0,
        "dispatch never reads whole letters"
    );
}

/// An APPROVED letter kept at HIGH risk is taken (and stamped); a moderator
/// clears it to NORMAL before the scheduler handles the batch, which re-arms
/// it. The batch still says HIGH (withheld) and the re-armed row is announced
/// by the next run: exactly one `letter.available`, never two.
async fn risk_cleared_right_after_the_take_is_announced_once(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let pending = approved_then_raised(&s, &author.id).await;

    let double = TestStorage::wrapping(dyn_storage(&s), Mode::Delegate);
    let letter_id = pending.id.clone();
    double.after_next_letter_take(move |storage| {
        Box::pin(async move {
            let cleared = storage
                .override_letter_risk(
                    OverrideLetterRisk {
                        letter_id,
                        risk_level: RiskLevel::Normal,
                        reason: None,
                        actor: hz_storage::testing::test_actor(StaffRole::Moderator),
                    },
                    secs(1),
                )
                .await
                .expect("clear risk");
            assert!(
                cleared.dispatched_at.is_none(),
                "clearing an APPROVED letter re-arms dispatch"
            );
        })
    });

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(double.clone(), &settings, &bus, secs(1));

    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts {
            letters_withheld: 1,
            ..Default::default()
        }
    );
    assert!(drain(&mut rx).is_empty());

    clock.set(secs(2));
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts {
            letters: 1,
            ..Default::default()
        }
    );
    clock.set(secs(3));
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts::default()
    );
    assert_eq!(
        letter_ids(&drain(&mut rx)),
        vec![pending.id.as_str()],
        "exactly one letter.available"
    );
    assert_eq!(
        s.get_letter(&pending.id)
            .await
            .unwrap()
            .unwrap()
            .dispatched_at,
        Some(secs(2))
    );
}

/// A panic in the letters stage is contained to that stage: the matured reply
/// is still delivered by the same run, then the panic is re-raised.
async fn replies_are_delivered_when_the_letter_stage_panics(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let responder = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &author.id, t0()).await;
    let reply = reply_as(&s, &letter.id, &responder.id, secs(10), secs(20)).await;
    approve_reply(&s, &reply.id, secs(30), 0).await;

    let double = TestStorage::wrapping(dyn_storage(&s), Mode::Delegate);
    double.panic_letter_takes(true);
    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(double.clone(), &settings, &bus, secs(40));

    let outcome = AssertUnwindSafe(scheduler.run_dispatch_once())
        .catch_unwind()
        .await;
    assert!(
        outcome.is_err(),
        "the letters-stage panic is re-raised after the replies stage ran"
    );
    assert_eq!(
        (double.calls().take_letters, double.calls().take_replies),
        (1, 1)
    );
    let events = drain(&mut rx);
    assert!(
        matches!(&events[..], [HzEvent::ReplyDelivered(e)] if e.reply_id == reply.id),
        "reply.delivered despite the letters panic: {events:?}"
    );

    // Once the letters stage recovers, the letter is announced and the reply is not repeated.
    double.panic_letter_takes(false);
    clock.set(secs(41));
    assert_eq!(
        scheduler.run_dispatch_once().await.unwrap(),
        DispatchCounts {
            letters: 1,
            ..Default::default()
        }
    );
    assert_eq!(letter_ids(&drain(&mut rx)), vec![letter.id.as_str()]);
}

async fn dispatch_drains_in_batches(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    for _ in 0..5 {
        testing::create_approved_letter(&s, &author.id, t0()).await;
    }
    let double = TestStorage::wrapping(dyn_storage(&s), Mode::Delegate);
    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(double.clone(), &settings, &bus, secs(1));
    let scheduler = scheduler.with_dispatch_batch(2);
    assert_eq!(scheduler.dispatch_batch(), 2);

    // 2 + 2 + 1: drained in one run, stopping at the short batch.
    let counts = scheduler.run_dispatch_once().await.unwrap();
    assert_eq!(counts.letters, 5);
    assert_eq!(drain(&mut rx).len(), 5);
    assert_eq!(double.calls().take_letters, 3);
    assert_eq!(double.calls().take_replies, 1);

    // An exact multiple needs one extra (empty) batch to notice the end: 2 + 2 + 0.
    for _ in 0..4 {
        testing::create_approved_letter(&s, &author.id, secs(2)).await;
    }
    clock.set(secs(3));
    assert_eq!(scheduler.run_dispatch_once().await.unwrap().letters, 4);
    assert_eq!(double.calls().take_letters, 6);
    assert_eq!(drain(&mut rx).len(), 4);
}

async fn lease_expiry_honours_live_lease_window(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let first = testing::create_user(&s, t0()).await;
    let second = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &author.id, t0()).await;
    s.claim_letter_for_reply(&letter.id, &first.id, t0(), LEASE)
        .await
        .unwrap();

    let (bus, settings) = (EventBus::default(), settings());
    let mut rx = bus.subscribe();
    let (scheduler, clock) = scheduler_at(
        dyn_storage(&s),
        &settings,
        &bus,
        mins(15) - Duration::seconds(1),
    );

    // 14m59s: still active.
    assert_eq!(scheduler.run_lease_expiry_once().await.unwrap(), 0);
    assert!(drain(&mut rx).is_empty());
    assert_eq!(
        s.get_match(&letter.id, &first.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Offered
    );

    // 15m: expired, announced once.
    clock.set(mins(15));
    assert_eq!(scheduler.run_lease_expiry_once().await.unwrap(), 1);
    let events = drain(&mut rx);
    assert_eq!(
        events,
        vec![HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: letter.id.clone(),
            status: MatchStatus::Expired,
            expires_at: None,
            responder_id: first.id.clone(),
        })]
    );
    assert!(events[0].is_visible_to(&Audience::User {
        user_id: second.id.clone()
    }));
    assert!(
        !events[0].data_json().contains(&first.id),
        "payload must not carry the responder id"
    );
    assert_eq!(
        s.get_match(&letter.id, &first.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Expired
    );
    assert_eq!(scheduler.run_lease_expiry_once().await.unwrap(), 0);
    assert!(drain(&mut rx).is_empty());

    // A live settings change applies at the very next run.
    s.claim_letter_for_reply(&letter.id, &second.id, mins(20), LEASE)
        .await
        .unwrap();
    clock.set(mins(25));
    assert_eq!(scheduler.run_lease_expiry_once().await.unwrap(), 0);
    settings.write().unwrap().lease_duration_minutes = 5;
    assert_eq!(scheduler.run_lease_expiry_once().await.unwrap(), 1);
    let events = drain(&mut rx);
    assert!(
        matches!(&events[..], [HzEvent::LeaseUpdated(e)] if e.responder_id == second.id && e.status == MatchStatus::Expired)
    );
}

/// Deletes the origin records older than the live `originRetentionMonths`
/// (calendar months, cutoff exclusive). That TROUBLING records stay is
/// covered by the storage suite.
async fn origin_purge_honours_live_retention(s: SqlStorage) {
    let now = t0() + Duration::days(400);
    let months_ago = |n: u32| now.checked_sub_months(Months::new(n)).unwrap();
    let author = testing::create_user(&s, t0()).await;
    let letter_at = |at: chrono::DateTime<Utc>| {
        let (s, author) = (s.clone(), author.id.clone());
        async move {
            testing::create_submitted_letter(&s, &author, RiskLevel::Normal, at)
                .await
                .id
        }
    };
    let old13 = letter_at(months_ago(13)).await;
    let old7 = letter_at(months_ago(7)).await;
    let just_past = letter_at(months_ago(3) - Duration::seconds(1)).await;
    let at_cutoff = letter_at(months_ago(3)).await;
    let fresh = letter_at(months_ago(1)).await;

    let (bus, settings) = (EventBus::default(), settings());
    let (scheduler, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, now);
    let kept = |id: String| {
        let s = s.clone();
        async move {
            !s.list_origin_records(OriginTargetType::Letter, &id)
                .await
                .unwrap()
                .is_empty()
        }
    };

    // Live retention changes apply at the next run.
    settings.write().unwrap().origin_retention_months = 12;
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 1);
    assert!(!kept(old13.clone()).await && kept(old7.clone()).await);
    settings.write().unwrap().origin_retention_months = 6;
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 1);
    assert!(!kept(old7.clone()).await);

    // Factory: 3 months.
    settings.write().unwrap().origin_retention_months = 3;
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 1);
    assert!(!kept(just_past).await);
    assert!(kept(at_cutoff).await, "the cutoff itself is kept");
    assert!(kept(fresh).await);
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 0);
}

/// Deletes `TROUBLING` origin records and `sealed_items` older than the live
/// `troublingRetentionMonths` (12..=36 calendar months from `troubling_since`,
/// cutoff exclusive), independently of `ORDINARY` `collected_at`.
async fn troubling_retention_purge_honours_live_retention(s: SqlStorage) {
    let now = t0() + Duration::days(1500);
    let months_ago = |n: u32| now.checked_sub_months(Months::new(n)).unwrap();
    let author = testing::create_user(&s, t0()).await;
    let admin = testing::test_actor(StaffRole::Admin);

    let ordinary_5m =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, months_ago(5))
            .await
            .id;

    let make_troubling = |collected_at: chrono::DateTime<Utc>,
                          escalated_at: chrono::DateTime<Utc>| {
        let (s, author_id, admin) = (s.clone(), author.id.clone(), admin.clone());
        async move {
            let letter =
                testing::create_submitted_letter(&s, &author_id, RiskLevel::Normal, collected_at)
                    .await;
            s.moderate_letter(
                ModerateLetter {
                    letter_id: letter.id.clone(),
                    status: LetterStatus::Rejected,
                    risk_level: RiskLevel::Normal,
                    reason: None,
                    actor: admin,
                },
                escalated_at,
                0,
            )
            .await
            .unwrap();
            letter.id
        }
    };

    let tr_26m = make_troubling(months_ago(30), months_ago(26)).await;
    let tr_14m = make_troubling(months_ago(20), months_ago(14)).await;
    let tr_just_past = make_troubling(months_ago(18), months_ago(12) - Duration::seconds(1)).await;
    let tr_at_cutoff = make_troubling(months_ago(18), months_ago(12)).await;
    let tr_fresh = make_troubling(months_ago(18), months_ago(6)).await;

    // Delete three of the troubling letters with a sealed copy (`troubling_since`
    // matches each letter's escalation timestamp, independent of `collected_at`).
    let copy_26m = make_troubling(months_ago(30), months_ago(26)).await;
    let copy_14m = make_troubling(months_ago(20), months_ago(14)).await;
    let copy_just_past =
        make_troubling(months_ago(18), months_ago(12) - Duration::seconds(1)).await;
    let copy_at_cutoff = make_troubling(months_ago(18), months_ago(12)).await;
    let copy_fresh = make_troubling(months_ago(18), months_ago(6)).await;
    for id in [
        &copy_26m,
        &copy_14m,
        &copy_just_past,
        &copy_at_cutoff,
        &copy_fresh,
    ] {
        let outcome = s
            .delete_letter_with_seal(
                &author.id,
                id,
                now,
                Some(Box::new(|input| {
                    Ok(Some(SealedCopyPayload {
                        sealed: "stub-sealed-copy".to_owned(),
                        seal_signer: Some("sig".to_owned()),
                        seal_recipients: vec!["rec".to_owned()],
                        content_sha256: hz_core::crypto::sha256_hex(&input.raw_text),
                        raw_sealed: input.raw_sealed,
                    }))
                })),
            )
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            DeleteLetterOutcome::TroublingSealed { .. }
        ));
    }

    let origin_kept = |id: &str| {
        let s = s.clone();
        let id = id.to_owned();
        async move {
            !s.list_origin_records(OriginTargetType::Letter, &id)
                .await
                .unwrap()
                .is_empty()
        }
    };
    let copy_kept = |id: &str| {
        let s = s.clone();
        let id = id.to_owned();
        async move {
            !s.list_sealed_items_for_letter(&id)
                .await
                .unwrap()
                .is_empty()
        }
    };

    let (bus, settings) = (EventBus::default(), settings());
    let (scheduler, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, now);

    // Ordinary purge (3 months) deletes only `ordinary_5m`; all TROUBLING
    // origins (even `collected_at = months_ago(30)`) and all sealed copies stay.
    settings.write().unwrap().origin_retention_months = 3;
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 1);
    assert!(!origin_kept(&ordinary_5m).await);
    assert!(origin_kept(&tr_26m).await);
    assert!(copy_kept(&copy_26m).await);

    // At 36 months nothing is old enough to purge.
    settings.write().unwrap().troubling_retention_months = 36;
    assert_eq!(
        scheduler.run_troubling_origin_purge_once().await.unwrap(),
        0
    );
    assert_eq!(scheduler.run_sealed_items_purge_once().await.unwrap(), 0);

    // Lowering live setting to 24 months purges the 26-month items only
    // (each 26m troubling pair deleted both origin + copy: tr_26m origin +
    // copy_26m origin = 2 origin rows, plus copy_26m sealed item = 1 item).
    settings.write().unwrap().troubling_retention_months = 24;
    assert_eq!(
        scheduler.run_troubling_origin_purge_once().await.unwrap(),
        2
    );
    assert_eq!(scheduler.run_sealed_items_purge_once().await.unwrap(), 1);
    assert!(!origin_kept(&tr_26m).await && origin_kept(&tr_14m).await);
    assert!(!copy_kept(&copy_26m).await && copy_kept(&copy_14m).await);

    // Factory 12 months removes 14m and (12m - 1s), while keeping 12m cutoff & 6m.
    settings.write().unwrap().troubling_retention_months = 12;
    assert_eq!(
        scheduler.run_troubling_origin_purge_once().await.unwrap(),
        4
    );
    assert_eq!(scheduler.run_sealed_items_purge_once().await.unwrap(), 2);
    assert!(!origin_kept(&tr_14m).await && !origin_kept(&tr_just_past).await);
    assert!(
        origin_kept(&tr_at_cutoff).await,
        "troubling cutoff is exclusive"
    );
    assert!(origin_kept(&tr_fresh).await);
    assert!(!copy_kept(&copy_14m).await && !copy_kept(&copy_just_past).await);
    assert!(
        copy_kept(&copy_at_cutoff).await,
        "sealed copy cutoff is exclusive"
    );
    assert!(copy_kept(&copy_fresh).await);
    assert_eq!(
        scheduler.run_troubling_origin_purge_once().await.unwrap(),
        0
    );
    assert_eq!(scheduler.run_sealed_items_purge_once().await.unwrap(), 0);
}

/// A preservation request keeps the purge from a record that is past its
/// retention; the daemon ends the request when its period has run out, and
/// only then does the record go.
async fn preservation_requests_hold_back_the_purge_until_they_run_out(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let held = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let free = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let account = s
        .create_staff_account(
            NewStaffAccount {
                login_id: "representative".into(),
                display_name: "Representative".into(),
                role: StaffRole::Admin,
                passphrase: StaffPassphrase {
                    digest: hz_core::crypto::sha256_hex("scheduler test words"),
                    iterations: 1,
                },
                enrollment_expires_at: Some(t0() + Duration::days(7)),
                dev_seeded: false,
            },
            None,
            t0(),
        )
        .await
        .unwrap();
    let representative = s
        .set_staff_representative(&account.id, true, t0())
        .await
        .unwrap()
        .register_actor();
    let request = s
        .create_preservation_hold(
            NewPreservationHold {
                agency: "서울중앙지방검찰청".into(),
                document_number: "2026-보존-1".into(),
                request_sha256: None,
                note: None,
                received_at: t0(),
                hold_days: 200,
                targets: vec![HoldItem::new(HoldTargetType::Letter, held.id.clone())],
                actor: representative,
            },
            t0(),
        )
        .await
        .unwrap();
    let origins = |id: String| {
        let s = s.clone();
        async move {
            s.list_origin_records(OriginTargetType::Letter, &id)
                .await
                .unwrap()
                .len()
        }
    };

    let (bus, settings) = (EventBus::default(), settings());
    // Four months on: both records are past the three months of an ordinary
    // record, the request still runs.
    let (scheduler, clock) = scheduler_at(
        dyn_storage(&s),
        &settings,
        &bus,
        t0().checked_add_months(Months::new(4)).unwrap(),
    );
    assert_eq!(scheduler.run_preservation_expiry_once().await.unwrap(), 0);
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 1);
    assert_eq!(
        origins(held.id.clone()).await,
        1,
        "held back by the request"
    );
    assert_eq!(origins(free.id.clone()).await, 0);

    // One second before the period ends, nothing changes.
    clock.set(t0() + Duration::days(200) - Duration::seconds(1));
    assert_eq!(scheduler.run_preservation_expiry_once().await.unwrap(), 0);
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 0);

    // At its end the daemon ends the request (with a register entry) and the
    // purge takes the record.
    clock.set(t0() + Duration::days(200));
    assert_eq!(scheduler.run_preservation_expiry_once().await.unwrap(), 1);
    assert_eq!(scheduler.run_preservation_expiry_once().await.unwrap(), 0);
    let ended = s.get_preservation_hold(&request.id).await.unwrap().unwrap();
    assert_eq!(ended.end, Some(HoldEnd::Expired));
    assert_eq!(ended.released_at, Some(t0() + Duration::days(200)));
    let last = s.list_register_entries(0, 0).await.unwrap().pop().unwrap();
    assert_eq!(last.kind, RegisterEntryKind::PreservationExpired);
    assert_eq!(last.staff_id, None);
    assert!(s.verify_disclosure_register().await.unwrap().ok());
    assert_eq!(scheduler.run_origin_purge_once().await.unwrap(), 1);
    assert_eq!(origins(held.id.clone()).await, 0);
}

/// The wall clock jumps 400 days ahead (a bad time source), while the server
/// runs and while it is down: the purge daemon deletes nothing early and ends
/// no preservation request, because it deletes by the time it keeps against
/// the monotonic clock and the database's newest activity.
async fn a_clock_jump_never_purges_or_ends_anything_early(s: SqlStorage) {
    assert_eq!(s.newest_activity_at().await.unwrap(), None, "empty");
    assert_eq!(s.load_kept_time().await.unwrap(), None, "never stored");
    let author = testing::create_user(&s, t0()).await;
    let held = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let free = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let account = s
        .create_staff_account(
            NewStaffAccount {
                login_id: "representative".into(),
                display_name: "Representative".into(),
                role: StaffRole::Admin,
                passphrase: StaffPassphrase {
                    digest: hz_core::crypto::sha256_hex("scheduler clock words"),
                    iterations: 1,
                },
                enrollment_expires_at: Some(t0() + Duration::days(7)),
                dev_seeded: false,
            },
            None,
            t0(),
        )
        .await
        .unwrap();
    let representative = s
        .set_staff_representative(&account.id, true, t0())
        .await
        .unwrap()
        .register_actor();
    let request = s
        .create_preservation_hold(
            NewPreservationHold {
                agency: "서울중앙지방검찰청".into(),
                document_number: "2026-보존-2".into(),
                request_sha256: None,
                note: None,
                received_at: t0(),
                hold_days: 200,
                targets: vec![HoldItem::new(HoldTargetType::Letter, held.id.clone())],
                actor: representative,
            },
            t0(),
        )
        .await
        .unwrap();
    let records = || {
        let s = s.clone();
        let ids = [held.id.clone(), free.id.clone()];
        async move {
            let mut total = 0;
            for id in ids {
                total += s
                    .list_origin_records(OriginTargetType::Letter, &id)
                    .await
                    .unwrap()
                    .len();
            }
            total
        }
    };
    let still_held = || {
        let (s, id) = (s.clone(), request.id.clone());
        async move {
            s.get_preservation_hold(&id)
                .await
                .unwrap()
                .unwrap()
                .end
                .is_none()
        }
    };
    assert_eq!(s.newest_activity_at().await.unwrap(), Some(t0()));

    // While running: a day after the letters, then the clock jumps.
    let (bus, settings) = (EventBus::default(), settings());
    let start = t0() + Duration::days(1);
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, start);
    assert!(scheduler.prime_kept_time().await, "as the server does");
    assert_eq!(scheduler.run_origin_purge_pass_once().await, Some(start));
    assert_eq!(s.load_kept_time().await.unwrap(), Some(start), "stored");
    clock.set(t0() + Duration::days(400));
    clock.advance(Duration::hours(1));
    assert_eq!(
        scheduler.run_origin_purge_pass_once().await,
        Some(start + Duration::hours(1)),
        "the jump is not followed"
    );
    assert_eq!(records().await, 2);
    assert!(still_held().await);
    // The clock is put right an hour later: followed again.
    clock.set(start + Duration::hours(1));
    clock.advance(Duration::hours(1));
    let kept = start + Duration::hours(2);
    assert_eq!(scheduler.run_origin_purge_pass_once().await, Some(kept));

    // The clock jumps again and requests write activity at the jumped time;
    // then the server restarts (a reboot, a crash restart). The stored kept
    // time bounds the start, not the activity the jumped clock wrote.
    let jumped = t0() + Duration::days(400);
    testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, jumped).await;
    assert_eq!(s.newest_activity_at().await.unwrap(), Some(jumped));
    let (restarted, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, jumped);
    assert_eq!(
        restarted.run_origin_purge_pass_once().await,
        Some(kept + START_GAP),
        "the stored kept time plus the gap"
    );
    assert_eq!(records().await, 2);
    assert!(still_held().await);
    // And again: each start catches up by the gap at most.
    let (again, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, jumped);
    assert_eq!(
        again.run_origin_purge_pass_once().await,
        Some(kept + START_GAP + START_GAP)
    );
    assert_eq!(records().await, 2);
    assert!(still_held().await);

    // The unguarded wall-clock run (what the daemon did before) would have
    // taken the two old records: the free one by retention, the held one
    // once its request was ended.
    assert_eq!(restarted.run_preservation_expiry_once().await.unwrap(), 1);
    assert_eq!(restarted.run_origin_purge_once().await.unwrap(), 2);
}

/// A database that cannot be read at the first pass: nothing is believed, so
/// nothing is purged or expired, and the next pass tries again.
async fn the_first_pass_waits_for_the_kept_time(s: SqlStorage) {
    let double = TestStorage::wrapping(dyn_storage(&s), Mode::Delegate);
    double.fail_kept_time_reads(true);
    let (bus, settings) = (EventBus::default(), settings());
    let (scheduler, _clock) = scheduler_at(double.clone(), &settings, &bus, t0());
    assert!(!scheduler.prime_kept_time().await);
    assert_eq!(scheduler.run_origin_purge_pass_once().await, None);
    assert_eq!(double.calls().purge, 0, "no purge ran");
    double.fail_kept_time_reads(false);
    assert_eq!(scheduler.run_origin_purge_pass_once().await, Some(t0()));
    assert_eq!(double.calls().purge, 1);
}
/// Deletes `staff_access_log` entries older than the live
/// `staffAccessLogRetentionMonths` (24..=60 calendar months, cutoff exclusive),
/// while keeping append-only review marks intact.
async fn staff_access_log_purge_honours_live_retention(s: SqlStorage) {
    let now = t0() + Duration::days(1500);
    let months_ago = |n: u32| now.checked_sub_months(Months::new(n)).unwrap();
    let add_entry = |task: &'static str, at: chrono::DateTime<Utc>| {
        let s = s.clone();
        async move {
            s.record_staff_access(NewStaffAccessLog {
                staff_id: "staff-1".into(),
                login_id: "alice".into(),
                accessed_at: at,
                client_ip: "198.51.100.5".into(),
                task: task.into(),
                target_kind: None,
                target_id: None,
                target_user_id: None,
                outcome: AccessLogOutcome::Allowed,
            })
            .await
            .unwrap()
            .id
        }
    };
    let old40 = add_entry("old40", months_ago(40)).await;
    let old28 = add_entry("old28", months_ago(28)).await;
    let just_past = add_entry("just_past", months_ago(24) - Duration::seconds(1)).await;
    let at_cutoff = add_entry("at_cutoff", months_ago(24)).await;
    let fresh = add_entry("fresh", months_ago(2)).await;

    // Review mark even older than 40 months is never purged.
    let review = s
        .create_staff_access_log_review(NewStaffAccessLogReview {
            staff_id: "staff-1".into(),
            login_id: "alice".into(),
            reviewed_at: months_ago(48),
            note: Some("old review".into()),
        })
        .await
        .unwrap();

    let (bus, settings) = (EventBus::default(), settings());
    let (scheduler, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, now);

    // 36 months deletes only `old40`.
    settings.write().unwrap().staff_access_log_retention_months = 36;
    assert_eq!(
        scheduler.run_staff_access_log_purge_once().await.unwrap(),
        1
    );
    let remaining_ids = |s: SqlStorage| async move {
        s.list_staff_access_logs(StaffAccessLogQuery {
            page: 0,
            page_size: 20,
            ..Default::default()
        })
        .await
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.id)
        .collect::<Vec<_>>()
    };
    let ids = remaining_ids(s.clone()).await;
    assert!(!ids.contains(&old40) && ids.contains(&old28));

    // Factory 24 months removes `old28` and `just_past`, keeps cutoff & fresh.
    settings.write().unwrap().staff_access_log_retention_months = 24;
    assert_eq!(
        scheduler.run_staff_access_log_purge_once().await.unwrap(),
        2
    );
    let ids = remaining_ids(s.clone()).await;
    assert!(!ids.contains(&old28) && !ids.contains(&just_past));
    assert!(ids.contains(&at_cutoff), "the cutoff itself is kept");
    assert!(ids.contains(&fresh));
    assert_eq!(
        scheduler.run_staff_access_log_purge_once().await.unwrap(),
        0
    );

    let reviews = s.list_staff_access_log_reviews(10).await.unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].id, review.id);
}

/// A logout revocation only matters until the token expires; the purge keeps
/// the live ones and drops the rest.
async fn staff_revocations_are_purged_once_their_token_expired(s: SqlStorage) {
    let now = t0() + Duration::hours(6);
    s.revoke_staff_token("digest-expired", now - Duration::minutes(1))
        .await
        .unwrap();
    s.revoke_staff_token("digest-expiring", now).await.unwrap();
    s.revoke_staff_token("digest-live", now + Duration::hours(1))
        .await
        .unwrap();

    let (bus, settings) = (EventBus::default(), settings());
    let (scheduler, clock) = scheduler_at(dyn_storage(&s), &settings, &bus, now);
    assert_eq!(
        scheduler.run_staff_revocation_purge_once().await.unwrap(),
        2
    );
    let left = s.list_staff_token_revocations(t0()).await.unwrap();
    assert_eq!(
        left.iter()
            .map(|r| r.token_digest.as_str())
            .collect::<Vec<_>>(),
        vec!["digest-live"]
    );
    assert_eq!(
        scheduler.run_staff_revocation_purge_once().await.unwrap(),
        0
    );

    clock.set(now + Duration::hours(2));
    assert_eq!(
        scheduler.run_staff_revocation_purge_once().await.unwrap(),
        1
    );
    assert!(
        s.list_staff_token_revocations(t0())
            .await
            .unwrap()
            .is_empty()
    );
}

async fn a_purge_pass_forgets_old_wrong_codes_and_browsers_of_the_staff_sign_in(s: SqlStorage) {
    let limits = StaffCodeLimits {
        device: 3,
        address: 3,
        total: 10,
        since: t0() - Duration::days(400),
    };
    for (n, at) in [(1, t0()), (2, t0() + Duration::days(3))] {
        let who = StaffCodeTry {
            device_id: format!("device {n}"),
            address_id: format!("address {n}"),
        };
        s.begin_staff_code_try(&who, limits, at)
            .await
            .unwrap()
            .unwrap();
    }
    let left = || async { s.list_staff_code_bans(limits).await.unwrap().wrong };
    let (bus, settings) = (EventBus::default(), settings());
    settings.write().unwrap().staff_code_ban_days = 7;
    let now = t0() + Duration::days(7);
    let (scheduler, _clock) = scheduler_at(dyn_storage(&s), &settings, &bus, now);
    assert_eq!(left().await, 2);
    assert_eq!(scheduler.run_origin_purge_pass_once().await, Some(now));
    assert_eq!(left().await, 1);
}

/// Real time, short intervals: the loops keep ticking through injected
/// storage errors and resume normal work once storage recovers.
async fn daemons_recover_after_storage_failures(s: SqlStorage) {
    let double = TestStorage::wrapping(dyn_storage(&s), Mode::Fail);
    let bus = EventBus::default();
    let mut rx = bus.subscribe();
    let tick = StdDuration::from_millis(20);
    let scheduler = Scheduler::new(double.clone(), settings(), bus.clone()).with_intervals(
        SchedulerIntervals {
            dispatch: tick,
            lease_expiry: tick,
            origin_purge: tick,
        },
    );
    let (stop, shutdown) = watch::channel(false);
    let handles = scheduler.spawn(shutdown);

    wait_until(
        "three failing ticks of every daemon",
        StdDuration::from_secs(20),
        || {
            let calls = double.calls();
            calls.take_letters >= 3
                && calls.take_replies >= 3
                && calls.expire >= 3
                && calls.purge >= 3
        },
    )
    .await;
    assert!(
        !handles.is_finished(),
        "a storage error must not stop a daemon"
    );

    let author = testing::create_user(&s, Utc::now()).await;
    let letter = testing::create_approved_letter(&s, &author.id, Utc::now()).await;
    double.set_mode(Mode::Delegate);

    let available = tokio::time::timeout(StdDuration::from_secs(20), async {
        loop {
            match rx.recv().await.expect("bus open") {
                HzEvent::LetterAvailable(event) if event.letter_id == letter.id => return event,
                _ => continue,
            }
        }
    })
    .await
    .expect("letter.available after storage recovered");
    assert_eq!(available.author_id, author.id);

    stop.send(true).unwrap();
    tokio::time::timeout(StdDuration::from_secs(10), handles.join())
        .await
        .expect("daemons stop promptly")
        .expect("no daemon panicked");
}
