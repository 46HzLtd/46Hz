//! The engine transfer (`hz_storage::transfer`, `hz-server transfer`): an
//! embedded database filled through the storage API, with rows in every one
//! of the 32 tables, is copied into an empty PostgreSQL schema and compared
//! value by value; and every refusal leaves the target without a copied row
//! and the source file untouched. That includes the checks that decide the
//! COMMIT (row counts, content digests, the order of the event tables, the
//! register head), each made to fail by a target that stores something else
//! than it is given; a COMMIT that fails; and a server that names the user
//! or the database of the URL in its answer.
//!
//! All of it needs both engines, so each test is skipped without
//! `HZ_TEST_DATABASE_URL` (but the one for the helpers that change a test
//! URL). A test drops the schema it made: a copied database per run would
//! otherwise wait for the sweep.
#![allow(unused_macros)]

#[macro_use]
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Duration;
use common::*;
use hz_core::crypto::{generate_session_token, hash_session_token, sha256_hex};
use hz_core::{
    AccessLogOutcome, AgeRange, DisclosureGround, HoldTargetType, OriginTargetType, ReplyStatus,
    RiskLevel, StaffRole, new_id,
};
use hz_storage::seed::seed_support_resources_if_empty;
use hz_storage::transfer::{self, ColumnKind, TABLES, TransferError, TransferReport, check_code};
use hz_storage::{
    BuildBundleFn, BundleDraft, DisclosureNotice, DisclosureTarget, HoldItem, ModerationLogQuery,
    NewComment, NewDisclosure, NewDraft, NewPreservationHold, NewStaffAccessLog,
    NewStaffAccessLogReview, NewStaffAccount, NewUser, RegisterActor, SealCopyFn, SealedCopyInput,
    SealedCopyPayload, SealedTextValue, SessionClient, SettingsAudit, SqlStorage,
    StaffAccessLogQuery, StaffAccount, StaffCodeUse, StaffLoginSuccess, StaffPassphrase,
    StorageConfig, StorageEngine, SubmitCounselorReply, SubmitFeedback, SupportResourceInput,
    SupportResourceOrder, testing,
};
use sqlx::{Connection, Row};

const SIGNER: &str = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";
const RECIPIENT: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const SIGNATURE: &str =
    "-----BEGIN 46HZ SERVER SIGNATURE V4-----\ntest\n-----END 46HZ SERVER SIGNATURE V4-----\n";

/// Runs `$body` with the configuration of a fresh, empty PostgreSQL test
/// schema, or says that the test was skipped.
macro_rules! with_target {
    ($name:literal, |$target:ident| $body:block) => {
        match testing::postgres_test_config().await {
            Some($target) => $body,
            None => eprintln!(concat!(
                "skipped ",
                $name,
                ": HZ_TEST_DATABASE_URL is not set"
            )),
        }
    };
}

fn armored(marker: &str) -> String {
    format!(
        "-----BEGIN 46HZ SEALED RECORD V4-----\n{marker}\n-----END 46HZ SEALED RECORD V4-----\n"
    )
}

fn words_digest(login_id: &str) -> String {
    sha256_hex(format!("words of {login_id}"))
}

async fn staff(s: &SqlStorage, login_id: &str, role: StaffRole) -> StaffAccount {
    s.create_staff_account(
        NewStaffAccount {
            login_id: login_id.to_owned(),
            display_name: format!("{login_id} 담당"),
            role,
            passphrase: StaffPassphrase {
                digest: words_digest(login_id),
                iterations: 1,
            },
            enrollment_expires_at: Some(t0() + Duration::days(7)),
            dev_seeded: false,
        },
        None,
        t0(),
    )
    .await
    .unwrap()
}

fn builder() -> BuildBundleFn {
    Box::new(|draft: BundleDraft| {
        let sealed = draft
            .texts
            .iter()
            .map(|text| SealedTextValue {
                item_id: text.item_id.clone(),
                sealed: armored(&format!("sealed text of {}", text.item_id)),
            })
            .collect();
        draft.into_bundle(sealed, Some(SIGNER), &[RECIPIENT.to_owned()], |_| {
            Ok(Some(SIGNATURE.to_owned()))
        })
    })
}

fn sealing() -> SealCopyFn {
    Box::new(move |input: SealedCopyInput| {
        Ok(Some(SealedCopyPayload {
            sealed: armored(&format!("copy {}", input.item_id)),
            seal_signer: Some(SIGNER.to_owned()),
            seal_recipients: vec![RECIPIENT.to_owned()],
            content_sha256: sha256_hex(input.raw_text.as_bytes()),
            raw_sealed: input.raw_sealed,
        }))
    })
}

fn hold_input(actor: &RegisterActor, targets: Vec<HoldItem>) -> NewPreservationHold {
    NewPreservationHold {
        agency: "서울중앙지방검찰청".into(),
        document_number: "2026-보존-17".into(),
        request_sha256: Some(sha256_hex("scan of the request")),
        note: Some("담당 검사실 확인".into()),
        received_at: t0(),
        hold_days: 60,
        targets,
        actor: actor.clone(),
    }
}

fn access(
    staff: &StaffAccount,
    minute: i64,
    task: &str,
    target: Option<&str>,
) -> NewStaffAccessLog {
    NewStaffAccessLog {
        staff_id: staff.id.clone(),
        login_id: staff.login_id.clone(),
        accessed_at: mins(minute),
        client_ip: "2001:db8::42".into(),
        task: task.to_owned(),
        target_kind: target.map(|_| "LETTER".to_owned()),
        target_id: target.map(str::to_owned),
        target_user_id: None,
        outcome: if target.is_some() {
            AccessLogOutcome::Allowed
        } else {
            AccessLogOutcome::Denied
        },
    }
}

/// What the comparison after the transfer looks up again.
struct Filled {
    user_ids: Vec<String>,
    letter_ids: Vec<String>,
    reply_ids: Vec<String>,
    staff_ids: Vec<String>,
    hold_id: String,
    case_id: String,
    kept_at: chrono::DateTime<chrono::Utc>,
}

