//! Users & sessions (incl. the zero-plaintext privacy scan), staff read models,
//! settings, crisis-resource seed, data-contract verification and the
//! migration runner.

#[macro_use]
mod common;

use std::collections::BTreeSet;

use chrono::Duration;
use common::*;
use hz_core::compliance::IncidentTargetType;
use hz_core::crypto::{
    generate_migration_code, generate_session_token, hash_session_token, normalize_migration_code,
};
use hz_core::{
    AgeRange, LetterStatus, OriginTargetType, OriginTier, OsFamily, ReplyStatus, ReplyType,
    RiskLevel, SealState, StaffRole,
};
use hz_storage::migrate;
use hz_storage::seed::{seed_demo_data, seed_support_resources_if_empty};
use hz_storage::testing::{self, draft_input, new_user_input};
use hz_storage::{
    AdminLetterQuery, AdminListOrder, AdminReplyQuery, AiUsageMonth, ConfirmDraft, EngineKind,
    LetterAttention, ModerateLetter, ModerationLogQuery, NewUser, OriginSummary,
    OverrideLetterRisk, PreferencesPatch, RestoreBlockedLetter, SessionClient, SettingsAudit,
    SqlStorage, StorageEngine, StorageError, SupportResourceInput, SupportResourceOrder,
};

dual!(
    sessions_and_credentials,
    preferences_and_suspension,
    origin_records_follow_letters_and_replies,
    origin_purge_keeps_troubling_records,
    origin_records_follow_comments,
    origin_stats_count_by_seal_state,
    privacy_no_plaintext_credentials_at_rest,
    admin_letter_list_filters_and_paging,
    unsent_letters_are_unknown_to_staff,
    peer_letters_are_approved_only_at_normal,
    letters_that_need_a_person_come_first,
    replies_that_need_a_person_come_first,
    admin_reply_list_and_details,
    dashboard_users_and_calendar,
    compliance_candidates_and_incident_sources,
    settings_round_trip,
    support_resources_seed_and_boundary,
    data_contract_verifies,
    data_contract_detects_drift,
    migration_checksum_tamper_is_refused,
    demo_seed_stores_only_hashes,
    origin_purge_waits_for_an_outside_writer,
    concurrent_resource_seeds_insert_once,
    admin_tag_filter_folds_unicode_case,
    ai_usage_adds_up_month_by_month,
);

async fn sessions_and_credentials(s: SqlStorage) {
    let input = new_user_input();
    let created = s.create_user(input.clone(), t0()).await.unwrap();
    assert!(
        created.anonymous_handle.starts_with("Letter ") && created.anonymous_handle.len() == 12
    );
    assert_eq!(created.trust_score, 50);
    assert_eq!(created.created_at, t0());
    assert_eq!(s.get_user(&created.id).await.unwrap().unwrap(), created);
    assert!(s.get_user("missing").await.unwrap().is_none());

    let by_session = s
        .find_user_by_session_hash(&input.session_token_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_session.id, created.id);
    let by_code = s
        .find_user_by_migration_hash(&input.migration_code_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_code.id, created.id);
    assert!(s.find_user_by_session_hash("").await.unwrap().is_none());

    s.set_session_token_hash(&created.id, None).await.unwrap();
    assert!(
        s.find_user_by_session_hash(&input.session_token_hash)
            .await
            .unwrap()
            .is_none(),
        "logout revokes"
    );
    let next_token = hash_session_token(&generate_session_token());
    s.set_session_token_hash(&created.id, Some(&next_token))
        .await
        .unwrap();
    assert_eq!(
        s.find_user_by_session_hash(&next_token)
            .await
            .unwrap()
            .unwrap()
            .id,
        created.id
    );
    let missing = s.set_session_token_hash("missing", Some("x")).await;
    assert!(
        matches!(missing, Err(StorageError::NotFound)),
        "{missing:?}"
    );

    s.rotate_migration_code(&created.id, "rotated-code-hash", mins(1))
        .await
        .unwrap();
    assert!(
        s.find_user_by_migration_hash(&input.migration_code_hash)
            .await
            .unwrap()
            .is_none(),
        "old code dies"
    );
    assert_eq!(
        s.find_user_by_migration_hash("rotated-code-hash")
            .await
            .unwrap()
            .unwrap()
            .id,
        created.id
    );
    let unknown = s.rotate_migration_code("missing", "h", mins(1)).await;
    assert!(
        matches!(unknown, Err(StorageError::NotFound)),
        "{unknown:?}"
    );

    // Hash collisions are conflicts, never silent overwrites.
    let other = s.create_user(new_user_input(), t0()).await.unwrap();
    let taken = s.set_session_token_hash(&other.id, Some(&next_token)).await;
    assert!(matches!(taken, Err(StorageError::Conflict(_))), "{taken:?}");
    let invalid = s
        .create_user(
            NewUser {
                language: "fr_FR".into(),
                ..new_user_input()
            },
            t0(),
        )
        .await;
    assert!(
        matches!(invalid, Err(StorageError::Validation { .. })),
        "{invalid:?}"
    );
}

async fn preferences_and_suspension(s: SqlStorage) {
    let member = user(&s).await;
    let updated = s
        .update_preferences(
            &member.id,
            PreferencesPatch {
                language: Some("en_US".into()),
                theme_preference: Some("dark".into()),
                preferred_reply_type: Some(ReplyType::Advice),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (
            updated.language.as_str(),
            updated.theme_preference.as_str(),
            updated.preferred_reply_type
        ),
        ("en_US", "dark", ReplyType::Advice)
    );
    let partial = s
        .update_preferences(
            &member.id,
            PreferencesPatch {
                language: Some("zh_CN".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (partial.language.as_str(), partial.theme_preference.as_str()),
        ("zh_CN", "dark")
    );
    let bad_theme = s
        .update_preferences(
            &member.id,
            PreferencesPatch {
                theme_preference: Some("dim".into()),
                ..Default::default()
            },
        )
        .await;
    assert!(
        matches!(bad_theme, Err(StorageError::Validation { .. })),
        "{bad_theme:?}"
    );
    let unknown = s
        .update_preferences("missing", PreferencesPatch::default())
        .await;
    assert!(
        matches!(unknown, Err(StorageError::NotFound)),
        "{unknown:?}"
    );

    let suspended = s
        .suspend_user(
            &member.id,
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(1),
        )
        .await
        .unwrap();
    assert_eq!(suspended.suspended_at, Some(mins(1)));
    let still = s
        .suspend_user(
            &member.id,
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(2),
        )
        .await
        .unwrap();
    assert_eq!(
        still.suspended_at,
        Some(mins(1)),
        "the first suspension time is kept"
    );
    let restored = s
        .unsuspend_user(
            &member.id,
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(3),
        )
        .await
        .unwrap();
    assert!(restored.suspended_at.is_none());
    let unknown = s
        .unsuspend_user(
            "missing",
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(3),
        )
        .await;
    assert!(
        matches!(unknown, Err(StorageError::NotFound)),
        "{unknown:?}"
    );
}

/// Confirming a letter and submitting a reply each write one origin row in
/// the same transaction; a refused write leaves no row and no letter change.
async fn origin_records_follow_letters_and_replies(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let open = approved(&s, &author.id).await;
    let records = s
        .list_origin_records(OriginTargetType::Letter, &open.id)
        .await
        .unwrap();
    assert_eq!(records.len(), 1, "{records:?}");
    let letter_origin = &records[0];
    assert_eq!(letter_origin.target_type, OriginTargetType::Letter);
    assert_eq!(letter_origin.user_id, author.id);
    assert_eq!(letter_origin.collected_at, t0());
    assert_eq!(letter_origin.client, SessionClient::Web);
    assert_eq!(letter_origin.os_family, Some(OsFamily::Windows));
    assert_eq!(letter_origin.seal_state, SealState::NoKey);
    assert!(letter_origin.sealed.is_none() && letter_origin.seal_recipients.is_empty());
    assert_eq!(letter_origin.tier, OriginTier::Ordinary);
    assert!(letter_origin.troubling_since.is_none());

    let reply = reply_as(&s, &open.id, &responder.id, mins(2)).await;
    let records = s
        .list_origin_records(OriginTargetType::Reply, &reply.id)
        .await
        .unwrap();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].user_id, responder.id);
    assert_eq!(records[0].collected_at, mins(2));
    assert!(
        s.list_origin_records(OriginTargetType::Letter, &reply.id)
            .await
            .unwrap()
            .is_empty(),
        "the target type is part of the key"
    );

    // A sealed record keeps the armored text, the signer and both recipients.
    let draft = s
        .create_draft(draft_input(&author.id, RiskLevel::Normal), mins(3))
        .await
        .unwrap();
    let mut sealed = testing::origin_input(&author.id, mins(3));
    sealed.seal_state = SealState::Sealed;
    sealed.os_family = Some(OsFamily::Android);
    sealed.sealed = Some(
        "-----BEGIN 46HZ SEALED RECORD V4-----\n...\n-----END 46HZ SEALED RECORD V4-----\n".into(),
    );
    sealed.seal_signer = Some("A".repeat(64));
    sealed.seal_recipients = vec!["B".repeat(64), "C".repeat(64)];
    let confirm = |origin| ConfirmDraft {
        author_id: author.id.clone(),
        letter_id: draft.id.clone(),
        raw_text: None,
        processed_text: draft.processed_text.clone(),
        risk_level: RiskLevel::Normal,
        origin,
        edit_sealed: None,
        mask_state: None,
        pending_text: None,
    };

    // Refused writes: `sealed` without SEALED, and another user's origin.
    let mut half = sealed.clone();
    half.sealed = None;
    let refused = s.confirm_draft(confirm(half), mins(3)).await;
    assert!(
        matches!(refused, Err(StorageError::Validation { .. })),
        "{refused:?}"
    );
    let mut foreign = sealed.clone();
    foreign.user_id = responder.id.clone();
    let refused = s.confirm_draft(confirm(foreign), mins(3)).await;
    assert!(
        matches!(refused, Err(StorageError::Validation { .. })),
        "{refused:?}"
    );
    assert_eq!(
        s.get_letter(&draft.id).await.unwrap().unwrap().status,
        LetterStatus::Draft,
        "a refused origin rolls the confirm back"
    );
    assert!(
        s.list_origin_records(OriginTargetType::Letter, &draft.id)
            .await
            .unwrap()
            .is_empty()
    );

    s.confirm_draft(confirm(sealed.clone()), mins(3))
        .await
        .unwrap();
    let records = s
        .list_origin_records(OriginTargetType::Letter, &draft.id)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].seal_state, SealState::Sealed);
    assert_eq!(records[0].sealed, sealed.sealed);
    assert_eq!(records[0].seal_signer, sealed.seal_signer);
    assert_eq!(records[0].seal_recipients, sealed.seal_recipients);
    assert_eq!(records[0].content_sha256, sealed.content_sha256);

    // The admin user list shows each user's newest record only.
    let users = s.list_users(0).await.unwrap();
    let row = |id: &str| {
        users
            .iter()
            .find(|u| u.id == id)
            .unwrap()
            .latest_origin
            .clone()
    };
    assert_eq!(
        row(&author.id),
        Some(OriginSummary {
            collected_at: mins(3),
            client: SessionClient::Web,
            os_family: Some(OsFamily::Android),
            seal_state: SealState::Sealed,
            tier: hz_core::OriginTier::Ordinary,
            troubling_since: None,
            troubling_reason: None,
        })
    );
    assert_eq!(row(&responder.id).map(|o| o.collected_at), Some(mins(2)));
    let quiet = user(&s).await;
    let users = s.list_users(0).await.unwrap();
    assert!(
        users
            .iter()
            .find(|u| u.id == quiet.id)
            .unwrap()
            .latest_origin
            .is_none()
    );
}

