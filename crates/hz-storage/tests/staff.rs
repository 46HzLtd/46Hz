//! Personal staff accounts (migrations 0006 and 0014): creation with
//! enrollment words (only their digest is stored, unique, and the account is
//! found by it), the first passkey enrolled once with them (parallel
//! enrollments: one wins), passkeys found by credential id and verified
//! after a round trip through storage, the sign-in success re-checked inside
//! its write (version, status, counter rule), the holder adding (after a
//! fresh check), renaming and removing passkeys (never the last one), an
//! admin removing any, the last-admin and self-change guards inside the
//! write transaction (the console may reset the last admin; a reset deletes
//! every passkey), enabling only an account that can still sign in, the
//! production disabling of development accounts (their public words and
//! passkeys erased), the development refresh, and the upgrades from schema 5
//! and schema 13 (TOTP and lockout columns dropped, history kept, sessions
//! ended, current words kept as enrollment words).

#[macro_use]
mod common;

use std::num::NonZeroU32;

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::passkey::testing::SoftAuthenticator;
use hz_core::passkey::{self, RelyingParty};
use hz_core::staff::passphrase_digest;
use hz_core::{ActorRole, ModerationTargetType, StaffAccountStatus, StaffEventAction, StaffRole};
use hz_storage::{
    ModerationLogQuery, NewStaffAccount, NewStaffPasskey, SqlStorage, StaffAccount,
    StaffAccountUpdate, StaffLoginSuccess, StaffPasskey, StaffPasskeyUse, StaffPassphrase,
    StorageEngine, StorageError,
};

dual!(
    accounts_are_created_active_and_found_by_their_words,
    enrollment_uses_the_words_up_once,
    parallel_enrollments_with_the_same_words_let_one_win,
    stored_passkeys_verify_after_the_round_trip,
    sign_in_success_writes_the_counter_and_rechecks_the_row,
    holders_add_rename_and_remove_their_passkeys,
    admins_remove_passkeys_of_others,
    remove_staff_passkey_refuses_stale_expected_version,
    console_guards_keep_an_admin_and_refuse_self_changes,
    the_console_resets_the_last_admin,
    only_an_account_that_can_sign_in_is_enabled,
    development_accounts_are_disabled_for_production,
    development_words_are_never_used_up,
    development_words_are_refreshed_only_on_development_accounts,
);

/// A staff key of the tests (the server derives its own from
/// `HZ_SESSION_SECRET`).
const KEY: [u8; 32] = [46; 32];
const CHEAP: u32 = 1_000;
/// `staffPasskeysMax` of the tests.
const MAX: u32 = 10;

/// `words` as storage keeps them, at `iterations`.
fn stored_at(words: &str, iterations: u32) -> StaffPassphrase {
    StaffPassphrase {
        digest: passphrase_digest(&KEY, words, NonZeroU32::new(iterations).unwrap()),
        iterations,
    }
}

fn stored(words: &str) -> StaffPassphrase {
    stored_at(words, CHEAP)
}

/// The factory `staffEnrollmentDays` after `at`.
fn week_after(at: DateTime<Utc>) -> DateTime<Utc> {
    at + Duration::days(7)
}

fn with_words(login_id: &str, role: StaffRole, words: &str) -> NewStaffAccount {
    NewStaffAccount {
        login_id: login_id.into(),
        display_name: format!("{login_id} name"),
        role,
        passphrase: stored(words),
        enrollment_expires_at: week_after(t0()),
        dev_seeded: false,
    }
}

/// The words the test accounts of [`active`] enroll with.
fn words_of(login_id: &str) -> String {
    format!("words of {login_id}")
}

async fn active(s: &SqlStorage, login_id: &str, role: StaffRole) -> StaffAccount {
    s.create_staff_account(with_words(login_id, role, &words_of(login_id)), None, t0())
        .await
        .unwrap()
}

/// A passkey with credential id `[tag; 16]` (storage does not read the key).
fn passkey(tag: u8, nickname: &str) -> NewStaffPasskey {
    NewStaffPasskey {
        credential_id: vec![tag; 16],
        public_key_cose: vec![0xa5, tag, 0x02],
        alg: passkey::COSE_ALG_ES256,
        sign_count: 0,
        backup_eligible: false,
        backup_state: false,
        nickname: nickname.into(),
    }
}

/// An ACTIVE account that enrolled its first passkey (`tag`) at `mins(1)`.
async fn enrolled(
    s: &SqlStorage,
    login_id: &str,
    role: StaffRole,
    tag: u8,
) -> (StaffAccount, StaffPasskey) {
    let account = active(s, login_id, role).await;
    s.enroll_staff_passkey(
        &account.id,
        &stored(&words_of(login_id)).digest,
        passkey(tag, &format!("{login_id} key")),
        MAX,
        mins(1),
    )
    .await
    .unwrap()
}

fn used(passkey: &StaffPasskey, sign_count: u32) -> StaffPasskeyUse {
    StaffPasskeyUse {
        passkey_id: passkey.id.clone(),
        sign_count,
        backup_state: passkey.backup_state,
    }
}

async fn actions(s: &SqlStorage, account_id: &str) -> Vec<(StaffEventAction, Option<String>)> {
    let mut events = s.list_staff_account_events(account_id, 0).await.unwrap();
    events.reverse();
    events.into_iter().map(|e| (e.action, e.actor_id)).collect()
}

async fn details(s: &SqlStorage, account_id: &str) -> Vec<(StaffEventAction, Option<String>)> {
    let mut events = s.list_staff_account_events(account_id, 0).await.unwrap();
    events.reverse();
    events.into_iter().map(|e| (e.action, e.detail)).collect()
}

async fn reload(s: &SqlStorage, account_id: &str) -> StaffAccount {
    s.get_staff_account(account_id).await.unwrap().unwrap()
}

fn status(status: StaffAccountStatus) -> StaffAccountUpdate {
    StaffAccountUpdate {
        status: Some(status),
        ..StaffAccountUpdate::default()
    }
}

fn refused_as(result: Result<StaffAccount, StorageError>, field: &str, code: &str) {
    match result {
        Err(StorageError::Validation { field: f, code: c }) => {
            assert_eq!((f.as_str(), c.as_str()), (field, code));
        }
        other => panic!("expected {field} / {code}, got {other:?}"),
    }
}

