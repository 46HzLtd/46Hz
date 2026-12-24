//! Letters of mailboxes left without a device session (schema 13): daemon 3
//! stamps a mailbox when its last session ends, a new session clears the
//! stamp, and once the stamp is older than `expiredMailboxLetterDays` the
//! mailbox's letters are deleted the way their author would delete them. A
//! letter that needs a sealed copy (troubling, or held) is deleted only with
//! that copy stored; otherwise it stays for a later run. The mailbox itself
//! goes later, once nothing its owner wrote is left. The review history has a
//! period of its own, which ends later for what is still needed.

#[macro_use]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::crypto::{generate_session_token, hash_session_token, sha256_hex};
use hz_core::moderation::{action, reason};
use hz_core::{
    ActorRole, HoldTargetType, LetterStatus, ModerationTargetType, ReplyStatus, RiskLevel,
    StaffRole,
};
use hz_storage::{
    HoldItem, ModerateLetter, NewComment, NewPreservationHold, NewStaffAccount, OverrideLetterRisk,
    RegisterActor, SealCopyFactory, SealCopyFn, SealedCopyInput, SealedCopyPayload, SessionClient,
    SqlStorage, StaffPassphrase, StorageEngine, testing,
};
use sqlx::Row;

dual!(
    sessionless_mailboxes_are_stamped_and_a_new_session_clears_the_stamp,
    a_stale_stamp_on_a_mailbox_with_a_session_is_cleared,
    expired_mailbox_letters_are_deleted_after_the_period,
    a_letter_that_needs_a_sealed_copy_is_deleted_only_with_it,
    a_kept_letter_never_holds_back_the_ones_after_it,
    a_letter_under_a_preservation_request_keeps_a_silent_copy,
    an_unused_mailbox_goes_once_nothing_is_left_in_it,
    a_mailbox_named_by_a_preservation_request_waits_for_its_end,
    a_mailbox_waits_until_its_owner_could_read_of_a_provision,
    the_review_history_goes_after_its_period_unless_it_is_still_needed,
    a_request_about_a_reply_keeps_no_other_history,
);

async fn a_stale_stamp_on_a_mailbox_with_a_session_is_cleared(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    // A stamp next to a live session (a reopen racing the stamp on PostgreSQL).
    sqlx::query("UPDATE users SET sessions_expired_at = $1 WHERE id = $2")
        .bind(ms(t0()))
        .bind(author.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();
    assert_eq!(s.mark_sessionless_mailboxes(days(400)).await.unwrap(), 0);
    assert_eq!(
        stamp_of(&s, &author.id).await,
        None,
        "cleared while a session lives"
    );

    // When that session ends later, the count starts then, not at the old stamp.
    s.revoke_all_sessions(&author.id).await.unwrap();
    assert_eq!(s.mark_sessionless_mailboxes(days(401)).await.unwrap(), 1);
    let run = s
        .delete_expired_mailbox_letters(days(401) - Duration::seconds(1), days(402), None, 100)
        .await
        .unwrap();
    assert!(run.deleted.is_empty(), "{run:?}");
    assert!(s.get_letter(&letter.id).await.unwrap().is_some());
}

async fn a_kept_letter_never_holds_back_the_ones_after_it(s: SqlStorage) {
    // An earlier-expired mailbox with a troubling letter (no seal keys) and a
    // later-expired one with an ordinary letter; one deletion per run.
    let early = user(&s).await;
    let late = user(&s).await;
    let troubling = approved(&s, &early.id).await;
    let ordinary = approved(&s, &late.id).await;
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: troubling.id.clone(),
            risk_level: RiskLevel::High,
            reason: Some("flag letter".into()),
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(2),
    )
    .await
    .unwrap();
    s.revoke_all_sessions(&early.id).await.unwrap();
    s.mark_sessionless_mailboxes(mins(10)).await.unwrap();
    s.revoke_all_sessions(&late.id).await.unwrap();
    s.mark_sessionless_mailboxes(mins(20)).await.unwrap();

    let run = s
        .delete_expired_mailbox_letters(mins(20), mins(30), None, 1)
        .await
        .unwrap();
    assert_eq!(run.kept_for_seal, 1);
    assert_eq!(
        run.deleted
            .iter()
            .map(|d| d.letter_id.as_str())
            .collect::<Vec<_>>(),
        vec![ordinary.id.as_str()],
        "the kept letter is passed over within the same run"
    );
    assert!(s.get_letter(&troubling.id).await.unwrap().is_some());
}