/// Daemon 3 deletes ORDINARY records collected strictly before the cutoff, in
/// batches, and never a TROUBLING one.
async fn origin_purge_keeps_troubling_records(s: SqlStorage) {
    let member = user(&s).await;
    let mut tx = s.pool().begin().await.unwrap();
    for n in 0..1204i64 {
        let tier = if n % 400 == 0 {
            "TROUBLING"
        } else {
            "ORDINARY"
        };
        sqlx::query(
            "INSERT INTO origin_records (id, target_type, target_id, user_id, collected_at, client, \
             seal_state, content_sha256, tier) VALUES ($1, 'LETTER', $2, $3, $4, 'web', 'NO_KEY', $5, $6)",
        )
        .bind(format!("origin{n:05}"))
        .bind(format!("letter{n:05}"))
        .bind(member.id.as_str())
        .bind((t0() - Duration::days(200) + Duration::minutes(n)).timestamp_millis())
        .bind("0".repeat(64))
        .bind(tier)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let fresh = testing::create_submitted_letter(&s, &member.id, RiskLevel::Normal, t0()).await;

    let cutoff = t0() - Duration::days(90);
    assert_eq!(
        s.purge_origin_records(cutoff).await.unwrap(),
        1200,
        "every ORDINARY record before the cutoff, over several batches"
    );
    assert_eq!(
        s.purge_origin_records(cutoff).await.unwrap(),
        0,
        "idempotent"
    );
    for n in [0i64, 400, 800, 1200] {
        let kept = s
            .list_origin_records(OriginTargetType::Letter, &format!("letter{n:05}"))
            .await
            .unwrap();
        assert_eq!(kept.len(), 1, "TROUBLING record {n} is kept");
        assert_eq!(kept[0].tier, OriginTier::Troubling);
    }
    assert_eq!(
        s.list_origin_records(OriginTargetType::Letter, &fresh.id)
            .await
            .unwrap()
            .len(),
        1,
        "a record inside the window is kept"
    );
    assert_eq!(
        s.purge_origin_records(t0()).await.unwrap(),
        0,
        "the cutoff itself is exclusive"
    );
    assert_eq!(
        s.purge_origin_records(t0() + Duration::seconds(1))
            .await
            .unwrap(),
        1
    );
}

/// A stored comment writes one origin row in the same transaction; a refused
/// comment leaves none, and a refused origin leaves no comment.
async fn origin_records_follow_comments(s: SqlStorage) {
    let author = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let comment = |who: &str, id: &str, max_per_user: u32| hz_storage::NewComment {
        comment_id: id.to_owned(),
        letter_id: letter.id.clone(),
        author_id: who.to_owned(),
        selected_text: "마음".into(),
        content: "이 문장이 오래 남아요.".into(),
        max_per_user,
        origin: testing::origin_input(who, mins(5)),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    };
    let records = |id: &'static str| {
        let s = s.clone();
        async move {
            s.list_origin_records(OriginTargetType::Comment, id)
                .await
                .unwrap()
        }
    };
    let comments = || {
        let s = s.clone();
        async move { count(&s, "SELECT COUNT(*) AS n FROM letter_comments").await }
    };

    let stored = s
        .add_comment(comment(&author.id, "comment-1", 2), mins(5))
        .await
        .unwrap();
    assert_eq!(stored.id, "comment-1", "the caller chose the id");
    let origin = records("comment-1").await;
    assert_eq!(origin.len(), 1, "{origin:?}");
    assert_eq!(origin[0].target_type, OriginTargetType::Comment);
    assert_eq!(origin[0].target_id, stored.id);
    assert_eq!(origin[0].user_id, author.id);
    assert_eq!(origin[0].collected_at, mins(5));
    assert_eq!(origin[0].os_family, Some(OsFamily::Windows));
    assert_eq!(origin[0].seal_state, SealState::NoKey);
    assert_eq!(origin[0].tier, OriginTier::Ordinary);
    for other in [OriginTargetType::Letter, OriginTargetType::Reply] {
        assert!(
            s.list_origin_records(other, &stored.id)
                .await
                .unwrap()
                .is_empty(),
            "the target type is part of the key"
        );
    }

    // Refused comments leave no record: a stranger, the cap, a blank text.
    let refused = s
        .add_comment(comment(&stranger.id, "comment-2", 2), mins(6))
        .await;
    assert!(
        matches!(refused, Err(StorageError::NotFound)),
        "{refused:?}"
    );
    let refused = s
        .add_comment(comment(&author.id, "comment-3", 1), mins(6))
        .await;
    assert!(
        matches!(refused, Err(StorageError::CommentLimitReached)),
        "{refused:?}"
    );
    let mut blank = comment(&author.id, "comment-4", 2);
    blank.content = "   ".into();
    assert!(s.add_comment(blank, mins(6)).await.is_err());
    // Refused origins leave no comment: another user's, a half-sealed one,
    // and a comment without an id.
    let mut foreign = comment(&author.id, "comment-5", 2);
    foreign.origin.user_id = stranger.id.clone();
    let refused = s.add_comment(foreign, mins(6)).await;
    assert!(
        matches!(refused, Err(StorageError::Validation { .. })),
        "{refused:?}"
    );
    let mut half = comment(&author.id, "comment-6", 2);
    half.origin.seal_state = SealState::Sealed;
    let refused = s.add_comment(half, mins(6)).await;
    assert!(
        matches!(refused, Err(StorageError::Validation { .. })),
        "{refused:?}"
    );
    let refused = s.add_comment(comment(&author.id, "", 2), mins(6)).await;
    assert!(
        matches!(refused, Err(StorageError::Validation { .. })),
        "{refused:?}"
    );
    assert_eq!(comments().await, 1, "nothing but the first comment");
    for id in [
        "comment-2",
        "comment-3",
        "comment-4",
        "comment-5",
        "comment-6",
    ] {
        assert!(records(id).await.is_empty(), "{id}");
    }
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM origin_records WHERE target_type = 'COMMENT'"
        )
        .await,
        1
    );

    // A sealed record is kept whole.
    let mut sealed = comment(&author.id, "comment-7", 2);
    sealed.origin.seal_state = SealState::Sealed;
    sealed.origin.sealed = Some("-----BEGIN 46HZ SEALED RECORD V4-----\n...\n".into());
    sealed.origin.seal_signer = Some("A".repeat(64));
    sealed.origin.seal_recipients = vec!["B".repeat(64)];
    sealed.origin.os_family = None;
    s.add_comment(sealed.clone(), mins(7)).await.unwrap();
    let origin = records("comment-7").await.remove(0);
    assert_eq!(origin.seal_state, SealState::Sealed);
    assert_eq!(origin.sealed, sealed.origin.sealed);
    assert_eq!(origin.seal_recipients, sealed.origin.seal_recipients);
    assert_eq!(origin.os_family, None);

    // The record outlives its comment (it is purged by age, like the others),
    // and it is the user's newest one in the admin list.
    s.delete_comment("comment-7", &author.id).await.unwrap();
    assert_eq!(records("comment-7").await.len(), 1);
    let users = s.list_users(0).await.unwrap();
    let latest = users
        .iter()
        .find(|u| u.id == author.id)
        .unwrap()
        .latest_origin
        .clone()
        .unwrap();
    assert_eq!(latest.collected_at, mins(5).max(origin.collected_at));
    assert_eq!(
        s.purge_origin_records(mins(60)).await.unwrap(),
        3,
        "the letter's record and both comment records"
    );
}

