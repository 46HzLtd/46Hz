//! One session per device (`user_sessions`, migration 0002): onboarding and
//! recovery add sessions, logout revokes one, "log out everywhere" revokes all,
//! the legacy single-session setter keeps working and `last_seen_at` is
//! touched at most once per minute.

#[macro_use]
mod common;

use common::*;
use hz_core::AccessLogOutcome;
use hz_core::crypto::{generate_session_token, hash_session_token};
use hz_storage::testing::new_user_input;
use hz_storage::{
    NewStaffAccessLog, NewStaffAccessLogReview, NewUser, SESSION_TOUCH_INTERVAL_SECONDS,
    SessionClient, SqlStorage, StaffAccessLogQuery, StorageEngine, StorageError,
};

dual!(
    devices_have_independent_sessions,
    session_touch_is_throttled,
    idle_sessions_expire,
    legacy_single_session_setter,
    migration_moves_legacy_session_hashes,
    staff_token_revocations_persist_until_expiry,
    staff_access_log_crud_filters_and_purge,
);

fn digest() -> String {
    hash_session_token(&generate_session_token())
}

/// This build clears `users.sessions_expired_at` (schema 13) whenever it adds a
/// session: an older database gets the column for the setup writes and loses
/// it again before the runner starts, so the upgrade starts from its true shape.
/// The columns of later schemas this build writes (the session-expiry stamp
/// of 0013 and the letter pool and user kind of 0016), added for the setup
/// writes of an upgrade test and dropped before the runner starts.
async fn with_stamp_column(s: &SqlStorage) {
    sqlx::raw_sql("ALTER TABLE users ADD COLUMN sessions_expired_at INTEGER")
        .execute(s.pool())
        .await
        .unwrap();
    hz_storage::testing::add_v16_columns(s).await;
    hz_storage::testing::add_v18_columns(s).await;
}

async fn without_stamp_column(s: &SqlStorage) {
    sqlx::raw_sql("ALTER TABLE users DROP COLUMN sessions_expired_at")
        .execute(s.pool())
        .await
        .unwrap();
    hz_storage::testing::drop_v18_columns(s).await;
    hz_storage::testing::drop_v16_columns(s).await;
}

async fn devices_have_independent_sessions(s: SqlStorage) {
    let web = digest();
    let user = s
        .create_user_with_session(
            NewUser {
                session_token_hash: web.clone(),
                ..new_user_input()
            },
            SessionClient::Web,
            t0(),
        )
        .await
        .unwrap();
    assert!(user.session_token_hash.is_none(), "legacy column unused");
    let (found, session) = s.resolve_session(&web, t0()).await.unwrap().unwrap();
    assert_eq!(found.id, user.id);
    assert_eq!(session.client, SessionClient::Web);
    assert_eq!(session.created_at, t0());

    // Recovery on a second device adds a session; the first stays valid.
    let maui = digest();
    let added = s
        .create_session(&user.id, &maui, SessionClient::Maui, mins(5))
        .await
        .unwrap();
    assert_eq!(added.client, SessionClient::Maui);
    assert_eq!(added.last_seen_at, mins(5));
    for hash in [&web, &maui] {
        assert_eq!(
            s.find_user_by_session_hash(hash).await.unwrap().unwrap().id,
            user.id
        );
    }
    let listed = s.list_sessions(&user.id).await.unwrap();
    assert_eq!(
        listed.iter().map(|x| x.client).collect::<Vec<_>>(),
        vec![SessionClient::Maui, SessionClient::Web],
        "newest first"
    );
    assert!(listed.iter().all(|x| x.user_id == user.id));

    // Logout on the web device only.
    assert!(s.revoke_session(&web).await.unwrap());
    assert!(!s.revoke_session(&web).await.unwrap(), "idempotent");
    assert!(!s.revoke_session("").await.unwrap());
    assert!(s.resolve_session(&web, mins(6)).await.unwrap().is_none());
    assert!(s.resolve_session(&maui, mins(6)).await.unwrap().is_some());

    // Refusals.
    let unknown = s
        .create_session("missing-user", &digest(), SessionClient::Web, t0())
        .await;
    assert!(
        matches!(unknown, Err(StorageError::NotFound)),
        "{unknown:?}"
    );
    let other = user_with_session(&s).await;
    let taken = s
        .create_session(&other, &maui, SessionClient::Web, t0())
        .await;
    assert!(matches!(taken, Err(StorageError::Conflict(_))), "{taken:?}");
    let blank = s
        .create_session(&user.id, "  ", SessionClient::Web, t0())
        .await;
    assert!(
        matches!(blank, Err(StorageError::Validation { .. })),
        "{blank:?}"
    );
    assert!(s.resolve_session("", t0()).await.unwrap().is_none());

    // Log out everywhere touches only this user.
    s.create_session(&user.id, &digest(), SessionClient::Other, mins(7))
        .await
        .unwrap();
    assert_eq!(s.revoke_all_sessions(&user.id).await.unwrap(), 2);
    assert!(s.list_sessions(&user.id).await.unwrap().is_empty());
    assert_eq!(s.revoke_all_sessions(&user.id).await.unwrap(), 0);
    assert_eq!(s.revoke_all_sessions("missing-user").await.unwrap(), 0);
    assert_eq!(s.list_sessions(&other).await.unwrap().len(), 1);
    assert!(
        s.get_user(&user.id).await.unwrap().is_some(),
        "revoking sessions never deletes the user"
    );
}

