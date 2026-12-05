//! Personal staff accounts (migrations 0006, 0014 and 0019): creation with
//! three-word passphrases (only their keyed PBKDF2 digest is stored, unique,
//! and sign-in looks the account up by it), initial/reset expiry cleared on
//! first sign-in, automatic PBKDF2 iteration upgrade on sign-in, own-account
//! passphrase rotation (verifying current words, bumping `credential_version`,
//! writing `PASSPHRASE_CHANGED`), last-admin and self-change guards inside the
//! write transaction (the console may reset the last admin), enabling only an
//! account that holds working words, production disabling of development
//! accounts, development refresh, and schema upgrades from v5, v13 and v17.

#[macro_use]
mod common;

use std::num::NonZeroU32;

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::staff::passphrase_digest;
use hz_core::{ActorRole, ModerationTargetType, StaffAccountStatus, StaffEventAction, StaffRole};
use hz_storage::{
    ModerationLogQuery, NewStaffAccount, SqlStorage, StaffAccount, StaffAccountUpdate,
    StaffLoginSuccess, StaffPassphrase, StorageEngine, StorageError,
};

dual!(
    accounts_are_created_active_and_found_by_their_words,
    first_sign_in_clears_expiry_and_upgrades_iterations,
    holders_rotate_their_own_passphrase_and_end_sessions,
    console_guards_keep_an_admin_and_refuse_self_changes,
    the_console_resets_the_last_admin,
    only_an_account_that_can_sign_in_is_enabled,
    development_accounts_are_disabled_for_production,
    development_words_are_refreshed_only_on_development_accounts,
);

const KEY: [u8; 32] = [46; 32];
const CHEAP: u32 = 1_000;

fn stored_at(words: &str, iterations: u32) -> StaffPassphrase {
    StaffPassphrase {
        digest: passphrase_digest(&KEY, words, NonZeroU32::new(iterations).unwrap()),
        iterations,
    }
}

fn stored(words: &str) -> StaffPassphrase {
    stored_at(words, CHEAP)
}

fn week_after(at: DateTime<Utc>) -> DateTime<Utc> {
    at + Duration::days(7)
}

fn with_words(login_id: &str, role: StaffRole, words: &str) -> NewStaffAccount {
    NewStaffAccount {
        login_id: login_id.into(),
        display_name: format!("{login_id} name"),
        role,
        passphrase: stored(words),
        enrollment_expires_at: Some(week_after(t0())),
        dev_seeded: false,
    }
}

fn words_of(login_id: &str) -> String {
    format!("words of {login_id}")
}

async fn active(s: &SqlStorage, login_id: &str, role: StaffRole) -> StaffAccount {
    s.create_staff_account(with_words(login_id, role, &words_of(login_id)), None, t0())
        .await
        .unwrap()
}