/// `origin_stats` counts per seal state over 24 hours, 30 days and all time,
/// lists every state and names the newest FAILED record's time.
async fn origin_stats_count_by_seal_state(s: SqlStorage) {
    let now = t0();
    let empty = s.origin_stats(now).await.unwrap();
    assert_eq!(empty.states.len(), SealState::ALL.len());
    assert!(empty.states.iter().all(|c| c.all_time == 0));
    assert_eq!(empty.newest_failed_at, None);

    // (state, age) of each record; the windows include their own edge.
    let hours = Duration::hours;
    let days = Duration::days;
    let rows = [
        ("SEALED", hours(1)),
        ("SEALED", hours(24)),
        ("SEALED", hours(25)),
        ("SEALED", days(30)),
        ("SEALED", days(31)),
        ("FAILED", hours(2)),
        ("FAILED", days(3)),
        ("FAILED", days(40)),
        ("NO_ADDRESS", days(10)),
    ];
    for (n, (state, age)) in rows.iter().enumerate() {
        sqlx::query(
            "INSERT INTO origin_records (id, target_type, target_id, user_id, collected_at, client, \
             seal_state, sealed, content_sha256) VALUES ($1, $2, $3, 'user-1', $4, 'web', $5, $6, $7)",
        )
        .bind(format!("origin{n}"))
        .bind(["LETTER", "REPLY", "COMMENT"][n % 3])
        .bind(format!("target{n}"))
        .bind((now - *age).timestamp_millis())
        .bind(*state)
        .bind((*state == "SEALED").then_some("sealed"))
        .bind("0".repeat(64))
        .execute(s.pool())
        .await
        .unwrap();
    }
    let stats = s.origin_stats(now).await.unwrap();
    let counts = |state| {
        let c = stats.count(state);
        (c.last_24_hours, c.last_30_days, c.all_time)
    };
    assert_eq!(counts(SealState::Sealed), (2, 4, 5));
    assert_eq!(counts(SealState::Failed), (1, 2, 3));
    assert_eq!(counts(SealState::NoAddress), (0, 1, 1));
    assert_eq!(counts(SealState::NoKey), (0, 0, 0));
    assert_eq!(
        stats
            .states
            .iter()
            .map(|c| c.seal_state)
            .collect::<Vec<_>>(),
        SealState::ALL
    );
    assert_eq!(stats.newest_failed_at, Some(now - hours(2)));
    // No record content and no ids in what the operator gets.
    let json = serde_json::to_string(&stats).unwrap();
    for hidden in ["origin0", "target0", "user-1", "sealed\""] {
        assert!(!json.contains(hidden), "{json}");
    }
    assert!(json.contains("\"sealState\":\"FAILED\"") && json.contains("\"last24Hours\":1"));
    assert!(json.contains("\"last30Days\"") && json.contains("\"newestFailedAt\""));

    // Asked later, the windows move; the totals do not.
    let later = s.origin_stats(now + days(29)).await.unwrap();
    assert_eq!(later.count(SealState::Sealed).last_24_hours, 0);
    assert_eq!(later.count(SealState::Sealed).last_30_days, 2);
    assert_eq!(later.count(SealState::Sealed).all_time, 5);
    assert_eq!(later.newest_failed_at, Some(now - hours(2)));
}