async fn user_with_session(s: &SqlStorage) -> String {
    s.create_user_with_session(new_user_input(), SessionClient::Web, t0())
        .await
        .unwrap()
        .id
}

async fn session_touch_is_throttled(s: SqlStorage) {
    let hash = digest();
    let user = s
        .create_user_with_session(
            NewUser {
                session_token_hash: hash.clone(),
                ..new_user_input()
            },
            SessionClient::Maui,
            t0(),
        )
        .await
        .unwrap();
    let seen = |s: SqlStorage, at| {
        let hash = hash.clone();
        async move {
            s.resolve_session(&hash, at)
                .await
                .unwrap()
                .unwrap()
                .1
                .last_seen_at
        }
    };
    let window = SESSION_TOUCH_INTERVAL_SECONDS;
    assert_eq!(seen(s.clone(), secs(window - 1)).await, t0(), "too early");
    assert_eq!(seen(s.clone(), secs(window)).await, secs(window));
    assert_eq!(
        seen(s.clone(), secs(window + 30)).await,
        secs(window),
        "touched at most once per window"
    );
    assert_eq!(seen(s.clone(), secs(3 * window)).await, secs(3 * window));
    // A clock that went backwards never rewinds the stamp.
    assert_eq!(seen(s.clone(), t0()).await, secs(3 * window));
    let stored = s.list_sessions(&user.id).await.unwrap();
    assert_eq!(stored[0].last_seen_at, secs(3 * window));
    assert_eq!(stored[0].created_at, t0());
}

async fn idle_sessions_expire(s: SqlStorage) {
    let day = chrono::Duration::days(1);
    let (active, idle) = (digest(), digest());
    let user = s
        .create_user_with_session(
            NewUser {
                session_token_hash: active.clone(),
                ..new_user_input()
            },
            SessionClient::Web,
            t0(),
        )
        .await
        .unwrap();
    s.create_session(&user.id, &idle, SessionClient::Maui, t0())
        .await
        .unwrap();

    // Within the limit: resolves and is touched.
    let (_, session) = s
        .resolve_active_session(&active, mins(23 * 60), day)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session.last_seen_at, mins(23 * 60));
    // Exactly at the limit still counts as active.
    assert!(
        s.resolve_active_session(&active, mins(47 * 60), day)
            .await
            .unwrap()
            .is_some()
    );

    // Past the limit: refused and not touched back to life, but kept for the
    // daemon (the request's clock may have jumped ahead).
    assert!(
        s.resolve_active_session(&idle, mins(24 * 60 + 1), day)
            .await
            .unwrap()
            .is_none()
    );
    let kept = s.list_sessions(&user.id).await.unwrap();
    assert_eq!(kept.len(), 2);
    assert!(
        kept.iter()
            .any(|session| session.token_hash == idle && session.last_seen_at == t0()),
        "not touched"
    );
    // A clock put right again: the same session resolves.
    assert!(
        s.resolve_active_session(&idle, mins(60), day)
            .await
            .unwrap()
            .is_some()
    );

    // Daemon purge removes what nobody resolved.
    let stale = digest();
    s.create_session(&user.id, &stale, SessionClient::Other, t0())
        .await
        .unwrap();
    assert_eq!(s.purge_idle_sessions(mins(60)).await.unwrap(), 1);
    assert_eq!(
        s.purge_idle_sessions(mins(60)).await.unwrap(),
        0,
        "idempotent"
    );
    let left = s.list_sessions(&user.id).await.unwrap();
    assert_eq!(left.len(), 2, "the active one and the one resolved again");
    assert!(left.iter().all(|session| session.token_hash != stale));
    assert!(s.get_user(&user.id).await.unwrap().is_some(), "users stay");
}

