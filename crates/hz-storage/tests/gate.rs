//! Blueprint Phase 2 verification gate: lease contention, the 7 → 15 harmonic
//! cap and the duplicate-reply race — on every engine.

#[macro_use]
mod common;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use hz_core::lease::ClaimError;
use hz_core::{LetterStatus, MatchStatus, ReplyStatus, RiskLevel, StaffRole};
use hz_storage::testing::{TEST_DATABASE_URL_ENV, new_test_schema};
use hz_storage::{
    ModerateLetter, OverrideLetterRisk, SqlStorage, StorageConfig, StorageEngine, StorageError,
};
use tokio::sync::Barrier;

dual!(
    lease_contention_has_exactly_one_winner,
    harmonic_cap_seven_to_fifteen,
    duplicate_reply_race_inserts_one_reply,
    active_lease_cap_counts_other_letters_only,
    active_lease_cap_ignores_letters_moderation_removed,
    active_lease_cap_holds_under_concurrency,
    refresh_behind_a_newer_claim_cannot_exceed_the_cap
);

fn too_many<T: std::fmt::Debug>(result: Result<T, StorageError>) -> bool {
    matches!(result, Err(StorageError::TooManyActiveClaims))
}

async fn active_lease_cap_counts_other_letters_only(s: SqlStorage) {
    let author = user(&s).await;
    let r = user(&s).await.id;
    let mut l = Vec::new();
    for _ in 0..4 {
        l.push(approved(&s, &author.id).await.id);
    }
    s.claim_letter_capped(&l[0], &r, t0(), LEASE, 2)
        .await
        .unwrap();
    s.claim_letter_capped(&l[1], &r, mins(1), LEASE, 2)
        .await
        .unwrap();
    // A third letter is refused and nothing is written for it.
    assert!(too_many(
        s.claim_letter_capped(&l[2], &r, mins(2), LEASE, 2).await
    ));
    assert!(s.get_match(&l[2], &r).await.unwrap().is_none());
    // Re-claiming a held letter refreshes it and is never counted, even
    // when the cap is now below what the responder holds.
    let refreshed = s
        .claim_letter_capped(&l[0], &r, mins(3), LEASE, 2)
        .await
        .unwrap();
    assert_eq!(refreshed.grant.lease_started_at, mins(3));
    s.claim_letter_capped(&l[1], &r, mins(3), LEASE, 1)
        .await
        .expect("refresh under a lowered cap");
    // Releasing a lease makes room.
    assert!(s.release_letter_claim(&l[1], &r).await.unwrap());
    s.claim_letter_capped(&l[2], &r, mins(4), LEASE, 2)
        .await
        .unwrap();
    assert!(too_many(
        s.claim_letter_capped(&l[3], &r, mins(5), LEASE, 2).await
    ));
    // Elapsed leases are not active (l[0] ends at 18 min, l[2] at 19 min).
    s.claim_letter_capped(&l[3], &r, mins(19), LEASE, 1)
        .await
        .expect("every other lease elapsed");
    // The cap is per responder.
    let other = user(&s).await.id;
    s.claim_letter_capped(&l[0], &other, mins(19), LEASE, 1)
        .await
        .unwrap();
    // Eligibility refusals keep their own codes.
    assert_eq!(
        claim_err(
            s.claim_letter_capped(&l[3], &other, mins(19), LEASE, 1)
                .await
        ),
        ClaimError::LockedByAnother
    );
}