async fn privacy_no_plaintext_credentials_at_rest(s: SqlStorage) {
    // Onboarding: the server hands out a code + token and stores digests only.
    let code = generate_migration_code("46HZ-");
    let token = generate_session_token();
    let canonical = normalize_migration_code(&code, "46HZ-").unwrap();
    let member = s
        .create_user(
            NewUser {
                migration_code_hash: testing::test_code_hasher().hash(&canonical),
                session_token_hash: hash_session_token(&token),
                ..new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    // Rotation + session renewal.
    let rotated = generate_migration_code("46HZ-");
    s.rotate_migration_code(
        &member.id,
        &testing::test_code_hasher().hash(&rotated),
        mins(1),
    )
    .await
    .unwrap();
    let renewed = generate_session_token();
    s.set_session_token_hash(&member.id, Some(&hash_session_token(&renewed)))
        .await
        .unwrap();
    // Some ordinary activity so every table has rows.
    let letter = approved(&s, &member.id).await;
    let responder = user(&s).await;
    reply_as(&s, &letter.id, &responder.id, mins(2)).await;
    // A staff account: its enrollment words are never stored in clear, only
    // their keyed digest (and new words replace it).
    let staff_words = hz_core::staff::generate_passphrase();
    let new_staff_words = hz_core::staff::generate_passphrase();
    let stored_words = |words: &str| hz_storage::StaffPassphrase {
        digest: hz_core::staff::passphrase_digest(
            &[46; 32],
            words,
            std::num::NonZeroU32::new(1_000).unwrap(),
        ),
        iterations: 1_000,
    };
    let staff = s
        .create_staff_account(
            hz_storage::NewStaffAccount {
                login_id: "privacy.staff".into(),
                display_name: "Privacy".into(),
                role: StaffRole::Moderator,
                passphrase: stored_words(&staff_words),
                enrollment_expires_at: Some(mins(2) + chrono::Duration::days(7)),
                dev_seeded: false,
            },
            None,
            mins(2),
        )
        .await
        .unwrap();
    let staff = s
        .reset_staff_account(
            &staff.id,
            stored_words(&new_staff_words),
            mins(3) + chrono::Duration::days(7),
            None,
            mins(3),
        )
        .await
        .expect("staff reset");
    assert!(
        s.record_staff_login_success(
            &staff.id,
            hz_storage::StaffLoginSuccess {
                credential_version: staff.credential_version,
                upgraded_passphrase: None,
                code: hz_storage::StaffCodeUse::NotAsked,
            },
            mins(4),
        )
        .await
        .unwrap()
    );

    let columns = testing::text_columns(&s).await.unwrap();
    assert!(
        columns
            .iter()
            .any(|(t, c)| t == "users" && c == "migration_code_hash")
    );
    assert!(
        columns
            .iter()
            .any(|(t, c)| t == "staff_accounts" && c == "passphrase_digest")
    );
    let secrets = [
        code.as_str(),
        rotated.as_str(),
        token.as_str(),
        renewed.as_str(),
        staff_words.as_str(),
        new_staff_words.as_str(),
    ];
    let mut scanned = 0;
    for (table, column) in &columns {
        for value in testing::text_values(&s, table, column).await.unwrap() {
            scanned += 1;
            assert!(
                !value.contains("46HZ-"),
                "plaintext migration code stored in {table}.{column}"
            );
            for secret in secrets {
                assert!(
                    !value.contains(secret),
                    "plaintext credential stored in {table}.{column}"
                );
            }
            for code in [&code, &rotated] {
                assert!(
                    !value.contains(&code[5..]),
                    "migration code body stored in {table}.{column}"
                );
            }
        }
    }
    assert!(
        scanned > 20,
        "the scan must actually see data ({scanned} values)"
    );
}

async fn admin_letter_list_filters_and_paging(s: SqlStorage) {
    let author = user(&s).await;
    let mut tagged = draft_input(&author.id, RiskLevel::Normal);
    tagged.emotion_tags = vec!["Anxious".into()];
    let anxious = testing::submit_draft(&s, tagged, mins(0)).await;
    let pending =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(1)).await;
    let high = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(2)).await;
    let open = testing::create_approved_letter(&s, &author.id, mins(3)).await;
    let responder = user(&s).await;
    let reply = reply_as(&s, &open.id, &responder.id, mins(4)).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(4), 0).await;

    let all = s
        .admin_list_letters(AdminLetterQuery::default())
        .await
        .unwrap();
    assert_eq!(all.total_filtered, 4);
    assert_eq!(
        all.rows
            .iter()
            .map(|r| r.letter.id.as_str())
            .collect::<Vec<_>>(),
        vec![
            open.id.as_str(),
            high.id.as_str(),
            pending.id.as_str(),
            anxious.id.as_str(),
        ]
    );
    let counts: Vec<_> = all
        .status_counts
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    assert_eq!(
        counts,
        vec![
            ("ALL", 4),
            ("APPROVED", 1),
            ("DRAFT", 0),
            ("PENDING", 2),
            ("REJECTED", 0),
            ("ROUTED_TO_SUPPORT", 1),
        ]
    );
    let open_row = &all.rows[0];
    assert_eq!(open_row.author_handle, author.anonymous_handle);
    assert_eq!(open_row.author_trust_score, 50);
    assert_eq!(open_row.raw_text, open.raw_text, "staff see the raw text");
    assert_eq!(
        (
            open_row.total_reply_count,
            open_row.letter.active_reply_count
        ),
        (1, 1)
    );
    assert_eq!(open_row.letter.delivered_reply_count, 1);

    let by_status = s
        .admin_list_letters(AdminLetterQuery {
            status: Some(LetterStatus::RoutedToSupport),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(by_status.rows.len(), 1);
    assert_eq!(by_status.rows[0].letter.id, high.id);
    assert_eq!(
        by_status.status_counts["ALL"], 4,
        "status counts ignore filters"
    );
    let by_risk = s
        .admin_list_letters(AdminLetterQuery {
            risk_level: Some(RiskLevel::High),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(by_risk.total_filtered, 1);
    let by_tag = s
        .admin_list_letters(AdminLetterQuery {
            emotion_tag: Some("anxious".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        by_tag
            .rows
            .iter()
            .map(|r| r.letter.id.as_str())
            .collect::<Vec<_>>(),
        vec![anxious.id.as_str()]
    );
    let by_range = s
        .admin_list_letters(AdminLetterQuery {
            created_from: Some(mins(1)),
            created_to: Some(mins(3)),
            order: AdminListOrder::OldestFirst,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        by_range
            .rows
            .iter()
            .map(|r| r.letter.id.as_str())
            .collect::<Vec<_>>(),
        vec![pending.id.as_str(), high.id.as_str(),]
    );
    let page = s
        .admin_list_letters(AdminLetterQuery {
            page: 1,
            page_size: 3,
            order: AdminListOrder::OldestFirst,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total_filtered, 4);
    assert_eq!(
        page.rows
            .iter()
            .map(|r| r.letter.id.as_str())
            .collect::<Vec<_>>(),
        vec![open.id.as_str()]
    );

    for i in 0..50 {
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(10 + i)).await;
    }
    let default_page = s
        .admin_list_letters(AdminLetterQuery::default())
        .await
        .unwrap();
    assert_eq!(default_page.rows.len(), 50, "page_size 0 means 50");
    assert_eq!(default_page.total_filtered, 54);
}

/// A letter its writer previewed and never sent: staff cannot list, count,
/// open or change it, no compliance packet names it, and no preservation
/// request can keep it. Its writer still can open and send it.
async fn unsent_letters_are_unknown_to_staff(s: SqlStorage) {
    let author = user(&s).await;
    let sent = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(1)).await;
    let mut drafts = Vec::new();
    for risk in [RiskLevel::Normal, RiskLevel::High, RiskLevel::Blocked] {
        let draft = s
            .create_draft(draft_input(&author.id, risk), mins(2))
            .await
            .unwrap();
        drafts.push(draft.id);
    }

    for query in [
        AdminLetterQuery::default(),
        AdminLetterQuery {
            order: AdminListOrder::AttentionFirst,
            ..Default::default()
        },
    ] {
        let page = s.admin_list_letters(query).await.unwrap();
        assert_eq!(page.total_filtered, 1);
        assert_eq!(page.rows[0].letter.id, sent.id);
        assert_eq!(
            (page.status_counts["ALL"], page.status_counts["DRAFT"]),
            (1, 0)
        );
    }
    let asked = s
        .admin_list_letters(AdminLetterQuery {
            status: Some(LetterStatus::Draft),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!((asked.total_filtered, asked.rows.len()), (0, 0));

    let metrics = s.dashboard_metrics(t0()).await.unwrap();
    assert_eq!(
        (
            metrics.letters_today,
            metrics.high_risk,
            metrics.unreviewed_letters
        ),
        (1, 1, 1)
    );
    let row = &s.list_users(0).await.unwrap()[0];
    assert_eq!((row.id.as_str(), row.letter_count), (author.id.as_str(), 1));
    let candidates = s.compliance_candidates(0).await.unwrap();
    assert_eq!(
        candidates.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        [sent.id.as_str()]
    );

    for id in &drafts {
        assert!(s.admin_letter_detail(id).await.unwrap().is_none());
        assert!(
            s.incident_source(IncidentTargetType::Letter, id)
                .await
                .unwrap()
                .is_none()
        );
        for status in [
            LetterStatus::Draft,
            LetterStatus::Pending,
            LetterStatus::Rejected,
        ] {
            let decided = s
                .moderate_letter(decide(id, status, RiskLevel::Normal), mins(3), 0)
                .await;
            assert!(
                matches!(decided, Err(StorageError::NotFound)),
                "{decided:?}"
            );
        }
        let actor = testing::test_actor(StaffRole::Admin);
        let overridden = s
            .override_letter_risk(
                OverrideLetterRisk {
                    letter_id: id.clone(),
                    risk_level: RiskLevel::Normal,
                    reason: None,
                    actor: actor.clone(),
                },
                mins(3),
            )
            .await;
        assert!(
            matches!(overridden, Err(StorageError::NotFound)),
            "{overridden:?}"
        );
        let restored = s
            .restore_blocked_letter(
                RestoreBlockedLetter {
                    letter_id: id.clone(),
                    risk_level: RiskLevel::Normal,
                    reason: None,
                    actor,
                },
                mins(3),
                0,
            )
            .await;
        assert!(
            matches!(restored, Err(StorageError::NotFound)),
            "{restored:?}"
        );
        let kept = s.get_draft(&author.id, id).await.unwrap().unwrap();
        assert_eq!(kept.status, LetterStatus::Draft, "nothing changed it");
    }
}

fn decide(letter_id: &str, status: LetterStatus, risk_level: RiskLevel) -> ModerateLetter {
    ModerateLetter {
        letter_id: letter_id.to_owned(),
        status,
        risk_level,
        reason: None,
        actor: testing::test_actor(StaffRole::Moderator),
    }
}

/// An approval promises that the people who reply will see the letter, so the
/// storage refuses one that would leave a peer-pool letter approved and seen by
/// nobody.
async fn peer_letters_are_approved_only_at_normal(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let refused = |result: Result<hz_core::Letter, StorageError>, what: &str| match result {
        Err(StorageError::Validation { field, code }) => {
            assert_eq!(
                (field.as_str(), code.as_str()),
                ("riskLevel", "required"),
                "{what}"
            );
        }
        other => panic!("{what}: expected riskLevel required, got {other:?}"),
    };

    // SENSITIVE is how every letter waits while no AI is configured; HIGH went
    // to the support resources.
    for start in [RiskLevel::Sensitive, RiskLevel::High] {
        let letter = testing::create_submitted_letter(&s, &author.id, start, t0()).await;
        for risk in [RiskLevel::Sensitive, RiskLevel::High, RiskLevel::Blocked] {
            refused(
                s.moderate_letter(decide(&letter.id, LetterStatus::Approved, risk), mins(1), 0)
                    .await,
                &format!("{start:?} letter approved at {risk:?}"),
            );
        }
        assert_eq!(
            s.get_letter(&letter.id).await.unwrap().unwrap(),
            letter,
            "a refused approval changes nothing"
        );
        let staff_rows = s
            .list_moderation_events(ModerationLogQuery {
                target_id: Some(letter.id.clone()),
                limit: 50,
                ..ModerationLogQuery::default()
            })
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.actor_id.is_some())
            .count();
        assert_eq!(staff_rows, 0, "and records nothing");

        let approved = s
            .moderate_letter(
                decide(&letter.id, LetterStatus::Approved, RiskLevel::Normal),
                mins(1),
                0,
            )
            .await
            .unwrap();
        assert_eq!(
            (approved.status, approved.risk_level),
            (LetterStatus::Approved, RiskLevel::Normal)
        );
        let pool = s
            .find_available_reply_letters(&responder.id, mins(2), LEASE, 0)
            .await
            .unwrap();
        assert!(
            pool.iter().any(|p| p.id == letter.id),
            "an approved letter is seen by the people who reply"
        );

        // Taking it back out of the pool stays possible.
        let withdrawn = s
            .moderate_letter(
                decide(&letter.id, LetterStatus::Approved, RiskLevel::Sensitive),
                mins(3),
                0,
            )
            .await
            .unwrap();
        assert_eq!(withdrawn.risk_level, RiskLevel::Sensitive);
    }

    // The same for a letter restored from the wrong automatic rejection of an
    // older server.
    let trust = async || s.get_user(&author.id).await.unwrap().unwrap().trust_score;
    let before = trust().await;
    let blocked = testing::create_automatically_rejected_letter(&s, &author.id, mins(4)).await;
    assert_eq!(blocked.status, LetterStatus::Rejected);
    assert_eq!(trust().await, before - 15);
    let restore = |risk_level| RestoreBlockedLetter {
        letter_id: blocked.id.clone(),
        risk_level,
        reason: Some("figurative".into()),
        actor: testing::test_actor(StaffRole::Moderator),
    };
    refused(
        s.restore_blocked_letter(restore(RiskLevel::Sensitive), mins(5), 0)
            .await,
        "restored at SENSITIVE",
    );
    assert_eq!(
        s.get_letter(&blocked.id).await.unwrap().unwrap().status,
        LetterStatus::Rejected
    );
    // Staff who only mark it as reviewed take no trust, so they change nothing
    // about what a later restore gives back.
    s.moderate_letter(
        decide(&blocked.id, LetterStatus::Rejected, RiskLevel::Blocked),
        mins(5),
        0,
    )
    .await
    .unwrap();
    assert_eq!(trust().await, before - 15);
    let restored = s
        .restore_blocked_letter(restore(RiskLevel::Normal), mins(5), 0)
        .await
        .unwrap();
    assert_eq!(restored.status, LetterStatus::Approved);
    assert_eq!(trust().await, before, "what the older server took");

    // A letter that a person rejected gets back what that rejection took.
    let letter = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(5)).await;
    s.moderate_letter(
        decide(&letter.id, LetterStatus::Rejected, RiskLevel::Blocked),
        mins(6),
        0,
    )
    .await
    .unwrap();
    assert_eq!(trust().await, before - 5);
    s.restore_blocked_letter(
        RestoreBlockedLetter {
            letter_id: letter.id.clone(),
            risk_level: RiskLevel::Normal,
            reason: Some("misread".into()),
            actor: testing::test_actor(StaffRole::Moderator),
        },
        mins(7),
        0,
    )
    .await
    .unwrap();
    assert_eq!(trust().await, before);

    // Counselors answer a letter of someone aged 14 to 17 at every risk.
    let young = s
        .create_user(
            NewUser {
                age_range: AgeRange::Under18,
                ..new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    let theirs =
        testing::create_submitted_letter(&s, &young.id, RiskLevel::Sensitive, mins(6)).await;
    let kept = s
        .moderate_letter(
            decide(&theirs.id, LetterStatus::Approved, RiskLevel::Sensitive),
            mins(7),
            0,
        )
        .await
        .unwrap();
    assert_eq!(kept.status, LetterStatus::Approved);
}

async fn letters_that_need_a_person_come_first(s: SqlStorage) {
    let author = user(&s).await;
    // A HIGH draft is nobody's to review: its writer has not sent it.
    s.create_draft(draft_input(&author.id, RiskLevel::High), mins(0))
        .await
        .unwrap();
    let decided = testing::create_approved_letter(&s, &author.id, mins(1)).await;
    let old_crisis =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(2)).await;
    let old_pending =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, mins(3)).await;
    let blocked = testing::create_automatically_rejected_letter(&s, &author.id, mins(4)).await;
    let new_crisis =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(5)).await;
    let new_pending =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(6)).await;
    let latest = testing::create_approved_letter(&s, &author.id, mins(7)).await;

    let list = |attention, order, page_size, page| {
        let s = s.clone();
        async move {
            let page = s
                .admin_list_letters(AdminLetterQuery {
                    attention,
                    order,
                    page,
                    page_size,
                    ..Default::default()
                })
                .await
                .unwrap();
            let ids: Vec<String> = page.rows.iter().map(|r| r.letter.id.clone()).collect();
            let open: Vec<String> = page
                .rows
                .iter()
                .filter(|r| r.needs_review)
                .map(|r| r.letter.id.clone())
                .collect();
            (ids, open, page.total_filtered)
        }
    };
    let first = AdminListOrder::AttentionFirst;

    let (ids, open, total) = list(None, first, 0, 0).await;
    assert_eq!(total, 7);
    assert_eq!(
        ids,
        [
            &old_crisis.id,
            &blocked.id,
            &new_crisis.id,
            &old_pending.id,
            &new_pending.id,
            &latest.id,
            &decided.id,
        ]
        .map(Clone::clone),
        "undecided crisis letters, then the waiting ones, the longest wait on top; the rest newest first"
    );
    assert_eq!(
        open,
        [&old_crisis.id, &blocked.id, &new_crisis.id].map(Clone::clone)
    );
    // The groups hold across pages.
    let (second_page, _, _) = list(None, first, 2, 1).await;
    assert_eq!(
        second_page,
        [&new_crisis.id, &old_pending.id].map(Clone::clone)
    );

    let unreviewed = Some(LetterAttention::Unreviewed);
    let (ids, _, total) = list(unreviewed, first, 0, 0).await;
    assert_eq!(total, 3);
    assert_eq!(
        ids,
        [&old_crisis.id, &blocked.id, &new_crisis.id].map(Clone::clone)
    );
    let metrics = s.dashboard_metrics(t0()).await.unwrap();
    assert_eq!(
        (metrics.unreviewed_letters, metrics.withheld_letters),
        (3, 0)
    );
    assert!(
        s.admin_letter_detail(&old_crisis.id)
            .await
            .unwrap()
            .unwrap()
            .needs_review
    );

    // Saving a decision that changes nothing is a decision.
    s.moderate_letter(
        decide(
            &old_crisis.id,
            LetterStatus::RoutedToSupport,
            RiskLevel::High,
        ),
        mins(8),
        0,
    )
    .await
    .unwrap();
    assert!(
        !s.admin_letter_detail(&old_crisis.id)
            .await
            .unwrap()
            .unwrap()
            .needs_review
    );
    // Staff who raise a waiting letter to HIGH put it on top, already reviewed.
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: new_pending.id.clone(),
            risk_level: RiskLevel::High,
            reason: None,
            actor: testing::test_actor(StaffRole::Moderator),
        },
        mins(8),
    )
    .await
    .unwrap();
    let (ids, open, _) = list(None, first, 0, 0).await;
    assert_eq!(
        ids[..4],
        [
            &blocked.id,
            &new_crisis.id,
            &new_pending.id,
            &old_pending.id
        ]
        .map(Clone::clone)
    );
    assert_eq!(open, [&blocked.id, &new_crisis.id].map(Clone::clone));

    // An approved letter taken out of the pool is listed as withheld until its
    // risk is cleared again.
    let risk = |risk_level| decide(&latest.id, LetterStatus::Approved, risk_level);
    s.moderate_letter(risk(RiskLevel::Sensitive), mins(9), 0)
        .await
        .unwrap();
    let withheld = Some(LetterAttention::Withheld);
    let (ids, _, total) = list(withheld, first, 0, 0).await;
    assert_eq!((ids, total), (vec![latest.id.clone()], 1));
    let metrics = s.dashboard_metrics(t0()).await.unwrap();
    assert_eq!(
        (metrics.unreviewed_letters, metrics.withheld_letters),
        (2, 1)
    );
    s.moderate_letter(risk(RiskLevel::Normal), mins(10), 0)
        .await
        .unwrap();
    assert_eq!(list(withheld, first, 0, 0).await.2, 0);
}

async fn replies_that_need_a_person_come_first(s: SqlStorage) {
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let mut replies = Vec::new();
    for (minute, risk) in [
        (1, "SENSITIVE"),
        (2, "HIGH"),
        (3, "NORMAL"),
        (4, "HIGH"),
        (5, "BLOCKED"),
    ] {
        let responder = user(&s).await;
        let reply = reply_as(&s, &letter.id, &responder.id, mins(minute)).await;
        sqlx::query("UPDATE replies SET risk_level = $1 WHERE id = $2")
            .bind(risk)
            .bind(reply.id.as_str())
            .execute(s.pool())
            .await
            .unwrap();
        replies.push(reply.id);
    }
    // The blocked one is already rejected; it needs nobody.
    moderate_reply(&s, &replies[4], ReplyStatus::Rejected, mins(6), 0).await;

    let page = s
        .admin_list_replies(AdminReplyQuery {
            order: AdminListOrder::AttentionFirst,
            ..Default::default()
        })
        .await
        .unwrap();
    let order: Vec<usize> = page
        .rows
        .iter()
        .map(|r| replies.iter().position(|id| *id == r.reply.id).unwrap())
        .collect();
    assert_eq!(
        order,
        [1, 3, 0, 2, 4],
        "HIGH ones, then the other waiting ones, then the decided one"
    );
}

async fn admin_reply_list_and_details(s: SqlStorage) {
    let author = user(&s).await;
    let (a, b) = (user(&s).await, user(&s).await);
    let letter = approved(&s, &author.id).await;
    let first = reply_as(&s, &letter.id, &a.id, mins(1)).await;
    let second = reply_as(&s, &letter.id, &b.id, mins(2)).await;
    moderate_reply(&s, &second.id, ReplyStatus::Rejected, mins(3), 0).await;

    let page = s
        .admin_list_replies(AdminReplyQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.rows
            .iter()
            .map(|r| r.reply.id.as_str())
            .collect::<Vec<_>>(),
        vec![second.id.as_str(), first.id.as_str(),]
    );
    assert_eq!(page.status_counts["ALL"], 2);
    assert_eq!(page.status_counts["PENDING"], 1);
    assert_eq!(page.status_counts["REJECTED"], 1);
    assert_eq!(page.status_counts["APPROVED"], 0);
    assert_eq!(page.rows[1].responder_handle, a.anonymous_handle);
    assert_eq!(page.rows[1].letter_processed_text, letter.processed_text);
    assert_eq!(page.rows[1].reply.raw_text, first.raw_text);
    let pending = s
        .admin_list_replies(AdminReplyQuery {
            status: Some(ReplyStatus::Pending),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(pending.total_filtered, 1);
    let ranged = s
        .admin_list_replies(AdminReplyQuery {
            created_from: Some(mins(2)),
            order: AdminListOrder::OldestFirst,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ranged.rows.len(), 1);
    assert_eq!(ranged.rows[0].reply.id, second.id);

    let detail = s.admin_letter_detail(&letter.id).await.unwrap().unwrap();
    assert_eq!(
        detail.letter,
        s.get_letter(&letter.id).await.unwrap().unwrap()
    );
    assert_eq!(
        (detail.author_handle.as_str(), detail.total_reply_count),
        (author.anonymous_handle.as_str(), 2)
    );
    assert!(s.admin_letter_detail("missing").await.unwrap().is_none());
    let reply_detail = s.admin_reply_detail(&first.id).await.unwrap().unwrap();
    assert_eq!(reply_detail.reply, first);
    assert_eq!(reply_detail.responder_trust_score, 50);
    assert!(s.admin_reply_detail("missing").await.unwrap().is_none());

    let sent = s.list_sent_replies(&b.id, 0).await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].status, sent[0].letter_desired_reply_type),
        (ReplyStatus::Rejected, ReplyType::JustBeingHeard)
    );
}

async fn dashboard_users_and_calendar(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let mut tagged = draft_input(&author.id, RiskLevel::Normal);
    tagged.emotion_tags = vec!["Lonely".into(), "SAD".into()];
    let earlier = testing::submit_draft(&s, tagged, t0() - Duration::days(1)).await;
    s.create_draft(draft_input(&author.id, RiskLevel::High), mins(1))
        .await
        .unwrap();
    testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(1)).await;
    testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(2)).await;
    let open = testing::create_approved_letter(&s, &author.id, mins(3)).await;
    let reply = reply_as(&s, &open.id, &responder.id, mins(4)).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(4), 0).await;
    s.submit_feedback(
        hz_storage::SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: true,
            helpful: true,
            too_judgmental: false,
            too_much_advice: false,
            report_reason: Some("checking".into()),
        },
        mins(5),
    )
    .await
    .unwrap();

    let m = s.dashboard_metrics(t0()).await.unwrap();
    assert_eq!(
        m.letters_today, 3,
        "not yesterday's letter, nor one never sent"
    );
    assert_eq!(m.pending_letters, 2);
    assert_eq!(m.high_risk, 1);
    assert_eq!((m.unreviewed_letters, m.withheld_letters), (1, 0));
    assert_eq!((m.feedback_count, m.reports, m.understood_count), (1, 1, 1));
    assert_eq!(
        (
            m.reply_count,
            m.replies_today,
            m.pending_replies,
            m.rejected_replies
        ),
        (1, 1, 0, 0)
    );
    assert_eq!(m.total_users, 2);
    assert!(
        m.recent_emotion_tags.is_empty(),
        "collective emotion tag aggregation is retired"
    );

    let users = s.list_users(0).await.unwrap();
    assert_eq!(users.len(), 2);
    let author_row = users.iter().find(|u| u.id == author.id).unwrap();
    assert_eq!((author_row.letter_count, author_row.reply_count), (4, 0));
    let responder_row = users.iter().find(|u| u.id == responder.id).unwrap();
    assert_eq!(
        (responder_row.reply_count, responder_row.trust_score),
        (1, 50 + 4 + 3 - 8),
        "report penalty applied"
    );
    assert_eq!(s.list_users(1).await.unwrap().len(), 1);

    let times = s
        .letter_created_times(t0() - Duration::days(2), mins(3))
        .await
        .unwrap();
    assert_eq!(
        times,
        vec![earlier.created_at, mins(1), mins(2)],
        "[from, to) ascending"
    );
}