async fn legacy_single_session_setter(s: SqlStorage) {
    let first = digest();
    let user = s
        .create_user(
            NewUser {
                session_token_hash: first.clone(),
                ..new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    let sessions = s.list_sessions(&user.id).await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].client, SessionClient::Other);
    s.create_session(&user.id, &digest(), SessionClient::Web, t0())
        .await
        .unwrap();

    // `Some` leaves exactly that session; `None` revokes all.
    let renewed = digest();
    s.set_session_token_hash(&user.id, Some(&renewed))
        .await
        .unwrap();
    let sessions = s.list_sessions(&user.id).await.unwrap();
    assert_eq!(
        sessions
            .iter()
            .map(|x| x.token_hash.as_str())
            .collect::<Vec<_>>(),
        vec![renewed.as_str()]
    );
    assert!(s.find_user_by_session_hash(&first).await.unwrap().is_none());
    s.set_session_token_hash(&user.id, None).await.unwrap();
    assert!(s.list_sessions(&user.id).await.unwrap().is_empty());

    // A user without a session digest has no session at all.
    let bare = s
        .create_user(
            NewUser {
                session_token_hash: String::new(),
                ..new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    assert!(s.list_sessions(&bare.id).await.unwrap().is_empty());
}

/// A staff logout is stored with the token's expiry (digest only): it is
/// idempotent, listed only while the token is alive, and purged afterwards.
async fn staff_token_revocations_persist_until_expiry(s: SqlStorage) {
    let (live, short) = (digest(), digest());
    s.revoke_staff_token(&live, mins(720)).await.unwrap();
    s.revoke_staff_token(&short, mins(60)).await.unwrap();
    // A second logout of the same token changes nothing, not even its expiry.
    s.revoke_staff_token(&live, mins(1)).await.unwrap();
    assert!(matches!(
        s.revoke_staff_token("  ", mins(60)).await,
        Err(StorageError::Validation { .. })
    ));

    let listed = |at| {
        let s = s.clone();
        async move {
            s.list_staff_token_revocations(at)
                .await
                .unwrap()
                .into_iter()
                .map(|r| (r.token_digest, r.expires_at))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        listed(mins(30)).await,
        vec![(short.clone(), mins(60)), (live.clone(), mins(720))],
        "oldest expiry first, both alive at 30 min"
    );
    assert_eq!(
        listed(mins(60)).await,
        vec![(live.clone(), mins(720))],
        "a token expiring right now is dead anyway"
    );

    assert_eq!(s.purge_staff_token_revocations(mins(59)).await.unwrap(), 0);
    assert_eq!(s.purge_staff_token_revocations(mins(60)).await.unwrap(), 1);
    assert_eq!(s.purge_staff_token_revocations(mins(60)).await.unwrap(), 0);
    assert_eq!(listed(mins(0)).await, vec![(live, mins(720))]);
    assert_eq!(s.purge_staff_token_revocations(mins(721)).await.unwrap(), 1);
    assert!(listed(mins(0)).await.is_empty());
}

/// Rewinds a migrated database to schema v1 with a legacy session digest in
/// `users.session_token_hash`, then lets the runner apply every later
/// migration again.
async fn migration_moves_legacy_session_hashes(s: SqlStorage) {
    let user = s.create_user(new_user_input(), t0()).await.unwrap();
    let legacy = digest();
    sqlx::raw_sql("DROP TABLE user_sessions")
        .execute(s.pool())
        .await
        .unwrap();
    sqlx::raw_sql("DROP TABLE staff_token_revocations")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0004: v1 still had the per-user IP trace.
    sqlx::raw_sql("DROP TABLE origin_records")
        .execute(s.pool())
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE users ADD COLUMN recent_ips TEXT NOT NULL DEFAULT '[]'")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0016: letters have no pool and users no kind yet (the CHECKs go
    // with the columns; the counselor role and the rebuilt staff accounts go
    // with their tables below, and running 0016 again rebuilds
    // Undo 0018: no raw-sealing columns or pending indexes yet.
    sqlx::raw_sql(
        "DROP INDEX letters_mask_state_pending_idx; \
         DROP INDEX replies_mask_state_pending_idx; \
         DROP INDEX letter_comments_mask_state_pending_idx",
    )
    .execute(s.pool())
    .await
    .unwrap();
    hz_storage::testing::drop_v18_columns(&s).await;
    // `moderation_events` once more).
    sqlx::raw_sql(
        "DROP INDEX letters_pool_status_created_at_idx; ALTER TABLE letters DROP COLUMN pool; \
         ALTER TABLE users DROP COLUMN kind",
    )
    .execute(s.pool())
    .await
    .unwrap();
    // Undo 0015: replies have no risk yet (the ASN columns it drops went with
    // `origin_records` above; its CHECK goes with the column).
    sqlx::raw_sql("ALTER TABLE replies DROP COLUMN risk_level")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0027: no wrong codes and no known browsers yet.
    sqlx::raw_sql("DROP TABLE staff_wrong_codes; DROP TABLE staff_known_browsers")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0026: no browser takes alerts yet.
    sqlx::raw_sql("DROP TABLE staff_push_subscriptions; DROP TABLE staff_push_key")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0025: no account of the AI's cost yet.
    sqlx::raw_sql("DROP TABLE ai_usage_months")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0024: no idle lock yet (the authenticator columns go with their
    // table below).
    sqlx::raw_sql("DROP TABLE staff_sessions")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0014 / 0019: `staff_passkeys` was already dropped by 0019.
    sqlx::raw_sql("DROP TABLE IF EXISTS staff_passkeys")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0006: no staff accounts and no actor ids yet.
    sqlx::raw_sql(
        "DROP TABLE staff_account_events; DROP TABLE staff_accounts; \
         ALTER TABLE moderation_events DROP COLUMN actor_id",
    )
    .execute(s.pool())
    .await
    .unwrap();
    // Undo 0008 and 0009: no staff access log and no sealed copies yet (the
    // index 0009 adds went with `origin_records`).
    sqlx::raw_sql(
        "DROP TABLE satisfaction_receipts; DROP TABLE anonymous_satisfaction_buckets; DROP TABLE content_translations; DROP TABLE staff_access_log_reviews; DROP TABLE staff_access_log; DROP TABLE sealed_items",
    )
    .execute(s.pool())
    .await
    .unwrap();
    // Undo 0012: no stored kept time yet.
    sqlx::raw_sql("DROP TABLE scheduler_clock")
        .execute(s.pool())
        .await
        .unwrap();
    // Undo 0011: no requests from authorities yet (the representative's mark,
    // the two new staff events and `sealed_items.hold_only` went with their
    // tables above; dropping the register drops its triggers).
    sqlx::raw_sql(
        "DROP TABLE disclosure_register; DROP TABLE disclosure_items; DROP TABLE disclosure_cases; \
         DROP TABLE hold_items; DROP TABLE preservation_holds",
    )
    .execute(s.pool())
    .await
    .unwrap();
    // Undo 0010: no consent columns yet.
    sqlx::raw_sql(
        "ALTER TABLE users DROP COLUMN sensitive_consent_at; \
         ALTER TABLE users DROP COLUMN consent_version",
    )
    .execute(s.pool())
    .await
    .unwrap();
    // Undo 0013: no session-expiry stamp yet.
    sqlx::raw_sql(
        "DROP INDEX idx_users_sessions_expired_at; ALTER TABLE users DROP COLUMN sessions_expired_at",
    )
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query("DELETE FROM _hz_schema_migrations WHERE version >= 2")
        .execute(s.pool())
        .await
        .unwrap();
    // A v1 row with a legacy session digest and an IP trace (0004 empties it).
    sqlx::query("UPDATE users SET session_token_hash = $1, recent_ips = $2 WHERE id = $3")
        .bind(legacy.as_str())
        .bind(r#"[{"ip":"198.51.100.77","at":"2026-01-05T09:00:00Z"}]"#)
        .bind(user.id.as_str())
        .execute(s.pool())
        .await
        .unwrap();
    assert_eq!(s.schema_version().await.unwrap(), 1);

    assert_eq!(s.run_migrations().await.unwrap(), 27);
    for (table, column) in hz_storage::testing::text_columns(&s).await.unwrap() {
        for value in hz_storage::testing::text_values(&s, &table, &column)
            .await
            .unwrap()
        {
            assert!(
                !value.contains("198.51.100.77"),
                "the old IP trace survived in {table}.{column}"
            );
        }
    }
    s.revoke_staff_token("rebuilt", mins(60)).await.unwrap();
    let (found, session) = s
        .resolve_session(&legacy, t0())
        .await
        .unwrap()
        .expect("legacy session migrated");
    assert_eq!(found.id, user.id);
    assert_eq!(session.client, SessionClient::Other);
    assert_eq!(session.created_at, user.created_at);
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM users WHERE session_token_hash IS NOT NULL"
        )
        .await,
        0,
        "the legacy column is cleared"
    );
    assert!(s.verify_data_contract().await.unwrap().ok);
}

/// Migration 0005 lets sessions and origin records say `winui`, and keeps
/// every row a v4 database already had: signed-in devices stay signed in.
async fn upgrade_to_v5_keeps_sessions_and_origins(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 4);
    // This build writes `moderation_events.actor_id` (schema 6): the v4 table
    // gets the column for the setup writes below and loses it again before
    // the runner starts, so the upgrade starts from a true v4 shape.
    sqlx::raw_sql("ALTER TABLE moderation_events ADD COLUMN actor_id TEXT")
        .execute(s.pool())
        .await
        .unwrap();
    // Likewise `origin_records.os_family` (schema 7): added for the setup
    // writes, and before the runner starts the row gets the `os` text a v4
    // server wrote and the column goes again.
    sqlx::raw_sql("ALTER TABLE origin_records ADD COLUMN os_family TEXT")
        .execute(s.pool())
        .await
        .unwrap();
    with_stamp_column(&s).await;
    let maui = digest();
    let user = s
        .create_user_with_session(
            NewUser {
                session_token_hash: maui.clone(),
                ..new_user_input()
            },
            SessionClient::Maui,
            t0(),
        )
        .await
        .unwrap();
    let letter = hz_storage::testing::create_submitted_letter(
        &s,
        &user.id,
        hz_core::RiskLevel::Normal,
        t0(),
    )
    .await;
    let before = s
        .list_origin_records(hz_core::OriginTargetType::Letter, &letter.id)
        .await
        .unwrap();
    assert_eq!(before.len(), 1);
    // v4 refuses the new kind.
    assert!(
        s.create_session(&user.id, &digest(), SessionClient::Winui, mins(1))
            .await
            .is_err()
    );

    sqlx::raw_sql("ALTER TABLE moderation_events DROP COLUMN actor_id")
        .execute(s.pool())
        .await
        .unwrap();
    assert_eq!(
        before[0].os_family,
        Some(hz_core::OsFamily::Windows),
        "what the setup wrote"
    );
    sqlx::raw_sql(
        "UPDATE origin_records SET os = 'Windows'; \
         ALTER TABLE origin_records DROP COLUMN os_family",
    )
    .execute(s.pool())
    .await
    .unwrap();
    without_stamp_column(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    let (found, session) = s
        .resolve_session(&maui, mins(2))
        .await
        .unwrap()
        .expect("the v4 session survived");
    assert_eq!(found.id, user.id);
    assert_eq!(session.client, SessionClient::Maui);
    assert_eq!(
        s.list_origin_records(hz_core::OriginTargetType::Letter, &letter.id)
            .await
            .unwrap(),
        before,
        "the v4 origin record is unchanged (0007 keeps the family of its OS)"
    );
    let winui = digest();
    let added = s
        .create_session(&user.id, &winui, SessionClient::Winui, mins(3))
        .await
        .unwrap();
    assert_eq!(added.client, SessionClient::Winui);
    assert_eq!(
        s.resolve_session(&winui, mins(4))
            .await
            .unwrap()
            .unwrap()
            .1
            .client,
        SessionClient::Winui
    );
    let draft = s
        .create_draft(
            hz_storage::testing::draft_input(&user.id, hz_core::RiskLevel::Normal),
            mins(5),
        )
        .await
        .unwrap();
    let confirmed = s
        .confirm_draft(
            hz_storage::ConfirmDraft {
                author_id: user.id.clone(),
                letter_id: draft.id,
                raw_text: None,
                processed_text: draft.processed_text,
                risk_level: hz_core::RiskLevel::Normal,
                origin: hz_storage::NewOriginRecord {
                    client: SessionClient::Winui,
                    os_family: Some(hz_core::OsFamily::Windows),
                    ..hz_storage::testing::origin_input(&user.id, mins(5))
                },
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            mins(5),
        )
        .await
        .unwrap();
    let origin = s
        .list_origin_records(hz_core::OriginTargetType::Letter, &confirmed.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(origin.client, SessionClient::Winui);
    assert_eq!(origin.os_family, Some(hz_core::OsFamily::Windows));
    assert!(s.verify_data_contract().await.unwrap().ok);
}

/// The origin rows a v6 server wrote, as (id, device model, OS text).
const V6_ORIGINS: &[(&str, Option<&str>, Option<&str>)] = &[
    ("o-android", Some("samsung SM-S918N"), Some("Android 14")),
    ("o-ios", None, Some("iOS")),
    ("o-ipados", Some("iPad"), Some("iPadOS 18.1")),
    ("o-windows", Some("LENOVO 21AH"), Some("Windows 11")),
    ("o-windows-upper", None, Some("WINDOWS")),
    ("o-macos", None, Some("macOS 14.5")),
    ("o-linux", None, Some("Linux")),
    ("o-chromeos", None, Some("Chrome OS")),
    ("o-chromium", None, Some("Chromium OS 130")),
    ("o-other", Some("HUAWEI Mate 60"), Some("HarmonyOS 4")),
    ("o-padded", None, Some("  Android 15 ")),
    ("o-blank", Some("Pixel 9"), Some("   ")),
    ("o-none", Some("Pixel 9"), None),
];

/// Migration 0007 keeps every origin record, turns its OS text into the OS
/// family (the same rule as `OsFamily::from_os_name`), removes the device
/// model and the exact OS, and lets a record be for a comment.
async fn upgrade_to_v7_keeps_origin_records(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 6);
    let insert = "INSERT INTO origin_records (id, target_type, target_id, user_id, collected_at, client, \
         device_model, os, asn, asn_name, seal_state, sealed, seal_signer, seal_recipients, content_sha256, \
         tier, troubling_since, troubling_reason) \
         VALUES ($1, $2, $3, 'user-1', $4, 'maui', $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)";
    for (n, (id, model, os)) in V6_ORIGINS.iter().enumerate() {
        // The first row is sealed, troubling and carries an ASN: every other
        // column must survive the rebuild.
        let first = n == 0;
        sqlx::query(insert)
            .bind(*id)
            .bind(if n % 2 == 0 { "LETTER" } else { "REPLY" })
            .bind(format!("target-{id}"))
            .bind((t0() + chrono::Duration::minutes(n as i64)).timestamp_millis())
            .bind(*model)
            .bind(*os)
            .bind(first.then_some(64_512_i64))
            .bind(first.then_some("EXAMPLE-AS"))
            .bind(if first { "SEALED" } else { "NO_KEY" })
            .bind(
                first.then_some("-----BEGIN PGP MESSAGE-----\nsealed\n-----END PGP MESSAGE-----\n"),
            )
            .bind(first.then(|| "A".repeat(40)))
            .bind(first.then(|| format!("{},{}", "B".repeat(40), "C".repeat(40))))
            .bind("ab".repeat(32))
            .bind(if first { "TROUBLING" } else { "ORDINARY" })
            .bind(first.then(|| mins(90).timestamp_millis()))
            .bind(first.then_some("reported"))
            .execute(s.pool())
            .await
            .unwrap();
    }
    // v6 knows no comment records.
    let comment = "INSERT INTO origin_records (id, target_type, target_id, user_id, collected_at, client, \
         seal_state, content_sha256) VALUES ('o-comment', 'COMMENT', 'comment-1', 'user-1', 0, 'web', 'NO_KEY', 'x')";
    assert!(sqlx::query(comment).execute(s.pool()).await.is_err());

    // Up to 16 only: 0017 (the seal reset) would delete the sealed record.
    assert_eq!(
        hz_storage::testing::migrate_until(&s, 16).await.unwrap(),
        16
    );

    for (n, (id, _, os)) in V6_ORIGINS.iter().enumerate() {
        let kind = if n % 2 == 0 {
            hz_core::OriginTargetType::Letter
        } else {
            hz_core::OriginTargetType::Reply
        };
        let records = s
            .list_origin_records(kind, &format!("target-{id}"))
            .await
            .unwrap();
        assert_eq!(records.len(), 1, "{id}");
        let record = &records[0];
        assert_eq!(record.id, *id);
        assert_eq!(
            record.os_family,
            os.and_then(hz_core::OsFamily::from_os_name),
            "{id}: the SQL rule and OsFamily::from_os_name agree"
        );
        assert_eq!(record.user_id, "user-1");
        assert_eq!(record.client, SessionClient::Maui);
        assert_eq!(
            record.collected_at,
            t0() + chrono::Duration::minutes(n as i64)
        );
        assert_eq!(record.content_sha256, "ab".repeat(32));
        if n == 0 {
            assert_eq!(record.seal_state, hz_core::SealState::Sealed);
            assert!(record.sealed.as_deref().unwrap().contains("sealed"));
            assert_eq!(record.seal_signer, Some("A".repeat(40)));
            assert_eq!(record.seal_recipients, ["B".repeat(40), "C".repeat(40)]);
            assert_eq!(record.tier, hz_core::OriginTier::Troubling);
            assert_eq!(record.troubling_since, Some(mins(90)));
            assert_eq!(record.troubling_reason.as_deref(), Some("reported"));
        } else {
            assert_eq!(record.seal_state, hz_core::SealState::NoKey);
            assert!(record.sealed.is_none() && record.seal_recipients.is_empty());
            assert_eq!(record.tier, hz_core::OriginTier::Ordinary);
            assert!(record.troubling_since.is_none());
        }
    }
    let family = |id: &'static str| {
        let s = s.clone();
        async move {
            let rows = sqlx::query("SELECT os_family FROM origin_records WHERE id = $1")
                .bind(id)
                .fetch_all(s.pool())
                .await
                .unwrap();
            use sqlx::Row;
            rows[0].try_get::<Option<String>, _>("os_family").unwrap()
        }
    };
    assert_eq!(family("o-android").await.as_deref(), Some("android"));
    assert_eq!(family("o-windows-upper").await.as_deref(), Some("windows"));
    assert_eq!(family("o-chromium").await.as_deref(), Some("chromeos"));
    assert_eq!(family("o-other").await.as_deref(), Some("other"));
    assert_eq!(family("o-padded").await.as_deref(), Some("android"));
    assert_eq!(family("o-blank").await, None);
    assert_eq!(family("o-none").await, None);

    // The model and the exact OS are gone: no such column, no such text.
    let columns = hz_storage::testing::text_columns(&s).await.unwrap();
    for gone in ["device_model", "os"] {
        assert!(
            !columns
                .iter()
                .any(|(table, column)| table == "origin_records" && column == gone),
            "origin_records.{gone} is still there"
        );
    }
    for (table, column) in &columns {
        for value in hz_storage::testing::text_values(&s, table, column)
            .await
            .unwrap()
        {
            for clear in [
                "SM-S918N",
                "LENOVO",
                "HUAWEI",
                "Pixel 9",
                "Android 14",
                "HarmonyOS",
            ] {
                assert!(
                    !value.contains(clear),
                    "{clear} survived in {table}.{column}"
                );
            }
        }
    }

    // v7 takes comment records, and only the listed OS families.
    sqlx::query(comment).execute(s.pool()).await.unwrap();
    let comments = s
        .list_origin_records(hz_core::OriginTargetType::Comment, "comment-1")
        .await
        .unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].os_family, None);
    for (value, accepted) in [
        ("android", true),
        ("chromeos", true),
        ("Android", false),
        ("beos", false),
    ] {
        let result = sqlx::query("UPDATE origin_records SET os_family = $1 WHERE id = 'o-comment'")
            .bind(value)
            .execute(s.pool())
            .await;
        assert_eq!(result.is_ok(), accepted, "{value}");
    }
    // 0017 deletes the pre-reset sealed record (no preservation request
    // covers it); the schema then matches this build.
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);
    // The purge still finds its rows (the indexes were rebuilt with the table).
    assert_eq!(
        s.purge_origin_records(t0() + chrono::Duration::days(1))
            .await
            .unwrap(),
        V6_ORIGINS.len() as u64,
        "every ORDINARY record (the comment one included), not the TROUBLING one"
    );
    let sealed = s
        .list_origin_records(
            hz_core::OriginTargetType::Letter,
            &format!("target-{}", V6_ORIGINS[0].0),
        )
        .await
        .unwrap();
    assert!(sealed.is_empty());
}

