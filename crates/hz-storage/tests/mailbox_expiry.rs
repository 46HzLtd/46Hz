//! Letters of mailboxes left without a device session (schema 13): daemon 3
//! stamps a mailbox when its last session ends, a new session clears the
//! stamp, and once the stamp is older than `expiredMailboxLetterDays` the
//! mailbox's letters are deleted the way their author would delete them. A
//! letter that needs a sealed copy (troubling, or held) is deleted only with
//! that copy stored; otherwise it stays for a later run.

#[macro_use]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::crypto::{generate_session_token, hash_session_token, sha256_hex};
use hz_core::moderation::{action, reason};
use hz_core::{ActorRole, HoldTargetType, ModerationTargetType, RiskLevel, StaffRole};
use hz_storage::{
    HoldItem, NewPreservationHold, NewStaffAccount, OverrideLetterRisk, SealCopyFactory,
    SealCopyFn, SealedCopyInput, SealedCopyPayload, SessionClient, SqlStorage, StaffPassphrase,
    StorageEngine, testing,
};
use sqlx::Row;

dual!(
    sessionless_mailboxes_are_stamped_and_a_new_session_clears_the_stamp,
    a_stale_stamp_on_a_mailbox_with_a_session_is_cleared,
    expired_mailbox_letters_are_deleted_after_the_period,
    a_letter_that_needs_a_sealed_copy_is_deleted_only_with_it,
    a_kept_letter_never_holds_back_the_ones_after_it,
    a_letter_under_a_preservation_request_keeps_a_silent_copy,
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
    assert_eq!(s.run_migrations().await.unwrap(), 22);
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