async fn accounts_are_created_active_and_found_by_their_words(s: SqlStorage) {
    let admin = active(&s, "lead", StaffRole::Admin).await;
    let words = stored("abacus river stone");
    let created = s
        .create_staff_account(
            with_words("mira.k", StaffRole::Moderator, "abacus river stone"),
            Some(&admin.actor()),
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(
        created.status,
        StaffAccountStatus::Active,
        "the words exist from the creation"
    );
    assert_eq!(created.credential_version, 1);
    assert_eq!(
        created.passphrase_digest.as_deref(),
        Some(words.digest.as_str())
    );
    assert_eq!(created.passphrase_iterations, Some(i64::from(CHEAP)));
    assert_eq!(created.enrollment_expires_at, Some(week_after(t0())));
    assert_eq!(created.passkeys, 0);
    assert!(created.enrollment_pending() && created.has_passphrase() && !created.dev_seeded);
    assert!(created.enrollment_open(t0()) && created.has_credential(t0()));
    assert!(
        !created.enrollment_open(week_after(t0())),
        "the words expire at their time"
    );
    assert!(!created.has_credential(week_after(t0())));
    // A random WebAuthn user handle of its own.
    assert_eq!(created.webauthn_user_handle.len(), 32);
    assert!(
        created
            .webauthn_user_handle
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_ne!(created.webauthn_user_handle, admin.webauthn_user_handle);
    assert_eq!(
        created.webauthn_user_id(),
        created.webauthn_user_handle.as_bytes()
    );
    assert_eq!(created.created_by.as_deref(), Some(admin.id.as_str()));
    assert_eq!(created.last_login_at, None);
    let printed = format!("{created:?} {words:?}");
    assert!(
        !printed.contains(&words.digest),
        "the digest leaked: {printed}"
    );
    assert!(!printed.contains("abacus"), "{printed}");
    assert!(printed.contains("mira.k"));
    assert_eq!(
        actions(&s, &created.id).await,
        vec![(StaffEventAction::Created, Some(admin.id.clone()))]
    );
    // The login id is unique (already normalized by the caller).
    assert!(matches!(
        s.create_staff_account(
            with_words("mira.k", StaffRole::Admin, "other words here"),
            None,
            t0()
        )
        .await,
        Err(StorageError::LoginIdTaken)
    ));
    // So is the digest: the caller generates other words.
    assert!(matches!(
        s.create_staff_account(
            with_words("twin", StaffRole::Moderator, "abacus river stone"),
            None,
            t0()
        )
        .await,
        Err(StorageError::PassphraseTaken)
    ));
    assert_eq!(s.find_staff_account_by_login("twin").await.unwrap(), None);
    // The unique indexes are the last word, whoever writes.
    let forced = sqlx::query("UPDATE staff_accounts SET passphrase_digest = $1 WHERE id = $2")
        .bind(words.digest.as_str())
        .bind(admin.id.as_str())
        .execute(s.pool())
        .await;
    assert!(forced.is_err(), "two accounts with one digest");
    let forced = sqlx::query("UPDATE staff_accounts SET webauthn_user_handle = $1 WHERE id = $2")
        .bind(created.webauthn_user_handle.as_str())
        .bind(admin.id.as_str())
        .execute(s.pool())
        .await;
    assert!(forced.is_err(), "two accounts with one user handle");

    assert_eq!(
        s.find_staff_account_by_passphrase(&words.digest)
            .await
            .unwrap(),
        Some(created.clone()),
        "the enrollment lookup"
    );
    assert_eq!(
        s.find_staff_account_by_passphrase(&stored("abacus river stony").digest)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        s.find_staff_account_by_login("mira.k").await.unwrap(),
        Some(created.clone())
    );
    assert_eq!(reload(&s, &created.id).await, created);
    assert_eq!(s.get_staff_account("nobody").await.unwrap(), None);
    assert_eq!(
        s.list_staff_accounts()
            .await
            .unwrap()
            .iter()
            .map(|a| a.login_id.as_str())
            .collect::<Vec<_>>(),
        vec!["lead", "mira.k"]
    );
    assert!(s.list_staff_passkeys(&created.id).await.unwrap().is_empty());
    // The iteration counts in use (an enrollment tries the others after the
    // configured one).
    assert_eq!(
        s.list_staff_passphrase_iterations().await.unwrap(),
        vec![i64::from(CHEAP)]
    );
    s.create_staff_account(
        NewStaffAccount {
            passphrase: stored_at("older cost words", 500),
            ..with_words("old.cost", StaffRole::Moderator, "unused")
        },
        None,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        s.list_staff_passphrase_iterations().await.unwrap(),
        vec![500, i64::from(CHEAP)]
    );
}

async fn enrollment_uses_the_words_up_once(s: SqlStorage) {
    let staff = active(&s, "newcomer", StaffRole::Moderator).await;
    let digest = stored(&words_of("newcomer")).digest;
    let enroll = |id: &str, digest: &str, tag: u8, at| {
        let s = s.clone();
        let (id, digest) = (id.to_owned(), digest.to_owned());
        async move {
            s.enroll_staff_passkey(&id, &digest, passkey(tag, "Laptop"), MAX, at)
                .await
        }
    };
    // Wrong words, an unknown account: one refusal for all.
    assert!(matches!(
        enroll(&staff.id, &stored("not the words").digest, 1, mins(1)).await,
        Err(StorageError::EnrollmentRefused)
    ));
    assert!(matches!(
        enroll("nobody", &digest, 1, mins(1)).await,
        Err(StorageError::EnrollmentRefused)
    ));
    let (account, first) = enroll(&staff.id, &digest, 1, mins(1)).await.unwrap();
    assert_eq!(first.account_id, staff.id);
    assert_eq!(first.credential_id, vec![1; 16]);
    assert_eq!(first.nickname, "Laptop");
    assert_eq!((first.sign_count, first.created_at), (0, mins(1)));
    assert_eq!(first.last_used_at, None);
    assert_eq!(account.passkeys, 1);
    assert!(!account.enrollment_pending());
    assert_eq!(
        (
            account.passphrase_digest.as_deref(),
            account.enrollment_expires_at
        ),
        (None, None),
        "the words are used up"
    );
    assert_eq!(account.passphrase_iterations, None);
    assert_eq!(account.last_login_at, Some(mins(1)), "it is a sign-in");
    assert_eq!(
        account.credential_version, staff.credential_version,
        "no session ends"
    );
    assert!(
        account.has_credential(mins(100_000)),
        "a passkey never expires"
    );
    assert_eq!(
        account.webauthn_user_handle, staff.webauthn_user_handle,
        "the handle stays"
    );
    assert_eq!(
        details(&s, &staff.id).await,
        vec![
            (StaffEventAction::Created, Some("MODERATOR".into())),
            (StaffEventAction::Enrolled, Some("Laptop".into())),
        ]
    );
    assert_eq!(
        actions(&s, &staff.id).await[1],
        (StaffEventAction::Enrolled, Some(staff.id.clone()))
    );
    // Used up: the same words enroll nothing more, and find nobody.
    assert!(matches!(
        enroll(&staff.id, &digest, 2, mins(2)).await,
        Err(StorageError::EnrollmentRefused)
    ));
    assert_eq!(
        s.find_staff_account_by_passphrase(&digest).await.unwrap(),
        None
    );
    // The sign-in lookup by credential id.
    let (found, owner) = s.find_staff_passkey(&[1; 16]).await.unwrap().unwrap();
    assert_eq!(found, first);
    assert_eq!(owner, account);
    assert_eq!(s.find_staff_passkey(&[9; 16]).await.unwrap(), None);
    assert_eq!(
        s.list_staff_passkeys(&staff.id).await.unwrap(),
        vec![first.clone()]
    );

    // A credential id is stored once across accounts; the refused enrollment
    // keeps the other account's words.
    let other = active(&s, "other", StaffRole::Moderator).await;
    let other_digest = stored(&words_of("other")).digest;
    assert!(matches!(
        enroll(&other.id, &other_digest, 1, mins(3)).await,
        Err(StorageError::PasskeyTaken)
    ));
    assert_eq!(reload(&s, &other.id).await, other);
    // Expired words: right, but too late (the expiry itself is too late).
    assert!(matches!(
        enroll(&other.id, &other_digest, 3, week_after(t0())).await,
        Err(StorageError::EnrollmentExpired)
    ));
    assert_eq!(reload(&s, &other.id).await, other, "nothing changed");
    let (just_in_time, _) = enroll(
        &other.id,
        &other_digest,
        3,
        week_after(t0()) - Duration::milliseconds(1),
    )
    .await
    .unwrap();
    assert_eq!(just_in_time.passkeys, 1);
    // A disabled account enrolls nothing.
    let admin = active(&s, "boss", StaffRole::Admin).await;
    let parked = active(&s, "parked", StaffRole::Moderator).await;
    s.update_staff_account(
        &parked.id,
        status(StaffAccountStatus::Disabled),
        Some(&admin.actor()),
        mins(4),
    )
    .await
    .unwrap();
    assert!(matches!(
        enroll(&parked.id, &stored(&words_of("parked")).digest, 4, mins(5)).await,
        Err(StorageError::EnrollmentRefused)
    ));
    assert_eq!(s.list_staff_passkeys(&parked.id).await.unwrap(), vec![]);
}

/// Two enrollments with the same (leaked) words at once: exactly one stores
/// its passkey, the other is refused, and the words are gone.
async fn parallel_enrollments_with_the_same_words_let_one_win(s: SqlStorage) {
    for round in 0..4u8 {
        let login = format!("racer{round}");
        let staff = active(&s, &login, StaffRole::Moderator).await;
        let digest = stored(&words_of(&login)).digest;
        let attempt = |tag: u8| {
            let (s, id, digest) = (s.clone(), staff.id.clone(), digest.clone());
            tokio::spawn(async move {
                s.enroll_staff_passkey(&id, &digest, passkey(tag, "racer"), MAX, mins(1))
                    .await
            })
        };
        let (a, b) = (attempt(round * 2 + 10), attempt(round * 2 + 11));
        let results = [a.await.unwrap(), b.await.unwrap()];
        let won = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(won, 1, "{results:?}");
        assert!(
            results
                .iter()
                .any(|r| matches!(r, Err(StorageError::EnrollmentRefused))),
            "{results:?}"
        );
        let after = reload(&s, &staff.id).await;
        assert_eq!((after.passkeys, after.passphrase_digest), (1, None));
        assert_eq!(
            actions(&s, &staff.id)
                .await
                .iter()
                .filter(|(a, _)| *a == StaffEventAction::Enrolled)
                .count(),
            1
        );
    }
}

/// A real software passkey: registered, stored, read back and verified,
/// so the credential id and the COSE key survive BLOB / BYTEA unchanged.
async fn stored_passkeys_verify_after_the_round_trip(s: SqlStorage) {
    let rp =
        RelyingParty::from_env(Some("example.org"), Some("https://example.org"), true).unwrap();
    let staff = active(&s, "real.key", StaffRole::Admin).await;
    for (mut device, tag) in [
        (SoftAuthenticator::es256("example.org"), "phone"),
        (
            SoftAuthenticator::ed25519("example.org").synced(),
            "keychain",
        ),
    ] {
        let challenge = [7u8; 32];
        let registration =
            device.register(&challenge, "https://example.org", staff.webauthn_user_id());
        let verified =
            passkey::verify_registration(&rp, &challenge, &registration.response()).unwrap();
        let new = NewStaffPasskey::from_registration(verified.clone(), tag.into());
        assert_eq!(new.credential_id, verified.credential_id);
        let digest = stored(&words_of("real.key")).digest;
        let stored_passkey = if tag == "phone" {
            s.enroll_staff_passkey(&staff.id, &digest, new, MAX, mins(1))
                .await
                .unwrap()
                .1
        } else {
            let account = reload(&s, &staff.id).await;
            let first = s.list_staff_passkeys(&staff.id).await.unwrap().remove(0);
            s.add_staff_passkey(
                &staff.id,
                account.credential_version,
                used(&first, first.sign_count + 1),
                new,
                MAX,
                mins(2),
            )
            .await
            .unwrap()
            .1
        };
        let (read, account) = s
            .find_staff_passkey(device.credential_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read, stored_passkey);
        assert_eq!(read.public_key_cose, device.public_key_cose());
        assert_eq!(read.alg, device.alg());
        assert_eq!(read.backup_eligible, tag == "keychain");
        let challenge = [8u8; 32];
        let assertion = device.assert(&challenge, "https://example.org");
        let checked = passkey::verify_assertion(
            &rp,
            &challenge,
            &read.stored_credential(&account),
            &assertion.response(),
            true,
        )
        .unwrap();
        assert!(
            s.record_staff_login_success(
                &staff.id,
                StaffLoginSuccess {
                    credential_version: account.credential_version,
                    passkey: StaffPasskeyUse {
                        passkey_id: read.id.clone(),
                        sign_count: checked.sign_count,
                        backup_state: checked.backup_state,
                    },
                },
                mins(3),
            )
            .await
            .unwrap()
        );
        let after = s
            .find_staff_passkey(device.credential_id())
            .await
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(after.sign_count, checked.sign_count);
        assert_eq!(after.last_used_at, Some(mins(3)));
    }
    assert_eq!(reload(&s, &staff.id).await.passkeys, 2);
}

/// The sign-in reads the account and the passkey, verifies the assertion,
/// then writes its success: the write holds only if the row is still what
/// the sign-in decided on and the counter did not go back meanwhile.
async fn sign_in_success_writes_the_counter_and_rechecks_the_row(s: SqlStorage) {
    let (staff, key) = enrolled(&s, "signer", StaffRole::Moderator, 1).await;
    let success = |version: i64, use_: StaffPasskeyUse| StaffLoginSuccess {
        credential_version: version,
        passkey: use_,
    };
    let v = staff.credential_version;
    assert!(
        s.record_staff_login_success(&staff.id, success(v, used(&key, 5)), mins(2))
            .await
            .unwrap()
    );
    let passkey_now =
        |s: SqlStorage| async move { s.find_staff_passkey(&[1; 16]).await.unwrap().unwrap().0 };
    let after = passkey_now(s.clone()).await;
    assert_eq!((after.sign_count, after.last_used_at), (5, Some(mins(2))));
    assert_eq!(reload(&s, &staff.id).await.last_login_at, Some(mins(2)));
    // A lower counter that is not 0: refused, and nothing at all is written
    // (the account row of the same transaction neither).
    assert!(
        !s.record_staff_login_success(&staff.id, success(v, used(&key, 4)), mins(3))
            .await
            .unwrap()
    );
    assert_eq!(reload(&s, &staff.id).await.last_login_at, Some(mins(2)));
    assert_eq!(passkey_now(s.clone()).await, after);
    // 0 after a non-zero counter and an equal non-zero counter are both
    // refused (WebAuthn L3 step 22); nothing is written.
    for (count, at) in [(0, mins(4)), (5, mins(5))] {
        assert!(
            !s.record_staff_login_success(&staff.id, success(v, used(&key, count)), at)
                .await
                .unwrap(),
            "{count}"
        );
    }
    assert_eq!(reload(&s, &staff.id).await.last_login_at, Some(mins(2)));
    assert_eq!(passkey_now(s.clone()).await, after);
    // Synced passkeys stay at 0: 0 after 0 is accepted and keeps sign_count at 0.
    let (synced_staff, synced_key) = enrolled(&s, "synced.signer", StaffRole::Moderator, 99).await;
    assert!(
        s.record_staff_login_success(
            &synced_staff.id,
            success(synced_staff.credential_version, used(&synced_key, 0)),
            mins(4)
        )
        .await
        .unwrap()
    );
    let synced_after = s.find_staff_passkey(&[99; 16]).await.unwrap().unwrap().0;
    assert_eq!(
        (synced_after.sign_count, synced_after.last_used_at),
        (0, Some(mins(4)))
    );
    // The backup state is written back.
    let backed_up = StaffPasskeyUse {
        backup_state: true,
        ..used(&key, 6)
    };
    assert!(
        s.record_staff_login_success(&staff.id, success(v, backed_up), mins(6))
            .await
            .unwrap()
    );
    assert!(passkey_now(s.clone()).await.backup_state);
    // Another account's passkey, an unknown passkey, an old version.
    let (other, other_key) = enrolled(&s, "other.signer", StaffRole::Moderator, 2).await;
    for refused in [
        success(v, used(&other_key, 9)),
        success(
            v,
            StaffPasskeyUse {
                passkey_id: "gone".into(),
                sign_count: 9,
                backup_state: false,
            },
        ),
        success(v + 1, used(&key, 9)),
    ] {
        assert!(
            !s.record_staff_login_success(&staff.id, refused.clone(), mins(7))
                .await
                .unwrap(),
            "{refused:?}"
        );
    }
    assert_eq!(reload(&s, &staff.id).await.last_login_at, Some(mins(6)));
    assert_eq!(
        s.find_staff_passkey(&[2; 16])
            .await
            .unwrap()
            .unwrap()
            .0
            .sign_count,
        0,
        "the other account's passkey is untouched"
    );
    // A disabled account gets no success.
    let admin = active(&s, "signer.admin", StaffRole::Admin).await;
    let disabled = s
        .update_staff_account(
            &other.id,
            status(StaffAccountStatus::Disabled),
            Some(&admin.actor()),
            mins(8),
        )
        .await
        .unwrap();
    assert!(
        !s.record_staff_login_success(
            &other.id,
            success(disabled.credential_version, used(&other_key, 10)),
            mins(9)
        )
        .await
        .unwrap()
    );
}

async fn holders_add_rename_and_remove_their_passkeys(s: SqlStorage) {
    let (staff, first) = enrolled(&s, "holder", StaffRole::Moderator, 1).await;
    let (_, stranger_key) = enrolled(&s, "stranger", StaffRole::Moderator, 2).await;
    let v = staff.credential_version;
    let add = |version: i64, step_up: StaffPasskeyUse, tag: u8, max: u32, at| {
        let (s, id) = (s.clone(), staff.id.clone());
        async move {
            s.add_staff_passkey(&id, version, step_up, passkey(tag, "Backup key"), max, at)
                .await
        }
    };
    // An old version, someone else's passkey as the fresh check, or a check
    // whose counter went back: nothing is added.
    assert!(matches!(
        add(v - 1, used(&first, 1), 3, MAX, mins(2)).await,
        Err(StorageError::Conflict(_))
    ));
    assert!(matches!(
        add(v, used(&stranger_key, 1), 3, MAX, mins(2)).await,
        Err(StorageError::PasskeyRefused)
    ));
    s.record_staff_login_success(
        &staff.id,
        StaffLoginSuccess {
            credential_version: v,
            passkey: used(&first, 7),
        },
        mins(2),
    )
    .await
    .unwrap();
    assert!(matches!(
        add(v, used(&first, 6), 3, MAX, mins(3)).await,
        Err(StorageError::PasskeyRefused)
    ));
    assert!(matches!(
        add(v, used(&first, 7), 3, MAX, mins(3)).await,
        Err(StorageError::PasskeyRefused)
    ));
    assert!(matches!(
        add(v, used(&first, 0), 3, MAX, mins(3)).await,
        Err(StorageError::PasskeyRefused)
    ));
    // At the cap nothing is added, and the fresh check is not written either.
    assert!(matches!(
        add(v, used(&first, 8), 3, 1, mins(3)).await,
        Err(StorageError::PasskeyLimitReached)
    ));
    // A credential id already stored.
    assert!(matches!(
        add(v, used(&first, 8), 2, MAX, mins(3)).await,
        Err(StorageError::PasskeyTaken)
    ));
    let unchanged = s.list_staff_passkeys(&staff.id).await.unwrap();
    assert_eq!(unchanged.len(), 1);
    assert_eq!(
        (unchanged[0].sign_count, unchanged[0].last_used_at),
        (7, Some(mins(2))),
        "refused additions wrote nothing"
    );
    let (account, second) = add(v, used(&first, 8), 3, MAX, mins(4)).await.unwrap();
    assert_eq!(account.passkeys, 2);
    assert_eq!(account.credential_version, v, "adding ends no session");
    assert_eq!(second.nickname, "Backup key");
    let listed = s.list_staff_passkeys(&staff.id).await.unwrap();
    assert_eq!(
        listed.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        [first.id.as_str(), second.id.as_str()],
        "oldest first"
    );
    assert_eq!(
        (listed[0].sign_count, listed[0].last_used_at),
        (8, Some(mins(4))),
        "the fresh check counts as a use"
    );

    // Renaming: `<old>-><new>`; the same name writes nothing; only the
    // account's own passkeys.
    let renamed = s
        .rename_staff_passkey(
            &staff.id,
            &second.id,
            "Office key",
            Some(&staff.actor()),
            mins(5),
        )
        .await
        .unwrap();
    assert_eq!(renamed.nickname, "Office key");
    assert_eq!(
        s.rename_staff_passkey(
            &staff.id,
            &second.id,
            "Office key",
            Some(&staff.actor()),
            mins(5)
        )
        .await
        .unwrap(),
        renamed
    );
    assert!(matches!(
        s.rename_staff_passkey(
            &staff.id,
            &stranger_key.id,
            "Mine now",
            Some(&staff.actor()),
            mins(5)
        )
        .await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        s.rename_staff_passkey("nobody", &second.id, "x", None, mins(5))
            .await,
        Err(StorageError::NotFound)
    ));

    // Removing one of two ends every session; the last one stays.
    let after_removal = s
        .remove_staff_passkey(&staff.id, &first.id, Some(v), Some(&staff.actor()), mins(6))
        .await
        .unwrap();
    assert_eq!(after_removal.passkeys, 1);
    assert_eq!(after_removal.credential_version, v + 1);
    assert_eq!(s.find_staff_passkey(&[1; 16]).await.unwrap(), None);
    assert!(matches!(
        s.remove_staff_passkey(
            &staff.id,
            &second.id,
            Some(after_removal.credential_version),
            Some(&staff.actor()),
            mins(7)
        )
        .await,
        Err(StorageError::LastPasskey)
    ));
    assert!(matches!(
        s.remove_staff_passkey(
            &staff.id,
            &stranger_key.id,
            Some(after_removal.credential_version),
            Some(&staff.actor()),
            mins(7)
        )
        .await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        s.remove_staff_passkey(
            &staff.id,
            &first.id,
            Some(after_removal.credential_version),
            Some(&staff.actor()),
            mins(7)
        )
        .await,
        Err(StorageError::NotFound),
    ));
    assert_eq!(reload(&s, &staff.id).await, after_removal);
    assert_eq!(
        details(&s, &staff.id).await,
        vec![
            (StaffEventAction::Created, Some("MODERATOR".into())),
            (StaffEventAction::Enrolled, Some("holder key".into())),
            (StaffEventAction::PasskeyAdded, Some("Backup key".into())),
            (
                StaffEventAction::PasskeyRenamed,
                Some("Backup key->Office key".into())
            ),
            (StaffEventAction::PasskeyRemoved, Some("holder key".into())),
        ]
    );
    assert!(
        actions(&s, &staff.id)
            .await
            .iter()
            .skip(1)
            .all(|(_, actor)| actor.as_deref() == Some(staff.id.as_str())),
        "the holder acted"
    );
    // A disabled holder adds and removes nothing.
    let admin = active(&s, "holder.admin", StaffRole::Admin).await;
    let disabled = s
        .update_staff_account(
            &staff.id,
            status(StaffAccountStatus::Disabled),
            Some(&admin.actor()),
            mins(8),
        )
        .await
        .unwrap();
    let survivor = s.list_staff_passkeys(&staff.id).await.unwrap().remove(0);
    assert!(matches!(
        s.add_staff_passkey(
            &staff.id,
            disabled.credential_version,
            used(&survivor, 20),
            passkey(4, "late"),
            MAX,
            mins(9)
        )
        .await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        s.remove_staff_passkey(
            &staff.id,
            &survivor.id,
            Some(disabled.credential_version),
            Some(&staff.actor()),
            mins(9)
        )
        .await,
        Err(StorageError::NotFound)
    ));
}

async fn admins_remove_passkeys_of_others(s: SqlStorage) {
    let admin = active(&s, "keeper", StaffRole::Admin).await;
    let (staff, only) = enrolled(&s, "lost.phone", StaffRole::Moderator, 1).await;
    // An admin may take even the last one (a lost device); the account then
    // holds nothing to sign in with until it is reset.
    let emptied = s
        .remove_staff_passkey(&staff.id, &only.id, None, Some(&admin.actor()), mins(2))
        .await
        .unwrap();
    assert_eq!(emptied.passkeys, 0);
    assert_eq!(emptied.credential_version, staff.credential_version + 1);
    assert!(emptied.is_active() && !emptied.has_credential(mins(2)));
    assert_eq!(
        actions(&s, &staff.id).await.last().unwrap(),
        &(StaffEventAction::PasskeyRemoved, Some(admin.id.clone()))
    );
    // The server console too.
    let (other, other_key) = enrolled(&s, "console.case", StaffRole::Moderator, 2).await;
    let by_console = s
        .remove_staff_passkey(&other.id, &other_key.id, None, None, mins(3))
        .await
        .unwrap();
    assert_eq!(by_console.passkeys, 0);
    assert_eq!(
        actions(&s, &other.id).await.last().unwrap(),
        &(StaffEventAction::PasskeyRemoved, None)
    );
    // A reset deletes every passkey and issues new words; the user handle
    // stays, so the next passkey replaces the stale one on the device.
    let (holder, _) = enrolled(&s, "reset.me", StaffRole::Moderator, 3).await;
    let second = s
        .add_staff_passkey(
            &holder.id,
            holder.credential_version,
            used(&s.list_staff_passkeys(&holder.id).await.unwrap()[0], 1),
            passkey(4, "spare"),
            MAX,
            mins(4),
        )
        .await
        .unwrap()
        .0;
    assert_eq!(second.passkeys, 2);
    let fresh = stored("fresh enrollment words");
    let reset = s
        .reset_staff_account(
            &holder.id,
            fresh.clone(),
            week_after(mins(5)),
            Some(&admin.actor()),
            mins(5),
        )
        .await
        .unwrap();
    assert_eq!(reset.passkeys, 0);
    assert!(reset.enrollment_pending());
    assert_eq!(
        reset.passphrase_digest.as_deref(),
        Some(fresh.digest.as_str())
    );
    assert_eq!(reset.enrollment_expires_at, Some(week_after(mins(5))));
    assert_eq!(reset.credential_version, second.credential_version + 1);
    assert_eq!(reset.webauthn_user_handle, holder.webauthn_user_handle);
    for tag in [3u8, 4] {
        assert_eq!(s.find_staff_passkey(&[tag; 16]).await.unwrap(), None);
    }
    // The new words enroll again.
    let (again, _) = s
        .enroll_staff_passkey(
            &holder.id,
            &fresh.digest,
            passkey(5, "new phone"),
            MAX,
            mins(6),
        )
        .await
        .unwrap();
    assert_eq!(again.passkeys, 1);
}

async fn remove_staff_passkey_refuses_stale_expected_version(s: SqlStorage) {
    let admin = active(&s, "version.admin", StaffRole::Admin).await;
    let (staff, first) = enrolled(&s, "version.holder", StaffRole::Moderator, 1).await;
    let (staff, second) = s
        .add_staff_passkey(
            &staff.id,
            staff.credential_version,
            used(&first, 1),
            passkey(2, "backup"),
            MAX,
            mins(2),
        )
        .await
        .unwrap();
    let (staff, third) = s
        .add_staff_passkey(
            &staff.id,
            staff.credential_version,
            used(&first, 2),
            passkey(3, "spare"),
            MAX,
            mins(3),
        )
        .await
        .unwrap();
    let stale_version = staff.credential_version;

    // An admin removes the third passkey, bumping credential_version.
    let bumped = s
        .remove_staff_passkey(&staff.id, &third.id, None, Some(&admin.actor()), mins(4))
        .await
        .unwrap();
    assert_eq!(bumped.credential_version, stale_version + 1);
    let events_before = actions(&s, &staff.id).await.len();

    // A holder request carrying the pre-bump version is refused with Conflict
    // without deleting the passkey or bumping credential_version again.
    assert!(matches!(
        s.remove_staff_passkey(
            &staff.id,
            &second.id,
            Some(stale_version),
            Some(&staff.actor()),
            mins(5),
        )
        .await,
        Err(StorageError::Conflict(_))
    ));
    let keys_after = s.list_staff_passkeys(&staff.id).await.unwrap();
    assert_eq!(keys_after.len(), 2);
    assert!(keys_after.iter().any(|k| k.id == second.id));
    assert_eq!(
        reload(&s, &staff.id).await.credential_version,
        stale_version + 1
    );
    assert_eq!(actions(&s, &staff.id).await.len(), events_before);

    // Matching the current version succeeds.
    let ok = s
        .remove_staff_passkey(
            &staff.id,
            &second.id,
            Some(bumped.credential_version),
            Some(&staff.actor()),
            mins(6),
        )
        .await
        .unwrap();
    assert_eq!(ok.passkeys, 1);
    assert_eq!(ok.credential_version, stale_version + 2);
}

async fn console_guards_keep_an_admin_and_refuse_self_changes(s: SqlStorage) {
    let (a, _) = enrolled(&s, "admin.a", StaffRole::Admin, 1).await;
    let (b, _) = enrolled(&s, "admin.b", StaffRole::Admin, 2).await;
    let m = active(&s, "mod.m", StaffRole::Moderator).await;

    // Nobody changes their own role or status, or resets themselves.
    for update in [
        StaffAccountUpdate {
            role: Some(StaffRole::Moderator),
            ..StaffAccountUpdate::default()
        },
        status(StaffAccountStatus::Disabled),
    ] {
        assert!(matches!(
            s.update_staff_account(&a.id, update, Some(&a.actor()), mins(2))
                .await,
            Err(StorageError::SelfChangeRefused)
        ));
    }
    assert!(matches!(
        s.reset_staff_account(
            &a.id,
            stored("self reset words"),
            week_after(mins(2)),
            Some(&a.actor()),
            mins(2)
        )
        .await,
        Err(StorageError::SelfChangeRefused)
    ));
    // Renaming oneself is fine and ends no session; the same role and
    // status are no change.
    let renamed = s
        .update_staff_account(
            &a.id,
            StaffAccountUpdate {
                display_name: Some("Admin A".into()),
                role: Some(StaffRole::Admin),
                status: Some(StaffAccountStatus::Active),
            },
            Some(&a.actor()),
            mins(3),
        )
        .await
        .unwrap();
    assert_eq!(renamed.display_name, "Admin A");
    assert_eq!(renamed.credential_version, a.credential_version);

    // A disables B: B's sessions end (version bump).
    let disabled = s
        .update_staff_account(
            &b.id,
            status(StaffAccountStatus::Disabled),
            Some(&a.actor()),
            mins(4),
        )
        .await
        .unwrap();
    assert_eq!(disabled.status, StaffAccountStatus::Disabled);
    assert_eq!(disabled.credential_version, b.credential_version + 1);
    assert_eq!(disabled.passkeys, 1, "a disable keeps the passkeys");
    // A is now the last ACTIVE ADMIN: the console can neither disable nor
    // demote it, and no account can reset it (the console can: see
    // `the_console_resets_the_last_admin`).
    for update in [
        status(StaffAccountStatus::Disabled),
        StaffAccountUpdate {
            role: Some(StaffRole::Moderator),
            ..StaffAccountUpdate::default()
        },
    ] {
        assert!(matches!(
            s.update_staff_account(&a.id, update, None, mins(5)).await,
            Err(StorageError::LastAdmin)
        ));
    }
    assert!(matches!(
        s.reset_staff_account(
            &a.id,
            stored("guarded words"),
            week_after(mins(5)),
            Some(&b.actor()),
            mins(5)
        )
        .await,
        Err(StorageError::LastAdmin)
    ));
    assert_eq!(
        reload(&s, &a.id).await.passkeys,
        1,
        "the refused reset kept the passkey"
    );
    // Enabling B again (its passkey signs it in, its words are long used up)
    // makes it ACTIVE.
    let enabled = s
        .update_staff_account(
            &b.id,
            status(StaffAccountStatus::Active),
            Some(&a.actor()),
            mins(6),
        )
        .await
        .unwrap();
    assert_eq!(enabled.status, StaffAccountStatus::Active);
    assert_eq!(enabled.credential_version, b.credential_version + 2);
    // Now B may demote A.
    let demoted = s
        .update_staff_account(
            &a.id,
            StaffAccountUpdate {
                role: Some(StaffRole::Moderator),
                ..StaffAccountUpdate::default()
            },
            Some(&b.actor()),
            mins(7),
        )
        .await
        .unwrap();
    assert_eq!(demoted.role, StaffRole::Moderator);
    assert_eq!(demoted.credential_version, renamed.credential_version + 1);

    // A reset never takes words another account holds.
    assert!(matches!(
        s.reset_staff_account(
            &a.id,
            stored(&words_of("mod.m")),
            week_after(mins(8)),
            Some(&b.actor()),
            mins(8)
        )
        .await,
        Err(StorageError::PassphraseTaken)
    ));
    let fresh = stored("fresh reset words");
    let reset = s
        .reset_staff_account(
            &a.id,
            fresh.clone(),
            week_after(mins(8)),
            Some(&b.actor()),
            mins(8),
        )
        .await
        .unwrap();
    assert_eq!(
        reset.status,
        StaffAccountStatus::Active,
        "the status is kept"
    );
    assert_eq!(
        reset.passphrase_digest.as_deref(),
        Some(fresh.digest.as_str())
    );
    assert_eq!(reset.passkeys, 0);
    assert_eq!(reset.credential_version, demoted.credential_version + 1);
    // A reset of a DISABLED account leaves it DISABLED until it is enabled.
    let off = s
        .update_staff_account(
            &m.id,
            status(StaffAccountStatus::Disabled),
            Some(&b.actor()),
            mins(9),
        )
        .await
        .unwrap();
    let reset_off = s
        .reset_staff_account(
            &m.id,
            stored("words while disabled"),
            week_after(mins(10)),
            Some(&b.actor()),
            mins(10),
        )
        .await
        .unwrap();
    assert_eq!(reset_off.status, StaffAccountStatus::Disabled);
    assert_eq!(reset_off.credential_version, off.credential_version + 1);
    assert_eq!(
        details(&s, &a.id).await,
        vec![
            (StaffEventAction::Created, Some("ADMIN".into())),
            (StaffEventAction::Enrolled, Some("admin.a key".into())),
            // The trail keeps the old name next to the new one.
            (
                StaffEventAction::Renamed,
                Some("admin.a name->Admin A".into())
            ),
            (
                StaffEventAction::RoleChanged,
                Some("ADMIN->MODERATOR".into())
            ),
            (StaffEventAction::Reset, None),
        ]
    );
    assert!(matches!(
        s.update_staff_account("nobody", StaffAccountUpdate::default(), None, mins(11))
            .await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        s.reset_staff_account(
            "nobody",
            stored("nobody's words"),
            week_after(mins(11)),
            None,
            mins(11)
        )
        .await,
        Err(StorageError::NotFound)
    ));
}

/// `hz-server staff reset` is the recovery path of a console whose only
/// admin lost every passkey: the server console (no actor) may reset the
/// last ACTIVE ADMIN, and holds the new enrollment words.
async fn the_console_resets_the_last_admin(s: SqlStorage) {
    let (only, _) = enrolled(&s, "only.admin", StaffRole::Admin, 1).await;
    let recovered = stored("recovered admin words");
    let reset = s
        .reset_staff_account(
            &only.id,
            recovered.clone(),
            week_after(mins(2)),
            None,
            mins(2),
        )
        .await
        .expect("the console may reset the last ACTIVE ADMIN");
    assert!(reset.is_active() && reset.role == StaffRole::Admin);
    assert_eq!(reset.credential_version, only.credential_version + 1);
    assert_eq!(reset.passkeys, 0, "the lost passkeys are gone");
    assert_eq!(
        s.find_staff_account_by_passphrase(&recovered.digest)
            .await
            .unwrap()
            .map(|a| a.id),
        Some(only.id.clone()),
        "the console's words enroll the admin's next passkey"
    );
    assert_eq!(
        actions(&s, &only.id).await,
        vec![
            (StaffEventAction::Created, None),
            (StaffEventAction::Enrolled, Some(only.id.clone())),
            (StaffEventAction::Reset, None),
        ]
    );
    // The console still cannot disable or demote the last ACTIVE ADMIN.
    for update in [
        status(StaffAccountStatus::Disabled),
        StaffAccountUpdate {
            role: Some(StaffRole::Moderator),
            ..StaffAccountUpdate::default()
        },
    ] {
        assert!(matches!(
            s.update_staff_account(&only.id, update, None, mins(3))
                .await,
            Err(StorageError::LastAdmin)
        ));
    }
}

/// Enabling needs something to sign in with: a passkey (the words of an
/// enrolled account are long used up) or enrollment words that still work.
async fn only_an_account_that_can_sign_in_is_enabled(s: SqlStorage) {
    let admin = active(&s, "enabler", StaffRole::Admin).await;
    let disable = |id: String, at| {
        let (s, actor) = (s.clone(), admin.actor());
        async move {
            s.update_staff_account(&id, status(StaffAccountStatus::Disabled), Some(&actor), at)
                .await
                .unwrap()
        }
    };
    let enable = |id: String, at| {
        let (s, actor) = (s.clone(), admin.actor());
        async move {
            s.update_staff_account(&id, status(StaffAccountStatus::Active), Some(&actor), at)
                .await
        }
    };
    // Enrolled: no words left, one passkey.
    let (enrolled_one, _) = enrolled(&s, "enrolled.one", StaffRole::Moderator, 1).await;
    disable(enrolled_one.id.clone(), mins(2)).await;
    assert!(
        enable(enrolled_one.id.clone(), mins(3))
            .await
            .unwrap()
            .is_active()
    );
    // Waiting for its first passkey, words still valid.
    let waiting = active(&s, "waiting", StaffRole::Moderator).await;
    disable(waiting.id.clone(), mins(2)).await;
    assert!(
        enable(waiting.id.clone(), mins(3))
            .await
            .unwrap()
            .is_active()
    );
    // Words expired, no passkey: reset first.
    disable(waiting.id.clone(), mins(4)).await;
    refused_as(
        enable(waiting.id.clone(), week_after(t0())).await,
        "status",
        "needs_reset",
    );
    s.reset_staff_account(
        &waiting.id,
        stored("words after expiry"),
        week_after(week_after(t0())),
        Some(&admin.actor()),
        week_after(t0()),
    )
    .await
    .unwrap();
    assert!(
        enable(waiting.id.clone(), week_after(t0()))
            .await
            .unwrap()
            .is_active()
    );
    // Its passkey removed by an admin: reset first.
    let (emptied, key) = enrolled(&s, "emptied", StaffRole::Moderator, 2).await;
    s.remove_staff_passkey(&emptied.id, &key.id, None, Some(&admin.actor()), mins(5))
        .await
        .unwrap();
    disable(emptied.id.clone(), mins(6)).await;
    refused_as(
        enable(emptied.id.clone(), mins(7)).await,
        "status",
        "needs_reset",
    );
}

fn dev(login_id: &str, role: StaffRole, words: &str) -> NewStaffAccount {
    NewStaffAccount {
        dev_seeded: true,
        ..with_words(login_id, role, words)
    }
}

async fn development_accounts_are_disabled_for_production(s: SqlStorage) {
    let dev_admin = s
        .create_staff_account(
            dev("admin", StaffRole::Admin, "local dev admin"),
            None,
            t0(),
        )
        .await
        .unwrap();
    assert!(dev_admin.dev_seeded && dev_admin.is_active());
    // It enrolled a passkey with its public words during development.
    s.enroll_staff_passkey(
        &dev_admin.id,
        &stored("local dev admin").digest,
        passkey(1, "dev laptop"),
        MAX,
        mins(1),
    )
    .await
    .unwrap();
    // A development moderator an admin disabled during development: it still
    // holds its public words and its passkey.
    let parked = s
        .create_staff_account(
            dev("moderator", StaffRole::Moderator, "local dev moderator"),
            None,
            t0(),
        )
        .await
        .unwrap();
    s.enroll_staff_passkey(
        &parked.id,
        &stored("local dev moderator").digest,
        passkey(2, "dev phone"),
        MAX,
        mins(1),
    )
    .await
    .unwrap();
    let real = active(&s, "real.admin", StaffRole::Admin).await;
    let parked = s
        .update_staff_account(
            &parked.id,
            status(StaffAccountStatus::Disabled),
            Some(&real.actor()),
            mins(1),
        )
        .await
        .unwrap();
    assert!(parked.has_passphrase() && parked.dev_seeded && parked.passkeys == 1);

    let disabled = s.disable_dev_staff_accounts(mins(2)).await.unwrap();
    assert_eq!(
        disabled.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec![dev_admin.id.as_str()],
        "only the ACTIVE one is newly disabled"
    );
    assert_eq!(disabled[0].status, StaffAccountStatus::Disabled);
    assert_eq!(
        disabled[0].credential_version,
        dev_admin.credential_version + 1,
        "its tokens die"
    );
    assert!(
        disabled[0].passphrase_digest.is_none()
            && disabled[0].passphrase_iterations.is_none()
            && disabled[0].enrollment_expires_at.is_none(),
        "the public words are erased with the disable"
    );
    assert_eq!(
        disabled[0].passkeys, 0,
        "and every passkey enrolled with them"
    );
    assert!(disabled[0].dev_seeded);
    assert!(reload(&s, &real.id).await.is_active());
    assert_eq!(
        actions(&s, &dev_admin.id).await,
        vec![
            (StaffEventAction::Created, None),
            (StaffEventAction::Enrolled, Some(dev_admin.id.clone())),
            (StaffEventAction::DevAccountDisabled, None),
        ]
    );
    // The one disabled earlier lost its public words and passkey too (no
    // new event).
    let scrubbed = reload(&s, &parked.id).await;
    assert_eq!(scrubbed.status, StaffAccountStatus::Disabled);
    assert!(!scrubbed.has_passphrase() && scrubbed.passkeys == 0);
    assert_eq!(scrubbed.credential_version, parked.credential_version + 1);
    assert_eq!(
        actions(&s, &parked.id).await.last().unwrap(),
        &(StaffEventAction::Disabled, Some(real.id.clone()))
    );
    for tag in [1u8, 2] {
        assert_eq!(s.find_staff_passkey(&[tag; 16]).await.unwrap(), None);
    }
    for words in ["local dev admin", "local dev moderator"] {
        assert_eq!(
            s.find_staff_account_by_passphrase(&stored(words).digest)
                .await
                .unwrap(),
            None,
            "{words}"
        );
    }
    assert!(
        s.disable_dev_staff_accounts(mins(3))
            .await
            .unwrap()
            .is_empty()
    );
    // Enabling a development account that production emptied is refused: it
    // has nothing to sign in with. A reset issues words (and keeps it
    // DISABLED); then it can be enabled as an ordinary account.
    for id in [&dev_admin.id, &parked.id] {
        refused_as(
            s.update_staff_account(
                id,
                status(StaffAccountStatus::Active),
                Some(&real.actor()),
                mins(4),
            )
            .await,
            "status",
            "needs_reset",
        );
        refused_as(
            s.update_staff_account(id, status(StaffAccountStatus::Active), None, mins(4))
                .await,
            "status",
            "needs_reset",
        );
    }
    let reset = s
        .reset_staff_account(
            &dev_admin.id,
            stored("real words now"),
            week_after(mins(5)),
            Some(&real.actor()),
            mins(5),
        )
        .await
        .unwrap();
    assert_eq!(reset.status, StaffAccountStatus::Disabled);
    assert!(reset.has_passphrase() && !reset.dev_seeded);
    let enabled = s
        .update_staff_account(
            &dev_admin.id,
            status(StaffAccountStatus::Active),
            Some(&real.actor()),
            mins(6),
        )
        .await
        .unwrap();
    assert!(enabled.is_active());
    assert!(
        s.disable_dev_staff_accounts(mins(7))
            .await
            .unwrap()
            .is_empty(),
        "a reset account is left alone"
    );
    assert!(reload(&s, &dev_admin.id).await.is_active());
}

/// A development account's public words enroll again and again (every
/// development run makes a fresh passkey with them); the account stays a
/// development account until a reset, so a production start erases all of
/// it. Never a session from the words alone: enrolling is the only use.
async fn development_words_are_never_used_up(s: SqlStorage) {
    let admin = s
        .create_staff_account(
            dev("admin", StaffRole::Admin, "local dev admin"),
            None,
            t0(),
        )
        .await
        .unwrap();
    let digest = stored("local dev admin").digest;
    for (tag, at) in [(1u8, mins(1)), (2, mins(2)), (3, mins(3))] {
        let (account, _) = s
            .enroll_staff_passkey(&admin.id, &digest, passkey(tag, "dev run"), MAX, at)
            .await
            .unwrap();
        assert_eq!(account.passphrase_digest.as_deref(), Some(digest.as_str()));
        assert!(account.dev_seeded);
        assert_eq!(account.passkeys, i64::from(tag));
    }
    // The cap holds for them too.
    assert!(matches!(
        s.enroll_staff_passkey(&admin.id, &digest, passkey(4, "dev run"), 3, mins(4))
            .await,
        Err(StorageError::PasskeyLimitReached)
    ));
    // A passkey a development account adds is a development passkey too.
    let account = reload(&s, &admin.id).await;
    let first = s.list_staff_passkeys(&admin.id).await.unwrap().remove(0);
    s.add_staff_passkey(
        &admin.id,
        account.credential_version,
        used(&first, 1),
        passkey(5, "added in dev"),
        MAX,
        mins(5),
    )
    .await
    .unwrap();
    assert_eq!(reload(&s, &admin.id).await.passkeys, 4);
    s.disable_dev_staff_accounts(mins(6)).await.unwrap();
    assert!(s.list_staff_passkeys(&admin.id).await.unwrap().is_empty());
    assert_eq!(
        s.find_staff_account_by_passphrase(&digest).await.unwrap(),
        None
    );

    // Reset by the console: an ordinary account from then on, whose words
    // are used up like anyone's.
    let moderator = s
        .create_staff_account(
            dev("moderator", StaffRole::Moderator, "local dev moderator"),
            None,
            t0(),
        )
        .await
        .unwrap();
    let real = stored("a real moderator's words");
    let reset = s
        .reset_staff_account(
            &moderator.id,
            real.clone(),
            week_after(mins(7)),
            None,
            mins(7),
        )
        .await
        .unwrap();
    assert!(reset.is_active() && !reset.dev_seeded);
    let (enrolled_real, _) = s
        .enroll_staff_passkey(
            &moderator.id,
            &real.digest,
            passkey(6, "real"),
            MAX,
            mins(8),
        )
        .await
        .unwrap();
    assert_eq!(enrolled_real.passphrase_digest, None);
    assert!(
        s.disable_dev_staff_accounts(mins(9))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(reload(&s, &moderator.id).await.passkeys, 1);
}

/// A development process without `HZ_SESSION_SECRET` has another staff key
/// at every start, so it stores the public words of its development
/// accounts again and re-arms their expiry. Nothing else is ever touched
/// this way.
async fn development_words_are_refreshed_only_on_development_accounts(s: SqlStorage) {
    let dev_admin = s
        .create_staff_account(
            dev("admin", StaffRole::Admin, "local dev admin"),
            None,
            t0(),
        )
        .await
        .unwrap();
    let real = active(&s, "real.staff", StaffRole::Moderator).await;
    // Another staff key: another digest of the same words.
    let rekeyed = StaffPassphrase {
        digest: passphrase_digest(
            &[47; 32],
            "local dev admin",
            NonZeroU32::new(CHEAP).unwrap(),
        ),
        iterations: CHEAP,
    };
    assert!(
        s.refresh_dev_staff_passphrase(
            &dev_admin.id,
            rekeyed.clone(),
            week_after(mins(1)),
            mins(1)
        )
        .await
        .unwrap()
    );
    let refreshed = reload(&s, &dev_admin.id).await;
    assert_eq!(
        refreshed.passphrase_digest.as_deref(),
        Some(rekeyed.digest.as_str())
    );
    assert_eq!(refreshed.enrollment_expires_at, Some(week_after(mins(1))));
    assert_eq!(
        refreshed.credential_version, dev_admin.credential_version,
        "no session ends"
    );
    assert!(refreshed.dev_seeded && refreshed.is_active());
    assert_eq!(
        actions(&s, &dev_admin.id).await,
        vec![(StaffEventAction::Created, None)],
        "no event"
    );
    // The same digest again re-arms the expiry (a development server that
    // ran for more than a week).
    assert!(
        s.refresh_dev_staff_passphrase(
            &dev_admin.id,
            rekeyed.clone(),
            week_after(mins(2)),
            mins(2)
        )
        .await
        .unwrap()
    );
    let rearmed = reload(&s, &dev_admin.id).await;
    assert_eq!(rearmed.enrollment_expires_at, Some(week_after(mins(2))));
    // Never an ordinary account, never onto another account's digest, never
    // an unknown id.
    assert!(
        !s.refresh_dev_staff_passphrase(
            &real.id,
            stored("taken over words"),
            week_after(mins(3)),
            mins(3)
        )
        .await
        .unwrap()
    );
    assert_eq!(reload(&s, &real.id).await, real);
    assert!(
        !s.refresh_dev_staff_passphrase(
            &dev_admin.id,
            stored(&words_of("real.staff")),
            week_after(mins(3)),
            mins(3)
        )
        .await
        .unwrap()
    );
    assert!(
        !s.refresh_dev_staff_passphrase(
            "nobody",
            stored("nobody's words"),
            week_after(mins(3)),
            mins(3)
        )
        .await
        .unwrap()
    );
    assert_eq!(reload(&s, &dev_admin.id).await, rearmed);
}

/// Migration 0006 keeps every audit row of a v5 database: the old rows have
/// no actor id, new staff actions name their account.
async fn upgrade_to_v6_keeps_moderation_events(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 5);
    sqlx::query(
        "INSERT INTO moderation_events (id, target_type, target_id, actor_role, action, reason, previous_status, \
         new_status, created_at) VALUES ('old-event', 'USER', 'user-1', 'ADMIN', 'SUSPENDED', 'v5 row', 'ACTIVE', \
         'SUSPENDED', $1)",
    )
    .bind(t0().timestamp_millis())
    .execute(s.pool())
    .await
    .unwrap();
    assert_eq!(s.run_migrations().await.unwrap(), 17);
    let events = s
        .list_moderation_events(ModerationLogQuery {
            target_type: Some(ModerationTargetType::User),
            target_id: Some("user-1".into()),
            limit: 0,
        })
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, "old-event");
    assert_eq!(events[0].actor_role, ActorRole::Admin);
    assert_eq!(
        (
            events[0].actor_id.as_deref(),
            events[0].actor_name.as_deref()
        ),
        (None, None)
    );

    let lead = active(&s, "lead", StaffRole::Admin).await;
    let member = user(&s).await;
    s.suspend_user(&member.id, None, &lead.actor(), mins(1))
        .await
        .unwrap();
    let latest = last_event(&s, ModerationTargetType::User, &member.id).await;
    assert_eq!(latest.actor_id.as_deref(), Some(lead.id.as_str()));
    assert_eq!(
        latest.actor_name.as_deref(),
        Some("lead name"),
        "joined at read time"
    );
    assert!(s.verify_data_contract().await.unwrap().ok);
}

mod upgrade_to_v6_keeps_moderation_events {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(5).await;
        super::upgrade_to_v6_keeps_moderation_events(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(5).await {
            Some(storage) => {
                super::upgrade_to_v6_keeps_moderation_events(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v6_keeps_moderation_events::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

/// Migration 0014 on a v13 database: the authenticator and lockout columns
/// are gone, every account gets its own user handle, every session ends
/// (credential_version + 1), current words stay as enrollment words for
/// seven days from the migration, and the event history, retired actions
/// included, reads in its order.
async fn upgrade_to_v14_drops_totp_and_keeps_history(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 13);
    let at = t0().timestamp_millis();
    let words = stored("current admin words");
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest, \
         passphrase_iterations, totp_secret, totp_last_step, credential_version, failed_logins, locked_until, \
         dev_seeded, created_at, updated_at, is_representative) \
         VALUES ('rep', 'rep', 'Representative', 'ADMIN', 'ACTIVE', $1, $2, 'enc:v1:sealed', 42, 3, 2, $3, FALSE, \
         $3, $3, TRUE)",
    )
    .bind(words.digest.as_str())
    .bind(i64::from(words.iterations))
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    // A development account a production start emptied: no words.
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, credential_version, \
         failed_logins, dev_seeded, created_at, updated_at) \
         VALUES ('emptied', 'admin', 'Dev admin', 'ADMIN', 'DISABLED', 2, 0, TRUE, $1, $1)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    for (id, action) in [
        ("e1", "CREATED"),
        ("e2", "TOTP_ENABLED"),
        ("e3", "PASSPHRASE_CHANGED"),
        ("e4", "LOCKED"),
        ("e5", "TOTP_DISABLED"),
    ] {
        sqlx::query(
            "INSERT INTO staff_account_events (id, account_id, action, created_at) VALUES ($1, 'rep', $2, $3)",
        )
        .bind(id)
        .bind(action)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }
    // v13 knows no passkey event.
    assert!(
        sqlx::query(
            "INSERT INTO staff_account_events (id, account_id, action, created_at) \
             VALUES ('e6', 'rep', 'ENROLLED', 0)"
        )
        .execute(s.pool())
        .await
        .is_err()
    );

    let before = Utc::now();
    assert_eq!(s.run_migrations().await.unwrap(), 17);
    let after = Utc::now();
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    for column in [
        "totp_secret",
        "totp_pending",
        "totp_last_step",
        "failed_logins",
        "locked_until",
    ] {
        assert!(
            sqlx::query(&format!("SELECT {column} FROM staff_accounts"))
                .fetch_all(s.pool())
                .await
                .is_err(),
            "{column} is gone"
        );
    }
    let rep = reload(&s, "rep").await;
    assert_eq!(rep.credential_version, 4, "every session ends");
    assert!(rep.is_representative && rep.is_active());
    assert_eq!(rep.passkeys, 0);
    assert_eq!(
        rep.passphrase_digest.as_deref(),
        Some(words.digest.as_str())
    );
    let expires = rep.enrollment_expires_at.expect("the words still enroll");
    assert!(
        expires >= week_after(before) - Duration::seconds(1)
            && expires <= week_after(after) + Duration::seconds(1),
        "{before} .. {expires} .. {after}"
    );
    let emptied = reload(&s, "emptied").await;
    assert_eq!(emptied.credential_version, 3);
    assert_eq!(
        (emptied.passphrase_digest, emptied.enrollment_expires_at),
        (None, None)
    );
    for handle in [&rep.webauthn_user_handle, &emptied.webauthn_user_handle] {
        assert_eq!(handle.len(), 32, "{handle}");
        assert!(
            handle
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }
    assert_ne!(rep.webauthn_user_handle, emptied.webauthn_user_handle);
    // The history reads, retired actions included, in its order.
    let events = s.list_staff_account_events("rep", 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .map(|e| (e.id.as_str(), e.action))
            .collect::<Vec<_>>(),
        [
            ("e5", StaffEventAction::TotpDisabled),
            ("e4", StaffEventAction::Locked),
            ("e3", StaffEventAction::PassphraseChanged),
            ("e2", StaffEventAction::TotpEnabled),
            ("e1", StaffEventAction::Created),
        ]
    );
    // The representative enrolls a passkey with the words known today.
    let (enrolled_rep, _) = s
        .enroll_staff_passkey(
            "rep",
            &words.digest,
            passkey(1, "rep phone"),
            MAX,
            Utc::now(),
        )
        .await
        .unwrap();
    assert_eq!(
        (enrolled_rep.passkeys, enrolled_rep.passphrase_digest),
        (1, None)
    );
    assert_eq!(
        s.list_staff_account_events("rep", 1).await.unwrap()[0].action,
        StaffEventAction::Enrolled
    );
}

mod upgrade_to_v14_drops_totp_and_keeps_history {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(13).await;
        super::upgrade_to_v14_drops_totp_and_keeps_history(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(13).await {
            Some(storage) => {
                super::upgrade_to_v14_drops_totp_and_keeps_history(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v14_drops_totp_and_keeps_history::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