mod upgrade_to_v7_keeps_origin_records {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(6).await;
        super::upgrade_to_v7_keeps_origin_records(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(6).await {
            Some(storage) => {
                super::upgrade_to_v7_keeps_origin_records(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v7_keeps_origin_records::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

mod upgrade_to_v5_keeps_sessions_and_origins {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(4).await;
        super::upgrade_to_v5_keeps_sessions_and_origins(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(4).await {
            Some(storage) => {
                super::upgrade_to_v5_keeps_sessions_and_origins(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v5_keeps_sessions_and_origins::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

async fn staff_access_log_crud_filters_and_purge(s: SqlStorage) {
    let e1 = s
        .record_staff_access(NewStaffAccessLog {
            staff_id: "staff-1".into(),
            login_id: "alice".into(),
            accessed_at: t0(),
            client_ip: "203.0.113.10".into(),
            task: "GET /api/v1/admin/letters/{id}".into(),
            target_kind: Some("LETTER".into()),
            target_id: Some("let-1".into()),
            target_user_id: Some("usr-1".into()),
            outcome: AccessLogOutcome::Allowed,
        })
        .await
        .unwrap();
    let _e2 = s
        .record_staff_access(NewStaffAccessLog {
            staff_id: "staff-1".into(),
            login_id: "alice".into(),
            accessed_at: t0(),
            client_ip: "203.0.113.10".into(),
            task: "GET /api/v1/admin/access-log".into(),
            target_kind: None,
            target_id: None,
            target_user_id: None,
            outcome: AccessLogOutcome::Denied,
        })
        .await
        .unwrap();
    let e3 = s
        .record_staff_access(NewStaffAccessLog {
            staff_id: "staff-2".into(),
            login_id: "bob".into(),
            accessed_at: mins(30),
            client_ip: "2001:db8::42".into(),
            task: "POST /api/v1/admin/moderate".into(),
            target_kind: Some("REPLY".into()),
            target_id: Some("rep-2".into()),
            target_user_id: Some("usr-2".into()),
            outcome: AccessLogOutcome::NotFound,
        })
        .await
        .unwrap();

    // All entries newest-first with deterministic sequence tiebreak.
    let all = s
        .list_staff_access_logs(StaffAccessLogQuery {
            page: 0,
            page_size: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(all.total_count, 3);
    assert_eq!(all.rows.len(), 2);
    assert_eq!(all.rows[0].id, e3.id);
    assert_eq!(all.rows[1].task, "GET /api/v1/admin/access-log");

    let page2 = s
        .list_staff_access_logs(StaffAccessLogQuery {
            page: 1,
            page_size: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page2.total_count, 3);
    assert_eq!(page2.rows.len(), 1);
    assert_eq!(page2.rows[0].id, e1.id);

    // Filter by login_id (case-insensitive normalization) + window.
    let filtered = s
        .list_staff_access_logs(StaffAccessLogQuery {
            login_id: Some("ALICE".into()),
            from: Some(t0()),
            to: Some(mins(10)),
            page: 0,
            page_size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(filtered.total_count, 2);

    // Invalid outcome rejected by CHECK constraint.
    assert!(
        sqlx::query(
            "INSERT INTO staff_access_log (id, staff_id, login_id, accessed_at, client_ip, task, outcome) \
             VALUES ('bad-log', 's1', 'alice', 0, '127.0.0.1', 'GET /x', 'BOGUS')",
        )
        .execute(s.pool())
        .await
        .is_err()
    );

    // Append-only review marks survive log purge.
    let r1 = s
        .create_staff_access_log_review(NewStaffAccessLogReview {
            staff_id: "staff-1".into(),
            login_id: "alice".into(),
            reviewed_at: mins(40),
            note: Some("  monthly check  ".into()),
        })
        .await
        .unwrap();
    assert_eq!(r1.note.as_deref(), Some("monthly check"));

    let purged = s.purge_staff_access_logs(mins(1)).await.unwrap();
    assert_eq!(purged, 2);

    let after = s
        .list_staff_access_logs(StaffAccessLogQuery {
            page: 0,
            page_size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(after.total_count, 1);
    assert_eq!(after.rows[0].id, e3.id);

    let reviews = s.list_staff_access_log_reviews(10).await.unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].id, r1.id);
}

/// Migration 0008 preserves every v7 row and adds `staff_access_log` +
/// `staff_access_log_reviews`.
async fn upgrade_to_v8_keeps_data_and_adds_staff_access_log(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 7);
    with_stamp_column(&s).await;
    let user = s
        .create_user_with_session(new_user_input(), SessionClient::Web, t0())
        .await
        .unwrap();
    let letter = hz_storage::testing::create_submitted_letter(
        &s,
        &user.id,
        hz_core::RiskLevel::Normal,
        t0(),
    )
    .await;

    without_stamp_column(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);
    assert_eq!(
        s.get_letter(&letter.id).await.unwrap().unwrap().id,
        letter.id
    );

    staff_access_log_crud_filters_and_purge(s).await;
}

mod upgrade_to_v8_keeps_data_and_adds_staff_access_log {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(7).await;
        super::upgrade_to_v8_keeps_data_and_adds_staff_access_log(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(7).await {
            Some(storage) => {
                super::upgrade_to_v8_keeps_data_and_adds_staff_access_log(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v8_keeps_data_and_adds_staff_access_log::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

async fn upgrade_to_v9_keeps_data_and_adds_sealed_items(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 8);
    with_stamp_column(&s).await;
    let user = s
        .create_user_with_session(new_user_input(), SessionClient::Web, t0())
        .await
        .unwrap();
    let ordinary = hz_storage::testing::create_submitted_letter(
        &s,
        &user.id,
        hz_core::RiskLevel::Normal,
        t0(),
    )
    .await;
    let troubling = hz_storage::testing::create_submitted_letter(
        &s,
        &user.id,
        hz_core::RiskLevel::High,
        mins(1),
    )
    .await;

    without_stamp_column(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);
    assert_eq!(
        s.get_letter(&ordinary.id).await.unwrap().unwrap().id,
        ordinary.id
    );
    assert_eq!(
        s.get_letter(&troubling.id).await.unwrap().unwrap().id,
        troubling.id
    );

    let ord_origin = s
        .list_origin_records(hz_core::OriginTargetType::Letter, &ordinary.id)
        .await
        .unwrap();
    assert_eq!(ord_origin.len(), 1);
    assert_eq!(ord_origin[0].tier, hz_core::OriginTier::Ordinary);
    assert_eq!(ord_origin[0].troubling_since, None);

    let tr_origin = s
        .list_origin_records(hz_core::OriginTargetType::Letter, &troubling.id)
        .await
        .unwrap();
    assert_eq!(tr_origin.len(), 1);
    assert_eq!(tr_origin[0].tier, hz_core::OriginTier::Troubling);
    assert_eq!(
        tr_origin[0].troubling_reason.as_deref(),
        Some(hz_core::moderation::troubling_reason::LETTER_CONFIRMED_HIGH_RISK)
    );

    assert!(
        !s.letter_retention_info(&ordinary.id, 12)
            .await
            .unwrap()
            .retained_on_delete
    );
    assert!(
        s.letter_retention_info(&troubling.id, 12)
            .await
            .unwrap()
            .retained_on_delete
    );

    let outcome = s
        .delete_letter_with_seal(
            &user.id,
            &troubling.id,
            mins(5),
            Some(Box::new(|input| {
                let sha = hz_core::crypto::sha256_hex(input.raw_text.as_bytes());
                Ok(Some(hz_storage::SealedCopyPayload {
                    sealed: format!("v9-sealed:{}", input.item_id),
                    seal_signer: Some("SIGNER-V9".into()),
                    seal_recipients: vec!["RECIP-V9".into()],
                    content_sha256: sha,
                    raw_sealed: input.raw_sealed,
                }))
            })),
        )
        .await
        .unwrap();
    let item_id = match outcome {
        hz_storage::DeleteLetterOutcome::TroublingSealed { item_id } => item_id,
        other => panic!("expected TroublingSealed, got {other:?}"),
    };
    let items = s.list_sealed_items(10).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, item_id);
    assert_eq!(items[0].target_type, hz_core::SealedCopyTargetType::Letter);
    assert_eq!(items[0].letter_id, troubling.id);

    assert!(
        sqlx::query(
            "INSERT INTO sealed_items (id, target_type, letter_id, user_id, troubling_since, troubling_reason, sealed, content_sha256, created_at) \
             VALUES ('bad-item', 'BOGUS', 'l1', 'u1', 0, 'LETTER_REJECTED', 'cipher', '00', 0)",
        )
        .execute(s.pool())
        .await
        .is_err()
    );
}

mod upgrade_to_v9_keeps_data_and_adds_sealed_items {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(8).await;
        super::upgrade_to_v9_keeps_data_and_adds_sealed_items(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(8).await {
            Some(storage) => {
                super::upgrade_to_v9_keeps_data_and_adds_sealed_items(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v9_keeps_data_and_adds_sealed_items::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

/// Migration 0010 keeps every v9 user (without a consent: nobody was asked
/// before) and lets a new user carry theirs.
async fn upgrade_to_v10_keeps_users_and_adds_consent(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 9);
    with_stamp_column(&s).await;
    let web = digest();
    let old = s
        .create_user_with_session(
            NewUser {
                session_token_hash: web.clone(),
                ..new_user_input()
            },
            SessionClient::Web,
            t0(),
        )
        .await
        .unwrap();
    let letter =
        hz_storage::testing::create_submitted_letter(&s, &old.id, hz_core::RiskLevel::Normal, t0())
            .await;
    // v9 has nowhere to keep a consent, and a user is never created without
    // the consent that was given: the whole creation is refused.
    assert!(
        s.create_user_with_session(
            hz_storage::testing::consented_user_input(),
            SessionClient::Web,
            t0(),
        )
        .await
        .is_err()
    );
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM users").await, 1);
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM user_sessions").await,
        1
    );

    without_stamp_column(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);

    let (found, session) = s
        .resolve_session(&web, mins(1))
        .await
        .unwrap()
        .expect("the v9 session survived");
    assert_eq!(found, old, "the v9 user is unchanged");
    assert_eq!(
        (found.sensitive_consent_at, found.consent_version.clone()),
        (None, None),
        "an older account has no recorded consent"
    );
    assert_eq!(session.client, SessionClient::Web);
    assert_eq!(
        s.get_letter(&letter.id).await.unwrap().unwrap().id,
        letter.id
    );

    let consented = s
        .create_user_with_session(
            hz_storage::testing::consented_user_input(),
            SessionClient::Maui,
            mins(2),
        )
        .await
        .unwrap();
    assert_eq!(consented.sensitive_consent_at, Some(mins(2)));
    assert_eq!(
        consented.consent_version.as_deref(),
        Some(hz_core::SENSITIVE_CONSENT_VERSION)
    );
    let stored = s.get_user(&consented.id).await.unwrap();
    assert_eq!(stored, Some(consented));

    // The v9 origin record is listed in the person's own records.
    let records = s.user_records(&old.id, 0).await.unwrap();
    assert_eq!(records.origins.len(), 1);
    assert_eq!(records.origins[0].target_id, letter.id);
    assert_eq!(
        records.origins[0].letter_id.as_deref(),
        Some(letter.id.as_str())
    );
    assert!(!records.origins_truncated);
    assert!(records.sealed_copies.is_empty());
}

mod upgrade_to_v10_keeps_users_and_adds_consent {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(9).await;
        super::upgrade_to_v10_keeps_users_and_adds_consent(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(9).await {
            Some(storage) => {
                super::upgrade_to_v10_keeps_users_and_adds_consent(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v10_keeps_users_and_adds_consent::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