/// A lease on a letter moderation took out of the pool (rejected, or its
/// risk raised) is of no use to its holder and does not count toward the
/// cap; it counts again if the letter returns to the pool inside the window.
async fn active_lease_cap_ignores_letters_moderation_removed(s: SqlStorage) {
    let author = user(&s).await;
    let r = user(&s).await.id;
    let mut l = Vec::new();
    for _ in 0..5 {
        l.push(approved(&s, &author.id).await.id);
    }
    let reject = |letter_id: &str| ModerateLetter {
        letter_id: letter_id.to_owned(),
        status: LetterStatus::Rejected,
        risk_level: RiskLevel::Normal,
        reason: None,
        actor: hz_storage::testing::test_actor(StaffRole::Admin),
    };
    let risk = |letter_id: &str, risk_level| OverrideLetterRisk {
        letter_id: letter_id.to_owned(),
        risk_level,
        reason: None,
        actor: hz_storage::testing::test_actor(StaffRole::Admin),
    };
    s.claim_letter_capped(&l[0], &r, t0(), LEASE, 2)
        .await
        .unwrap();
    s.claim_letter_capped(&l[1], &r, mins(1), LEASE, 2)
        .await
        .unwrap();
    // l[0] is rejected: only l[1] still counts, so one more fits.
    s.moderate_letter(reject(&l[0]), mins(2), 0).await.unwrap();
    s.claim_letter_capped(&l[2], &r, mins(2), LEASE, 2)
        .await
        .expect("a rejected letter's lease is not counted");
    assert!(too_many(
        s.claim_letter_capped(&l[3], &r, mins(3), LEASE, 2).await
    ));
    // The same for a risk raise (HIGH leaves the pool).
    s.override_letter_risk(risk(&l[1], RiskLevel::High), mins(3))
        .await
        .unwrap();
    s.claim_letter_capped(&l[3], &r, mins(3), LEASE, 2)
        .await
        .expect("a risk-routed letter's lease is not counted");
    // Back in the pool, the held lease counts again.
    s.override_letter_risk(risk(&l[1], RiskLevel::Normal), mins(4))
        .await
        .unwrap();
    assert!(too_many(
        s.claim_letter_capped(&l[4], &r, mins(5), LEASE, 2).await
    ));
}

/// A refresh decided on a clock read just before a lease expires can commit
/// after a claim that read the clock at the expiry and counted that lease as
/// elapsed (Postgres commit order is not clock order). The refresh must then
/// be decided as of that claim, not slip in as a third active lease.
async fn refresh_behind_a_newer_claim_cannot_exceed_the_cap(s: SqlStorage) {
    let author = user(&s).await;
    let r = user(&s).await.id;
    let mut l = Vec::new();
    for _ in 0..3 {
        l.push(approved(&s, &author.id).await.id);
    }
    let expiry = mins(i64::from(LEASE));
    s.claim_letter_capped(&l[0], &r, t0(), LEASE, 2)
        .await
        .unwrap();
    s.claim_letter_capped(&l[1], &r, mins(5), LEASE, 2)
        .await
        .unwrap();
    // l[0]'s window has just elapsed: l[2] is the second active lease.
    s.claim_letter_capped(&l[2], &r, expiry, LEASE, 2)
        .await
        .unwrap();
    // The refresh read its clock 1 ms before the expiry but commits last.
    let behind = expiry - chrono::Duration::milliseconds(1);
    assert!(too_many(
        s.claim_letter_capped(&l[0], &r, behind, LEASE, 2).await
    ));
    let after = expiry + chrono::Duration::milliseconds(1);
    let mut active = 0;
    for letter in &l {
        let context = s.reply_context(letter, &r, after, LEASE).await.unwrap();
        active += i32::from(context.my_lease.is_some());
    }
    assert_eq!(active, 2, "the responder never holds more than the cap");
    // Uncapped claims keep their own clock (and take no responder lock).
    s.claim_letter_for_reply(&l[0], &r, behind, LEASE)
        .await
        .expect("an uncapped claim is decided on the caller's clock");
}

async fn active_lease_cap_holds_under_concurrency(s: SqlStorage) {
    const LETTERS: usize = 8;
    const CAP: u32 = 2;
    let author = user(&s).await;
    let responder = user(&s).await.id;
    let mut letters = Vec::with_capacity(LETTERS);
    for _ in 0..LETTERS {
        letters.push(approved(&s, &author.id).await.id);
    }
    let barrier = Arc::new(Barrier::new(LETTERS));
    let tasks: Vec<_> = letters
        .iter()
        .map(|letter| {
            let (s, letter, responder, barrier) = (
                s.clone(),
                letter.clone(),
                responder.clone(),
                barrier.clone(),
            );
            tokio::spawn(async move {
                barrier.wait().await;
                s.claim_letter_capped(&letter, &responder, t0(), LEASE, CAP)
                    .await
            })
        })
        .collect();
    let results: Vec<_> = futures::future::join_all(tasks)
        .await
        .into_iter()
        .map(|r| r.expect("task"))
        .collect();
    let granted = results.iter().filter(|r| r.is_ok()).count();
    let refused = results
        .iter()
        .filter(|r| matches!(r, Err(StorageError::TooManyActiveClaims)))
        .count();
    assert_eq!(granted, CAP as usize, "{results:?}");
    assert_eq!(refused, LETTERS - CAP as usize, "{results:?}");
    let offered = count(
        &s,
        &format!(
            "SELECT COUNT(*) AS n FROM matches WHERE responder_id = '{responder}' AND status = 'OFFERED'"
        ),
    )
    .await;
    assert_eq!(offered, i64::from(CAP));
}