async fn a_letter_under_a_preservation_request_keeps_a_silent_copy(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    // A second letter that no request covers, with a reply that one does.
    let responder = user(&s).await;
    let answered = approved(&s, &author.id).await;
    let reply = reply_as(&s, &answered.id, &responder.id, mins(1)).await;
    let account = s
        .create_staff_account(
            NewStaffAccount {
                login_id: "representative".into(),
                display_name: "representative".into(),
                role: StaffRole::Admin,
                passphrase: StaffPassphrase {
                    digest: sha256_hex("words of the representative"),
                    iterations: 1,
                },
                enrollment_expires_at: Some(t0() + chrono::Duration::days(7)),
                dev_seeded: false,
            },
            None,
            t0(),
        )
        .await
        .unwrap();
    let rep = s
        .set_staff_representative(&account.id, true, t0())
        .await
        .unwrap()
        .register_actor();
    s.create_preservation_hold(
        NewPreservationHold {
            agency: "서울중앙지방검찰청".into(),
            document_number: "2026-보존-31".into(),
            request_sha256: Some(sha256_hex("scan of the request")),
            note: None,
            received_at: t0(),
            hold_days: 60,
            targets: vec![
                HoldItem::new(HoldTargetType::Letter, letter.id.clone()),
                HoldItem::new(HoldTargetType::Reply, reply.id.clone()),
            ],
            actor: rep,
        },
        mins(1),
    )
    .await
    .unwrap();
    s.revoke_all_sessions(&author.id).await.unwrap();
    s.mark_sessionless_mailboxes(mins(10)).await.unwrap();

    // Without keys, or when sealing fails: kept.
    for factory in [None, Some(failing())] {
        let run = s
            .delete_expired_mailbox_letters(mins(10), mins(20), factory, 100)
            .await
            .unwrap();
        assert!(run.deleted.is_empty(), "{run:?}");
        assert_eq!(run.kept_for_seal, 2);
        assert!(s.get_letter(&letter.id).await.unwrap().is_some());
        assert!(s.get_reply(&reply.id).await.unwrap().is_some());
    }

    // With the seal: deleted, and a copy only the request sees is kept.
    let calls = Arc::new(AtomicUsize::new(0));
    let run = s
        .delete_expired_mailbox_letters(mins(10), mins(21), Some(sealing(&calls)), 100)
        .await
        .unwrap();
    assert_eq!(run.deleted.len(), 2);
    assert!(
        run.deleted.iter().all(|d| !d.troubling_copy_kept),
        "a held copy is never reported"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "the letter and the reply that are covered, nothing else"
    );
    for id in [&letter.id, &answered.id] {
        assert!(s.get_letter(id).await.unwrap().is_none());
        let held_copies = count(
            &s,
            &format!(
                "SELECT COUNT(*) AS n FROM sealed_items WHERE letter_id = '{id}' AND hold_only"
            ),
        )
        .await;
        assert_eq!(held_copies, 1);
    }
}