/// Rows in every one of the 32 tables, written the way the server writes
/// them.
async fn fill(s: &SqlStorage) -> Filled {
    // People: three adults with a device session each, one aged 14 to 17.
    let author = user(s).await;
    let responder = user(s).await;
    let second = user(s).await;
    let young = s
        .create_user(
            NewUser {
                age_range: AgeRange::Under18,
                ..testing::consented_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    s.create_session(
        &author.id,
        &hash_session_token(&generate_session_token()),
        SessionClient::Winui,
        mins(1),
    )
    .await
    .unwrap();

    // A peer letter with an approved reply, feedback with mixed flags (and a
    // report), a pending second reply and a passage comment.
    let letter = approved(s, &author.id).await;
    let reply = reply_as(s, &letter.id, &responder.id, mins(2)).await;
    moderate_reply(s, &reply.id, ReplyStatus::Approved, mins(3), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: true,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some("조금 단정적으로 느껴졌어요".into()),
        },
        mins(4),
    )
    .await
    .unwrap();
    s.submit_satisfaction(&reply.id, &author.id, 5, mins(4))
        .await
        .unwrap();
    let pending = reply_as(s, &letter.id, &second.id, mins(5)).await;
    s.add_comment(
        NewComment {
            comment_id: new_id(),
            letter_id: letter.id.clone(),
            author_id: responder.id.clone(),
            selected_text: "마음".into(),
            content: "이 문장이 오래 남아요. 🌙".into(),
            max_per_user: 10,
            origin: testing::origin_input(&responder.id, mins(6)),
            raw_seal: hz_storage::RawSealData::default(),
            mask_state: hz_core::MaskState::Full,
            pending_text: None,
        },
        mins(6),
    )
    .await
    .unwrap();
    // A second device answers too.
    let feedback_only = approved(s, &second.id).await;
    let other_reply = reply_as(s, &feedback_only.id, &author.id, mins(7)).await;
    moderate_reply(s, &other_reply.id, ReplyStatus::Approved, mins(7), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: other_reply.id.clone(),
            from_user_id: second.id.clone(),
            felt_understood: false,
            helpful: true,
            too_judgmental: false,
            too_much_advice: true,
            report_reason: None,
        },
        mins(8),
    )
    .await
    .unwrap();
    s.submit_satisfaction(&other_reply.id, &second.id, 4, mins(8))
        .await
        .unwrap();

    // A held HIGH letter, a draft with Chinese and emoji, and a letter in
    // the counselor pool that a counselor answers.
    let high = testing::create_submitted_letter(s, &author.id, RiskLevel::High, t0()).await;
    let draft = s
        .create_draft(
            NewDraft {
                raw_text: "今天心里有点沉，想找个人静静地听我说说话。谢谢你读到这里 🙏".into(),
                processed_text: "今天心里有点沉，想找个人静静地听我说说话。".into(),
                emotion_tags: vec!["孤独".into(), "TIRED".into()],
                situation_tags: Vec::new(),
                language: "zh_CN".into(),
                ..testing::draft_input(&second.id, RiskLevel::Normal)
            },
            mins(9),
        )
        .await
        .unwrap();
    let young_letter =
        testing::create_submitted_letter(s, &young.id, RiskLevel::Normal, mins(10)).await;

    // Staff: the representative, a moderator (signed in once) and a counselor.
    let rep_account = staff(s, "representative", StaffRole::Admin).await;
    let rep_account = s
        .set_staff_representative(&rep_account.id, true, t0())
        .await
        .unwrap();
    let rep = rep_account.register_actor();
    let moderator = staff(s, "moderator", StaffRole::Moderator).await;
    let counselor = staff(s, "counselor", StaffRole::Moderator).await;
    assert!(
        s.record_staff_login_success(
            &moderator.id,
            StaffLoginSuccess {
                credential_version: moderator.credential_version,
                upgraded_passphrase: None,
                code: StaffCodeUse::NewApp {
                    secret: "enc:v1:sealed-by-the-server".into(),
                    step: 42,
                },
            },
            mins(11),
        )
        .await
        .unwrap()
    );
    // What the external AI cost, two months of it.
    for month in ["2026-11", "2026-12"] {
        let used = hz_storage::AiUsageMonth {
            month: month.into(),
            calls: 3,
            input_tokens: 4_200,
            output_tokens: 900,
            cost_micro_usd: 28_710,
        };
        s.add_ai_usage(used, mins(11)).await.unwrap();
    }
    // Alerts to a closed console: the server's key and one browser.
    s.put_staff_push_key("enc:v1:push-key", None, mins(11))
        .await
        .unwrap();
    let browser = hz_storage::NewStaffPushSubscription {
        id: "f".repeat(64),
        account_id: moderator.id.clone(),
        sealed: "enc:v1:push-address".into(),
        locale: "ko_KR".into(),
    };
    s.put_staff_push_subscription(browser, 10, mins(11))
        .await
        .unwrap();
    s.mark_staff_push_sent(&"f".repeat(64), mins(12))
        .await
        .unwrap();
    // The code alone: one wrong code of nobody known, and a sign-in.
    let who = hz_storage::StaffCodeTry {
        device_id: "0".repeat(64),
        address_id: "1".repeat(64),
    };
    let limits = hz_storage::StaffCodeLimits {
        device: 3,
        address: 3,
        total: 10,
        since: mins(0),
    };
    s.begin_staff_code_try(&who, limits, mins(12))
        .await
        .unwrap()
        .expect("nothing is banned");
    s.staff_signed_in_on(
        &"2".repeat(64),
        &"3".repeat(64),
        &moderator.id,
        limits,
        mins(12),
    )
    .await
    .unwrap();
    // Their console: one open, one locked.
    for token in ["d".repeat(64), "e".repeat(64)] {
        s.start_staff_session(&token, &moderator.id, mins(731), mins(11))
            .await
            .unwrap();
    }
    assert!(
        s.lock_staff_session(&"e".repeat(64), mins(12))
            .await
            .unwrap()
    );
    let counselor_user = new_id();
    let counseled = s
        .submit_counselor_reply(
            SubmitCounselorReply {
                reply_id: new_id(),
                letter_id: young_letter.id.clone(),
                counselor_user_id: counselor_user.clone(),
                text: "편지를 보내줘서 고마워요. 천천히 이야기해 줘도 괜찮아요.".into(),
                actor: counselor.actor(),
                origin: testing::origin_input(&counselor_user, mins(12)),
                raw_seal: hz_storage::RawSealData::default(),
            },
            mins(12),
            60,
        )
        .await
        .unwrap();

    // The access log: two rows of the same millisecond, and two reviews.
    for (task, target) in [
        ("GET /api/v1/admin/letters/{id}", Some(letter.id.as_str())),
        ("GET /api/v1/admin/access-log", None),
        ("GET /api/v1/admin/letters/{id}", Some(high.id.as_str())),
    ] {
        s.record_staff_access(access(&moderator, 13, task, target))
            .await
            .unwrap();
    }
    for note in [Some("월간 점검"), None] {
        s.create_staff_access_log_review(NewStaffAccessLogReview {
            staff_id: rep_account.id.clone(),
            login_id: rep_account.login_id.clone(),
            reviewed_at: mins(14),
            note: note.map(str::to_owned),
        })
        .await
        .unwrap();
    }

    // Requests from authorities: a sealed origin, a preservation request
    // (extended), a letter deleted under it (a sealed copy stays), a
    // provision with its receipt: five register entries.
    let sealed = sqlx::query(
        "UPDATE origin_records SET seal_state = 'SEALED', sealed = $1, seal_signer = $2 \
         WHERE target_type = $3 AND target_id = $4",
    )
    .bind(armored("ORIGIN-OF-THE-LETTER"))
    .bind(SIGNER)
    .bind(OriginTargetType::Letter.as_str())
    .bind(&letter.id)
    .execute(s.pool())
    .await
    .unwrap();
    assert_eq!(sealed.rows_affected(), 1);
    let doomed = approved(s, &author.id).await;
    let doomed_reply = reply_as(s, &doomed.id, &responder.id, mins(15)).await;
    let hold = s
        .create_preservation_hold(
            hold_input(
                &rep,
                vec![
                    HoldItem::new(HoldTargetType::Reply, doomed_reply.id.clone()),
                    HoldItem::new(HoldTargetType::User, author.id.clone()),
                ],
            ),
            mins(16),
        )
        .await
        .unwrap();
    s.extend_preservation_hold(&hold.id, 30, &rep, mins(17))
        .await
        .unwrap();
    s.delete_letter_with_seal(&author.id, &doomed.id, mins(18), Some(sealing()))
        .await
        .unwrap();
    let export = s
        .export_disclosure(
            NewDisclosure {
                ground: DisclosureGround::Warrant,
                agency: "서울중앙지방법원".into(),
                document_number: "2026-영장-204".into(),
                request_sha256: Some(sha256_hex("scan of the warrant")),
                period_from: Some(t0()),
                period_to: None,
                note: None,
                targets: vec![DisclosureTarget {
                    target_type: OriginTargetType::Letter,
                    target_id: letter.id.clone(),
                    origin: true,
                    text: true,
                }],
                notice: DisclosureNotice {
                    from: Some(mins(600)),
                    secrecy: true,
                    reason: None,
                },
                actor: rep.clone(),
            },
            builder(),
            mins(19),
        )
        .await
        .unwrap();
    s.record_disclosure_receipt(&export.case.id, &sha256_hex("receipt"), &rep, mins(20))
        .await
        .unwrap();
    let second_hold = s
        .create_preservation_hold(
            hold_input(
                &rep,
                vec![HoldItem::new(HoldTargetType::Letter, high.id.clone())],
            ),
            mins(21),
        )
        .await
        .unwrap();
    s.release_preservation_hold(&second_hold.id, &rep, mins(22))
        .await
        .unwrap();

    // Settings, the scheduler's kept time, a logged-out staff token, and the
    // support resources: the seed plus one switched off.
    let settings = serde_json::to_value(hz_core::EditableSystemSettings::factory()).unwrap();
    s.save_settings_json(
        &settings,
        SettingsAudit {
            action: "SYSTEM_SETTINGS_UPDATED".into(),
            reason: "Updated system settings".into(),
            previous_status: "LIVE".into(),
            new_status: "PERSISTED".into(),
            actor: rep_account.actor(),
        },
        mins(23),
    )
    .await
    .unwrap();
    let kept_at = mins(24);
    s.save_kept_time(kept_at).await.unwrap();
    s.revoke_staff_token(&sha256_hex("a staff token"), mins(720))
        .await
        .unwrap();
    assert_eq!(seed_support_resources_if_empty(s, t0()).await.unwrap(), 10);
    s.save_support_resource(
        SupportResourceInput {
            id: None,
            title: "임시 안내".into(),
            description: "운영 종료된 창구".into(),
            region: "KR".into(),
            language: "ko_KR".into(),
            url: Some("https://example.invalid/help?a=1&b=%20".into()),
            phone: None,
            active: false,
        },
        &rep_account.actor(),
        mins(25),
    )
    .await
    .unwrap();

    s.upsert_translation(
        hz_storage::NewContentTranslation {
            target_type: hz_core::TranslationTargetType::Letter,
            target_id: letter.id.clone(),
            target_locale: "en_US".into(),
            source_locale: Some("ko_KR".into()),
            source_hash: hz_core::crypto::sha256_hex(&letter.processed_text),
            translated_text: "Translated letter body for transfer test.".into(),
            model: "test-model".into(),
        },
        mins(26),
    )
    .await
    .unwrap();

    Filled {
        user_ids: vec![
            author.id,
            responder.id,
            second.id,
            young.id,
            counseled.reply.responder_id.clone(),
        ],
        letter_ids: vec![
            letter.id,
            feedback_only.id,
            high.id,
            draft.id,
            young_letter.id,
        ],
        reply_ids: vec![reply.id, pending.id, other_reply.id, counseled.reply.id],
        staff_ids: vec![rep_account.id, moderator.id, counselor.id],
        hold_id: hold.id,
        case_id: export.case.id,
        kept_at,
    }
}