async fn lease_contention_has_exactly_one_winner(s: SqlStorage) {
    const RESPONDERS: usize = 16;
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let mut responders = Vec::with_capacity(RESPONDERS);
    for _ in 0..RESPONDERS {
        responders.push(user(&s).await.id);
    }

    let barrier = Arc::new(Barrier::new(RESPONDERS));
    let tasks: Vec<_> = responders
        .iter()
        .map(|responder| {
            let (s, letter_id, responder, barrier) = (
                s.clone(),
                letter.id.clone(),
                responder.clone(),
                barrier.clone(),
            );
            tokio::spawn(async move {
                barrier.wait().await;
                let result = s
                    .claim_letter_for_reply(&letter_id, &responder, t0(), LEASE)
                    .await;
                (responder, result)
            })
        })
        .collect();
    let results: Vec<_> = futures::future::join_all(tasks)
        .await
        .into_iter()
        .map(|r| r.expect("task"))
        .collect();

    let winners: Vec<_> = results
        .iter()
        .filter(|(_, r)| r.is_ok())
        .map(|(id, _)| id.clone())
        .collect();
    let locked = results
        .iter()
        .filter(|(_, r)| matches!(r, Err(StorageError::Claim(ClaimError::LockedByAnother))))
        .count();
    assert_eq!(
        winners.len(),
        1,
        "exactly one responder may hold the lease: {results:?}"
    );
    assert_eq!(
        locked,
        RESPONDERS - 1,
        "everyone else is LOCKED_BY_ANOTHER: {results:?}"
    );

    let offered = count(
        &s,
        &format!(
            "SELECT COUNT(*) AS n FROM matches WHERE letter_id = '{}' AND status = 'OFFERED'",
            letter.id
        ),
    )
    .await;
    assert_eq!(offered, 1);
    let grant_holder = s.get_match(&letter.id, &winners[0]).await.unwrap().unwrap();
    assert_eq!(grant_holder.status, MatchStatus::Offered);
}

/// Postgres whose server / role default isolation is SERIALIZABLE: claims
/// still yield one winner and `LOCKED_BY_ANOTHER` for everyone else (no
/// serialization failures, no double leases) because write transactions pin
/// READ COMMITTED.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_contention_under_a_serializable_default() {
    let Some(url) = std::env::var(TEST_DATABASE_URL_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty())
    else {
        eprintln!(
            "skipped lease_contention_under_a_serializable_default: HZ_TEST_DATABASE_URL is not set"
        );
        return;
    };
    let sep = if url.contains('?') { '&' } else { '?' };
    let schema = new_test_schema(&url).await;
    let storage = hz_storage::connect(&StorageConfig::Postgres {
        url: format!("{url}{sep}options%5Bdefault_transaction_isolation%5D=serializable"),
        max_connections: 10,
        connect_timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_secs(30),
        schema: Some(schema),
    })
    .await
    .expect("open Postgres test schema");
    lease_contention_has_exactly_one_winner(storage.clone()).await;
    duplicate_reply_race_inserts_one_reply(storage.clone()).await;
    storage.close().await;
}