async fn compliance_candidates_and_incident_sources(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let high = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(1)).await;
    let open = testing::create_approved_letter(&s, &author.id, mins(2)).await;
    let reply = reply_as(&s, &open.id, &responder.id, mins(3)).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Rejected, mins(4), 0).await;

    let candidates = s.compliance_candidates(0).await.unwrap();
    assert_eq!(candidates.len(), 2);
    assert_eq!(
        (candidates[0].target_type, candidates[0].id.as_str()),
        (IncidentTargetType::Reply, reply.id.as_str())
    );
    assert_eq!(candidates[0].classification, "REJECTED");
    assert_eq!(
        candidates[0].origin,
        Some(OriginSummary {
            collected_at: mins(3),
            client: SessionClient::Web,
            os_family: Some(OsFamily::Windows),
            seal_state: SealState::NoKey,
            tier: hz_core::OriginTier::Troubling,
            troubling_since: Some(mins(4)),
            troubling_reason: Some(hz_core::moderation::troubling_reason::REPLY_REJECTED.into()),
        }),
        "the reply's own origin record"
    );
    assert_eq!(
        (
            candidates[1].target_type,
            candidates[1].classification.as_str()
        ),
        (IncidentTargetType::Letter, "HIGH")
    );
    assert_eq!(
        candidates[1].origin.as_ref().map(|o| o.collected_at),
        Some(mins(1)),
        "the letter's own origin record, not the author's newest"
    );
    assert_eq!(candidates[1].author_handle, author.anonymous_handle);

    let letter_source = s
        .incident_source(IncidentTargetType::Letter, &high.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(letter_source.risk_classification, "HIGH");
    assert_eq!(letter_source.raw_content, high.raw_text);
    assert_eq!(letter_source.author_pseudonym, author.anonymous_handle);
    assert_eq!(letter_source.created_at, mins(1));
    assert_eq!(
        letter_source
            .moderation_trail
            .iter()
            .map(|(a, _, _)| a.as_str())
            .collect::<Vec<_>>(),
        vec!["SAFETY_ROUTED"]
    );

    let reply_source = s
        .incident_source(IncidentTargetType::Reply, &reply.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply_source.risk_classification, "REJECTED");
    assert_eq!(reply_source.author_pseudonym, responder.anonymous_handle);
    assert_eq!(
        reply_source
            .moderation_trail
            .iter()
            .map(|(a, _, at)| (a.as_str(), *at))
            .collect::<Vec<_>>(),
        vec![("SUBMITTED", mins(3)), ("ADMIN_MODERATED", mins(4))],
        "trail is ascending"
    );
    assert!(
        s.incident_source(IncidentTargetType::Letter, &reply.id)
            .await
            .unwrap()
            .is_none()
    );
    let packet = hz_core::compliance::generate_incident_packet(
        &reply_source,
        &hz_core::EditableSystemSettings::factory(),
        mins(10),
    );
    assert_eq!(packet.incident.raw_content, reply.raw_text);
}