/// The representative, who alone writes preservation requests.
async fn representative(s: &SqlStorage) -> RegisterActor {
    let account = s
        .create_staff_account(
            NewStaffAccount {
                login_id: "representative".into(),
                display_name: "representative".into(),
                role: StaffRole::Admin,
                passphrase: StaffPassphrase {
                    digest: sha256_hex("words of the representative"),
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
    s.set_staff_representative(&account.id, true, t0())
        .await
        .unwrap()
        .register_actor()
}

async fn hold(s: &SqlStorage, actor: &RegisterActor, target: HoldItem) -> String {
    s.create_preservation_hold(
        NewPreservationHold {
            agency: "서울중앙지방검찰청".into(),
            document_number: format!("2026-보존-{}", target.target_id),
            request_sha256: Some(sha256_hex("scan of the request")),
            note: None,
            received_at: t0(),
            hold_days: 60,
            targets: vec![target],
            actor: actor.clone(),
        },
        mins(1),
    )
    .await
    .unwrap()
    .id
}

async fn exists(s: &SqlStorage, user_id: &str) -> bool {
    s.get_user(user_id).await.unwrap().is_some()
}

async fn an_unused_mailbox_goes_once_nothing_is_left_in_it(s: SqlStorage) {
    let empty = user(&s).await;
    let suspended = user(&s).await;
    let writer = user(&s).await;
    let responder = user(&s).await;
    let reopened = user(&s).await;
    let active = user(&s).await;
    let own = approved(&s, &writer.id).await;
    let answered = approved(&s, &active.id).await;
    let reply = reply_as(&s, &answered.id, &responder.id, mins(1)).await;
    // A comment whose writer's reply is gone already stands alone.
    let commenter = user(&s).await;
    let lost = reply_as(&s, &answered.id, &commenter.id, mins(1)).await;
    let comment = s
        .add_comment(
            NewComment {
                comment_id: hz_core::new_id(),
                letter_id: answered.id.clone(),
                author_id: commenter.id.clone(),
                selected_text: "마음".into(),
                content: "이 문장이 오래 남아요.".into(),
                max_per_user: 20,
                origin: testing::origin_input(&commenter.id, t0()),
                raw_seal: hz_storage::RawSealData::default(),
                mask_state: hz_core::MaskState::Full,
                pending_text: None,
            },
            mins(1),
        )
        .await
        .unwrap();
    sqlx::query("DELETE FROM replies WHERE id = $1")
        .bind(lost.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();
    s.suspend_user(
        &suspended.id,
        None,
        &testing::test_actor(StaffRole::Admin),
        mins(2),
    )
    .await
    .unwrap();
    for id in [
        &empty.id,
        &suspended.id,
        &writer.id,
        &responder.id,
        &commenter.id,
        &reopened.id,
    ] {
        s.revoke_all_sessions(id).await.unwrap();
    }
    assert_eq!(s.mark_sessionless_mailboxes(mins(10)).await.unwrap(), 6);
    s.create_session(&reopened.id, &digest(), SessionClient::Web, mins(11))
        .await
        .unwrap();

    // Not before the period is over, and at most `limit` at a time.
    let sweep = async |before, limit| {
        s.delete_unused_mailboxes(before, days(400), limit)
            .await
            .unwrap()
    };
    assert_eq!(sweep(mins(9), 100).await, 0);
    assert_eq!(sweep(mins(10), 1).await, 1);
    assert_eq!(sweep(mins(10), 100).await, 1);
    assert_eq!(sweep(mins(10), 100).await, 0);
    assert!(!exists(&s, &empty.id).await && !exists(&s, &suspended.id).await);
    // What somebody wrote keeps their mailbox, for their own letters' period
    // and for the people who still read them.
    for id in [
        &writer.id,
        &responder.id,
        &commenter.id,
        &reopened.id,
        &active.id,
    ] {
        assert!(exists(&s, id).await);
    }
    assert!(s.get_reply(&reply.id).await.unwrap().is_some());
    let comments = format!(
        "SELECT COUNT(*) AS n FROM letter_comments WHERE id = '{}'",
        comment.id
    );
    assert_eq!(count(&s, &comments).await, 1);
    assert_event(
        &last_event(&s, ModerationTargetType::User, &suspended.id).await,
        action::MAILBOX_DELETED,
        Some(reason::MAILBOX_DELETED_UNUSED),
        Some("SUSPENDED"),
        Some("DELETED"),
        ActorRole::System,
    );

    // Their letters go after their own period, the reply with the letter it
    // stands under: then nothing holds the mailboxes any more.
    let run = s
        .delete_expired_mailbox_letters(mins(10), days(401), None, 100)
        .await
        .unwrap();
    assert_eq!(run.deleted.len(), 1);
    assert_eq!(run.deleted[0].letter_id, own.id);
    assert_eq!(sweep(mins(10), 100).await, 1);
    s.delete_letter_with_seal(&active.id, &answered.id, days(402), None)
        .await
        .unwrap();
    assert_eq!(sweep(mins(10), 100).await, 2);
    assert!(!exists(&s, &writer.id).await && !exists(&s, &responder.id).await);
    assert!(!exists(&s, &commenter.id).await);
    assert!(exists(&s, &reopened.id).await && exists(&s, &active.id).await);
}

async fn a_mailbox_named_by_a_preservation_request_waits_for_its_end(s: SqlStorage) {
    let person = user(&s).await;
    let rep = representative(&s).await;
    let request = hold(
        &s,
        &rep,
        HoldItem::new(HoldTargetType::User, person.id.clone()),
    )
    .await;
    // Staff rows are no mailboxes, whatever their stamp says.
    let counselor = user(&s).await;
    sqlx::query("UPDATE users SET kind = 'COUNSELOR', sessions_expired_at = $1 WHERE id = $2")
        .bind(ms(t0()))
        .bind(counselor.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();
    for id in [&person.id, &counselor.id] {
        s.revoke_all_sessions(id).await.unwrap();
    }
    s.mark_sessionless_mailboxes(mins(10)).await.unwrap();
    let sweep = async || {
        s.delete_unused_mailboxes(days(100), days(400), 100)
            .await
            .unwrap()
    };
    assert_eq!(sweep().await, 0);
    s.release_preservation_hold(&request, &rep, days(20))
        .await
        .unwrap();
    assert_eq!(sweep().await, 1);
    assert!(!exists(&s, &person.id).await);
    assert!(exists(&s, &counselor.id).await);
}

async fn a_mailbox_waits_until_its_owner_could_read_of_a_provision(s: SqlStorage) {
    let person = user(&s).await;
    sqlx::query(
        "INSERT INTO disclosure_cases (id, ground, agency, document_number, bundle_sha256, \
         bundle_bytes, item_count, staff_id, staff_login, created_at) \
         VALUES ('c1', 'WARRANT', 'agency', '1', 'x', 1, 1, 's', 's', $1)",
    )
    .bind(ms(t0()))
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO disclosure_items (id, case_id, ordinal, kind, target_type, target_id, \
         user_id, record_id, sealed_sha256) \
         VALUES ('i1', 'c1', 1, 'ORIGIN', 'LETTER', 'l1', $1, 'o1', 'x')",
    )
    .bind(person.id.as_str())
    .execute(s.pool())
    .await
    .unwrap();
    s.revoke_all_sessions(&person.id).await.unwrap();
    s.mark_sessionless_mailboxes(mins(10)).await.unwrap();
    let sweep = async |notice: Option<DateTime<Utc>>, secrecy: bool| {
        sqlx::query("UPDATE disclosure_cases SET notice_from = $1, secrecy = $2")
            .bind(notice.map(ms))
            .bind(secrecy)
            .execute(s.pool())
            .await
            .unwrap();
        s.delete_unused_mailboxes(days(100), days(400), 100)
            .await
            .unwrap()
    };
    assert_eq!(sweep(None, false).await, 0, "no date yet");
    assert_eq!(sweep(Some(days(50)), true).await, 0, "still secret");
    assert_eq!(
        sweep(Some(days(101)), false).await,
        0,
        "not shown long enough"
    );
    assert!(exists(&s, &person.id).await);
    assert_eq!(sweep(Some(days(100)), false).await, 1);
    assert!(!exists(&s, &person.id).await);
}

async fn the_review_history_goes_after_its_period_unless_it_is_still_needed(s: SqlStorage) {
    let author = user(&s).await;
    let events = async |kind, id: &str| events_for(&s, kind, id).await.len();
    use ModerationTargetType::{Letter, Reply, User};

    let plain = approved(&s, &author.id).await;
    let calm = reply_as(&s, &plain.id, &user(&s).await.id, mins(1)).await;
    let crisis = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    let blocked = {
        let responder = user(&s).await;
        s.claim_letter_for_reply(&plain.id, &responder.id, mins(1), LEASE)
            .await
            .unwrap();
        let mut input = reply_input(&plain.id, &responder.id);
        input.risk_level = RiskLevel::Blocked;
        s.submit_reply(input, mins(1), LEASE).await.unwrap()
    };
    // Turned down by a person, whatever the risk.
    let other = approved(&s, &author.id).await;
    let refused = reply_as(&s, &other.id, &user(&s).await.id, mins(1)).await;
    moderate_reply(&s, &refused.id, ReplyStatus::Rejected, mins(2), 0).await;
    let rejected = approved(&s, &author.id).await;
    s.moderate_letter(
        ModerateLetter {
            letter_id: rejected.id.clone(),
            status: LetterStatus::Rejected,
            risk_level: RiskLevel::Normal,
            reason: None,
            actor: testing::test_actor(StaffRole::Moderator),
        },
        mins(2),
        0,
    )
    .await
    .unwrap();
    let suspended = user(&s).await;
    let admin = testing::test_actor(StaffRole::Admin);
    s.suspend_user(&suspended.id, Some("abuse".into()), &admin, mins(2))
        .await
        .unwrap();
    let released = user(&s).await;
    s.suspend_user(&released.id, Some("abuse".into()), &admin, mins(2))
        .await
        .unwrap();
    s.unsuspend_user(&released.id, None, &admin, mins(3))
        .await
        .unwrap();
    // One letter an active request names, and one whose writer it names.
    let rep = representative(&s).await;
    let named = approved(&s, &user(&s).await.id).await;
    let watched = user(&s).await;
    let theirs = approved(&s, &watched.id).await;
    let answer = reply_as(&s, &other.id, &watched.id, mins(3)).await;
    let gone = approved(&s, &watched.id).await;
    s.delete_letter_with_seal(&watched.id, &gone.id, mins(4), None)
        .await
        .unwrap();
    let on_letter = hold(
        &s,
        &rep,
        HoldItem::new(HoldTargetType::Letter, named.id.clone()),
    )
    .await;
    let on_person = hold(
        &s,
        &rep,
        HoldItem::new(HoldTargetType::User, watched.id.clone()),
    )
    .await;
    // The sealed records keep their own periods; here only the ones that say
    // something about the rules under test are left.
    sqlx::query("DELETE FROM origin_records WHERE tier = 'TROUBLING'")
        .execute(s.pool())
        .await
        .unwrap();

    assert_eq!(s.purge_moderation_events(t0()).await.unwrap(), 0, "too new");
    s.purge_moderation_events(days(30)).await.unwrap();
    for (kind, id) in [(Letter, &plain.id), (Reply, &calm.id), (User, &released.id)] {
        assert_eq!(events(kind, id).await, 0, "{kind:?} {id}");
    }
    for (kind, id) in [
        (Letter, &crisis.id),
        (Reply, &blocked.id),
        (Reply, &refused.id),
        (Letter, &rejected.id),
        (User, &suspended.id),
        (Letter, &named.id),
        (Letter, &theirs.id),
        (Reply, &answer.id),
        (Letter, &gone.id),
    ] {
        assert!(events(kind, id).await > 0, "{kind:?} {id}");
    }

    // Each reason ends, and the history with it.
    for request in [&on_letter, &on_person] {
        s.release_preservation_hold(request, &rep, days(31))
            .await
            .unwrap();
    }
    s.unsuspend_user(&suspended.id, None, &admin, days(31))
        .await
        .unwrap();
    s.purge_moderation_events(days(40)).await.unwrap();
    for (kind, id) in [
        (Letter, &named.id),
        (Letter, &theirs.id),
        (Reply, &answer.id),
        (Letter, &gone.id),
        (User, &suspended.id),
    ] {
        assert_eq!(events(kind, id).await, 0, "{kind:?} {id}");
    }
    assert!(events(Letter, &crisis.id).await > 0);

    // A record still under seal keeps the history of what it is about.
    let troubled = approved(&s, &user(&s).await.id).await;
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: troubled.id.clone(),
            risk_level: RiskLevel::High,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(5),
    )
    .await
    .unwrap();
    let owner = &troubled.author_id;
    s.suspend_user(owner, Some("abuse".into()), &admin, mins(5))
        .await
        .unwrap();
    s.unsuspend_user(owner, None, &admin, mins(5))
        .await
        .unwrap();
    let before = events(Letter, &troubled.id).await;
    let calls = Arc::new(AtomicUsize::new(0));
    s.delete_letter_with_seal(owner, &troubled.id, mins(6), sealing(&calls)())
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // First its origin record, then the sealed copy alone.
    for table in ["origin_records", "sealed_items"] {
        s.purge_moderation_events(days(40)).await.unwrap();
        assert!(events(Letter, &troubled.id).await > before, "{table}");
        assert_eq!(events(User, owner).await, 2, "{table}");
        sqlx::query(&format!("DELETE FROM {table}"))
            .execute(s.pool())
            .await
            .unwrap();
    }
    s.purge_moderation_events(days(40)).await.unwrap();
    assert_eq!(events(Letter, &troubled.id).await, 0);
    assert_eq!(events(User, owner).await, 0);
}

/// The copy a request keeps of one reply names the letter and the writer, but
/// covers neither: their history goes as if there were no request.
async fn a_request_about_a_reply_keeps_no_other_history(s: SqlStorage) {
    let rep = representative(&s).await;
    let letter = approved(&s, &user(&s).await.id).await;
    let writer = user(&s).await;
    let reply = reply_as(&s, &letter.id, &writer.id, mins(1)).await;
    let admin = testing::test_actor(StaffRole::Admin);
    s.suspend_user(&writer.id, None, &admin, mins(2))
        .await
        .unwrap();
    s.unsuspend_user(&writer.id, None, &admin, mins(2))
        .await
        .unwrap();
    hold(
        &s,
        &rep,
        HoldItem::new(HoldTargetType::Reply, reply.id.clone()),
    )
    .await;
    let calls = Arc::new(AtomicUsize::new(0));
    s.delete_reply_with_seal(&reply.id, &writer.id, mins(3), sealing(&calls)())
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    s.purge_troubling_origin_records(days(400)).await.unwrap();

    s.purge_moderation_events(days(30)).await.unwrap();
    let left = async |kind, id: &str| events_for(&s, kind, id).await.len();
    assert!(left(ModerationTargetType::Reply, &reply.id).await > 0);
    assert_eq!(left(ModerationTargetType::Letter, &letter.id).await, 0);
    assert_eq!(left(ModerationTargetType::User, &writer.id).await, 0);
}

async fn stamp_of(s: &SqlStorage, user_id: &str) -> Option<i64> {
    sqlx::query("SELECT sessions_expired_at FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(s.pool())
        .await
        .expect("read the stamp")
        .try_get::<Option<i64>, _>("sessions_expired_at")
        .expect("stamp column")
}

fn ms(t: DateTime<Utc>) -> i64 {
    t.timestamp_millis()
}

fn digest() -> String {
    hash_session_token(&generate_session_token())
}

fn days(n: i64) -> DateTime<Utc> {
    t0() + Duration::days(n)
}

/// A factory whose callbacks seal every copy and count the calls.
fn sealing(calls: &Arc<AtomicUsize>) -> SealCopyFactory {
    let calls = Arc::clone(calls);
    Arc::new(move || {
        let calls = Arc::clone(&calls);
        let seal: SealCopyFn = Box::new(move |input: SealedCopyInput| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(SealedCopyPayload {
                sealed: format!(
                    "-----BEGIN 46HZ SEALED RECORD V4-----sealed-{}",
                    input.item_id
                ),
                seal_signer: Some("SIGNER".into()),
                seal_recipients: vec!["RECIPIENT".into()],
                content_sha256: sha256_hex(input.raw_text.as_bytes()),
                raw_sealed: input.raw_sealed,
            }))
        });
        Some(seal)
    })
}

/// A factory whose callbacks cannot seal (keys absent at seal time).
fn failing() -> SealCopyFactory {
    Arc::new(|| {
        let seal: SealCopyFn = Box::new(|_input: SealedCopyInput| Ok(None));
        Some(seal)
    })
}

async fn sessionless_mailboxes_are_stamped_and_a_new_session_clears_the_stamp(s: SqlStorage) {
    let kept = user(&s).await;
    let leaving = user(&s).await;
    assert_eq!(
        stamp_of(&s, &leaving.id).await,
        None,
        "a new mailbox has a session"
    );

    // Nothing to stamp while every mailbox has a session.
    assert_eq!(s.mark_sessionless_mailboxes(mins(5)).await.unwrap(), 0);

    // Signed out everywhere: stamped at the next pass, once.
    s.revoke_all_sessions(&leaving.id).await.unwrap();
    assert_eq!(s.mark_sessionless_mailboxes(mins(10)).await.unwrap(), 1);
    assert_eq!(stamp_of(&s, &leaving.id).await, Some(ms(mins(10))));
    assert_eq!(s.mark_sessionless_mailboxes(mins(20)).await.unwrap(), 0);
    assert_eq!(
        stamp_of(&s, &leaving.id).await,
        Some(ms(mins(10))),
        "the first time without a session counts"
    );
    assert_eq!(stamp_of(&s, &kept.id).await, None);

    // Idle sessions purged: the same.
    s.purge_idle_sessions(days(400)).await.unwrap();
    assert_eq!(s.mark_sessionless_mailboxes(days(400)).await.unwrap(), 1);
    assert_eq!(stamp_of(&s, &kept.id).await, Some(ms(days(400))));

    // Reopened with the transfer code: a new session clears the stamp.
    s.create_session(&leaving.id, &digest(), SessionClient::Web, days(401))
        .await
        .unwrap();
    assert_eq!(stamp_of(&s, &leaving.id).await, None);
}

async fn expired_mailbox_letters_are_deleted_after_the_period(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let active = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    let second = approved(&s, &author.id).await;
    let others = approved(&s, &active.id).await;

    s.revoke_all_sessions(&author.id).await.unwrap();
    assert_eq!(s.mark_sessionless_mailboxes(mins(20)).await.unwrap(), 1);

    // Stamped after the cutoff: nothing yet.
    let run = s
        .delete_expired_mailbox_letters(mins(19), mins(30), None, 100)
        .await
        .unwrap();
    assert!(run.deleted.is_empty() && run.kept_for_seal == 0, "{run:?}");
    assert!(s.get_letter(&letter.id).await.unwrap().is_some());

    // At most `limit` letters per call, oldest stamp first.
    let first_run = s
        .delete_expired_mailbox_letters(mins(20), mins(30), None, 1)
        .await
        .unwrap();
    assert_eq!(first_run.deleted.len(), 1);
    let rest = s
        .delete_expired_mailbox_letters(mins(20), mins(31), None, 100)
        .await
        .unwrap();
    assert_eq!(rest.deleted.len(), 1);
    let mut deleted: Vec<String> = first_run
        .deleted
        .iter()
        .chain(&rest.deleted)
        .map(|d| d.letter_id.clone())
        .collect();
    deleted.sort();
    let mut expected = vec![letter.id.clone(), second.id.clone()];
    expected.sort();
    assert_eq!(deleted, expected);
    assert!(
        first_run
            .deleted
            .iter()
            .chain(&rest.deleted)
            .all(|d| d.was_in_peer_pool && !d.troubling_copy_kept)
    );

    // Gone with their replies, audited as a daemon deletion.
    for id in [&letter.id, &second.id] {
        assert!(s.get_letter(id).await.unwrap().is_none(), "{id}");
        assert_event(
            &last_event(&s, ModerationTargetType::Letter, id).await,
            action::DELETED_MAILBOX_EXPIRED,
            Some(reason::LETTER_DELETED_MAILBOX_EXPIRED),
            Some("APPROVED"),
            Some("DELETED"),
            ActorRole::System,
        );
    }
    let replies_left = count(
        &s,
        &format!(
            "SELECT COUNT(*) AS n FROM replies WHERE id = '{}'",
            reply.id
        ),
    )
    .await;
    assert_eq!(replies_left, 0, "the reply under the letter went with it");

    // The mailbox itself stays (its transfer code still opens it), and a
    // mailbox with a session keeps its letters.
    assert!(s.get_user(&author.id).await.unwrap().is_some());
    assert!(s.get_letter(&others.id).await.unwrap().is_some());

    // Nothing left to do.
    let again = s
        .delete_expired_mailbox_letters(days(400), days(400), None, 100)
        .await
        .unwrap();
    assert!(again.deleted.is_empty(), "{again:?}");
}

async fn a_letter_that_needs_a_sealed_copy_is_deleted_only_with_it(s: SqlStorage) {
    let author = user(&s).await;
    let troubling = approved(&s, &author.id).await;
    let ordinary = approved(&s, &author.id).await;
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: troubling.id.clone(),
            risk_level: RiskLevel::High,
            reason: Some("flag letter".into()),
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(2),
    )
    .await
    .unwrap();
    s.revoke_all_sessions(&author.id).await.unwrap();
    s.mark_sessionless_mailboxes(mins(10)).await.unwrap();

    // No seal keys: the ordinary letter goes, the troubling one stays.
    let run = s
        .delete_expired_mailbox_letters(mins(10), mins(20), None, 100)
        .await
        .unwrap();
    assert_eq!(
        run.deleted
            .iter()
            .map(|d| d.letter_id.as_str())
            .collect::<Vec<_>>(),
        vec![ordinary.id.as_str()]
    );
    assert_eq!(run.kept_for_seal, 1);
    assert!(s.get_letter(&troubling.id).await.unwrap().is_some());
    assert!(
        s.list_sealed_items_for_letter(&troubling.id)
            .await
            .unwrap()
            .is_empty()
    );

    // Sealing fails: still kept, nothing stored.
    let run = s
        .delete_expired_mailbox_letters(mins(10), mins(21), Some(failing()), 100)
        .await
        .unwrap();
    assert!(run.deleted.is_empty());
    assert_eq!(run.kept_for_seal, 1);
    assert!(s.get_letter(&troubling.id).await.unwrap().is_some());

    // With the seal: deleted, and its sealed copy is kept.
    let calls = Arc::new(AtomicUsize::new(0));
    let run = s
        .delete_expired_mailbox_letters(mins(10), mins(22), Some(sealing(&calls)), 100)
        .await
        .unwrap();
    assert_eq!(run.kept_for_seal, 0);
    assert_eq!(run.deleted.len(), 1);
    assert_eq!(run.deleted[0].letter_id, troubling.id);
    assert!(run.deleted[0].troubling_copy_kept);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(s.get_letter(&troubling.id).await.unwrap().is_none());
    assert_eq!(
        s.list_sealed_items_for_letter(&troubling.id)
            .await
            .unwrap()
            .len(),
        1
    );
}

/// The upgrade stamps the mailboxes that already have no session at the
/// time it runs (never earlier), and leaves the others alone.
#[tokio::test]
async fn upgrade_to_v13_stamps_only_sessionless_mailboxes() {
    let (s, _dir) = testing::temp_storage_at(12).await;
    upgrade_check(&s).await;
    s.close().await;
}

#[tokio::test]
async fn upgrade_to_v13_stamps_only_sessionless_mailboxes_postgres() {
    match testing::postgres_storage_at(12).await {
        Some(s) => {
            upgrade_check(&s).await;
            s.close().await;
        }
        None => eprintln!("skipped: HZ_TEST_DATABASE_URL is not set"),
    }
}

async fn upgrade_check(s: &SqlStorage) {
    for (id, handle) in [("u-with", "Letter WITHS"), ("u-without", "Letter WTOUT")] {
        sqlx::query(
            "INSERT INTO users (id, anonymous_handle, language, age_range, preferred_reply_type, created_at) \
             VALUES ($1, $2, 'ko_KR', 'ADULT', 'COMFORT', $3)",
        )
        .bind(id)
        .bind(handle)
        .bind(ms(t0()))
        .execute(s.pool())
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO user_sessions (token_hash, user_id, created_at, last_seen_at, client) \
         VALUES ($1, 'u-with', $2, $2, 'web')",
    )
    .bind(digest())
    .bind(ms(t0()))
    .execute(s.pool())
    .await
    .unwrap();

    let before = Utc::now().timestamp_millis();
    assert_eq!(s.run_migrations().await.unwrap(), 23);
    let after = Utc::now().timestamp_millis();

    assert_eq!(stamp_of(s, "u-with").await, None);
    let stamp = stamp_of(s, "u-without")
        .await
        .expect("stamped by the upgrade");
    assert!(
        (before - 1000..=after + 1000).contains(&stamp),
        "stamped at the upgrade time: {stamp} not in {before}..{after}"
    );
}
