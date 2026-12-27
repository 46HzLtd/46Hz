//! Test support (`cfg(test)` or feature `testing`): throwaway databases and
//! small fixtures shared by this crate's tests and downstream crates.
//!
//! - [`temp_storage`]: a migrated embedded engine in a temporary directory.
//! - [`postgres_storage`]: when `HZ_TEST_DATABASE_URL` is set, a migrated
//!   Postgres engine isolated in a fresh schema (via `search_path`); `None`
//!   otherwise so callers can skip.
//! - [`postgres_test_config`]: the configuration of such a schema before
//!   anything was migrated (the empty target of an engine transfer).
//! - [`new_test_schema`]: the name of every Postgres test schema. Nothing
//!   drops a test's schema when it ends, so the first call in a process
//!   sweeps away the ones earlier runs left ([`sweep_stale_test_schemas`]).

use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use hz_core::crypto::{generate_session_token, hash_session_token, sha256_hex};
use hz_core::{
    AgeRange, Letter, LetterStatus, MaskState, OsFamily, ReplyType, RiskLevel, SealState,
    StaffActor, StaffRole, User, new_id,
};
use sqlx::{AnyConnection, Connection};
use tokio::sync::OnceCell;

use crate::config::{
    DEFAULT_CONNECT_TIMEOUT_MS, DEFAULT_IDLE_TIMEOUT_MS, DEFAULT_POOL_MAX, StorageConfig, connect,
    install_drivers, open,
};
use crate::engine::{
    ConfirmDraft, ModerateLetter, NewDraft, NewOriginRecord, NewUser, RawSealData, SessionClient,
    StorageEngine,
};
use crate::error::StorageResult;
use crate::sql::{Dialect, RowExt, SqlStorage};

/// Environment variable that enables the Postgres variants of the suite.
pub const TEST_DATABASE_URL_ENV: &str = "HZ_TEST_DATABASE_URL";

/// Migration-code hasher keyed with a fixed, test-only pepper.
pub fn test_code_hasher() -> hz_core::crypto::MigrationCodeHasher {
    hz_core::crypto::MigrationCodeHasher::new(b"46hz-test-only-migration-code-pepper-0001")
        .expect("test pepper is long enough")
}

/// A fixed, millisecond-precise instant used as "now" by tests.
pub fn base_time() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 5, 9, 0, 0)
        .single()
        .expect("valid base time")
}

/// A migrated embedded engine backed by a file in a fresh temporary directory.
/// Keep the `TempDir` alive for as long as the storage is used.
pub async fn temp_storage() -> (SqlStorage, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().expect("create temporary directory");
    let storage = connect(&StorageConfig::embedded(dir.path().join("46hz-test.db")))
        .await
        .expect("open embedded test database");
    (storage, dir)
}

/// A migrated Postgres engine in a brand-new schema, or `None` when
/// `HZ_TEST_DATABASE_URL` is not set. Panics when the URL is set but unusable.
pub async fn postgres_storage() -> Option<SqlStorage> {
    Some(
        connect(&postgres_test_config().await?)
            .await
            .expect("open Postgres test schema"),
    )
}

/// The configuration of a Postgres engine in a brand-new schema that holds
/// nothing yet (no table, no migration ledger), or `None` when
/// `HZ_TEST_DATABASE_URL` is not set. [`connect`] migrates it;
/// [`open_without_migrating`] leaves it as it is.
pub async fn postgres_test_config() -> Option<StorageConfig> {
    let url = std::env::var(TEST_DATABASE_URL_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty())?;
    let schema = new_test_schema(&url).await;
    Some(StorageConfig::Postgres {
        url,
        max_connections: DEFAULT_POOL_MAX,
        connect_timeout: Duration::from_millis(DEFAULT_CONNECT_TIMEOUT_MS),
        idle_timeout: Duration::from_millis(DEFAULT_IDLE_TIMEOUT_MS),
        schema: Some(schema),
    })
}

/// Every Postgres test schema name starts with this; the sweep never looks at
/// a schema outside it.
pub const TEST_SCHEMA_PREFIX: &str = "hz_test_";

/// A test schema whose name was stamped longer ago than this is left over
/// from an earlier run and swept. Far longer than one full
/// `cargo test --workspace` run, so a run going on at the same time (another
/// checkout, the CI runner) never loses its schemas.
pub const STALE_TEST_SCHEMA_AGE: Duration = Duration::from_secs(3 * 60 * 60);

/// How long a sweep waits for a lock on one schema before it skips it, so a
/// schema still in use cannot hold up the tests.
const SWEEP_LOCK_TIMEOUT: &str = "SET lock_timeout = '10s'";