async fn rows_in(s: &SqlStorage, table: &str) -> i64 {
    count(s, &format!("SELECT COUNT(*) AS n FROM \"{table}\"")).await
}

async fn row_counts(s: &SqlStorage) -> BTreeMap<&'static str, i64> {
    let mut counts = BTreeMap::new();
    for spec in TABLES {
        counts.insert(spec.name, rows_in(s, spec.name).await);
    }
    counts
}

/// The tables of the schema the target configuration names.
async fn target_tables(target: &StorageConfig) -> (SqlStorage, Vec<String>) {
    let storage = testing::open_without_migrating(target).await;
    let tables = sqlx::query(
        "SELECT table_name::text AS name FROM information_schema.tables \
         WHERE table_schema = current_schema() ORDER BY 1",
    )
    .fetch_all(storage.pool())
    .await
    .unwrap()
    .iter()
    .map(|row| row.try_get::<String, _>("name").unwrap())
    .collect();
    (storage, tables)
}

/// A target the transfer left without a copied row: either no table at all,
/// or this build's schema with every table empty.
async fn assert_target_holds_nothing(target: &StorageConfig) {
    let (storage, tables) = target_tables(target).await;
    if !tables.is_empty() {
        let counts = row_counts(&storage).await;
        assert!(
            counts.values().all(|n| *n == 0),
            "rows stayed in the target: {counts:?}"
        );
    }
    storage.close().await;
}

async fn drop_target(target: &StorageConfig) {
    testing::drop_test_schema(testing::open_without_migrating(target).await).await;
}

/// The embedded database of `dir`, as the transfer is given it.
fn database_of(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("46hz-test.db")
}

/// Stops the "server": closes the embedded engine and waits until SQLite
/// folded its WAL into the database file, which is then what the transfer
/// must leave untouched.
async fn stop(source: SqlStorage, dir: &tempfile::TempDir) -> PathBuf {
    let database = database_of(dir);
    testing::close_and_settle(source, &database).await;
    database
}

