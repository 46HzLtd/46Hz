//! Personal staff accounts (migrations 0006, 0014, 0019 and 0024): creation with
//! three-word passphrases (only their keyed PBKDF2 digest is stored, unique,
//! and sign-in looks the account up by it), initial/reset expiry cleared on
//! first sign-in, automatic PBKDF2 iteration upgrade on sign-in, own-account
//! passphrase rotation (verifying current words, bumping `credential_version`,
//! writing `PASSPHRASE_CHANGED`), last-admin and self-change guards inside the
//! write transaction (the console may reset the last admin), enabling only an
//! account that holds working words, production disabling of development
//! accounts, development refresh, authenticator apps (registered with the
//! first code, each code once, taken away by a reset, replaced by the holder),
//! the idle lock of a session, the browsers that take alerts for an account
//! (0026), and schema upgrades from v5, v13, v17 and v23.

#[macro_use]
mod common;

use std::num::NonZeroU32;

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::staff::passphrase_digest;
use hz_core::{ActorRole, ModerationTargetType, StaffAccountStatus, StaffEventAction, StaffRole};
use hz_storage::{
    ModerationLogQuery, NewStaffAccount, NewStaffPushSubscription, SqlStorage, StaffAccount,
    StaffAccountUpdate, StaffCodeUse, StaffLoginSuccess, StaffPassphrase, StorageEngine,
    StorageError,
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
    an_authenticator_is_registered_with_its_first_code_and_every_code_works_once,
    a_reset_takes_the_authenticator_away,
    holders_replace_their_authenticator_and_end_their_other_sessions,
    an_idle_session_locks_and_opens_again_with_a_code,
    browsers_take_alerts_until_their_account_loses_its_sign_in,
    the_push_key_stands_until_it_cannot_be_read,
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
                code: StaffCodeUse::NotAsked,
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

fn browser(id: &str, account: &StaffAccount) -> NewStaffPushSubscription {
    NewStaffPushSubscription {
        id: id.into(),
        account_id: account.id.clone(),
        sealed: format!("sealed {id}"),
        locale: "ko_KR".into(),
    }
}

/// The browsers that would be alerted, with the account of each.
async fn alerted(s: &SqlStorage) -> Vec<(String, String)> {
    let recipients = s.list_staff_push_recipients().await.unwrap();
    recipients
        .into_iter()
        .map(|r| (r.id, r.account_id))
        .collect()
}

async fn browsers_take_alerts_until_their_account_loses_its_sign_in(s: SqlStorage) {
    let (lead, mira) = (
        active(&s, "lead", StaffRole::Admin).await,
        active(&s, "mira", StaffRole::Moderator).await,
    );
    let put = |new: NewStaffPushSubscription, at: i64| {
        let s = s.clone();
        async move {
            s.put_staff_push_subscription(new, 3, mins(at))
                .await
                .unwrap()
        }
    };
    for (n, id) in ["a", "b", "c"].into_iter().enumerate() {
        let at = i64::try_from(n).unwrap();
        assert_eq!(put(browser(id, &mira), at + 1).await, at + 1);
    }
    // Known already: no second row, and it keeps its place in the queue.
    assert_eq!(
        put(
            NewStaffPushSubscription {
                locale: "en_US".into(),
                ..browser("a", &mira)
            },
            9
        )
        .await,
        3
    );
    let recipients = s.list_staff_push_recipients().await.unwrap();
    let first = &recipients[0];
    assert_eq!((first.id.as_str(), first.locale.as_str()), ("a", "en_US"));
    assert_eq!(
        (first.role, first.dev_seeded),
        (StaffRole::Moderator, false)
    );
    assert_eq!(first.sealed, "sealed a");

    // One too many: the one added longest ago makes room.
    assert_eq!(put(browser("d", &mira), 10).await, 3);
    let of_mira = |ids: &[&str]| -> Vec<(String, String)> {
        ids.iter()
            .map(|id| ((*id).to_owned(), mira.id.clone()))
            .collect()
    };
    assert_eq!(alerted(&s).await, of_mira(&["b", "c", "d"]));

    // The same browser, now used by somebody else.
    assert_eq!(put(browser("c", &lead), 11).await, 1);
    assert_eq!(s.count_staff_push_subscriptions(&mira.id).await.unwrap(), 2);
    s.mark_staff_push_sent("c", mins(12)).await.unwrap();
    s.delete_staff_push_subscription("c").await.unwrap();
    assert_eq!(alerted(&s).await, of_mira(&["b", "d"]));

    // A disabled account is told nothing, and starts anew once enabled.
    put(browser("e", &lead), 13).await;
    let actor = lead.actor();
    s.update_staff_account(
        &mira.id,
        status(StaffAccountStatus::Disabled),
        Some(&actor),
        mins(14),
    )
    .await
    .unwrap();
    assert_eq!(alerted(&s).await, [("e".to_owned(), lead.id.clone())]);
    s.update_staff_account(
        &mira.id,
        status(StaffAccountStatus::Active),
        Some(&actor),
        mins(15),
    )
    .await
    .unwrap();
    assert_eq!(s.count_staff_push_subscriptions(&mira.id).await.unwrap(), 0);

    // A reset, perhaps for a lost device, takes them away as well.
    put(browser("f", &mira), 16).await;
    s.reset_staff_account(
        &mira.id,
        stored("new words here"),
        week_after(t0()),
        Some(&actor),
        mins(17),
    )
    .await
    .unwrap();
    assert_eq!(s.count_staff_push_subscriptions(&mira.id).await.unwrap(), 0);
    s.delete_staff_push_subscriptions_of(&lead.id)
        .await
        .unwrap();
    assert_eq!(alerted(&s).await, []);
}

async fn the_push_key_stands_until_it_cannot_be_read(s: SqlStorage) {
    let mira = active(&s, "mira", StaffRole::Moderator).await;
    assert_eq!(s.staff_push_key().await.unwrap(), None);
    let put = |sealed: &'static str, replaces: Option<&'static str>| {
        let s = s.clone();
        async move {
            s.put_staff_push_key(sealed, replaces, mins(1))
                .await
                .unwrap()
        }
    };
    assert_eq!(put("first", None).await, "first");
    // Two instances started at once: both go on with the same key.
    assert_eq!(put("second", None).await, "first");
    s.put_staff_push_subscription(browser("a", &mira), 3, mins(2))
        .await
        .unwrap();
    // Replaced meanwhile by another instance: nothing more is lost.
    assert_eq!(put("third", Some("zeroth")).await, "first");
    assert_eq!(alerted(&s).await.len(), 1);
    // The session secret changed: a new key, and no browser belongs to it.
    assert_eq!(put("third", Some("first")).await, "third");
    assert_eq!(s.staff_push_key().await.unwrap().as_deref(), Some("third"));
    assert_eq!(alerted(&s).await, []);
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
                code: StaffCodeUse::NotAsked,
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
                code: StaffCodeUse::NotAsked,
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
                code: StaffCodeUse::NotAsked,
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
                code: StaffCodeUse::NotAsked,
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
    assert_eq!(s.run_migrations().await.unwrap(), 26);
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
    assert_eq!(s.run_migrations().await.unwrap(), 26);
    let after = Utc::now();
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    for column in [
        "totp_pending",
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
    // 0024 brought the columns back, not the secrets of that time.
    assert_eq!(rep.authenticator, None);
    let kept: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM staff_accounts WHERE totp_secret IS NOT NULL OR totp_last_step IS NOT NULL",
    )
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(kept, 0);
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

    assert_eq!(s.run_migrations().await.unwrap(), 26);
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

/// A sign-in of `account` completed by `code`, as the server records it.
async fn sign_in_with(
    s: &SqlStorage,
    account: &StaffAccount,
    code: StaffCodeUse,
    at: DateTime<Utc>,
) -> bool {
    s.record_staff_login_success(
        &account.id,
        StaffLoginSuccess {
            credential_version: account.credential_version,
            upgraded_passphrase: None,
            code,
        },
        at,
    )
    .await
    .unwrap()
}

fn new_app(secret: &str, step: i64) -> StaffCodeUse {
    StaffCodeUse::NewApp {
        secret: secret.into(),
        step,
    }
}

async fn an_authenticator_is_registered_with_its_first_code_and_every_code_works_once(
    s: SqlStorage,
) {
    let staff = active(&s, "app.first", StaffRole::Moderator).await;
    assert_eq!(staff.authenticator, None);
    // Without an app there is no code of one to accept.
    assert!(!sign_in_with(&s, &staff, StaffCodeUse::Registered { step: 100 }, mins(1)).await);
    assert!(sign_in_with(&s, &staff, new_app("enc:v1:first", 100), mins(1)).await);
    let after = reload(&s, &staff.id).await;
    let app = after.authenticator.clone().unwrap();
    assert_eq!((app.secret.as_str(), app.last_step), ("enc:v1:first", 100));
    assert_eq!(app.enabled_at, mins(1));
    // The sign-in itself was recorded with it, and its version stays.
    assert_eq!(after.last_login_at, Some(mins(1)));
    assert_eq!(after.enrollment_expires_at, None);
    assert_eq!(after.credential_version, staff.credential_version);
    assert!(!format!("{after:?}").contains("enc:v1"));
    assert_eq!(
        actions(&s, &staff.id).await,
        [
            (StaffEventAction::Created, None),
            (StaffEventAction::TotpEnabled, Some(staff.id.clone())),
        ]
    );

    // A second app cannot slip in, an account with an app is always asked,
    // and a step works once: only a later one is accepted.
    assert!(!sign_in_with(&s, &after, new_app("enc:v1:other", 101), mins(2)).await);
    assert!(!sign_in_with(&s, &after, StaffCodeUse::NotAsked, mins(2)).await);
    assert!(!sign_in_with(&s, &after, StaffCodeUse::Registered { step: 100 }, mins(2)).await);
    assert_eq!(reload(&s, &staff.id).await, after);
    assert!(sign_in_with(&s, &after, StaffCodeUse::Registered { step: 101 }, mins(2)).await);
    assert_eq!(
        reload(&s, &staff.id).await.authenticator.unwrap().last_step,
        101
    );

    let version = after.credential_version;
    assert!(!s.use_staff_code(&staff.id, version, 101).await.unwrap());
    assert!(!s.use_staff_code(&staff.id, version + 1, 102).await.unwrap());
    assert!(s.use_staff_code(&staff.id, version, 102).await.unwrap());
    assert!(!s.use_staff_code("nobody", version, 103).await.unwrap());
}

async fn a_reset_takes_the_authenticator_away(s: SqlStorage) {
    let admin = signed_in(&s, "app.admin", StaffRole::Admin).await;
    let staff = active(&s, "app.lost", StaffRole::Moderator).await;
    assert!(sign_in_with(&s, &staff, new_app("enc:v1:lost", 7), mins(1)).await);
    let reset = s
        .reset_staff_account(
            &staff.id,
            stored("fresh words here"),
            week_after(mins(2)),
            Some(&admin.actor()),
            mins(2),
        )
        .await
        .unwrap();
    assert_eq!(reset.authenticator, None);
    let trail = actions(&s, &staff.id).await;
    assert_eq!(
        trail[2..],
        [
            (StaffEventAction::Reset, Some(admin.id.clone())),
            (StaffEventAction::TotpDisabled, Some(admin.id.clone())),
        ]
    );
    // The next sign-in registers an app again; an account that had none is
    // reset without a word about it.
    assert!(sign_in_with(&s, &reset, new_app("enc:v1:next", 9), mins(3)).await);
    let plain = active(&s, "app.none", StaffRole::Moderator).await;
    s.reset_staff_account(
        &plain.id,
        stored("other fresh words"),
        week_after(mins(4)),
        None,
        mins(4),
    )
    .await
    .unwrap();
    assert_eq!(
        actions(&s, &plain.id).await,
        [
            (StaffEventAction::Created, None),
            (StaffEventAction::Reset, None)
        ]
    );
}

async fn holders_replace_their_authenticator_and_end_their_other_sessions(s: SqlStorage) {
    let staff = active(&s, "app.new.phone", StaffRole::Admin).await;
    assert!(sign_in_with(&s, &staff, new_app("enc:v1:old", 20), mins(1)).await);
    let version = staff.credential_version;
    let stale = s
        .replace_staff_authenticator(&staff.id, version + 1, "enc:v1:new", 3, mins(2))
        .await;
    assert!(matches!(stale, Err(StorageError::Conflict(_))), "{stale:?}");
    // Another app has steps of its own: an earlier one is fine.
    let changed = s
        .replace_staff_authenticator(&staff.id, version, "enc:v1:new", 3, mins(2))
        .await
        .unwrap();
    let app = changed.authenticator.clone().unwrap();
    assert_eq!((app.secret.as_str(), app.last_step), ("enc:v1:new", 3));
    assert_eq!(app.enabled_at, mins(2));
    assert_eq!(changed.credential_version, version + 1);
    assert_eq!(
        actions(&s, &staff.id).await[1..],
        [
            (StaffEventAction::TotpEnabled, Some(staff.id.clone())),
            (StaffEventAction::TotpEnabled, Some(staff.id.clone())),
        ]
    );
    let nobody = s
        .replace_staff_authenticator("nobody", 1, "enc:v1:new", 3, mins(2))
        .await;
    assert!(matches!(nobody, Err(StorageError::NotFound)), "{nobody:?}");
}

async fn an_idle_session_locks_and_opens_again_with_a_code(s: SqlStorage) {
    let staff = active(&s, "app.idle", StaffRole::Moderator).await;
    assert!(sign_in_with(&s, &staff, new_app("enc:v1:idle", 50), mins(0)).await);
    let version = staff.credential_version;
    let (token, idle) = ("a".repeat(64), Duration::minutes(30));
    assert_eq!(s.get_staff_session(&token).await.unwrap(), None);
    let unknown = s
        .start_staff_session(&token, "nobody", mins(720), mins(0))
        .await;
    assert!(
        matches!(unknown, Err(StorageError::NotFound)),
        "{unknown:?}"
    );
    s.start_staff_session(&token, &staff.id, mins(720), mins(0))
        .await
        .unwrap();
    let state = |at: DateTime<Utc>| {
        let (s, token) = (&s, &token);
        async move {
            s.get_staff_session(token)
                .await
                .unwrap()
                .unwrap()
                .is_locked(idle, at)
        }
    };
    assert!(!state(mins(29)).await);
    assert!(state(mins(30)).await);
    // Activity moves the line while the session is open, never once it is
    // over: nobody types their way back in without a code.
    assert!(
        s.touch_staff_session(&token, mins(29) - idle, mins(29))
            .await
            .unwrap()
    );
    assert!(!state(mins(58)).await);
    assert!(
        !s.touch_staff_session(&token, mins(59) - idle, mins(59))
            .await
            .unwrap()
    );
    assert!(state(mins(59)).await);

    // A code opens it, once; a wrong account or an old step does not.
    let open = |account: String, step: i64, at: DateTime<Utc>| {
        let (s, token) = (&s, &token);
        async move {
            s.unlock_staff_session(token, &account, version, step, at)
                .await
                .unwrap()
        }
    };
    assert!(!open(staff.id.clone(), 50, mins(60)).await);
    assert!(!open("nobody".into(), 51, mins(60)).await);
    assert!(open(staff.id.clone(), 51, mins(60)).await);
    assert!(!state(mins(61)).await);
    assert!(!open(staff.id.clone(), 51, mins(61)).await);

    // Locked by hand it stays locked, whatever happens on the page.
    assert!(s.lock_staff_session(&token, mins(62)).await.unwrap());
    assert!(s.lock_staff_session(&token, mins(63)).await.unwrap());
    let locked = s.get_staff_session(&token).await.unwrap().unwrap();
    assert_eq!(locked.locked_at, Some(mins(62)));
    assert!(
        !s.touch_staff_session(&token, mins(63) - idle, mins(63))
            .await
            .unwrap()
    );
    assert!(state(mins(63)).await);
    assert!(open(staff.id.clone(), 60, mins(64)).await);
    assert!(
        !s.lock_staff_session(&"b".repeat(64), mins(64))
            .await
            .unwrap()
    );

    // The row goes with the token.
    s.purge_staff_token_revocations(mins(719)).await.unwrap();
    assert!(s.get_staff_session(&token).await.unwrap().is_some());
    s.purge_staff_token_revocations(mins(720)).await.unwrap();
    assert_eq!(s.get_staff_session(&token).await.unwrap(), None);
}

/// Migration 0024 keeps the accounts and their words; nobody has an app yet,
/// so the next sign-in registers one.
async fn upgrade_to_v24_asks_everybody_for_an_app(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 23);
    let at = t0().timestamp_millis();
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest, \
         passphrase_iterations, credential_version, dev_seeded, created_at, updated_at) \
         VALUES ('staff-1', 'owner', 'Owner', 'ADMIN', 'ACTIVE', $1, 1000, 4, FALSE, $2, $2)",
    )
    .bind(stored("words kept here").digest)
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    assert_eq!(s.run_migrations().await.unwrap(), 26);
    let owner = s
        .find_staff_account_by_passphrase(&stored("words kept here").digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (owner.id.as_str(), owner.credential_version),
        ("staff-1", 4)
    );
    assert_eq!(owner.authenticator, None);
    assert!(sign_in_with(&s, &owner, new_app("enc:v1:owner", 1), mins(1)).await);
    s.start_staff_session(&"c".repeat(64), &owner.id, mins(720), mins(1))
        .await
        .unwrap();
}

#[tokio::test]
async fn upgrade_to_v24_asks_everybody_for_an_app_sqlite() {
    let (s, _dir) = hz_storage::testing::temp_storage_at(23).await;
    upgrade_to_v24_asks_everybody_for_an_app(s).await;
}

#[tokio::test]
async fn upgrade_to_v24_asks_everybody_for_an_app_postgres() {
    if let Some(s) = hz_storage::testing::postgres_storage_at(23).await {
        upgrade_to_v24_asks_everybody_for_an_app(s).await;
    }
}