/// The name of a Postgres test schema made at `now`:
/// `hz_test_<unix seconds>_<id>`, only lowercase letters, digits and
/// underscores (what `connect_postgres` accepts). The time stamp is what lets
/// [`sweep_stale_test_schemas`] tell a left-over schema from one in use.
/// Tests take their names from [`new_test_schema`].
pub fn test_schema_name(now: DateTime<Utc>) -> String {
    format!(
        "{TEST_SCHEMA_PREFIX}{}_{}",
        now.timestamp().max(0),
        new_id()
    )
}

/// What a schema name says about the test run that made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TestSchemaKind {
    /// `hz_test_<unix seconds>_<id>` ([`test_schema_name`]).
    Stamped(i64),
    /// `hz_test_<id>` with the exact shape of `new_id()` (24 characters), as
    /// builds before the time stamp named them. A pre-fix build must not run
    /// its Postgres tests against the same database at the same time: its
    /// schemas carry no time and are swept on sight.
    Legacy,
}

/// The length of a `new_id()` (cuid2), which old unstamped names carry.
const LEGACY_ID_LEN: usize = 24;

fn test_schema_kind(name: &str) -> Option<TestSchemaKind> {
    // `new_id()`: a cuid2, which starts with a lowercase letter.
    fn is_id(s: &str) -> bool {
        s.starts_with(|c: char| c.is_ascii_lowercase())
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }
    let rest = name.strip_prefix(TEST_SCHEMA_PREFIX)?;
    match rest.split_once('_') {
        Some((secs, id))
            if !secs.is_empty() && secs.chars().all(|c| c.is_ascii_digit()) && is_id(id) =>
        {
            secs.parse().ok().map(TestSchemaKind::Stamped)
        }
        Some(_) => None,
        None => (rest.len() == LEGACY_ID_LEN && is_id(rest)).then_some(TestSchemaKind::Legacy),
    }
}

/// Whether the sweep at `now` drops the schema `name`: a test schema stamped
/// more than [`STALE_TEST_SCHEMA_AGE`] before `now`, or one named the old way
/// with no time stamp. Any other name, test-like or not, is never touched.
pub fn is_stale_test_schema(name: &str, now: DateTime<Utc>) -> bool {
    match test_schema_kind(name) {
        Some(TestSchemaKind::Legacy) => true,
        Some(TestSchemaKind::Stamped(secs)) => {
            let max_age = i64::try_from(STALE_TEST_SCHEMA_AGE.as_secs()).unwrap_or(i64::MAX);
            now.timestamp().saturating_sub(secs) > max_age
        }
        None => false,
    }
}

/// What [`sweep_stale_test_schemas`] did.
#[derive(Debug, Default)]
pub struct TestSchemaSweep {
    /// Schemas dropped (or already gone when their turn came).
    pub dropped: Vec<String>,
    /// Schemas that could not be dropped, with the error.
    pub failed: Vec<(String, String)>,
}

/// Drops, on the Postgres database at `url`, every schema that
/// [`is_stale_test_schema`] calls stale at `now`: one `DROP SCHEMA ...
/// CASCADE` statement (one transaction) per schema on one plain connection,
/// since one transaction over thousands of schemas runs out of lock slots.
/// A schema that cannot be dropped is reported and skipped; the error is for
/// failing to connect or to list the schemas.
pub async fn sweep_stale_test_schemas(
    url: &str,
    now: DateTime<Utc>,
) -> StorageResult<TestSchemaSweep> {
    install_drivers();
    let mut conn = AnyConnection::connect(url).await?;
    let result = sweep_on(&mut conn, now).await;
    let _ = conn.close().await;
    result
}

async fn sweep_on(conn: &mut AnyConnection, now: DateTime<Utc>) -> StorageResult<TestSchemaSweep> {
    sqlx::raw_sql(SWEEP_LOCK_TIMEOUT)
        .execute(&mut *conn)
        .await?;
    let names = sqlx::query(
        "SELECT nspname::text AS name FROM pg_namespace WHERE starts_with(nspname::text, $1)",
    )
    .bind(TEST_SCHEMA_PREFIX)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|row| row.text("name"))
    .collect::<StorageResult<Vec<_>>>()?;
    let mut sweep = TestSchemaSweep::default();
    for name in names {
        if !is_stale_test_schema(&name, now) {
            continue;
        }
        // Safe to quote: a stale name holds only [a-z0-9_].
        match sqlx::raw_sql(&format!("DROP SCHEMA IF EXISTS \"{name}\" CASCADE"))
            .execute(&mut *conn)
            .await
        {
            Ok(_) => sweep.dropped.push(name),
            Err(e) => sweep.failed.push((name, e.to_string())),
        }
    }
    Ok(sweep)
}

/// Swept once per process (every `#[tokio::test]` has its own runtime; the
/// cell's waiting works across them).
static SWEPT: OnceCell<()> = OnceCell::const_new();