/// What must not change when the source is only read: the bytes of the
/// database file and the files beside it.
fn fingerprint(database: &Path) -> (String, Vec<String>) {
    let mut names: Vec<String> = std::fs::read_dir(database.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    (sha256_hex(std::fs::read(database).unwrap()), names)
}

fn refused(outcome: Result<TransferReport, TransferError>) -> TransferReport {
    match outcome {
        Err(TransferError::Refused(report)) => {
            assert!(!report.committed && !report.ok());
            *report
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn detail<'a>(report: &'a TransferReport, code: &str) -> &'a str {
    &report
        .checks
        .iter()
        .find(|check| check.code == code)
        .unwrap_or_else(|| panic!("no {code} check in {:?}", report.checks))
        .detail
}

/// Every TEXT column of every table holds the same values on both sides.
async fn assert_same_text(source: &SqlStorage, target: &SqlStorage) {
    let ledger = transfer::LEDGER_TABLE;
    let mut columns = testing::text_columns(source).await.unwrap();
    columns.retain(|(table, _)| table != ledger);
    columns.sort();
    let mut theirs = testing::text_columns(target).await.unwrap();
    theirs.retain(|(table, _)| table != ledger);
    theirs.sort();
    assert_eq!(columns, theirs, "the TEXT columns of the two schemas");
    assert!(columns.len() > 120, "{} TEXT columns", columns.len());
    for (table, column) in &columns {
        let mut ours = testing::text_values(source, table, column).await.unwrap();
        let mut copied = testing::text_values(target, table, column).await.unwrap();
        ours.sort();
        copied.sort();
        assert_eq!(ours, copied, "{table}.{column}");
    }
}

/// One cell of a row, as text: its kind, then the value.
fn cell(row: &sqlx::any::AnyRow, at: usize, kind: ColumnKind, sqlite: bool) -> String {
    match kind {
        ColumnKind::Text => match row.try_get::<Option<String>, _>(at).unwrap() {
            Some(text) => format!("T:{text}"),
            None => "T-".to_owned(),
        },
        ColumnKind::Int => match row.try_get::<Option<i64>, _>(at).unwrap() {
            Some(n) => format!("I:{n}"),
            None => "I-".to_owned(),
        },
        // INTEGER 0/1 on SQLite, BOOLEAN on PostgreSQL.
        ColumnKind::Flag if sqlite => match row.try_get::<Option<i64>, _>(at).unwrap() {
            Some(n) => format!("F:{n}"),
            None => "F-".to_owned(),
        },
        ColumnKind::Flag => match row.try_get::<Option<bool>, _>(at).unwrap() {
            Some(flag) => format!("F:{}", i64::from(flag)),
            None => "F-".to_owned(),
        },
        ColumnKind::Bytes => match row.try_get::<Option<Vec<u8>>, _>(at).unwrap() {
            Some(bytes) => format!("B:{bytes:02x?}"),
            None => "B-".to_owned(),
        },
    }
}

/// Every row of every table, read with plain SQL on both engines and
/// compared cell by cell (independent of the transfer's own digests).
async fn assert_same_rows(source: &SqlStorage, target: &SqlStorage) {
    let mut cells = 0;
    for spec in TABLES {
        let columns: Vec<String> = spec
            .columns
            .iter()
            .map(|column| format!("\"{}\"", column.name))
            .collect();
        let sql = format!("SELECT {} FROM \"{}\"", columns.join(", "), spec.name);
        let mut sides = Vec::new();
        for storage in [source, target] {
            let sqlite = storage.dialect() == hz_storage::Dialect::Sqlite;
            let mut rows: Vec<Vec<String>> = sqlx::query(&sql)
                .fetch_all(storage.pool())
                .await
                .unwrap()
                .iter()
                .map(|row| {
                    spec.columns
                        .iter()
                        .enumerate()
                        .map(|(at, column)| cell(row, at, column.kind, sqlite))
                        .collect()
                })
                .collect();
            rows.sort();
            sides.push(rows);
        }
        assert!(!sides[0].is_empty(), "{} is empty", spec.name);
        assert_eq!(sides[0], sides[1], "rows of {}", spec.name);
        cells += sides[0].len() * spec.columns.len();
    }
    assert!(cells > 1_000, "{cells} cells compared");
}

/// Everything the storage API reads, read from both engines and compared:
/// integers, flags and bytes besides text, and every order the API promises.
async fn assert_same_reads(source: &SqlStorage, target: &SqlStorage, filled: &Filled) {
    macro_rules! same {
        ($what:literal, |$s:ident| $read:expr) => {{
            let ours = {
                let $s = source;
                $read
            };
            let copied = {
                let $s = target;
                $read
            };
            assert_eq!(ours, copied, $what);
            ours
        }};
    }
    for id in &filled.user_ids {
        let user = same!("user", |s| s.get_user(id).await.unwrap());
        assert!(user.is_some(), "user {id}");
        same!("sessions", |s| s.list_sessions(id).await.unwrap());
        same!("activity", |s| s.user_activity_counts(id).await.unwrap());
    }
    for id in &filled.letter_ids {
        let letter = same!("letter", |s| s.get_letter(id).await.unwrap());
        assert!(letter.is_some(), "letter {id}");
        same!("letter origins", |s| s
            .list_origin_records(OriginTargetType::Letter, id)
            .await
            .unwrap());
        same!("admin letter detail", |s| s
            .admin_letter_detail(id)
            .await
            .unwrap());
    }
    for id in &filled.reply_ids {
        let reply = same!("reply", |s| s.get_reply(id).await.unwrap());
        assert!(reply.is_some(), "reply {id}");
        same!("admin reply detail", |s| s
            .admin_reply_detail(id)
            .await
            .unwrap());
    }
    // The author reads the letter with its replies, feedback and comments.
    let author = &filled.user_ids[0];
    let detail = same!("letter detail", |s| s
        .letter_detail(&filled.letter_ids[0], author, mins(600))
        .await
        .unwrap());
    assert!(detail.is_some());
    same!("reports", |s| s.list_reports(0).await.unwrap());
    same!("users", |s| s.list_users(0).await.unwrap());

    // Staff accounts and their events.
    let accounts = same!("staff accounts", |s| s.list_staff_accounts().await.unwrap());
    assert_eq!(accounts.len(), 3);
    assert_eq!(accounts.iter().filter(|a| a.is_representative).count(), 1);
    let counselor_row = same!("counselor row", |s| s
        .counselor_user_id(&filled.staff_ids[2])
        .await
        .unwrap());
    assert_eq!(counselor_row.as_ref(), Some(&filled.user_ids[4]));
    for id in &filled.staff_ids {
        let events = same!("staff events", |s| s
            .list_staff_account_events(id, 0)
            .await
            .unwrap());
        assert!(!events.is_empty());
    }
    same!("passphrase iterations", |s| s
        .list_staff_passphrase_iterations()
        .await
        .unwrap());

    // The event tables, in the order the API lists them (newest first, rows
    // of the same millisecond by their position).
    let events = same!("moderation events", |s| s
        .list_moderation_events(ModerationLogQuery {
            target_type: None,
            target_id: None,
            limit: 500,
        })
        .await
        .unwrap());
    assert!(events.len() >= 15, "{} moderation events", events.len());
    let stamps: Vec<_> = events.iter().map(|event| event.created_at).collect();
    assert!(
        stamps.windows(2).any(|pair| pair[0] == pair[1]),
        "no two events share a millisecond, so their order proves nothing"
    );
    let log = same!("access log", |s| s
        .list_staff_access_logs(StaffAccessLogQuery {
            staff_id: None,
            login_id: None,
            from: None,
            to: None,
            page: 0,
            page_size: 100,
        })
        .await
        .unwrap());
    assert_eq!(log.rows.len(), 3);
    let reviews = same!("access log reviews", |s| s
        .list_staff_access_log_reviews(0)
        .await
        .unwrap());
    assert_eq!(reviews.len(), 2);

    // Requests from authorities and the register.
    let hold = same!("hold", |s| s
        .get_preservation_hold(&filled.hold_id)
        .await
        .unwrap());
    assert!(hold.is_some());
    same!("holds", |s| s.list_preservation_holds(0).await.unwrap());
    let case = same!("case", |s| s
        .get_disclosure_case(&filled.case_id)
        .await
        .unwrap());
    assert!(case.is_some());
    same!("cases", |s| s.list_disclosure_cases(0).await.unwrap());
    let entries = same!("register", |s| s.list_register_entries(0, 0).await.unwrap());
    assert_eq!(entries.len(), 6);
    let verified = same!("register verification", |s| s
        .verify_disclosure_register()
        .await
        .unwrap());
    assert!(verified.ok());
    assert_eq!((verified.verified, verified.head.seq), (6, 6));
    same!("sealed copies", |s| s.list_sealed_items(0).await.unwrap());
    same!("troubling origins", |s| s
        .list_troubling_origin_records(0)
        .await
        .unwrap());

    // Settings, the kept time, revocations, support resources.
    let settings = same!("settings", |s| s.load_settings_json().await.unwrap());
    assert!(settings.is_some());
    let kept = same!("kept time", |s| s.load_kept_time().await.unwrap());
    assert_eq!(kept, Some(filled.kept_at));
    let revoked = same!("revocations", |s| s
        .list_staff_token_revocations(t0())
        .await
        .unwrap());
    assert_eq!(revoked.len(), 1);
    let resources = same!("support resources", |s| s
        .list_support_resources(SupportResourceOrder::Admin)
        .await
        .unwrap());
    assert_eq!(resources.len(), 11);
    assert_eq!(resources.iter().filter(|r| !r.active).count(), 1);
    same!("dashboard", |s| s
        .dashboard_metrics(t0() - Duration::days(1))
        .await
        .unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_row_of_every_table_arrives_and_the_target_serves() {
    with_target!(
        "every_row_of_every_table_arrives_and_the_target_serves",
        |target| {
            let (source, dir) = testing::temp_storage().await;
            let filled = fill(&source).await;
            let counts = row_counts(&source).await;
            let empty: Vec<_> = counts.iter().filter(|(_, n)| **n == 0).collect();
            assert!(empty.is_empty(), "tables the fixture left empty: {empty:?}");
            assert_eq!(counts.len(), 32);
            let database = stop(source, &dir).await;
            let before = fingerprint(&database);

            // The dry run: every check passes, and nothing is written, not even
            // the schema.
            let planned = transfer::plan(&database, &target).await.unwrap();
            assert!(planned.dry_run && !planned.committed && planned.ok());
            assert_eq!(planned.target.schema_version, Some(0));
            assert!(!planned.target.schema_created);
            assert!(detail(&planned, check_code::TARGET_SCHEMA).contains("will create"));
            let (unmigrated, tables) = target_tables(&target).await;
            unmigrated.close().await;
            assert_eq!(tables, Vec::<String>::new(), "a dry run creates nothing");
            assert_eq!(fingerprint(&database), before);

            // The transfer.
            let report = transfer::run(&database, &target).await.unwrap();
            assert!(!report.dry_run && report.committed && report.ok());
            assert_eq!(fingerprint(&database), before, "the source is only read");
            let latest = hz_storage::migrate::latest_version(hz_storage::Dialect::Postgres);
            assert_eq!(report.source.schema_version, Some(latest));
            assert_eq!(report.target.schema_version, Some(latest));
            assert!(report.target.schema_created);
            assert_eq!(report.target.engine, "postgres");
            assert_eq!(
                report.source.size_bytes,
                std::fs::metadata(&database).unwrap().len()
            );
            assert_eq!(
                report
                    .tables
                    .iter()
                    .map(|table| (table.name.as_str(), table.rows))
                    .collect::<Vec<_>>(),
                TABLES
                    .iter()
                    .map(|spec| (spec.name, counts[spec.name]))
                    .collect::<Vec<_>>()
            );
            assert_eq!(report.total_rows, counts.values().sum::<i64>());
            assert_eq!(report.tables, planned.tables);
            assert_eq!(report.register, planned.register);
            let register = report.register.clone().unwrap();
            assert!(register.verified);
            assert_eq!((register.entries, register.head_seq), (6, 6));
            assert_eq!(
                report
                    .checks
                    .iter()
                    .map(|check| check.code.as_str())
                    .collect::<Vec<_>>(),
                [
                    check_code::SOURCE_SCHEMA_VERSION,
                    check_code::SOURCE_INTEGRITY,
                    check_code::SOURCE_FOREIGN_KEYS,
                    check_code::TABLE_LIST,
                    check_code::SOURCE_REGISTER,
                    check_code::TARGET_ENCODING,
                    check_code::TARGET_SCHEMA,
                    check_code::TARGET_CONTRACT,
                    check_code::TARGET_EMPTY,
                    check_code::SOURCE_TEXT_NUL,
                    check_code::SOURCE_FLAGS,
                    check_code::SOURCE_TAGS,
                    check_code::ROW_COUNTS,
                    check_code::CONTENT_DIGESTS,
                    check_code::EVENT_ORDER,
                    check_code::REGISTER_HEAD,
                    check_code::SOURCE_UNCHANGED,
                ]
            );
            // Nothing of the database's content, and nothing of the URL.
            let printed = serde_json::to_string(&report).unwrap();
            let StorageConfig::Postgres { url, .. } = &target else {
                unreachable!("a PostgreSQL test configuration");
            };
            for secret in [
                url.as_str(),
                "ORIGIN-OF-THE-LETTER",
                "2001:db8::42",
                "마음",
                "representative",
            ] {
                assert!(!printed.contains(secret), "{secret} is in the report");
            }

            // The target opens the normal way (nothing left to migrate) and
            // holds what the source holds.
            let copied = hz_storage::connect(&target).await.unwrap();
            assert!(copied.verify_data_contract().await.unwrap().ok);
            assert_eq!(row_counts(&copied).await, counts);
            let source = hz_storage::connect_existing(&StorageConfig::embedded(&database))
                .await
                .unwrap();
            assert_same_text(&source, &copied).await;
            assert_same_rows(&source, &copied).await;
            assert_same_reads(&source, &copied, &filled).await;
            testing::close_and_settle(source, &database).await;

            // It takes writes: a new event sorts after the copied ones of the
            // same millisecond (the identity went on from the copied rows), and
            // the register goes on at the head.
            let newest = copied
                .record_staff_access(NewStaffAccessLog {
                    staff_id: filled.staff_ids[1].clone(),
                    login_id: "moderator".into(),
                    accessed_at: mins(13),
                    client_ip: "203.0.113.10".into(),
                    task: "GET /api/v1/admin/replies".into(),
                    target_kind: None,
                    target_id: None,
                    target_user_id: None,
                    outcome: AccessLogOutcome::Allowed,
                })
                .await
                .unwrap();
            let log = copied
                .list_staff_access_logs(StaffAccessLogQuery {
                    staff_id: None,
                    login_id: None,
                    from: None,
                    to: None,
                    page: 0,
                    page_size: 100,
                })
                .await
                .unwrap();
            assert_eq!(log.rows.len(), 4);
            assert_eq!(log.rows[0].id, newest.id, "the new row is the newest");
            let rep = copied
                .get_staff_account(&filled.staff_ids[0])
                .await
                .unwrap()
                .unwrap()
                .register_actor();
            copied
                .create_preservation_hold(
                    hold_input(
                        &rep,
                        vec![HoldItem::new(
                            HoldTargetType::Letter,
                            filled.letter_ids[0].clone(),
                        )],
                    ),
                    mins(30),
                )
                .await
                .unwrap();
            let verified = copied.verify_disclosure_register().await.unwrap();
            assert!(verified.ok());
            assert_eq!((verified.verified, verified.head.seq), (7, 7));
            // The seed does not run again: the resources came with the copy.
            assert_eq!(
                seed_support_resources_if_empty(&copied, t0())
                    .await
                    .unwrap(),
                0
            );
            let after_writes = row_counts(&copied).await;
            copied.close().await;

            // A second transfer is refused: the target is not empty any more.
            let again = refused(transfer::run(&database, &target).await);
            assert_eq!(again.failed_codes(), [check_code::TARGET_EMPTY]);
            assert!(detail(&again, check_code::TARGET_EMPTY).contains("users: 5 rows"));
            assert!(!again.target.schema_created);
            let again = refused(transfer::plan(&database, &target).await);
            assert_eq!(again.failed_codes(), [check_code::TARGET_EMPTY]);
            let kept = testing::open_without_migrating(&target).await;
            assert_eq!(
                row_counts(&kept).await,
                after_writes,
                "a refusal changes nothing"
            );
            assert_eq!(fingerprint(&database), before);
            testing::drop_test_schema(kept).await;
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dry_run_writes_nothing() {
    with_target!("a_dry_run_writes_nothing", |target| {
        let (source, dir) = testing::temp_storage().await;
        let author = user(&source).await;
        approved(&source, &author.id).await;
        let rows: i64 = row_counts(&source).await.values().sum();
        assert!(
            rows >= 5,
            "a user, a session, a letter, an origin, an event"
        );
        let database = stop(source, &dir).await;
        let before = fingerprint(&database);

        // On a target without tables.
        let planned = transfer::plan(&database, &target).await.unwrap();
        assert_eq!(planned.total_rows, rows);
        let (storage, tables) = target_tables(&target).await;
        assert!(tables.is_empty(), "a dry run does not migrate: {tables:?}");
        storage.close().await;

        // On a migrated and empty target: the same answer, still no row.
        hz_storage::connect(&target).await.unwrap().close().await;
        let planned = transfer::plan(&database, &target).await.unwrap();
        assert!(planned.ok() && !planned.committed);
        assert_eq!(
            planned.target.schema_version,
            Some(hz_storage::migrate::latest_version(
                hz_storage::Dialect::Postgres
            ))
        );
        assert!(detail(&planned, check_code::TARGET_EMPTY).contains("32 tables are empty"));
        assert!(
            !planned
                .checks
                .iter()
                .any(|check| check.code == check_code::SOURCE_UNCHANGED
                    || check.code == check_code::ROW_COUNTS),
            "a dry run copies nothing"
        );
        assert_target_holds_nothing(&target).await;
        assert_eq!(fingerprint(&database), before);

        // The transfer into the already migrated target creates no schema.
        let report = transfer::run(&database, &target).await.unwrap();
        assert!(report.committed && !report.target.schema_created);
        assert_eq!(report.tables, planned.tables);
        drop_target(&target).await;
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_target_a_server_was_started_against_is_refused() {
    with_target!(
        "a_target_a_server_was_started_against_is_refused",
        |target| {
            let (source, dir) = testing::temp_storage().await;
            user(&source).await;
            let database = stop(source, &dir).await;
            let before = fingerprint(&database);

            // What a first server start leaves: the schema, the ten seeded
            // support resources and the scheduler's kept time.
            let started = hz_storage::connect(&target).await.unwrap();
            seed_support_resources_if_empty(&started, t0())
                .await
                .unwrap();
            started.save_kept_time(t0()).await.unwrap();
            let seeded = row_counts(&started).await;
            started.close().await;

            for outcome in [
                transfer::plan(&database, &target).await,
                transfer::run(&database, &target).await,
            ] {
                let report = refused(outcome);
                assert_eq!(report.failed_codes(), [check_code::TARGET_EMPTY]);
                let why = detail(&report, check_code::TARGET_EMPTY);
                assert!(why.contains("support_resources: 10 rows"), "{why}");
                assert!(why.contains("scheduler_clock: 1 row"), "{why}");
                assert!(why.contains("recreate the database"), "{why}");
            }
            let kept = testing::open_without_migrating(&target).await;
            assert_eq!(row_counts(&kept).await, seeded, "nothing was merged");
            assert_eq!(fingerprint(&database), before);
            testing::drop_test_schema(kept).await;
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn values_postgres_cannot_hold_refuse_the_whole_copy() {
    with_target!(
        "values_postgres_cannot_hold_refuse_the_whole_copy",
        |target| {
            // A NUL character in the middle of the table that is copied second:
            // the rows before it were already inserted when it is met.
            let (source, dir) = testing::temp_storage().await;
            let author = user(&source).await;
            approved(&source, &author.id).await;
            let poisoned =
                "SENTINEL 편지\u{0}의 한가운데에 NUL 문자가 있어요. 다른 프로그램이 넣은 글자예요.";
            source
                .create_draft(
                    NewDraft {
                        raw_text: poisoned.into(),
                        processed_text: "가려진 글".into(),
                        ..testing::draft_input(&author.id, RiskLevel::Normal)
                    },
                    mins(1),
                )
                .await
                .unwrap();
            approved(&source, &author.id).await;
            let database = stop(source, &dir).await;
            let before = fingerprint(&database);

            let report = refused(transfer::plan(&database, &target).await);
            assert_eq!(report.failed_codes(), [check_code::SOURCE_TEXT_NUL]);
            let report = refused(transfer::run(&database, &target).await);
            assert_eq!(report.failed_codes(), [check_code::SOURCE_TEXT_NUL]);
            let why = detail(&report, check_code::SOURCE_TEXT_NUL);
            assert!(why.contains("letters.raw_text: 1 value"), "{why}");
            assert!(!serde_json::to_string(&report).unwrap().contains("SENTINEL"));
            // Every table was still read and counted.
            assert_eq!(report.tables[1].rows, 3);
            assert!(report.target.schema_created, "the schema may stay");
            assert_target_holds_nothing(&target).await;
            assert_eq!(fingerprint(&database), before);

            // A flag that is neither 0 nor 1 (only a program that switches the
            // CHECKs off can store one).
            let (source, dir) = testing::temp_storage().await;
            seed_support_resources_if_empty(&source, t0())
                .await
                .unwrap();
            let database = stop(source, &dir).await;
            let mut other = sqlx::AnyConnection::connect(&format!(
                "sqlite:{}?mode=rw",
                database.to_string_lossy().replace('\\', "/")
            ))
            .await
            .unwrap();
            sqlx::raw_sql(
                "PRAGMA ignore_check_constraints = ON; \
             UPDATE support_resources SET active = 2 WHERE region = 'CN'",
            )
            .execute(&mut other)
            .await
            .unwrap();
            other.close().await.unwrap();
            let before = fingerprint(&database);
            let report = refused(transfer::plan(&database, &target).await);
            assert_eq!(
                report.failed_codes(),
                [check_code::SOURCE_INTEGRITY, check_code::SOURCE_FLAGS]
            );
            let why = detail(&report, check_code::SOURCE_FLAGS);
            assert!(why.contains("support_resources.active: 3 values"), "{why}");
            // The real transfer stops at the first failed source check.
            let report = refused(transfer::run(&database, &target).await);
            assert_eq!(report.failed_codes(), [check_code::SOURCE_INTEGRITY]);
            assert!(report.tables.is_empty());
            assert_target_holds_nothing(&target).await;
            assert_eq!(fingerprint(&database), before);
            drop_target(&target).await;
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broken_register_or_an_older_source_is_refused_before_the_target_is_touched() {
    with_target!(
        "a_broken_register_or_an_older_source_is_refused_before_the_target_is_touched",
        |target| {
            // A register whose chain is broken: copied as it is, nobody
            // could ever correct it in PostgreSQL.
            let (source, dir) = testing::temp_storage().await;
            let rep = staff(&source, "representative", StaffRole::Admin).await;
            let rep = source
                .set_staff_representative(&rep.id, true, t0())
                .await
                .unwrap()
                .register_actor();
            let author = user(&source).await;
            for minute in 1..=3 {
                source
                    .create_preservation_hold(
                        hold_input(
                            &rep,
                            vec![HoldItem::new(HoldTargetType::User, author.id.clone())],
                        ),
                        mins(minute),
                    )
                    .await
                    .unwrap();
            }
            sqlx::raw_sql(
                "DROP TRIGGER disclosure_register_no_update; \
                 UPDATE disclosure_register SET payload = '{\"agency\":\"SENTINEL\"}' WHERE seq = 2",
            )
            .execute(source.pool())
            .await
            .unwrap();
            let database_path = stop(source, &dir).await;
            let before = fingerprint(&database_path);
            for outcome in [
                transfer::plan(&database_path, &target).await,
                transfer::run(&database_path, &target).await,
            ] {
                let report = refused(outcome);
                assert_eq!(report.failed_codes(), [check_code::SOURCE_REGISTER]);
                let why = detail(&report, check_code::SOURCE_REGISTER);
                assert!(why.contains("entry 2"), "{why}");
                assert!(!why.contains("SENTINEL"), "{why}");
                let register = report.register.unwrap();
                assert!(!register.verified);
                assert_eq!((register.entries, register.head_seq), (1, 1));
            }
            assert_eq!(fingerprint(&database_path), before);

            // A source an older release left.
            let latest = hz_storage::migrate::latest_version(hz_storage::Dialect::Sqlite);
            let (older, dir) = testing::temp_storage_at(latest - 1).await;
            let database_path = stop(older, &dir).await;
            let before = fingerprint(&database_path);
            for outcome in [
                transfer::plan(&database_path, &target).await,
                transfer::run(&database_path, &target).await,
            ] {
                let report = refused(outcome);
                assert_eq!(report.failed_codes(), [check_code::SOURCE_SCHEMA_VERSION]);
                assert_eq!(report.source.schema_version, Some(latest - 1));
                assert_eq!(
                    report.target.schema_version, None,
                    "the target was not opened"
                );
                assert!(
                    detail(&report, check_code::SOURCE_SCHEMA_VERSION)
                        .contains("hz-server migrate")
                );
            }
            assert_eq!(fingerprint(&database_path), before);

            // None of the four runs created anything in the target.
            let (storage, tables) = target_tables(&target).await;
            assert!(tables.is_empty(), "{tables:?}");
            testing::drop_test_schema(storage).await;
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_target_in_another_schema_state_is_refused() {
    let (source, dir) = testing::temp_storage().await;
    user(&source).await;
    let database = stop(source, &dir).await;
    let before = fingerprint(&database);
    let latest = hz_storage::migrate::latest_version(hz_storage::Dialect::Postgres);

    // An older schema (a database an older server made).
    with_target!("a_target_in_another_schema_state_is_refused", |target| {
        let older = testing::open_without_migrating(&target).await;
        testing::migrate_until(&older, latest - 1).await.unwrap();
        older.close().await;
        for outcome in [
            transfer::plan(&database, &target).await,
            transfer::run(&database, &target).await,
        ] {
            let report = refused(outcome);
            assert_eq!(report.failed_codes(), [check_code::TARGET_SCHEMA]);
            assert_eq!(report.target.schema_version, Some(latest - 1));
            assert!(!report.target.schema_created);
            let why = detail(&report, check_code::TARGET_SCHEMA);
            assert!(why.contains("recreate the database"), "{why}");
        }
        // It was not migrated on the way.
        let kept = testing::open_without_migrating(&target).await;
        assert_eq!(
            kept.migration_plan().await.unwrap().schema_version,
            latest - 1
        );
        testing::drop_test_schema(kept).await;
    });

    // Tables nobody's ledger knows: one of our names, and a stranger's.
    with_target!("a_target_in_another_schema_state_is_refused", |target| {
        let foreign = testing::open_without_migrating(&target).await;
        sqlx::raw_sql("CREATE TABLE users (id TEXT PRIMARY KEY); CREATE TABLE coupons (id TEXT)")
            .execute(foreign.pool())
            .await
            .unwrap();
        foreign.close().await;
        for outcome in [
            transfer::plan(&database, &target).await,
            transfer::run(&database, &target).await,
        ] {
            let report = refused(outcome);
            assert_eq!(report.failed_codes(), [check_code::TARGET_SCHEMA]);
            let why = detail(&report, check_code::TARGET_SCHEMA);
            assert!(why.contains("2 tables but no migration ledger"), "{why}");
        }
        let (kept, tables) = target_tables(&target).await;
        assert_eq!(
            tables,
            ["coupons", "users"],
            "nothing was created beside them"
        );
        testing::drop_test_schema(kept).await;
    });

    // This build's schema with one table more (a later migration this
    // transfer list does not know would look like this).
    with_target!("a_target_in_another_schema_state_is_refused", |target| {
        let extended = hz_storage::connect(&target).await.unwrap();
        sqlx::raw_sql("CREATE TABLE coupons (id TEXT); ALTER TABLE users ADD COLUMN nickname TEXT")
            .execute(extended.pool())
            .await
            .unwrap();
        extended.close().await;
        for outcome in [
            transfer::plan(&database, &target).await,
            transfer::run(&database, &target).await,
        ] {
            let report = refused(outcome);
            assert_eq!(report.failed_codes(), [check_code::TARGET_SCHEMA]);
            let why = detail(&report, check_code::TARGET_SCHEMA);
            assert!(why.contains("unknown table coupons"), "{why}");
            assert!(why.contains("unknown column users.nickname"), "{why}");
        }
        assert_target_holds_nothing(&target).await;
        drop_target(&target).await;
    });
    assert_eq!(fingerprint(&database), before);
}

/// Another empty test schema, inside a test that was already given one.
async fn another_target() -> StorageConfig {
    testing::postgres_test_config()
        .await
        .expect("HZ_TEST_DATABASE_URL was set a moment ago")
}

/// Migrates the empty schema of `target` (as `hz-server migrate` would have)
/// and then runs `sql` in it: something neither the transfer's schema check
/// nor the data contract looks at, which changes what the target stores.
async fn tamper(target: &StorageConfig, sql: &str) {
    let migrated = hz_storage::connect(target).await.unwrap();
    sqlx::raw_sql(sql).execute(migrated.pool()).await.unwrap();
    migrated.close().await;
}

/// A trigger that runs `body` before every row inserted into `table`.
fn before_insert(table: &str, body: &str) -> String {
    format!(
        "CREATE FUNCTION hz_test_tamper() RETURNS trigger LANGUAGE plpgsql AS $tamper$\n\
         BEGIN\n{body}\nEND;\n$tamper$;\n\
         CREATE TRIGGER hz_test_tamper BEFORE INSERT ON \"{table}\" \
         FOR EACH ROW EXECUTE FUNCTION hz_test_tamper()"
    )
}

/// One way a target can store something else than it was given, and the
/// checks that must then refuse the commit: exactly these, in this order.
struct Tampering {
    what: &'static str,
    table: &'static str,
    body: &'static str,
    failed: &'static [&'static str],
    /// A failed check and what its detail must say.
    says: &'static [(&'static str, &'static str)],
}

/// The checks that decide the COMMIT, each made to fail. Everything before
/// them passes (the schema is this build's and every table is empty): only
/// the comparison of what was read back with what was read from the source
/// stands between a wrong copy and a commit that could never be corrected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_copy_that_does_not_read_back_as_the_source_is_never_committed() {
    with_target!(
        "a_copy_that_does_not_read_back_as_the_source_is_never_committed",
        |first| {
            let (source, dir) = testing::temp_storage().await;
            fill(&source).await;
            let counts = row_counts(&source).await;
            assert_eq!(counts["feedback"], 2, "one helpful, one not");
            assert_eq!(counts["staff_access_log"], 3, "two allowed, one denied");
            assert!(counts["letter_comments"] >= 1 && counts["disclosure_register"] >= 2);
            assert!(counts["moderation_events"] >= 2, "an order needs two rows");
            let database = stop(source, &dir).await;
            let before = fingerprint(&database);

            let cases = [
                Tampering {
                    what: "a value arrives changed",
                    table: "letter_comments",
                    body: "NEW.content := NEW.content || '!'; RETURN NEW;",
                    failed: &[check_code::CONTENT_DIGESTS],
                    says: &[(
                        check_code::CONTENT_DIGESTS,
                        "differ from the source in letter_comments",
                    )],
                },
                Tampering {
                    what: "a row does not arrive",
                    table: "feedback",
                    body: "IF NEW.helpful THEN RETURN NULL; END IF; RETURN NEW;",
                    failed: &[check_code::ROW_COUNTS, check_code::CONTENT_DIGESTS],
                    says: &[
                        (
                            check_code::ROW_COUNTS,
                            "the row counts differ (feedback: 2 in the source, 1 in the target)",
                        ),
                        (
                            check_code::CONTENT_DIGESTS,
                            "differ from the source in feedback",
                        ),
                    ],
                },
                Tampering {
                    what: "a register entry arrives changed",
                    table: "disclosure_register",
                    body: "NEW.payload := NEW.payload || ' '; RETURN NEW;",
                    failed: &[check_code::CONTENT_DIGESTS, check_code::REGISTER_HEAD],
                    says: &[
                        (
                            check_code::CONTENT_DIGESTS,
                            "differ from the source in disclosure_register",
                        ),
                        (check_code::REGISTER_HEAD, "is not the source's"),
                    ],
                },
                // An event table answers every INSERT with the identity
                // value of the row: a row it did not keep has none, and is
                // found by the counts like any other.
                Tampering {
                    what: "an event does not arrive",
                    table: "staff_access_log",
                    body: "IF NEW.outcome = 'DENIED' THEN RETURN NULL; END IF; RETURN NEW;",
                    failed: &[check_code::ROW_COUNTS, check_code::CONTENT_DIGESTS],
                    says: &[
                        (
                            check_code::ROW_COUNTS,
                            "the row counts differ (staff_access_log: 3 in the source, 2 in the target)",
                        ),
                        (
                            check_code::CONTENT_DIGESTS,
                            "differ from the source in staff_access_log",
                        ),
                    ],
                },
                // The events are numbered against the order they are
                // inserted in: every row arrives, with every value, and the
                // event queries would still list them backwards.
                Tampering {
                    what: "the events are numbered backwards",
                    table: "moderation_events",
                    body: "NEW.seq := -NEW.seq; RETURN NEW;",
                    failed: &[check_code::EVENT_ORDER],
                    says: &[(
                        check_code::EVENT_ORDER,
                        "the order of the rows differs in moderation_events",
                    )],
                },
            ];
            let mut first = Some(first);
            for case in cases {
                let target = match first.take() {
                    Some(target) => target,
                    None => another_target().await,
                };
                tamper(&target, &before_insert(case.table, case.body)).await;
                // A dry run writes nothing, so it cannot see it.
                let planned = transfer::plan(&database, &target).await.unwrap();
                assert!(planned.ok(), "{}: {:?}", case.what, planned.checks);

                let report = refused(transfer::run(&database, &target).await);
                assert_eq!(report.failed_codes(), case.failed, "{}", case.what);
                for (code, words) in case.says {
                    let why = detail(&report, code);
                    assert!(why.contains(words), "{}: {why}", case.what);
                }
                // The whole source was read and counted, and the report
                // names tables only.
                assert_eq!(report.total_rows, counts.values().sum::<i64>());
                let printed = serde_json::to_string(&report).unwrap();
                for secret in ["마음", "🌙", "2001:db8::42", "ORIGIN-OF-THE-LETTER"] {
                    assert!(!printed.contains(secret), "{secret} is in the report");
                }
                assert_target_holds_nothing(&target).await;
                assert_eq!(fingerprint(&database), before, "{}", case.what);
                drop_target(&target).await;
            }

            // The same database goes over once nothing interferes.
            let target = another_target().await;
            let report = transfer::run(&database, &target).await.unwrap();
            assert!(report.committed && report.ok());
            drop_target(&target).await;
        }
    );
}

/// A COMMIT that returns an error is the one failure after which the target
/// may hold the copy (a connection lost after the server applied it). Here
/// the server refuses the commit itself, so nothing stays, but the transfer
/// cannot tell the two apart and must not say "nothing was committed".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_that_fails_is_reported_as_unknown() {
    with_target!("a_commit_that_fails_is_reported_as_unknown", |target| {
        let (source, dir) = testing::temp_storage().await;
        let author = user(&source).await;
        approved(&source, &author.id).await;
        let database = stop(source, &dir).await;
        let before = fingerprint(&database);

        // A deferred constraint trigger runs when the transaction commits.
        tamper(
            &target,
            "CREATE FUNCTION hz_test_refuse_commit() RETURNS trigger LANGUAGE plpgsql AS $refuse$\n\
             BEGIN\n    RAISE EXCEPTION 'this commit is refused';\nEND;\n$refuse$;\n\
             CREATE CONSTRAINT TRIGGER hz_test_refuse_commit AFTER INSERT ON users \
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION hz_test_refuse_commit()",
        )
        .await;
        let outcome = transfer::run(&database, &target).await;
        let Err(error @ TransferError::CommitUnknown(_)) = &outcome else {
            panic!("expected a failed commit, got {outcome:?}");
        };
        let message = error.to_string();
        assert!(
            message.starts_with("the commit of the copy failed (")
                && message.contains("this commit is refused"),
            "{message}"
        );
        assert!(
            message.contains(
                "it is not known whether the copy was committed: check the PostgreSQL database before another attempt"
            ),
            "{message}"
        );
        assert!(!message.contains("nothing was committed"), "{message}");
        assert!(!message.contains(&author.id), "{message}");
        // This time the server said no, so nothing stays.
        assert_target_holds_nothing(&target).await;
        assert_eq!(fingerprint(&database), before);

        // Without the trigger the same copy commits.
        let repaired = testing::open_without_migrating(&target).await;
        sqlx::raw_sql("DROP TRIGGER hz_test_refuse_commit ON users")
            .execute(repaired.pool())
            .await
            .unwrap();
        repaired.close().await;
        let report = transfer::run(&database, &target).await.unwrap();
        assert!(report.committed);
        drop_target(&target).await;
    });
}

/// `url` with another database name (its path).
fn with_database(url: &str, database: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url, None),
    };
    let authority = base.find("://").map_or(0, |at| at + 3);
    let end = base[authority..]
        .find('/')
        .map_or(base.len(), |at| authority + at);
    let mut changed = format!("{}/{database}", &base[..end]);
    if let Some(query) = query {
        changed.push('?');
        changed.push_str(query);
    }
    changed
}

/// `url` with another user name (a password stays).
fn with_user(url: &str, user: &str) -> String {
    let authority = url.find("://").map_or(0, |at| at + 3);
    let (scheme, rest) = url.split_at(authority);
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) => match rest[..at].split_once(':') {
            Some((_, password)) => format!("{scheme}{user}:{password}{}", &rest[at..]),
            None => format!("{scheme}{user}{}", &rest[at..]),
        },
        None => format!("{scheme}{user}@{rest}"),
    }
}

#[test]
fn test_urls_are_changed_in_one_place_only() {
    assert_eq!(
        with_database("postgres://hz46@localhost:5432/hz46_test", "other"),
        "postgres://hz46@localhost:5432/other"
    );
    assert_eq!(
        with_database("postgres://hz46:pw@db/hz46_test?sslmode=disable", "other"),
        "postgres://hz46:pw@db/other?sslmode=disable"
    );
    assert_eq!(
        with_database("postgres://localhost", "other"),
        "postgres://localhost/other"
    );
    assert_eq!(
        with_user("postgres://hz46@localhost:5432/hz46_test", "other"),
        "postgres://other@localhost:5432/hz46_test"
    );
    assert_eq!(
        with_user("postgres://hz46:p:w@db/hz46_test?a=b@c", "other"),
        "postgres://other:p:w@db/hz46_test?a=b@c"
    );
    assert_eq!(
        with_user("postgres://localhost/hz46_test", "other"),
        "postgres://other@localhost/hz46_test"
    );
}

/// Whether `message` reports a connection whose refusal never arrived. A
/// PostgreSQL backend on Windows sends its reason and exits, and Windows may
/// then reset the connection and discard what the client had not read yet:
/// the server's log shows "database ... does not exist" while the client saw
/// only the reset. A busy test run meets this now and then (CI did on
/// 2026-11-28), so on Windows it is the other acceptable answer.
fn refusal_lost_on_windows(message: &str) -> bool {
    cfg!(windows)
        && ["connection reset", "connection aborted"].iter().any(|kind| {
            message
                == format!(
                    "cannot connect to the PostgreSQL database of DATABASE_URL: the server could not be reached ({kind})"
                )
        })
}

/// What a PostgreSQL server answers when the URL names a database or a user
/// it does not have repeats that name. The transfer says which of the two
/// was refused and repeats nothing of the URL.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_database_or_a_user_the_server_does_not_know_is_never_named() {
    with_target!(
        "a_database_or_a_user_the_server_does_not_know_is_never_named",
        |target| {
            const NO_DATABASE: &str = "sentinel_no_such_database";
            const NO_USER: &str = "sentinel_no_such_user";
            let StorageConfig::Postgres {
                url,
                max_connections,
                connect_timeout,
                idle_timeout,
                schema,
            } = target
            else {
                unreachable!("a PostgreSQL test configuration");
            };
            let (source, dir) = testing::temp_storage().await;
            user(&source).await;
            let database = stop(source, &dir).await;
            let before = fingerprint(&database);

            for (wrong, reason) in [
                (
                    with_database(&url, NO_DATABASE),
                    "the database named in the URL does not exist",
                ),
                (
                    with_user(&url, NO_USER),
                    "the server refused the user name or the password",
                ),
            ] {
                assert_ne!(wrong, url);
                // In a test schema, and as `hz-server transfer` opens it.
                for schema in [schema.clone(), None] {
                    let wrong = StorageConfig::Postgres {
                        url: wrong.clone(),
                        max_connections,
                        connect_timeout,
                        idle_timeout,
                        schema,
                    };
                    for outcome in [
                        transfer::plan(&database, &wrong).await,
                        transfer::run(&database, &wrong).await,
                    ] {
                        let Err(TransferError::Failed(message)) = &outcome else {
                            panic!("expected a refused connection, got {outcome:?}");
                        };
                        let refused = format!(
                            "cannot connect to the PostgreSQL database of DATABASE_URL: {reason}"
                        );
                        assert!(
                            *message == refused || refusal_lost_on_windows(message),
                            "expected {refused:?}, got {message:?}"
                        );
                        assert!(
                            !message.contains(NO_DATABASE) && !message.contains(NO_USER),
                            "{message}"
                        );
                    }
                }
            }
            assert_eq!(fingerprint(&database), before);
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_source_that_is_still_written_to_is_never_committed() {
    with_target!(
        "a_source_that_is_still_written_to_is_never_committed",
        |target| {
            // The server was not stopped: it keeps committing while the copy
            // runs.
            let (source, dir) = testing::temp_storage().await;
            for _ in 0..40 {
                user(&source).await;
            }
            let database = database_of(&dir);
            let stop = Arc::new(AtomicBool::new(false));
            let written = Arc::new(Mutex::new(0u32));
            let writer = {
                let (source, stop, written) =
                    (source.clone(), Arc::clone(&stop), Arc::clone(&written));
                tokio::spawn(async move {
                    while !stop.load(Ordering::Relaxed) {
                        user(&source).await;
                        *written.lock().unwrap() += 1;
                    }
                })
            };
            let outcome = transfer::run(&database, &target).await;
            stop.store(true, Ordering::Relaxed);
            writer.await.unwrap();
            assert!(*written.lock().unwrap() > 0, "the writer never ran");

            let report = refused(outcome);
            assert_eq!(report.failed_codes(), [check_code::SOURCE_UNCHANGED]);
            let why = detail(&report, check_code::SOURCE_UNCHANGED);
            assert!(why.contains("stop the service"), "{why}");
            // The copy itself was consistent (one snapshot), and still nothing
            // of it stays.
            for code in [
                check_code::ROW_COUNTS,
                check_code::CONTENT_DIGESTS,
                check_code::EVENT_ORDER,
                check_code::REGISTER_HEAD,
            ] {
                assert!(
                    report
                        .checks
                        .iter()
                        .any(|check| check.code == code && check.ok),
                    "{code}"
                );
            }
            assert!(report.tables[0].rows >= 40);
            assert_target_holds_nothing(&target).await;

            // Once the server is stopped the same database goes over.
            source.close().await;
            let report = transfer::run(&database, &target).await.unwrap();
            assert!(report.committed);
            assert!(report.tables[0].rows > 40);
            drop_target(&target).await;
        }
    );
}