async fn settings_round_trip(s: SqlStorage) {
    assert!(s.load_settings_json().await.unwrap().is_none());
    let mut settings = hz_core::EditableSystemSettings::factory();
    settings.delivery_delay_seconds = 0;
    settings.brand_name = "46Hz Studio".into();
    let json = serde_json::to_value(&settings).unwrap();
    let audit = SettingsAudit {
        action: "SYSTEM_SETTINGS_UPDATED".into(),
        reason: "Updated system settings".into(),
        previous_status: "LIVE".into(),
        new_status: "PERSISTED".into(),
        actor: hz_storage::testing::test_actor(StaffRole::Admin),
    };
    s.save_settings_json(&json, audit.clone(), t0())
        .await
        .unwrap();
    let loaded = s.load_settings_json().await.unwrap().unwrap();
    assert_eq!(loaded, json);
    let parsed: hz_core::EditableSystemSettings = serde_json::from_value(loaded).unwrap();
    assert_eq!(parsed, settings);

    let reset = serde_json::to_value(hz_core::EditableSystemSettings::factory()).unwrap();
    s.save_settings_json(
        &reset,
        SettingsAudit {
            action: "SYSTEM_SETTINGS_RESET".into(),
            reason: hz_core::moderation::reason::SETTINGS_RESET.into(),
            previous_status: "CUSTOM".into(),
            new_status: "FACTORY_DEFAULT".into(),
            ..audit
        },
        mins(1),
    )
    .await
    .unwrap();
    assert_eq!(
        s.load_settings_json().await.unwrap().unwrap(),
        reset,
        "upsert overwrites the singleton"
    );
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM system_settings").await,
        1
    );
    let trail = events_for(
        &s,
        hz_core::ModerationTargetType::SystemSettings,
        "singleton",
    )
    .await;
    assert_eq!(
        trail.iter().map(|e| e.action.as_str()).collect::<Vec<_>>(),
        vec!["SYSTEM_SETTINGS_UPDATED", "SYSTEM_SETTINGS_RESET"]
    );
}