/// The name for a new Postgres test schema on the database at `url`
/// ([`test_schema_name`] for now). The first call in a process first sweeps
/// the stale test schemas earlier runs left behind
/// ([`sweep_stale_test_schemas`]); a failed sweep is reported on stderr and
/// never fails the test.
pub async fn new_test_schema(url: &str) -> String {
    SWEPT
        .get_or_init(|| async {
            match sweep_stale_test_schemas(url, Utc::now()).await {
                Ok(sweep) => {
                    if !sweep.failed.is_empty() {
                        eprintln!(
                            "swept {} stale Postgres test schemas; {} could not be dropped (first: {:?})",
                            sweep.dropped.len(),
                            sweep.failed.len(),
                            sweep.failed[0]
                        );
                    }
                }
                Err(e) => eprintln!("could not sweep stale Postgres test schemas: {e}"),
            }
        })
        .await;
    test_schema_name(Utc::now())
}

/// An embedded engine migrated only up to schema `version`, as an older
/// release left it (upgrade tests; finish with `run_migrations`).
pub async fn temp_storage_at(version: i64) -> (SqlStorage, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().expect("create temporary directory");
    let storage = open(&StorageConfig::embedded(dir.path().join("46hz-test.db")))
        .await
        .expect("open embedded test database");
    crate::migrate::run_until(&storage, version)
        .await
        .expect("migrate to the older version");
    (storage, dir)
}

/// Applies the embedded migrations of an engine opened by [`temp_storage_at`]
/// or [`postgres_storage_at`] up to and including schema `version` (an
/// upgrade test that checks one migration before a later one runs).
pub async fn migrate_until(storage: &SqlStorage, version: i64) -> StorageResult<i64> {
    crate::migrate::run_until(storage, version).await
}

/// [`temp_storage_at`] for Postgres, or `None` when `HZ_TEST_DATABASE_URL` is
/// not set.
pub async fn postgres_storage_at(version: i64) -> Option<SqlStorage> {
    let storage = open(&postgres_test_config().await?)
        .await
        .expect("open Postgres test schema");
    crate::migrate::run_until(&storage, version)
        .await
        .expect("migrate to the older version");
    Some(storage)
}