/// Embedded engine: a writer outside this instance's mutex (another process,
/// a CLI seed / migrate run) holds SQLite's write lock while a claim starts.
/// The claim waits for it (`BEGIN IMMEDIATE` + busy_timeout) instead of
/// failing with `SQLITE_BUSY` after its first read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn embedded_claim_waits_for_a_foreign_writer() {
    let harness = Harness::embedded().await;
    let s = harness.storage.clone();
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;

    let mut foreign = s.pool().acquire().await.unwrap();
    sqlx::raw_sql("BEGIN IMMEDIATE")
        .execute(&mut *foreign)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET trust_score = 51 WHERE id = $1")
        .bind(author.id.as_str())
        .execute(&mut *foreign)
        .await
        .unwrap();
    let claim = tokio::spawn({
        let (s, letter_id, responder_id) = (s.clone(), letter.id.clone(), responder.id.clone());
        async move {
            s.claim_letter_for_reply(&letter_id, &responder_id, t0(), LEASE)
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    sqlx::raw_sql("COMMIT")
        .execute(&mut *foreign)
        .await
        .unwrap();
    drop(foreign);

    claim
        .await
        .unwrap()
        .expect("the claim waits for the foreign writer");
    assert_eq!(
        s.get_user(&author.id).await.unwrap().unwrap().trust_score,
        51,
        "the foreign write committed too"
    );
    harness.close().await;
}

async fn harmonic_cap_seven_to_fifteen(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    assert_eq!(letter.max_replies, 7);

    let mut replies = Vec::new();
    for _ in 0..7 {
        let responder = user(&s).await;
        replies.push(reply_as(&s, &letter.id, &responder.id, t0()).await);
    }
    let eighth = user(&s).await;
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&letter.id, &eighth.id, t0(), LEASE)
                .await
        ),
        ClaimError::ResonanceLimitReached
    );
    let pool = s
        .find_available_reply_letters(&eighth.id, t0(), LEASE, 0)
        .await
        .unwrap();
    assert!(
        pool.iter().all(|p| p.id != letter.id),
        "a full letter leaves the pool"
    );

    let expanded = s
        .expand_resonance(&author.id, &letter.id, 15, t0())
        .await
        .unwrap();
    assert!(expanded.changed);
    assert_eq!(expanded.letter.max_replies, 15);
    s.claim_letter_for_reply(&letter.id, &eighth.id, t0(), LEASE)
        .await
        .expect("expanded letter accepts claims");
    s.submit_reply(reply_input(&letter.id, &eighth.id), t0(), LEASE)
        .await
        .unwrap();
    for _ in 9..=15 {
        let responder = user(&s).await;
        reply_as(&s, &letter.id, &responder.id, t0()).await;
    }
    let sixteenth = user(&s).await;
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&letter.id, &sixteenth.id, t0(), LEASE)
                .await
        ),
        ClaimError::ResonanceLimitReached
    );

    // Rejected replies free capacity, but their authors can never reply again.
    moderate_reply(&s, &replies[0].id, ReplyStatus::Rejected, t0(), 0).await;
    s.claim_letter_for_reply(&letter.id, &sixteenth.id, t0(), LEASE)
        .await
        .expect("rejection freed a slot");
    s.release_letter_claim(&letter.id, &sixteenth.id)
        .await
        .unwrap();
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&letter.id, &replies[0].responder_id, t0(), LEASE)
                .await
        ),
        ClaimError::AlreadyReplied
    );
}

async fn duplicate_reply_race_inserts_one_reply(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let responder = user(&s).await;
    s.claim_letter_for_reply(&letter.id, &responder.id, t0(), LEASE)
        .await
        .unwrap();

    const ATTEMPTS: usize = 4;
    let barrier = Arc::new(Barrier::new(ATTEMPTS));
    let tasks: Vec<_> = (0..ATTEMPTS)
        .map(|_| {
            let (s, letter_id, responder_id, barrier) = (
                s.clone(),
                letter.id.clone(),
                responder.id.clone(),
                barrier.clone(),
            );
            tokio::spawn(async move {
                barrier.wait().await;
                s.submit_reply(reply_input(&letter_id, &responder_id), t0(), LEASE)
                    .await
            })
        })
        .collect();
    let results: Vec<_> = futures::future::join_all(tasks)
        .await
        .into_iter()
        .map(|r| r.expect("task"))
        .collect();
    let ok: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
    assert_eq!(ok.len(), 1, "{results:?}");
    for result in results.iter().filter(|r| r.is_err()) {
        assert!(
            matches!(result, Err(StorageError::Claim(ClaimError::AlreadyReplied))),
            "losers see ALREADY_REPLIED: {result:?}"
        );
    }
    let stored = s.list_sent_replies(&responder.id, 0).await.unwrap();
    assert_eq!(stored.len(), 1);
    let ids: HashSet<_> = stored.iter().map(|r| r.id.clone()).collect();
    assert!(ids.contains(&ok[0].id));
    assert_eq!(
        s.get_match(&letter.id, &responder.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        MatchStatus::Responded
    );
}