async fn support_resources_seed_and_boundary(s: SqlStorage) {
    assert_eq!(seed_support_resources_if_empty(&s, t0()).await.unwrap(), 10);
    assert_eq!(
        seed_support_resources_if_empty(&s, t0()).await.unwrap(),
        0,
        "seeding is idempotent"
    );
    let public = s
        .list_support_resources(SupportResourceOrder::Public)
        .await
        .unwrap();
    let mut phones: Vec<_> = public.iter().filter_map(|r| r.phone.clone()).collect();
    phones.sort();
    let mut expected = vec![
        "109",
        "1393",
        "1577-0199",
        "1388",
        "1588-9191",
        "1588-5644",
        "1588-5644",
        "400-161-9995",
        "12355",
        "010-82951332",
    ];
    expected.sort_unstable();
    assert_eq!(phones, expected, "exactly the mandated KR/CN crisis lines");
    assert!(public.iter().all(|r| r.region == "KR" || r.region == "CN"));
    assert!(public.iter().all(|r| r.active));
    let lifeline = public
        .iter()
        .find(|r| r.phone.as_deref() == Some("1588-9191"))
        .unwrap();
    assert_eq!(
        (lifeline.region.as_str(), lifeline.language.as_str()),
        ("KR", "ko")
    );
    assert!(lifeline.title.contains("한국생명의전화"));
    let keys: Vec<_> = public
        .iter()
        .map(|r| (r.region.clone(), r.language.clone(), r.title.clone()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "public order is region, language, title");
    let regions: BTreeSet<_> = public.iter().map(|r| r.region.as_str()).collect();
    assert_eq!(regions.into_iter().collect::<Vec<_>>(), vec!["CN", "KR"]);

    let foreign = SupportResourceInput {
        id: None,
        title: "988 Lifeline".into(),
        description: "US crisis line".into(),
        region: "US".into(),
        language: "en".into(),
        url: None,
        phone: Some("988".into()),
        active: true,
    };
    let refused = s
        .save_support_resource(
            foreign.clone(),
            &hz_storage::testing::test_actor(StaffRole::Admin),
            t0(),
        )
        .await;
    assert!(
        matches!(&refused, Err(StorageError::Validation { field, .. }) if field == "region"),
        "only KR/CN resources may exist: {refused:?}"
    );
    let blank = s
        .save_support_resource(
            SupportResourceInput {
                region: "KR".into(),
                title: "  ".into(),
                ..foreign
            },
            &hz_storage::testing::test_actor(StaffRole::Admin),
            t0(),
        )
        .await;
    assert!(
        matches!(blank, Err(StorageError::Validation { .. })),
        "{blank:?}"
    );

    let first = public[0].clone();
    s.save_support_resource(
        SupportResourceInput {
            id: Some(first.id.clone()),
            title: first.title.clone(),
            description: first.description.clone(),
            region: first.region.clone(),
            language: first.language.clone(),
            url: Some("  ".into()),
            phone: first.phone.clone(),
            active: false,
        },
        &hz_storage::testing::test_actor(StaffRole::Admin),
        mins(1),
    )
    .await
    .unwrap();
    let admin = s
        .list_support_resources(SupportResourceOrder::Admin)
        .await
        .unwrap();
    assert_eq!(admin.len(), 10);
    assert_eq!(
        admin.last().unwrap().id,
        first.id,
        "inactive resources sort last for staff"
    );
    assert!(!admin.last().unwrap().active && admin.last().unwrap().url.is_none());
    assert_eq!(admin.last().unwrap().created_at, first.created_at);
    assert_eq!(
        s.list_support_resources(SupportResourceOrder::Public)
            .await
            .unwrap()
            .len(),
        9
    );
}

fn ai_month(month: &str, n: i64) -> AiUsageMonth {
    AiUsageMonth {
        month: month.into(),
        calls: n,
        input_tokens: 1_000 * n,
        output_tokens: 100 * n,
        cost_micro_usd: 4_950 * n,
    }
}

async fn ai_usage_adds_up_month_by_month(s: SqlStorage) {
    assert_eq!(s.list_ai_usage(12).await.unwrap(), []);
    for (used, total) in [(1, 1), (1, 2), (3, 5)] {
        assert_eq!(
            s.add_ai_usage(ai_month("2026-12", used), t0())
                .await
                .unwrap(),
            ai_month("2026-12", total),
            "the new totals come back"
        );
    }
    s.add_ai_usage(ai_month("2027-01", 2), t0()).await.unwrap();
    s.add_ai_usage(ai_month("2026-11", 9), t0()).await.unwrap();
    assert_eq!(
        s.list_ai_usage(2).await.unwrap(),
        [ai_month("2027-01", 2), ai_month("2026-12", 5)],
        "newest first"
    );
    // Calls that end together lose nothing.
    let calls = (0..20).map(|_| s.add_ai_usage(ai_month("2027-02", 1), t0()));
    futures::future::try_join_all(calls).await.unwrap();
    assert_eq!(s.list_ai_usage(1).await.unwrap(), [ai_month("2027-02", 20)]);
}

async fn data_contract_verifies(s: SqlStorage) {
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);
    assert!(report.errors.is_empty());
    assert_eq!(report.engine, s.kind());
    assert_eq!(
        report.engine,
        match s.dialect() {
            hz_storage::Dialect::Sqlite => EngineKind::Embedded,
            hz_storage::Dialect::Postgres => EngineKind::Postgres,
        }
    );
    assert_eq!(report.schema_version, "25");
    assert_eq!(s.schema_version().await.unwrap(), 25);
    assert_eq!(report.profile_hash, migrate::profile_hash(s.dialect()));
    assert_eq!(
        report.models,
        vec![
            "AnonymousSatisfactionBucket",
            "ContentTranslation",
            "DisclosureCase",
            "DisclosureItem",
            "DisclosureRegisterEntry",
            "Feedback",
            "HoldItem",
            "Letter",
            "LetterComment",
            "Match",
            "ModerationEvent",
            "OriginRecord",
            "PreservationHold",
            "Reply",
            "SatisfactionReceipt",
            "SealedItem",
            "StaffAccessLog",
            "StaffAccessLogReview",
            "StaffAccount",
            "StaffAccountEvent",
            "SupportResource",
            "User",
            "UserSession"
        ]
    );
    assert_eq!(
        report.enums.keys().map(String::as_str).collect::<Vec<_>>(),
        vec![
            "AccessLogOutcome",
            "ActorRole",
            "AgeRange",
            "DisclosureGround",
            "DisclosureItemKind",
            "HoldEnd",
            "HoldTargetType",
            "LetterPool",
            "LetterStatus",
            "MaskState",
            "MatchStatus",
            "ModerationTargetType",
            "OriginTargetType",
            "OriginTier",
            "OsFamily",
            "RawSealState",
            "RegisterEntryKind",
            "ReplyStatus",
            "ReplyType",
            "RiskLevel",
            "SealState",
            "SealedCopyTargetType",
            "SessionClient",
            "StaffAccountStatus",
            "StaffEventAction",
            "StaffRole",
            "TranslationTargetType",
            "UserKind"
        ]
    );
    assert_eq!(report.enums["LetterPool"], vec!["PEER", "COUNSELOR"]);
    assert_eq!(report.enums["UserKind"], vec!["PERSON", "COUNSELOR"]);
    assert_eq!(report.enums["StaffRole"], vec!["ADMIN", "MODERATOR"]);
    assert_eq!(
        report.enums["ActorRole"],
        vec!["ADMIN", "MODERATOR", "SYSTEM", "COUNSELOR"]
    );
    assert_eq!(
        report.enums["SessionClient"],
        vec!["web", "maui", "winui", "other"]
    );
    assert_eq!(
        report.enums["OriginTargetType"],
        vec!["LETTER", "REPLY", "COMMENT"]
    );
    assert_eq!(
        report.enums["OsFamily"],
        vec![
            "android", "ios", "windows", "macos", "linux", "chromeos", "other"
        ]
    );
    assert_eq!(
        report.enums["SealState"],
        vec!["SEALED", "NO_KEY", "NO_ADDRESS", "FAILED"]
    );
    assert_eq!(
        report.enums["RiskLevel"],
        vec!["NORMAL", "SENSITIVE", "HIGH", "BLOCKED"]
    );
    assert_eq!(report.enums["SealedCopyTargetType"], vec!["LETTER"]);
    assert_eq!(
        report.enums["DisclosureGround"],
        vec![
            "WARRANT",
            "COURT_APPROVED_REQUEST",
            "COURT_ORDER",
            "EMERGENCY",
            "PRESERVATION",
            "SUBJECT_REQUEST"
        ]
    );
    assert_eq!(
        report.enums["HoldTargetType"],
        vec!["LETTER", "REPLY", "COMMENT", "USER", "SEALED_COPY"]
    );
    assert_eq!(report.enums["RegisterEntryKind"].len(), 7);
    assert!(
        report.enums["StaffEventAction"]
            .iter()
            .any(|action| action == "REPRESENTATIVE_SET")
    );
    // Passkey events are written; the retired ones stay readable.
    for action in [
        "ENROLLED",
        "PASSKEY_ADDED",
        "PASSKEY_REMOVED",
        "PASSKEY_RENAMED",
        "TOTP_ENABLED",
    ] {
        assert!(
            report.enums["StaffEventAction"].iter().any(|a| a == action),
            "{action}"
        );
    }
    s.ping().await.unwrap();
}

async fn data_contract_detects_drift(s: SqlStorage) {
    sqlx::query("DROP TABLE letter_comments")
        .execute(s.pool())
        .await
        .unwrap();
    let report = s.verify_data_contract().await.unwrap();
    assert!(!report.ok);
    assert!(
        report.errors.iter().any(|e| e == "Model 'LetterComment' is missing from the database schema (table 'letter_comments')."),
        "{:?}",
        report.errors
    );
    assert_eq!(report.models.len(), 22);
}