/// Closes an embedded test engine (pass the last clone) and waits until its
/// `-wal` and `-shm` files are gone: the database file is then as a stopped
/// server leaves it, and a test can tell whether something wrote to it.
///
/// `close` alone is not enough: the pool hands a connection that was just
/// used back on a spawned task, and one that arrives while `close` is
/// already waiting stays open until the pool itself is dropped. The last
/// connection to close is the one that folds the WAL into the database file.
pub async fn close_and_settle(storage: SqlStorage, database: &std::path::Path) {
    assert_eq!(
        storage.dialect(),
        Dialect::Sqlite,
        "only the embedded engine has a WAL"
    );
    storage.close().await;
    drop(storage);
    let beside = |suffix: &str| {
        let mut name = database.as_os_str().to_owned();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    for round in 0..1000 {
        if !beside("-wal").exists() && !beside("-shm").exists() {
            return;
        }
        // Two of the pool's connections that close at the same moment can each
        // find the other still open and skip the checkpoint. The WAL then stays
        // until a connection opens and closes alone (seen on Linux), so do that
        // once. A clone of the engine that is still alive keeps the WAL anyway.
        if round == 20 {
            fold_leftover_wal(database).await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "the WAL of {} did not go away: is a clone of the engine still alive?",
        database.display()
    );
}

/// Opens the database once more, alone, and closes it: the last connection to
/// close folds the WAL into the database file and removes it.
async fn fold_leftover_wal(database: &std::path::Path) {
    install_drivers();
    let url = crate::config::sqlite_url_with_mode(database, "rw");
    if let Ok(mut connection) = AnyConnection::connect(&url).await {
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&mut connection)
            .await;
        let _ = connection.close().await;
    }
}

/// Opens the configured engine as it is: nothing is migrated (a test that
/// looks at what an engine transfer left in its target).
pub async fn open_without_migrating(config: &StorageConfig) -> SqlStorage {
    open(config).await.expect("open the test database")
}

/// Drops the Postgres test schema `storage` works in and closes the engine,
/// for a test that fills its schema with a whole copied database: waiting
/// for the sweep would let the test database grow. Only a schema named by
/// [`new_test_schema`] is ever dropped.
pub async fn drop_test_schema(storage: SqlStorage) {
    assert_eq!(
        storage.dialect(),
        Dialect::Postgres,
        "only Postgres has test schemas"
    );
    let schema = sqlx::query("SELECT current_schema()::text AS name")
        .fetch_one(storage.pool())
        .await
        .expect("read the schema name")
        .text("name")
        .expect("schema name");
    assert!(
        test_schema_kind(&schema).is_some(),
        "refusing to drop {schema}: not a test schema"
    );
    // Safe to quote: a test schema name holds only [a-z0-9_].
    sqlx::raw_sql(&format!("DROP SCHEMA \"{schema}\" CASCADE"))
        .execute(storage.pool())
        .await
        .expect("drop the test schema");
    storage.close().await;
}

/// A staff actor for tests: the role and a fixed fake account id
/// (`test-admin` / `test-moderator`; audit rows have no foreign key).
pub fn test_actor(role: StaffRole) -> StaffActor {
    let id = match role {
        StaffRole::Admin => "test-admin",
        StaffRole::Moderator => "test-moderator",
    };
    StaffActor::new(role, id)
}

/// The schema-16 columns this build reads and writes on every letter and
/// user (`letters.pool`, `users.kind`). An upgrade test that writes its rows
/// through the storage API on a database an older release left adds them
/// for those setup writes, and drops them again
/// ([`drop_v16_columns`]) before the migration runner starts, so the upgrade
/// starts from the true older shape.
pub async fn add_v16_columns(storage: &SqlStorage) {
    sqlx::raw_sql(
        "ALTER TABLE letters ADD COLUMN pool TEXT NOT NULL DEFAULT 'PEER'; \
         ALTER TABLE users ADD COLUMN kind TEXT NOT NULL DEFAULT 'PERSON'",
    )
    .execute(storage.pool())
    .await
    .expect("add the schema-16 columns for setup writes");
}

/// Forgets the last accepted code of an account's authenticator app, so the
/// code of now works again: a test signs in more often than thirty seconds
/// allow.
pub async fn forget_staff_code_step(storage: &SqlStorage, account_id: &str) {
    sqlx::query(
        "UPDATE staff_accounts SET totp_last_step = 0 WHERE id = $1 AND totp_secret IS NOT NULL",
    )
    .bind(account_id)
    .execute(storage.pool())
    .await
    .expect("forget the last accepted step");
}

/// Undoes [`add_v16_columns`].
pub async fn drop_v16_columns(storage: &SqlStorage) {
    sqlx::raw_sql("ALTER TABLE letters DROP COLUMN pool; ALTER TABLE users DROP COLUMN kind")
        .execute(storage.pool())
        .await
        .expect("drop the schema-16 setup columns");
}

/// The schema-18 columns this build writes on every letter, reply, comment and
/// sealed copy (`raw_sealed`, `raw_seal_*`, `edit_sealed`, `mask_state`,
/// `pending_text`), `origin_records.hold_only` of schema 23, which it reads
/// there, and the staff authenticator columns of schema 24. An upgrade test that writes its rows through the storage API
/// on a database an older release left adds them for setup writes and drops
/// them again ([`drop_v18_columns`]) before the migration runner starts.
pub async fn add_v18_columns(storage: &SqlStorage) {
    sqlx::raw_sql(
        "ALTER TABLE letters ADD COLUMN raw_sealed TEXT; \
         ALTER TABLE letters ADD COLUMN raw_seal_state TEXT NOT NULL DEFAULT 'NO_KEY'; \
         ALTER TABLE letters ADD COLUMN raw_seal_signer TEXT; \
         ALTER TABLE letters ADD COLUMN raw_seal_recipients TEXT; \
         ALTER TABLE letters ADD COLUMN edit_sealed TEXT; \
         ALTER TABLE letters ADD COLUMN mask_state TEXT NOT NULL DEFAULT 'FULL'; \
         ALTER TABLE letters ADD COLUMN pending_text TEXT; \
         ALTER TABLE replies ADD COLUMN raw_sealed TEXT; \
         ALTER TABLE replies ADD COLUMN raw_seal_state TEXT NOT NULL DEFAULT 'NO_KEY'; \
         ALTER TABLE replies ADD COLUMN raw_seal_signer TEXT; \
         ALTER TABLE replies ADD COLUMN raw_seal_recipients TEXT; \
         ALTER TABLE replies ADD COLUMN mask_state TEXT NOT NULL DEFAULT 'FULL'; \
         ALTER TABLE replies ADD COLUMN pending_text TEXT; \
         ALTER TABLE letter_comments ADD COLUMN raw_sealed TEXT; \
         ALTER TABLE letter_comments ADD COLUMN raw_seal_state TEXT NOT NULL DEFAULT 'NO_KEY'; \
         ALTER TABLE letter_comments ADD COLUMN raw_seal_signer TEXT; \
         ALTER TABLE letter_comments ADD COLUMN raw_seal_recipients TEXT; \
         ALTER TABLE letter_comments ADD COLUMN mask_state TEXT NOT NULL DEFAULT 'FULL'; \
         ALTER TABLE letter_comments ADD COLUMN pending_text TEXT",
    )
    .execute(storage.pool())
    .await
    .expect("add the schema-18 columns for setup writes");
    if staff_lack_an_authenticator(storage).await {
        let number = match storage.dialect() {
            Dialect::Sqlite => "INTEGER",
            Dialect::Postgres => "BIGINT",
        };
        sqlx::raw_sql(&format!(
            "ALTER TABLE staff_accounts ADD COLUMN totp_secret TEXT; \
             ALTER TABLE staff_accounts ADD COLUMN totp_enabled_at {number}; \
             ALTER TABLE staff_accounts ADD COLUMN totp_last_step {number}"
        ))
        .execute(storage.pool())
        .await
        .expect("add the schema-24 staff columns for setup writes");
    }
    if storage.schema_version().await.unwrap_or(0) >= 9 {
        sqlx::raw_sql("ALTER TABLE sealed_items ADD COLUMN raw_sealed TEXT")
            .execute(storage.pool())
            .await
            .expect("add sealed_items.raw_sealed for setup writes");
    }
    if !has_origin_records(storage).await {
        return;
    }
    let hold_only = match storage.dialect() {
        Dialect::Sqlite => "INTEGER NOT NULL DEFAULT 0",
        Dialect::Postgres => "BOOLEAN NOT NULL DEFAULT FALSE",
    };
    sqlx::raw_sql(&format!(
        "ALTER TABLE origin_records ADD COLUMN hold_only {hold_only}"
    ))
    .execute(storage.pool())
    .await
    .expect("add origin_records.hold_only for setup writes");
}

/// Whether `staff_accounts` stands without the authenticator columns this
/// build reads: schema 14 dropped those of an earlier try, 24 adds them.
async fn staff_lack_an_authenticator(storage: &SqlStorage) -> bool {
    matches!(storage.schema_version().await, Ok(14..=23))
}

/// Whether the database has origin records (schema 4), whatever its version
/// table says: a test may have undone that schema by hand.
async fn has_origin_records(storage: &SqlStorage) -> bool {
    sqlx::raw_sql("SELECT id FROM origin_records LIMIT 1")
        .execute(storage.pool())
        .await
        .is_ok()
}

/// Undoes [`add_v18_columns`].
pub async fn drop_v18_columns(storage: &SqlStorage) {
    sqlx::raw_sql(
        "ALTER TABLE letters DROP COLUMN raw_sealed; \
         ALTER TABLE letters DROP COLUMN raw_seal_state; \
         ALTER TABLE letters DROP COLUMN raw_seal_signer; \
         ALTER TABLE letters DROP COLUMN raw_seal_recipients; \
         ALTER TABLE letters DROP COLUMN edit_sealed; \
         ALTER TABLE letters DROP COLUMN mask_state; \
         ALTER TABLE letters DROP COLUMN pending_text; \
         ALTER TABLE replies DROP COLUMN raw_sealed; \
         ALTER TABLE replies DROP COLUMN raw_seal_state; \
         ALTER TABLE replies DROP COLUMN raw_seal_signer; \
         ALTER TABLE replies DROP COLUMN raw_seal_recipients; \
         ALTER TABLE replies DROP COLUMN mask_state; \
         ALTER TABLE replies DROP COLUMN pending_text; \
         ALTER TABLE letter_comments DROP COLUMN raw_sealed; \
         ALTER TABLE letter_comments DROP COLUMN raw_seal_state; \
         ALTER TABLE letter_comments DROP COLUMN raw_seal_signer; \
         ALTER TABLE letter_comments DROP COLUMN raw_seal_recipients; \
         ALTER TABLE letter_comments DROP COLUMN mask_state; \
         ALTER TABLE letter_comments DROP COLUMN pending_text",
    )
    .execute(storage.pool())
    .await
    .expect("drop the schema-18 setup columns");
    if staff_lack_an_authenticator(storage).await {
        sqlx::raw_sql(
            "ALTER TABLE staff_accounts DROP COLUMN totp_secret; \
             ALTER TABLE staff_accounts DROP COLUMN totp_enabled_at; \
             ALTER TABLE staff_accounts DROP COLUMN totp_last_step",
        )
        .execute(storage.pool())
        .await
        .expect("drop the schema-24 staff setup columns");
    }
    if storage.schema_version().await.unwrap_or(0) >= 9 {
        sqlx::raw_sql("ALTER TABLE sealed_items DROP COLUMN raw_sealed")
            .execute(storage.pool())
            .await
            .expect("drop sealed_items.raw_sealed setup column");
    }
    if !has_origin_records(storage).await {
        return;
    }
    sqlx::raw_sql("ALTER TABLE origin_records DROP COLUMN hold_only")
        .execute(storage.pool())
        .await
        .expect("drop origin_records.hold_only setup column");
}

/// The state a database upgraded from schema 15 leaves for someone who said
/// they are 14 to 17 (migration 0016's backfill, for one user): the age band
/// is `UNDER_18`, their letters are in the counselor pool and the open leases
/// on them ended, while the replies already written (to their letters by
/// peers, and theirs to peer letters) stay. Tests write the "before" rows as
/// an adult through the storage API, then call this.
pub async fn backfill_minor(storage: &SqlStorage, user_id: &str) {
    for sql in [
        "UPDATE users SET age_range = 'UNDER_18' WHERE id = $1",
        "UPDATE letters SET pool = 'COUNSELOR' WHERE author_id = $1",
        "UPDATE matches SET status = 'EXPIRED' WHERE status = 'OFFERED' \
         AND letter_id IN (SELECT id FROM letters WHERE author_id = $1)",
    ] {
        sqlx::query(sql)
            .bind(user_id)
            .execute(storage.pool())
            .await
            .expect("backfill a minor as migration 0016 does");
    }
}

/// Onboarding input with random credential hashes and no recorded consent
/// (so it also works on a database migrated only to an older schema; use
/// [`consented_user_input`] for a user as the onboarding route creates it).
pub fn new_user_input() -> NewUser {
    NewUser {
        language: "ko_KR".into(),
        theme_preference: "system".into(),
        age_range: AgeRange::Adult,
        preferred_reply_type: ReplyType::Comfort,
        migration_code_hash: sha256_hex(new_id()),
        session_token_hash: hash_session_token(&generate_session_token()),
        consent_version: None,
    }
}

/// [`new_user_input`] with the consent to the processing of sensitive
/// information, to the current wording (schema 10 and later).
pub fn consented_user_input() -> NewUser {
    NewUser {
        consent_version: Some(hz_core::SENSITIVE_CONSENT_VERSION.to_owned()),
        ..new_user_input()
    }
}

pub async fn create_user(storage: &SqlStorage, now: DateTime<Utc>) -> User {
    storage
        .create_user(new_user_input(), now)
        .await
        .expect("create user")
}

pub fn draft_input(author_id: &str, risk_level: RiskLevel) -> NewDraft {
    NewDraft {
        letter_id: None,
        author_id: author_id.to_owned(),
        raw_text: "오늘은 마음이 조금 무겁고 누군가 제 이야기를 조용히 들어주었으면 좋겠어요. 긴 하루였어요.".into(),
        processed_text: "오늘은 마음이 조금 무겁고 누군가 제 이야기를 조용히 들어주었으면 좋겠어요.".into(),
        emotion_tags: vec!["lonely".into(), "tired".into()],
        situation_tags: vec!["work".into()],
        desired_reply_type: ReplyType::JustBeingHeard,
        risk_level,
        language: "ko_KR".into(),
        max_replies: 7,
        raw_seal: RawSealData::default(),
        mask_state: MaskState::Full,
        pending_text: None,
    }
}

/// An unsealed (`NO_KEY`) origin row for `user_id`, as a development server
/// without seal keys writes it.
pub fn origin_input(user_id: &str, now: DateTime<Utc>) -> NewOriginRecord {
    NewOriginRecord {
        id: new_id(),
        user_id: user_id.to_owned(),
        collected_at: now,
        client: SessionClient::Web,
        os_family: Some(OsFamily::Windows),
        seal_state: SealState::NoKey,
        sealed: None,
        seal_signer: None,
        seal_recipients: Vec::new(),
        content_sha256: sha256_hex(new_id()),
    }
}

/// DRAFT → confirmed (routed by `risk_level`).
pub async fn create_submitted_letter(
    storage: &SqlStorage,
    author_id: &str,
    risk_level: RiskLevel,
    now: DateTime<Utc>,
) -> Letter {
    submit_draft(storage, draft_input(author_id, risk_level), now).await
}

/// Writes `input` as a DRAFT and sends it at once.
pub async fn submit_draft(storage: &SqlStorage, input: NewDraft, now: DateTime<Utc>) -> Letter {
    let risk_level = input.risk_level;
    let draft = storage
        .create_draft(input, now)
        .await
        .expect("create draft");
    let author_id = draft.author_id.as_str();
    storage
        .confirm_draft(
            ConfirmDraft {
                author_id: author_id.to_owned(),
                letter_id: draft.id,
                raw_text: None,
                processed_text: draft.processed_text,
                risk_level,
                origin: origin_input(author_id, now),
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            now,
        )
        .await
        .expect("confirm draft")
}

/// A letter that a server before 2026-12 rejected on its own (BLOCKED,
/// REJECTED, trust taken). Nothing writes such a row any more, but they stay
/// and staff may restore them.
pub async fn create_automatically_rejected_letter(
    storage: &SqlStorage,
    author_id: &str,
    now: DateTime<Utc>,
) -> Letter {
    let letter = create_submitted_letter(storage, author_id, RiskLevel::High, now).await;
    for sql in [
        "UPDATE letters SET risk_level = 'BLOCKED', status = 'REJECTED' WHERE id = $1",
        "UPDATE moderation_events SET new_status = 'REJECTED' \
         WHERE target_type = 'LETTER' AND target_id = $1",
        "UPDATE users SET trust_score = trust_score - 15 \
         WHERE id = (SELECT author_id FROM letters WHERE id = $1)",
    ] {
        sqlx::query(sql)
            .bind(letter.id.as_str())
            .execute(storage.pool())
            .await
            .expect("rewrite the letter as an older server left it");
    }
    storage
        .get_letter(&letter.id)
        .await
        .expect("read the letter")
        .expect("the letter exists")
}

/// A NORMAL letter approved by an admin with the given Schumann delay.
pub async fn create_approved_letter_with_delay(
    storage: &SqlStorage,
    author_id: &str,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> Letter {
    let letter = create_submitted_letter(storage, author_id, RiskLevel::Normal, now).await;
    storage
        .moderate_letter(
            ModerateLetter {
                letter_id: letter.id,
                status: LetterStatus::Approved,
                risk_level: RiskLevel::Normal,
                reason: None,
                actor: test_actor(StaffRole::Admin),
            },
            now,
            delay_seconds,
        )
        .await
        .expect("approve letter")
}

/// A NORMAL letter approved with no delivery delay (immediately in the pool).
pub async fn create_approved_letter(
    storage: &SqlStorage,
    author_id: &str,
    now: DateTime<Utc>,
) -> Letter {
    create_approved_letter_with_delay(storage, author_id, now, 0).await
}

/// `(table, column)` for every TEXT column of every application table.
pub async fn text_columns(storage: &SqlStorage) -> StorageResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    match storage.dialect() {
        Dialect::Sqlite => {
            let tables = sqlx::query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .fetch_all(storage.pool())
            .await?;
            for table in tables {
                let table = table.text("name")?;
                let columns = sqlx::query(&format!(
                    "SELECT name, type FROM pragma_table_info('{table}')"
                ))
                .fetch_all(storage.pool())
                .await?;
                for column in columns {
                    if column.text("type")?.eq_ignore_ascii_case("TEXT") {
                        out.push((table.clone(), column.text("name")?));
                    }
                }
            }
        }
        Dialect::Postgres => {
            let rows = sqlx::query(
                "SELECT table_name::text AS t, column_name::text AS c FROM information_schema.columns \
                 WHERE table_schema = current_schema() AND data_type = 'text'",
            )
            .fetch_all(storage.pool())
            .await?;
            for row in rows {
                out.push((row.text("t")?, row.text("c")?));
            }
        }
    }
    Ok(out)
}

/// Every non-NULL value of one TEXT column.
pub async fn text_values(
    storage: &SqlStorage,
    table: &str,
    column: &str,
) -> StorageResult<Vec<String>> {
    let sql = format!("SELECT \"{column}\" AS v FROM \"{table}\" WHERE \"{column}\" IS NOT NULL");
    let rows = sqlx::query(&sql).fetch_all(storage.pool()).await?;
    rows.iter().map(|r| r.text("v")).collect()
}

/// Drops `staff_access_log` on a throwaway test database so access-log writes
/// fail cleanly (used to verify fail-closed behaviour on staff endpoints).
pub async fn drop_staff_access_log_table(storage: &SqlStorage) -> StorageResult<()> {
    sqlx::query("DROP TABLE staff_access_log")
        .execute(storage.pool())
        .await?;
    Ok(())
}

/// Takes the table of the AI's cost away, so that writing to it fails as on a
/// database in trouble, or brings it back with its rows.
pub async fn hide_ai_usage_table(storage: &SqlStorage, hidden: bool) -> StorageResult<()> {
    let (from, to) = if hidden {
        ("ai_usage_months", "ai_usage_months_hidden")
    } else {
        ("ai_usage_months_hidden", "ai_usage_months")
    };
    sqlx::raw_sql(&format!("ALTER TABLE {from} RENAME TO {to}"))
        .execute(storage.pool())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;

    #[test]
    fn test_schema_names_carry_their_time_and_connect_accepts_them() {
        let now = base_time();
        let name = test_schema_name(now);
        assert!(name.starts_with(TEST_SCHEMA_PREFIX), "{name}");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "connect_postgres refuses {name}"
        );
        assert!(name.len() <= 63, "Postgres truncates identifiers: {name}");
        assert_eq!(
            test_schema_kind(&name),
            Some(TestSchemaKind::Stamped(now.timestamp()))
        );
        assert_ne!(name, test_schema_name(now), "names made at once differ");
    }

    #[test]
    fn stamped_schemas_are_stale_only_past_the_window() {
        let now = base_time();
        let window = TimeDelta::from_std(STALE_TEST_SCHEMA_AGE).unwrap();
        let stale = |made: DateTime<Utc>| is_stale_test_schema(&test_schema_name(made), now);
        assert!(stale(now - TimeDelta::hours(4)));
        assert!(stale(now - window - TimeDelta::seconds(1)));
        assert!(stale(now - TimeDelta::days(400)));
        assert!(!stale(now - window), "exactly the window is still in use");
        assert!(!stale(now - TimeDelta::minutes(20)));
        assert!(!stale(now));
        assert!(
            !stale(now + TimeDelta::hours(1)),
            "a clock ahead is not old"
        );
    }

    #[test]
    fn legacy_names_without_a_time_stamp_are_stale() {
        let legacy = format!("{TEST_SCHEMA_PREFIX}{}", new_id());
        assert_eq!(test_schema_kind(&legacy), Some(TestSchemaKind::Legacy));
        assert!(is_stale_test_schema(&legacy, base_time()));
        assert!(is_stale_test_schema(
            "hz_test_tz4a98xxat96iws9zmbrgj3a",
            base_time()
        ));
    }

    #[test]
    fn other_names_are_never_stale() {
        // Even a century later.
        let later = base_time() + TimeDelta::days(36_500);
        for name in [
            "public",
            "pg_catalog",
            "information_schema",
            "pg_toast",
            "hz_testing",
            "hz_testing_tz4a98xxat96iws9zmbrgj3a",
            "hz_test",
            "hz_test_",
            "xhz_test_1700000000_tz4a98xxat96iws9zmbrgj3a",
            "HZ_TEST_1700000000_tz4a98xxat96iws9zmbrgj3a",
            "hz_test_1700000000_Tz4a98xxat96iws9zmbrgj3a",
            "hz_test_1700000000_",
            "hz_test__tz4a98xxat96iws9zmbrgj3a",
            "hz_test_1700000000_tz4a98_xxat96",
            "hz_test_1700000000_9z4a98xxat96iws9zmbrgj3a",
            "hz_test_17000x0000_tz4a98xxat96iws9zmbrgj3a",
            "hz_test_99999999999999999999_tz4a98xxat96iws9zmbrgj3a",
            "hz_test_1700000000",
            "hz_test_keep_me",
            "hz_test_backup",
            "hz_test_tz4a98xxat96iws9zmbrgj3",
            "hz_test_tz4a98xxat96iws9zmbrgj3ab",
            "hz_test_tz4a98xxat96-iws9",
        ] {
            assert!(
                !is_stale_test_schema(name, later),
                "{name} must be left alone"
            );
        }
    }

    async fn schema_names(conn: &mut AnyConnection) -> Vec<String> {
        sqlx::query("SELECT nspname::text AS name FROM pg_namespace")
            .fetch_all(&mut *conn)
            .await
            .expect("list schemas")
            .iter()
            .map(|row| row.text("name").expect("schema name"))
            .collect()
    }

    #[tokio::test]
    async fn sweep_drops_stale_and_legacy_test_schemas_only() {
        let Some(url) = std::env::var(TEST_DATABASE_URL_ENV)
            .ok()
            .filter(|u| !u.trim().is_empty())
        else {
            eprintln!("skipped: HZ_TEST_DATABASE_URL is not set");
            return;
        };
        // Let this process's own sweep finish first, so it cannot race the
        // schemas made below.
        new_test_schema(&url).await;

        let now = Utc::now();
        let stale = test_schema_name(now - TimeDelta::hours(4));
        let fresh = test_schema_name(now - TimeDelta::minutes(5));
        let legacy = format!("{TEST_SCHEMA_PREFIX}{}", new_id());
        let other = format!("hz_testing_{}", new_id());
        install_drivers();
        let mut conn = AnyConnection::connect(&url).await.expect("connect");
        for name in [&stale, &fresh, &legacy, &other] {
            sqlx::raw_sql(&format!(
                "CREATE SCHEMA \"{name}\"; CREATE TABLE \"{name}\".t (id INTEGER)"
            ))
            .execute(&mut conn)
            .await
            .expect("create a schema with a table");
        }

        let sweep = sweep_stale_test_schemas(&url, now)
            .await
            .expect("sweep stale test schemas");
        assert!(
            sweep
                .dropped
                .iter()
                .all(|name| name.starts_with(TEST_SCHEMA_PREFIX) && *name != fresh),
            "dropped {:?}",
            sweep.dropped
        );
        let left = schema_names(&mut conn).await;
        assert!(!left.contains(&stale), "the stale schema is gone");
        assert!(!left.contains(&legacy), "the legacy schema is gone");
        assert!(left.contains(&fresh), "a schema in use stays");
        assert!(left.contains(&other), "an unrelated schema stays");
        for name in ["public", "pg_catalog", "information_schema"] {
            assert!(left.iter().any(|n| n == name), "{name} stays");
        }

        for name in [&fresh, &other] {
            sqlx::raw_sql(&format!("DROP SCHEMA \"{name}\" CASCADE"))
                .execute(&mut conn)
                .await
                .expect("clean up");
        }
        conn.close().await.expect("close");
    }
}