/// An ACTIVE account that has completed its first sign-in at `mins(1)` so its
/// words no longer expire.
async fn signed_in(s: &SqlStorage, login_id: &str, role: StaffRole) -> StaffAccount {
    let account = active(s, login_id, role).await;
    assert!(
        s.record_staff_login_success(
            &account.id,
            StaffLoginSuccess {
                credential_version: account.credential_version,
                upgraded_passphrase: None,
            },
            mins(1),
        )
        .await
        .unwrap()
    );
    reload(s, &account.id).await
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
    assert_eq!(created.status, StaffAccountStatus::Active);
    assert_eq!(created.credential_version, 1);
    assert_eq!(
        created.passphrase_digest.as_deref(),
        Some(words.digest.as_str())
    );
    assert_eq!(created.passphrase_iterations, Some(i64::from(CHEAP)));
    assert_eq!(created.enrollment_expires_at, Some(week_after(t0())));
    assert!(created.enrollment_pending() && created.has_passphrase() && !created.dev_seeded);
    assert!(!created.words_expired(t0()) && created.has_credential(t0()));
    assert!(created.words_expired(week_after(t0())));
    assert!(!created.has_credential(week_after(t0())));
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

    assert!(matches!(
        s.create_staff_account(
            with_words("mira.k", StaffRole::Admin, "other words here"),
            None,
            t0()
        )
        .await,
        Err(StorageError::LoginIdTaken)
    ));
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

    let forced = sqlx::query("UPDATE staff_accounts SET passphrase_digest = $1 WHERE id = $2")
        .bind(words.digest.as_str())
        .bind(admin.id.as_str())
        .execute(s.pool())
        .await;
    assert!(forced.is_err(), "two accounts with one digest");

    assert_eq!(
        s.find_staff_account_by_passphrase(&words.digest)
            .await
            .unwrap(),
        Some(created.clone())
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

async fn first_sign_in_clears_expiry_and_upgrades_iterations(s: SqlStorage) {
    let staff = s
        .create_staff_account(
            NewStaffAccount {
                passphrase: stored_at("amber falcon window", 500),
                ..with_words("signer", StaffRole::Moderator, "unused")
            },
            None,
            t0(),
        )
        .await
        .unwrap();
    assert!(staff.enrollment_pending());

    // An expired initial passphrase cannot record a sign-in.
    assert!(
        !s.record_staff_login_success(
            &staff.id,
            StaffLoginSuccess {
                credential_version: staff.credential_version,
                upgraded_passphrase: None,
            },
            week_after(t0()),
        )
        .await
        .unwrap()
    );
    assert_eq!(reload(&s, &staff.id).await, staff);

    // A stale credential_version is refused.
    assert!(
        !s.record_staff_login_success(
            &staff.id,
            StaffLoginSuccess {
                credential_version: staff.credential_version + 1,
                upgraded_passphrase: None,
            },
            mins(1),
        )
        .await
        .unwrap()
    );

    // First valid sign-in clears `enrollment_expires_at` and upgrades the
    // iteration count in the same transaction.
    let upgraded = stored_at("amber falcon window", CHEAP);
    assert!(
        s.record_staff_login_success(
            &staff.id,
            StaffLoginSuccess {
                credential_version: staff.credential_version,
                upgraded_passphrase: Some(upgraded.clone()),
            },
            mins(2),
        )
        .await
        .unwrap()
    );
    let after = reload(&s, &staff.id).await;
    assert!(!after.enrollment_pending());
    assert_eq!(after.enrollment_expires_at, None);
    assert_eq!(after.last_login_at, Some(mins(2)));
    assert_eq!(
        after.passphrase_digest.as_deref(),
        Some(upgraded.digest.as_str())
    );
    assert_eq!(after.passphrase_iterations, Some(i64::from(CHEAP)));
    assert!(after.has_credential(mins(500_000)));

    // Disabled accounts record no sign-in.
    let admin = active(&s, "signer.admin", StaffRole::Admin).await;
    let disabled = s
        .update_staff_account(
            &staff.id,
            status(StaffAccountStatus::Disabled),
            Some(&admin.actor()),
            mins(3),
        )
        .await
        .unwrap();
    assert!(
        !s.record_staff_login_success(
            &staff.id,
            StaffLoginSuccess {
                credential_version: disabled.credential_version,
                upgraded_passphrase: None,
            },
            mins(4),
        )
        .await
        .unwrap()
    );
}

async fn holders_rotate_their_own_passphrase_and_end_sessions(s: SqlStorage) {
    let admin = signed_in(&s, "holder.admin", StaffRole::Admin).await;
    let staff = active(&s, "holder", StaffRole::Moderator).await;
    let current = stored(&words_of("holder")).digest;
    let next = stored("cobalt lantern meadow");

    // Wrong current digest or unknown account -> InvalidCredentials.
    assert!(matches!(
        s.rotate_own_staff_passphrase(
            &staff.id,
            staff.credential_version,
            &stored("wrong words here").digest,
            next.clone(),
            mins(2),
        )
        .await,
        Err(StorageError::InvalidCredentials)
    ));
    assert!(matches!(
        s.rotate_own_staff_passphrase("nobody", 1, &current, next.clone(), mins(2))
            .await,
        Err(StorageError::InvalidCredentials)
    ));

    // Expired unused words -> EnrollmentExpired.
    assert!(matches!(
        s.rotate_own_staff_passphrase(
            &staff.id,
            staff.credential_version,
            &current,
            next.clone(),
            week_after(t0()),
        )
        .await,
        Err(StorageError::EnrollmentExpired)
    ));

    // Stale credential_version -> Conflict.
    assert!(matches!(
        s.rotate_own_staff_passphrase(
            &staff.id,
            staff.credential_version + 1,
            &current,
            next.clone(),
            mins(2),
        )
        .await,
        Err(StorageError::Conflict(_))
    ));

    // Same digest or another account's digest -> PassphraseTaken.
    assert!(matches!(
        s.rotate_own_staff_passphrase(
            &staff.id,
            staff.credential_version,
            &current,
            stored(&words_of("holder")),
            mins(2),
        )
        .await,
        Err(StorageError::PassphraseTaken)
    ));
    assert!(matches!(
        s.rotate_own_staff_passphrase(
            &staff.id,
            staff.credential_version,
            &current,
            stored(&words_of("holder.admin")),
            mins(2),
        )
        .await,
        Err(StorageError::PassphraseTaken)
    ));

    // Valid rotation replaces digest, clears expiry, bumps credential_version
    // and writes PASSPHRASE_CHANGED.
    let rotated = s
        .rotate_own_staff_passphrase(
            &staff.id,
            staff.credential_version,
            &current,
            next.clone(),
            mins(3),
        )
        .await
        .unwrap();
    assert_eq!(rotated.credential_version, staff.credential_version + 1);
    assert_eq!(rotated.enrollment_expires_at, None);
    assert!(!rotated.enrollment_pending());
    assert_eq!(
        rotated.passphrase_digest.as_deref(),
        Some(next.digest.as_str())
    );
    assert_eq!(
        s.find_staff_account_by_passphrase(&current).await.unwrap(),
        None
    );
    assert_eq!(
        s.find_staff_account_by_passphrase(&next.digest)
            .await
            .unwrap()
            .map(|a| a.id),
        Some(staff.id.clone())
    );
    assert_eq!(
        actions(&s, &staff.id).await,
        vec![
            (StaffEventAction::Created, None),
            (StaffEventAction::PassphraseChanged, Some(staff.id.clone())),
        ]
    );

    // A disabled holder cannot rotate.
    let disabled = s
        .update_staff_account(
            &staff.id,
            status(StaffAccountStatus::Disabled),
            Some(&admin.actor()),
            mins(4),
        )
        .await
        .unwrap();
    assert!(matches!(
        s.rotate_own_staff_passphrase(
            &staff.id,
            disabled.credential_version,
            &next.digest,
            stored("velvet harbor quartz"),
            mins(5),
        )
        .await,
        Err(StorageError::InvalidCredentials)
    ));
}

async fn console_guards_keep_an_admin_and_refuse_self_changes(s: SqlStorage) {
    let a = signed_in(&s, "admin.a", StaffRole::Admin).await;
    let b = signed_in(&s, "admin.b", StaffRole::Admin).await;
    let m = active(&s, "mod.m", StaffRole::Moderator).await;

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
    assert!(disabled.has_passphrase(), "a disable keeps the words");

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
    assert_eq!(reset.status, StaffAccountStatus::Active);
    assert_eq!(
        reset.passphrase_digest.as_deref(),
        Some(fresh.digest.as_str())
    );
    assert!(reset.enrollment_pending());
    assert_eq!(reset.credential_version, demoted.credential_version + 1);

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

async fn the_console_resets_the_last_admin(s: SqlStorage) {
    let only = signed_in(&s, "only.admin", StaffRole::Admin).await;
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
    assert!(reset.enrollment_pending());
    assert_eq!(
        s.find_staff_account_by_passphrase(&recovered.digest)
            .await
            .unwrap()
            .map(|a| a.id),
        Some(only.id.clone())
    );
    assert_eq!(
        actions(&s, &only.id).await,
        vec![
            (StaffEventAction::Created, None),
            (StaffEventAction::Reset, None),
        ]
    );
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

    // Signed-in account: permanent words.
    let permanent = signed_in(&s, "permanent.one", StaffRole::Moderator).await;
    disable(permanent.id.clone(), mins(2)).await;
    assert!(
        enable(permanent.id.clone(), week_after(t0()))
            .await
            .unwrap()
            .is_active()
    );

    // Unused words still open -> may enable; expired -> needs_reset.
    let waiting = active(&s, "waiting", StaffRole::Moderator).await;
    disable(waiting.id.clone(), mins(2)).await;
    assert!(
        enable(waiting.id.clone(), mins(3))
            .await
            .unwrap()
            .is_active()
    );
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
}

fn dev(login_id: &str, role: StaffRole, words: &str) -> NewStaffAccount {
    NewStaffAccount {
        enrollment_expires_at: None,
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
    assert!(dev_admin.dev_seeded && dev_admin.is_active() && !dev_admin.enrollment_pending());
    let parked = s
        .create_staff_account(
            dev("moderator", StaffRole::Moderator, "local dev moderator"),
            None,
            t0(),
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
    assert!(parked.has_passphrase() && parked.dev_seeded);

    let disabled = s.disable_dev_staff_accounts(mins(2)).await.unwrap();
    assert_eq!(
        disabled.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec![dev_admin.id.as_str()]
    );
    assert_eq!(disabled[0].status, StaffAccountStatus::Disabled);
    assert_eq!(
        disabled[0].credential_version,
        dev_admin.credential_version + 1
    );
    assert!(
        disabled[0].passphrase_digest.is_none()
            && disabled[0].passphrase_iterations.is_none()
            && disabled[0].enrollment_expires_at.is_none()
    );
    assert!(disabled[0].dev_seeded);
    assert!(reload(&s, &real.id).await.is_active());
    assert_eq!(
        actions(&s, &dev_admin.id).await,
        vec![
            (StaffEventAction::Created, None),
            (StaffEventAction::DevAccountDisabled, None),
        ]
    );

    let scrubbed = reload(&s, &parked.id).await;
    assert_eq!(scrubbed.status, StaffAccountStatus::Disabled);
    assert!(!scrubbed.has_passphrase());
    assert_eq!(scrubbed.credential_version, parked.credential_version + 1);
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
            .is_empty()
    );
    assert!(reload(&s, &dev_admin.id).await.is_active());
}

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
    let rekeyed = StaffPassphrase {
        digest: passphrase_digest(
            &[47; 32],
            "local dev admin",
            NonZeroU32::new(CHEAP).unwrap(),
        ),
        iterations: CHEAP,
    };
    assert!(
        s.refresh_dev_staff_passphrase(&dev_admin.id, rekeyed.clone(), mins(1))
            .await
            .unwrap()
    );
    let refreshed = reload(&s, &dev_admin.id).await;
    assert_eq!(
        refreshed.passphrase_digest.as_deref(),
        Some(rekeyed.digest.as_str())
    );
    assert_eq!(refreshed.enrollment_expires_at, None);
    assert_eq!(refreshed.credential_version, dev_admin.credential_version);
    assert!(refreshed.dev_seeded && refreshed.is_active());
    assert_eq!(
        actions(&s, &dev_admin.id).await,
        vec![(StaffEventAction::Created, None)]
    );

    assert!(
        !s.refresh_dev_staff_passphrase(&real.id, stored("taken over words"), mins(3))
            .await
            .unwrap()
    );
    assert_eq!(reload(&s, &real.id).await, real);
    assert!(
        !s.refresh_dev_staff_passphrase(&dev_admin.id, stored(&words_of("real.staff")), mins(3))
            .await
            .unwrap()
    );
    assert!(
        !s.refresh_dev_staff_passphrase("nobody", stored("nobody's words"), mins(3))
            .await
            .unwrap()
    );
    assert_eq!(reload(&s, &dev_admin.id).await, refreshed);
}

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
    assert_eq!(s.run_migrations().await.unwrap(), 19);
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
    assert_eq!(latest.actor_name.as_deref(), Some("lead name"));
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

    let before = Utc::now();
    assert_eq!(s.run_migrations().await.unwrap(), 19);
    let after = Utc::now();
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    for column in [
        "totp_secret",
        "totp_pending",
        "totp_last_step",
        "failed_logins",
        "locked_until",
        "webauthn_user_handle",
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
    // Bumped once by 0014 and once by 0019.
    assert_eq!(rep.credential_version, 5);
    assert!(rep.is_representative && rep.is_active());
    assert_eq!(
        rep.passphrase_digest.as_deref(),
        Some(words.digest.as_str())
    );
    let expires = rep.enrollment_expires_at.expect("initial expiry kept");
    assert!(
        expires >= week_after(before) - Duration::seconds(1)
            && expires <= week_after(after) + Duration::seconds(1),
        "{before} .. {expires} .. {after}"
    );
    let emptied = reload(&s, "emptied").await;
    assert_eq!(emptied.credential_version, 4);
    assert_eq!(
        (emptied.passphrase_digest, emptied.enrollment_expires_at),
        (None, None)
    );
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

/// Migration 0019 on a v18 database: `staff_passkeys` and
/// `staff_accounts.webauthn_user_handle` are dropped, `credential_version` is
/// bumped on every account, historical passkey events still read back, an
/// account with unused words keeps them, and an account whose words were
/// consumed by passkey enrollment waits for `staff reset`.
async fn upgrade_to_v19_drops_passkeys_and_invalidates_sessions(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 18);
    let at = t0().timestamp_millis();
    let unused = stored("unused moderator words");

    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, credential_version, \
         dev_seeded, created_at, updated_at, webauthn_user_handle, is_representative) \
         VALUES ('enrolled', 'lead', 'Lead', 'ADMIN', 'ACTIVE', 4, FALSE, $1, $1, 'handle-enrolled', TRUE)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO staff_passkeys (id, account_id, credential_id, public_key_cose, alg, sign_count, nickname, created_at) \
         VALUES ('pk-1', 'enrolled', $1, $2, -7, 3, 'Lead phone', $3)",
    )
    .bind(vec![1_u8; 16])
    .bind(vec![0xa5_u8, 1])
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest, \
         passphrase_iterations, enrollment_expires_at, credential_version, dev_seeded, created_at, \
         updated_at, webauthn_user_handle, is_representative) \
         VALUES ('pending', 'mira', 'Mira', 'MODERATOR', 'ACTIVE', $1, $2, $3, 1, FALSE, $4, $4, 'handle-pending', FALSE)",
    )
    .bind(unused.digest.as_str())
    .bind(i64::from(unused.iterations))
    .bind(week_after(t0()).timestamp_millis())
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    for (id, action, detail) in [
        ("e1", "CREATED", Some("ADMIN")),
        ("e2", "ENROLLED", Some("Lead phone")),
        ("e3", "PASSKEY_ADDED", Some("Backup key")),
        ("e4", "PASSKEY_RENAMED", Some("Backup key->Office key")),
        ("e5", "PASSKEY_REMOVED", Some("Office key")),
    ] {
        sqlx::query(
            "INSERT INTO staff_account_events (id, account_id, action, detail, created_at) \
             VALUES ($1, 'enrolled', $2, $3, $4)",
        )
        .bind(id)
        .bind(action)
        .bind(detail)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }

    assert_eq!(s.run_migrations().await.unwrap(), 19);
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    assert!(
        sqlx::query("SELECT id FROM staff_passkeys")
            .fetch_all(s.pool())
            .await
            .is_err(),
        "staff_passkeys table is dropped"
    );
    assert!(
        sqlx::query("SELECT webauthn_user_handle FROM staff_accounts")
            .fetch_all(s.pool())
            .await
            .is_err(),
        "webauthn_user_handle column is dropped"
    );

    let enrolled = reload(&s, "enrolled").await;
    assert_eq!(enrolled.credential_version, 5);
    assert!(!enrolled.has_credential(t0()));
    assert!(enrolled.is_representative);

    let pending = reload(&s, "pending").await;
    assert_eq!(pending.credential_version, 2);
    assert!(pending.has_credential(t0()) && pending.enrollment_pending());
    assert_eq!(
        s.find_staff_account_by_passphrase(&unused.digest)
            .await
            .unwrap()
            .map(|a| a.id),
        Some("pending".into())
    );

    let history = s.list_staff_account_events("enrolled", 0).await.unwrap();
    assert_eq!(
        history
            .iter()
            .map(|e| (e.id.as_str(), e.action))
            .collect::<Vec<_>>(),
        [
            ("e5", StaffEventAction::PasskeyRemoved),
            ("e4", StaffEventAction::PasskeyRenamed),
            ("e3", StaffEventAction::PasskeyAdded),
            ("e2", StaffEventAction::Enrolled),
            ("e1", StaffEventAction::Created),
        ]
    );

    // Console recovery resets `enrolled` and makes it usable again.
    let reset_words = stored("fresh lead words");
    let reset = s
        .reset_staff_account(
            "enrolled",
            reset_words.clone(),
            week_after(t0()),
            None,
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(reset.credential_version, 6);
    assert!(reset.has_credential(t0()));
}

mod upgrade_to_v19_drops_passkeys_and_invalidates_sessions {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(18).await;
        super::upgrade_to_v19_drops_passkeys_and_invalidates_sessions(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(18).await {
            Some(storage) => {
                super::upgrade_to_v19_drops_passkeys_and_invalidates_sessions(storage.clone())
                    .await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v19_drops_passkeys_and_invalidates_sessions::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