async fn migration_checksum_tamper_is_refused(s: SqlStorage) {
    assert_eq!(
        s.run_migrations().await.unwrap(),
        migrate::latest_version(s.dialect()),
        "re-running is a no-op"
    );
    // The dry run of an up-to-date database has nothing to do.
    let plan = s.migration_plan().await.unwrap();
    assert_eq!(plan.schema_version, migrate::latest_version(s.dialect()));
    assert_eq!(plan.latest_version, plan.schema_version);
    assert!(plan.pending.is_empty() && plan.refusal.is_none() && plan.seal_reset.is_none());
    assert!(plan.would_succeed());
    sqlx::query("UPDATE _hz_schema_migrations SET checksum = 'tampered' WHERE version = 1")
        .execute(s.pool())
        .await
        .unwrap();
    match s.run_migrations().await {
        Err(StorageError::Database(message)) => assert!(message.contains("checksum"), "{message}"),
        other => panic!("a modified migration must refuse to start: {other:?}"),
    }
    // The dry run names the same refusal and changes nothing.
    let plan = s.migration_plan().await.unwrap();
    assert!(
        plan.refusal
            .as_deref()
            .is_some_and(|r| r.contains("checksum")),
        "{plan:?}"
    );
    assert!(!plan.would_succeed());
    sqlx::query("UPDATE _hz_schema_migrations SET checksum = $1 WHERE version = 1")
        .bind(migrate::checksum(migrate::embedded(s.dialect())[0].sql))
        .execute(s.pool())
        .await
        .unwrap();
    s.run_migrations()
        .await
        .expect("restored checksum is accepted");

    sqlx::query("INSERT INTO _hz_schema_migrations (version, name, checksum, applied_at) VALUES (999, 'future', 'x', 0)")
        .execute(s.pool())
        .await
        .unwrap();
    match s.run_migrations().await {
        Err(StorageError::Database(message)) => assert!(message.contains("newer"), "{message}"),
        other => panic!("a database from a newer build must refuse to start: {other:?}"),
    }
    let plan = s.migration_plan().await.unwrap();
    assert!(
        plan.refusal.as_deref().is_some_and(|r| r.contains("newer")),
        "{plan:?}"
    );
    assert_eq!(plan.schema_version, 999);
}

async fn demo_seed_stores_only_hashes(s: SqlStorage) {
    let leftover = user(&s).await;
    let seed = seed_demo_data(&s, "46HZ-", &testing::test_code_hasher(), t0())
        .await
        .unwrap();
    assert!(
        s.get_user(&leftover.id).await.unwrap().is_none(),
        "the demo seed wipes existing rows"
    );
    assert_eq!(seed.users.len(), 4);
    assert_eq!(seed.support_resources, 10);
    assert_eq!(
        seed.users
            .iter()
            .map(|u| u.anonymous_handle.as_str())
            .collect::<Vec<_>>(),
        vec!["Letter MIRA", "Letter SOL", "Letter HAN", "Letter NAMI"]
    );
    for demo in &seed.users {
        assert!(demo.migration_code.starts_with("46HZ-") && demo.migration_code.len() == 14);
        let found = s
            .find_user_by_migration_hash(&testing::test_code_hasher().hash(&demo.migration_code))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.id, demo.user_id);
    }
    let writer = s.get_user(&seed.users[0].user_id).await.unwrap().unwrap();
    assert_eq!(writer.trust_score, 54);

    let inbox = s
        .list_author_letters(&seed.users[0].user_id, t0())
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(
        (
            inbox[0].status,
            inbox[0].delivered_reply_count,
            inbox[0].active_reply_count
        ),
        (LetterStatus::Approved, 1, 2)
    );
    let high = s
        .get_letter(&seed.high_risk_letter_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (high.status, high.risk_level),
        (LetterStatus::RoutedToSupport, RiskLevel::High)
    );
    // The demo minor's letter is in the counselor pool, and the minor
    // answers no peer letter.
    let young = &seed.users[3];
    assert_eq!(young.role, "young_writer");
    assert_eq!(high.author_id, young.user_id);
    assert_eq!(high.pool, hz_core::LetterPool::Counselor);
    assert!(
        s.list_sent_replies(&young.user_id, 0)
            .await
            .unwrap()
            .is_empty()
    );
    let pending_reply = s.get_reply(&seed.pending_reply_id).await.unwrap().unwrap();
    assert_eq!(pending_reply.status, ReplyStatus::Pending);
    assert_eq!(pending_reply.responder_id, seed.users[2].user_id);
    assert_eq!(
        s.list_moderation_events(Default::default())
            .await
            .unwrap()
            .len(),
        4
    );
    assert!(
        s.take_due_letter_dispatches(t0(), 0)
            .await
            .unwrap()
            .is_empty(),
        "demo rows are already delivered"
    );

    for (table, column) in testing::text_columns(&s).await.unwrap() {
        for value in testing::text_values(&s, &table, &column).await.unwrap() {
            assert!(
                !value.contains("46HZ-"),
                "plaintext demo code stored in {table}.{column}"
            );
        }
    }
}

/// The purge runs while another writer (another process on SQLite, another
/// connection on Postgres) holds an uncommitted origin insert: it waits or
/// skips the invisible row instead of failing, and a later run takes it.
async fn origin_purge_waits_for_an_outside_writer(s: SqlStorage) {
    let member = user(&s).await;
    let old = t0() - Duration::days(200);
    let insert = |id: &'static str| {
        sqlx::query(
            "INSERT INTO origin_records (id, target_type, target_id, user_id, collected_at, client, \
             seal_state, content_sha256, tier) VALUES ($1, 'REPLY', $1, $2, $3, 'maui', 'NO_ADDRESS', $4, 'ORDINARY')",
        )
        .bind(id)
        .bind(member.id.clone())
        .bind(old.timestamp_millis())
        .bind("f".repeat(64))
    };
    insert("committed").execute(s.pool()).await.unwrap();

    // The outside writer holds its write lock (uncommitted) first.
    let mut writer = s.pool().acquire().await.unwrap();
    let begin = match s.dialect() {
        hz_storage::Dialect::Sqlite => "BEGIN IMMEDIATE",
        hz_storage::Dialect::Postgres => "BEGIN",
    };
    sqlx::raw_sql(begin).execute(&mut *writer).await.unwrap();
    insert("pending").execute(&mut *writer).await.unwrap();

    let purge = tokio::spawn({
        let s = s.clone();
        async move { s.purge_origin_records(t0()).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    sqlx::raw_sql("COMMIT").execute(&mut *writer).await.unwrap();
    drop(writer);

    let first = purge
        .await
        .unwrap()
        .expect("the purge waits for the writer instead of failing");
    let second = s.purge_origin_records(t0()).await.unwrap();
    assert_eq!(
        first + second,
        2,
        "both old records go ({first} + {second})"
    );
    for id in ["committed", "pending"] {
        assert!(
            s.list_origin_records(OriginTargetType::Reply, id)
                .await
                .unwrap()
                .is_empty()
        );
    }
}

/// Several processes (replicas) starting together seed the crisis lines once.
async fn concurrent_resource_seeds_insert_once(s: SqlStorage) {
    const SEEDERS: usize = 4;
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(SEEDERS));
    let tasks: Vec<_> = (0..SEEDERS)
        .map(|_| {
            let (s, barrier) = (s.clone(), barrier.clone());
            tokio::spawn(async move {
                barrier.wait().await;
                seed_support_resources_if_empty(&s, t0()).await
            })
        })
        .collect();
    let mut inserted = 0;
    for task in futures::future::join_all(tasks).await {
        inserted += task.unwrap().expect("seed");
    }
    assert_eq!(inserted, 10, "exactly one seeder inserted the rows");
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM support_resources").await,
        10,
        "no duplicated hotlines"
    );
}

/// Tag filtering folds case with full Unicode rules on both engines (SQLite's
/// built-in `lower()` is ASCII-only).
async fn admin_tag_filter_folds_unicode_case(s: SqlStorage) {
    let author = user(&s).await;
    let mut tagged = draft_input(&author.id, RiskLevel::Normal);
    tagged.emotion_tags = vec!["Épuisé".into(), "  ".into(), "ÜBERFORDERT".into()];
    let letter = testing::submit_draft(&s, tagged, t0()).await;
    assert_eq!(letter.emotion_tags, vec!["épuisé", "überfordert"]);
    assert_eq!(
        s.get_letter(&letter.id)
            .await
            .unwrap()
            .unwrap()
            .emotion_tags,
        vec!["épuisé", "überfordert"],
        "stored lowercased"
    );
    testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    for query in ["Épuisé", "épuisé", "ÉPUISÉ", "überFORDERT"] {
        let page = s
            .admin_list_letters(AdminLetterQuery {
                emotion_tag: Some(query.into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(
            page.rows
                .iter()
                .map(|r| r.letter.id.as_str())
                .collect::<Vec<_>>(),
            vec![letter.id.as_str()],
            "filter {query:?}"
        );
    }
}
