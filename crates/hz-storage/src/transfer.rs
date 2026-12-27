//! One-time copy of an embedded database into an empty PostgreSQL database
//! (`hz-server transfer`).
//!
//! An operator who started on the embedded SQLite engine moves every row
//! into PostgreSQL once and then switches `HZ_DB_ENGINE`. One direction
//! only, into an empty target only: there is no merge mode.
//!
//! - The source is opened as it is (never created, no pragma that writes, so
//!   a `hz-server backup` copy keeps its bytes and its `.sha256`, and so
//!   does the database of a server that was stopped) on ONE connection, and
//!   every read happens inside one read transaction: one snapshot for the
//!   checks, the copy and the digests. `PRAGMA data_version` at the start
//!   and at the end tells whether another process committed meanwhile.
//!   Only a database that still has a `-wal` file (the server was killed)
//!   changes on disk: SQLite folds that file into the database when the
//!   last connection closes, as the next server start would. No row changes.
//! - The target is filled in ONE transaction that first locks every
//!   application table, requires all of them to be empty, copies, verifies
//!   and only then commits. The disclosure register accepts no `UPDATE`,
//!   `DELETE` or `TRUNCATE`, so a committed wrong row could never be
//!   corrected: everything is checked before `COMMIT`, and any refusal or
//!   error rolls the whole copy back.
//! - The verification reads every table back by its primary key (served by
//!   an index) and compares row counts and content digests with the source.
//!   The four event tables have an identity column on PostgreSQL that the
//!   event queries order by, with no index on it: their order is proved by
//!   the write itself, since every `INSERT` returns the identity value its
//!   row was given and each must be greater than the one before.
//! - Rows are bound by the TARGET column kind ([`ColumnKind`]): the `Any`
//!   driver types its NULLs, PostgreSQL has `BOOLEAN` where SQLite has
//!   `INTEGER 0/1`, and `BYTEA` where SQLite has `BLOB`. Columns are always
//!   named (their order differs between the engines).
//! - [`TABLES`] is the single list of what is copied. Both databases are
//!   compared with it at run time, and tests compare it with the schema the
//!   migrations build, so a table or column added by a later migration
//!   cannot be left behind silently. `_hz_schema_migrations` is never copied
//!   (its checksums differ per engine): the target gets its own ledger from
//!   its own migration run.
//!
//! Nothing here prints or returns a stored value: reports and errors carry
//! table names, column names, counts and the register head only, and a
//! database error is reduced to its primary message (PostgreSQL's `DETAIL`
//! carries the failing row).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hz_core::crypto::Sha256Stream;
use serde::Serialize;
use sqlx::any::AnyRow;
use sqlx::{AnyConnection, Connection, Row};

use crate::config::{
    PostgresConnectError, StorageConfig, connect_postgres, install_drivers, sqlite_url_with_mode,
};
use crate::engine::{RegisterVerification, StorageEngine};
use crate::error::StorageError;
use crate::migrate;
use crate::sql::{Dialect, SqlStorage, verify_register_on};

// ───────────────────────────── the table list ─────────────────────────────

/// How a column travels: what is read from SQLite and what is bound for
/// PostgreSQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// `TEXT` on both engines.
    Text,
    /// `INTEGER` on SQLite; `BIGINT` (or `SMALLINT`) on PostgreSQL.
    Int,
    /// `INTEGER` 0/1 with a CHECK on SQLite; `BOOLEAN` on PostgreSQL.
    Flag,
    /// `BLOB` on SQLite; `BYTEA` on PostgreSQL.
    Bytes,
}

/// One column of [`TableSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnSpec {
    pub name: &'static str,
    pub kind: ColumnKind,
}

/// The order the source rows of a table are read (and inserted) in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOrder {
    /// By SQLite's `rowid`, the insertion order.
    Rowid,
    /// By the table's own `seq` column (the disclosure register, whose
    /// trigger accepts a row only at `MAX(seq) + 1`).
    Seq,
}

/// One application table: what is copied and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableSpec {
    pub name: &'static str,
    /// Every column both engines have.
    pub columns: &'static [ColumnSpec],
    /// The primary key, in key order.
    pub primary_key: &'static [&'static str],
    pub read_order: ReadOrder,
    /// PostgreSQL has a `seq BIGINT GENERATED ALWAYS AS IDENTITY` column
    /// where SQLite orders by `rowid`. An `INSERT` never gives it a value:
    /// inserting in `rowid` order on one connection hands out ascending
    /// values in the same order, and the `INSERT` returns the value so the
    /// transfer sees that it did.
    pub identity_seq: bool,
}

/// The migration ledger: in both databases, never copied.
pub const LEDGER_TABLE: &str = "_hz_schema_migrations";
/// The PostgreSQL-only identity column of [`TableSpec::identity_seq`].
pub const IDENTITY_SEQ_COLUMN: &str = "seq";

const fn text(name: &'static str) -> ColumnSpec {
    ColumnSpec {
        name,
        kind: ColumnKind::Text,
    }
}

const fn int(name: &'static str) -> ColumnSpec {
    ColumnSpec {
        name,
        kind: ColumnKind::Int,
    }
}

const fn flag(name: &'static str) -> ColumnSpec {
    ColumnSpec {
        name,
        kind: ColumnKind::Flag,
    }
}

/// A table whose primary key is `id`.
const fn table(name: &'static str, columns: &'static [ColumnSpec]) -> TableSpec {
    keyed(name, &["id"], columns)
}

const fn keyed(
    name: &'static str,
    primary_key: &'static [&'static str],
    columns: &'static [ColumnSpec],
) -> TableSpec {
    TableSpec {
        name,
        columns,
        primary_key,
        read_order: ReadOrder::Rowid,
        identity_seq: false,
    }
}

/// An append-only event table: `id` primary key, `seq` identity on
/// PostgreSQL.
const fn events(name: &'static str, columns: &'static [ColumnSpec]) -> TableSpec {
    TableSpec {
        name,
        columns,
        primary_key: &["id"],
        read_order: ReadOrder::Rowid,
        identity_seq: true,
    }
}

/// Every application table, in foreign-key order (a parent before its
/// children; no foreign key is deferrable), with every column.
///
/// A migration that adds a table or a column must add it here: the tests
/// `the_table_list_is_the_sqlite_schema` and
/// `the_table_list_is_the_postgres_schema` fail otherwise, and so does the
/// transfer itself (check `TABLE_LIST` / `TARGET_SCHEMA`).
pub const TABLES: &[TableSpec] = &[
    table(
        "users",
        &[
            text("id"),
            text("anonymous_handle"),
            text("migration_code_hash"),
            text("session_token_hash"),
            text("language"),
            text("theme_preference"),
            text("age_range"),
            text("preferred_reply_type"),
            int("trust_score"),
            int("suspended_at"),
            int("created_at"),
            int("sensitive_consent_at"),
            text("consent_version"),
            int("sessions_expired_at"),
            text("kind"),
        ],
    ),
    table(
        "letters",
        &[
            text("id"),
            text("author_id"),
            text("raw_text"),
            text("processed_text"),
            text("emotion_tags"),
            text("situation_tags"),
            text("desired_reply_type"),
            text("risk_level"),
            text("language"),
            text("status"),
            int("max_replies"),
            int("available_at"),
            int("dispatched_at"),
            int("created_at"),
            int("updated_at"),
            text("pool"),
            text("raw_sealed"),
            text("raw_seal_state"),
            text("raw_seal_signer"),
            text("raw_seal_recipients"),
            text("edit_sealed"),
            text("mask_state"),
            text("pending_text"),
        ],
    ),
    table(
        "replies",
        &[
            text("id"),
            text("letter_id"),
            text("responder_id"),
            text("raw_text"),
            text("coached_text"),
            text("status"),
            int("delivered_at"),
            int("dispatched_at"),
            int("created_at"),
            int("updated_at"),
            text("risk_level"),
            text("raw_sealed"),
            text("raw_seal_state"),
            text("raw_seal_signer"),
            text("raw_seal_recipients"),
            text("mask_state"),
            text("pending_text"),
        ],
    ),
    table(
        "matches",
        &[
            text("id"),
            text("letter_id"),
            text("responder_id"),
            text("status"),
            text("match_reason"),
            int("created_at"),
        ],
    ),
    table(
        "feedback",
        &[
            text("id"),
            text("reply_id"),
            text("from_user_id"),
            flag("felt_understood"),
            flag("helpful"),
            flag("too_judgmental"),
            flag("too_much_advice"),
            text("report_reason"),
            int("created_at"),
        ],
    ),
    keyed("satisfaction_receipts", &["reply_id"], &[text("reply_id")]),
    table(
        "letter_comments",
        &[
            text("id"),
            text("letter_id"),
            text("author_id"),
            text("selected_text"),
            text("content"),
            int("created_at"),
            int("updated_at"),
            text("raw_sealed"),
            text("raw_seal_state"),
            text("raw_seal_signer"),
            text("raw_seal_recipients"),
            text("mask_state"),
            text("pending_text"),
        ],
    ),
    keyed(
        "user_sessions",
        &["token_hash"],
        &[
            text("token_hash"),
            text("user_id"),
            int("created_at"),
            int("last_seen_at"),
            text("client"),
        ],
    ),
    table(
        "staff_accounts",
        &[
            text("id"),
            text("login_id"),
            text("display_name"),
            text("role"),
            text("status"),
            text("passphrase_digest"),
            int("passphrase_iterations"),
            int("credential_version"),
            flag("dev_seeded"),
            int("created_at"),
            int("updated_at"),
            int("last_login_at"),
            text("created_by"),
            flag("is_representative"),
            int("enrollment_expires_at"),
            text("counselor_user_id"),
            text("totp_secret"),
            int("totp_enabled_at"),
            int("totp_last_step"),
        ],
    ),
    table(
        "preservation_holds",
        &[
            text("id"),
            text("agency"),
            text("document_number"),
            text("request_sha256"),
            text("note"),
            int("received_at"),
            int("expires_at"),
            int("extended_at"),
            int("released_at"),
            text("end_kind"),
            text("staff_id"),
            text("staff_login"),
            int("created_at"),
        ],
    ),
    keyed(
        "hold_items",
        &["hold_id", "target_type", "target_id"],
        &[text("hold_id"), text("target_type"), text("target_id")],
    ),
    table(
        "disclosure_cases",
        &[
            text("id"),
            text("ground"),
            text("agency"),
            text("document_number"),
            text("request_sha256"),
            int("period_from"),
            int("period_to"),
            text("note"),
            text("bundle_sha256"),
            int("bundle_bytes"),
            text("signer"),
            text("recipients"),
            int("item_count"),
            text("staff_id"),
            text("staff_login"),
            int("created_at"),
            int("notice_from"),
            flag("secrecy"),
            text("receipt_sha256"),
            int("receipt_at"),
        ],
    ),
    table(
        "disclosure_items",
        &[
            text("id"),
            text("case_id"),
            int("ordinal"),
            text("kind"),
            text("target_type"),
            text("target_id"),
            text("user_id"),
            text("record_id"),
            text("sealed_sha256"),
        ],
    ),
    // From here on no table has a foreign key.
    events(
        "moderation_events",
        &[
            text("id"),
            text("target_type"),
            text("target_id"),
            text("actor_role"),
            text("action"),
            text("reason"),
            text("previous_status"),
            text("new_status"),
            int("created_at"),
            text("actor_id"),
        ],
    ),
    events(
        "staff_account_events",
        &[
            text("id"),
            text("account_id"),
            text("action"),
            text("actor_id"),
            text("detail"),
            int("created_at"),
        ],
    ),
    events(
        "staff_access_log",
        &[
            text("id"),
            text("staff_id"),
            text("login_id"),
            int("accessed_at"),
            text("client_ip"),
            text("task"),
            text("target_kind"),
            text("target_id"),
            text("target_user_id"),
            text("outcome"),
        ],
    ),
    events(
        "staff_access_log_reviews",
        &[
            text("id"),
            text("staff_id"),
            text("login_id"),
            int("reviewed_at"),
            text("note"),
        ],
    ),
    table(
        "origin_records",
        &[
            text("id"),
            text("target_type"),
            text("target_id"),
            text("user_id"),
            int("collected_at"),
            text("client"),
            text("os_family"),
            text("seal_state"),
            text("sealed"),
            text("seal_signer"),
            text("seal_recipients"),
            text("content_sha256"),
            text("tier"),
            int("troubling_since"),
            text("troubling_reason"),
            flag("hold_only"),
        ],
    ),
    table(
        "sealed_items",
        &[
            text("id"),
            text("target_type"),
            text("letter_id"),
            text("user_id"),
            int("troubling_since"),
            text("troubling_reason"),
            text("sealed"),
            text("seal_signer"),
            text("seal_recipients"),
            text("content_sha256"),
            int("created_at"),
            flag("hold_only"),
            text("raw_sealed"),
        ],
    ),
    TableSpec {
        name: "disclosure_register",
        columns: &[
            int("seq"),
            text("id"),
            text("kind"),
            text("case_id"),
            text("hold_id"),
            int("created_at"),
            text("staff_id"),
            text("staff_login"),
            text("payload"),
            text("prev_hash"),
            text("entry_hash"),
        ],
        primary_key: &["seq"],
        read_order: ReadOrder::Seq,
        identity_seq: false,
    },
    table(
        "support_resources",
        &[
            text("id"),
            text("title"),
            text("description"),
            text("region"),
            text("language"),
            text("url"),
            text("phone"),
            flag("active"),
            int("created_at"),
            int("updated_at"),
        ],
    ),
    table(
        "system_settings",
        &[text("id"), text("json"), int("updated_at")],
    ),
    keyed(
        "staff_token_revocations",
        &["token_digest"],
        &[text("token_digest"), int("expires_at")],
    ),
    keyed(
        "staff_sessions",
        &["token_digest"],
        &[
            text("token_digest"),
            text("account_id"),
            int("created_at"),
            int("expires_at"),
            int("last_active_at"),
            int("locked_at"),
        ],
    ),
    table(
        "staff_push_subscriptions",
        &[
            text("id"),
            text("account_id"),
            text("subscription"),
            text("locale"),
            int("created_at"),
            int("last_sent_at"),
        ],
    ),
    table(
        "staff_push_key",
        &[int("id"), text("sealed"), int("created_at")],
    ),
    table(
        "staff_wrong_codes",
        &[
            text("id"),
            text("device_id"),
            text("address_id"),
            text("account_id"),
            int("at"),
        ],
    ),
    keyed(
        "staff_known_browsers",
        &["device_id", "account_id"],
        &[text("device_id"), text("account_id"), int("last_at")],
    ),
    table("scheduler_clock", &[int("id"), int("kept_at")]),
    keyed(
        "ai_usage_months",
        &["month"],
        &[
            text("month"),
            int("calls"),
            int("input_tokens"),
            int("output_tokens"),
            int("cost_micro_usd"),
            int("updated_at"),
        ],
    ),
    table(
        "content_translations",
        &[
            text("id"),
            text("target_type"),
            text("target_id"),
            text("target_locale"),
            text("source_locale"),
            text("source_hash"),
            text("translated_text"),
            text("model"),
            int("created_at"),
        ],
    ),
    keyed(
        "anonymous_satisfaction_buckets",
        &["bucket_date", "score"],
        &[text("bucket_date"), int("score"), int("response_count")],
    ),
];

/// TEXT columns that hold a JSON array (PostgreSQL casts them with `::json`
/// when a tag filter runs, and is stricter than SQLite's `json_each`).
const JSON_ARRAY_COLUMNS: &[(&str, &str)] =
    &[("letters", "emotion_tags"), ("letters", "situation_tags")];

/// Rows read from the source per page.
const SOURCE_PAGE: i64 = 500;
/// Rows read back from the target per page.
const TARGET_PAGE: i64 = 500;
/// How many problems of one kind a check names.
const PROBLEMS_SHOWN: usize = 5;
/// How long the copy transaction waits for its table locks: a session that
/// holds one (a server started against the target) must not hang the
/// transfer.
const LOCK_TIMEOUT: &str = "SET LOCAL lock_timeout = '15s'";

// ───────────────────────────── the report ─────────────────────────────

/// The stable code of every check a transfer makes (`checks[].code`).
pub mod check_code {
    pub const SOURCE_SCHEMA_VERSION: &str = "SOURCE_SCHEMA_VERSION";
    pub const SOURCE_INTEGRITY: &str = "SOURCE_INTEGRITY";
    pub const SOURCE_FOREIGN_KEYS: &str = "SOURCE_FOREIGN_KEYS";
    pub const TABLE_LIST: &str = "TABLE_LIST";
    pub const SOURCE_REGISTER: &str = "SOURCE_REGISTER";
    pub const TARGET_ENCODING: &str = "TARGET_ENCODING";
    pub const TARGET_SCHEMA: &str = "TARGET_SCHEMA";
    pub const TARGET_CONTRACT: &str = "TARGET_CONTRACT";
    pub const TARGET_EMPTY: &str = "TARGET_EMPTY";
    pub const SOURCE_TEXT_NUL: &str = "SOURCE_TEXT_NUL";
    pub const SOURCE_FLAGS: &str = "SOURCE_FLAGS";
    pub const SOURCE_TAGS: &str = "SOURCE_TAGS";
    pub const ROW_COUNTS: &str = "ROW_COUNTS";
    pub const CONTENT_DIGESTS: &str = "CONTENT_DIGESTS";
    pub const EVENT_ORDER: &str = "EVENT_ORDER";
    pub const REGISTER_HEAD: &str = "REGISTER_HEAD";
    pub const SOURCE_UNCHANGED: &str = "SOURCE_UNCHANGED";
    /// Made by `hz-server transfer` itself (the storage layer cannot see a
    /// running server).
    pub const SERVER_STOPPED: &str = "SERVER_STOPPED";
}

/// One check of a transfer: table names, column names and counts only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// One of [`check_code`].
    pub code: String,
    pub ok: bool,
    pub detail: String,
}

impl Check {
    pub fn new(code: &str, ok: bool, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            ok,
            detail: detail.into(),
        }
    }
}

/// The embedded database that is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceReport {
    pub path: String,
    /// The highest applied migration (0: never migrated); `None` until it
    /// was read.
    pub schema_version: Option<i64>,
    /// Size in bytes of the database file plus its write-ahead log (the
    /// `-wal` file beside it), when there is one: see [`source_size`].
    pub size_bytes: u64,
}

/// The size of the embedded database at `path` as a report states it: the
/// database file plus its `-wal` file when one exists. A server that is
/// running, or that was stopped uncleanly, keeps its newest rows in the
/// write-ahead log, so the main file alone can look almost empty. `None` when
/// `path` is not a file.
pub fn source_size(path: &Path) -> Option<u64> {
    let metadata = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let wal_bytes = std::fs::metadata(wal).map_or(0, |m| m.len());
    Some(metadata.len() + wal_bytes)
}

/// Where the caller took the connection URL of the target from. The URL
/// itself is never reported: this is what tells an operator which
/// `DATABASE_URL` every letter was written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum UrlSource {
    /// The service's environment file (`--env-file`).
    #[serde(rename = "environment file")]
    EnvironmentFile,
    /// The environment of the process (no `--env-file`: compose, containers).
    #[serde(rename = "process environment")]
    ProcessEnvironment,
}

impl UrlSource {
    /// `environment file` or `process environment`, as the JSON document
    /// has it.
    pub fn as_str(self) -> &'static str {
        match self {
            UrlSource::EnvironmentFile => "environment file",
            UrlSource::ProcessEnvironment => "process environment",
        }
    }
}

/// The PostgreSQL database that is written. Never its URL, host, user or
/// database name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetReport {
    /// Always `postgres`.
    pub engine: String,
    /// Where the connection URL came from. The storage layer is handed a
    /// configuration and cannot know: the caller that read the URL sets it
    /// (`hz-server transfer` always does), and it is `null` until then.
    pub url_source: Option<UrlSource>,
    /// The highest applied migration (0: no schema yet); `None` until it
    /// was read.
    pub schema_version: Option<i64>,
    /// This run created the schema (the target had no tables).
    pub schema_created: bool,
}

/// The rows of one table in the source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRows {
    pub name: String,
    pub rows: i64,
}

/// The disclosure register of the source: what `hz-server verify-register`
/// prints. After a transfer the target's register is the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterReport {
    /// Entries that continue the chain, counted from the first.
    pub entries: i64,
    pub head_seq: i64,
    pub head_hash: String,
    /// Every entry continues the chain.
    pub verified: bool,
}

impl RegisterReport {
    fn new(verification: &RegisterVerification) -> Self {
        Self {
            entries: verification.verified,
            head_seq: verification.head.seq,
            head_hash: verification.head.entry_hash.clone(),
            verified: verification.ok(),
        }
    }
}

/// What a transfer (or its dry run) found and did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferReport {
    /// Nothing was to be written ([`plan`]).
    pub dry_run: bool,
    /// The copy was committed. Only a [`run`] whose every check passed.
    pub committed: bool,
    pub source: SourceReport,
    pub target: TargetReport,
    /// Per table in copy order; empty when the rows were not read.
    pub tables: Vec<TableRows>,
    pub total_rows: i64,
    /// `None` until the source register was verified.
    pub register: Option<RegisterReport>,
    /// Every check made, in the order it was made.
    pub checks: Vec<Check>,
}

impl TransferReport {
    /// A report with nothing read yet.
    pub fn new(source: &Path, size_bytes: u64, dry_run: bool) -> Self {
        Self {
            dry_run,
            committed: false,
            source: SourceReport {
                path: source.to_string_lossy().into_owned(),
                schema_version: None,
                size_bytes,
            },
            target: TargetReport {
                engine: "postgres".to_owned(),
                url_source: None,
                schema_version: None,
                schema_created: false,
            },
            tables: Vec::new(),
            total_rows: 0,
            register: None,
            checks: Vec::new(),
        }
    }

    /// No check failed.
    pub fn ok(&self) -> bool {
        self.checks.iter().all(|check| check.ok)
    }

    /// The codes of the failed checks.
    pub fn failed_codes(&self) -> Vec<&str> {
        self.checks
            .iter()
            .filter(|check| !check.ok)
            .map(|check| check.code.as_str())
            .collect()
    }

    /// Records a check; a second result for the same code replaces the
    /// first (the target schema is looked at again after it was created).
    fn check(&mut self, code: &str, ok: bool, detail: impl Into<String>) {
        let check = Check::new(code, ok, detail);
        match self.checks.iter_mut().find(|c| c.code == code) {
            Some(existing) => *existing = check,
            None => self.checks.push(check),
        }
    }
}

/// Why a transfer did not end with a verified, committed copy. With every
/// variant but [`TransferError::CommitUnknown`] the target holds no copied
/// row (a schema the run created may remain): the failure came before
/// `COMMIT`, and the transaction was rolled back or never begun.
#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    /// The source file does not exist (it is never created here).
    #[error("no database at {}", .0.display())]
    MissingSource(PathBuf),
    /// The target configuration is not a PostgreSQL one.
    #[error("the transfer writes to PostgreSQL only")]
    TargetNotPostgres,
    /// A check said no: the report lists every check made until then.
    #[error("the transfer was refused ({}): nothing was committed", .0.failed_codes().join(", "))]
    Refused(Box<TransferReport>),
    /// A database could not be read or written, before `COMMIT`: nothing
    /// was committed. Table and column names only: never a value, never a
    /// part of the connection URL.
    #[error("{0}")]
    Failed(String),
    /// Every check passed and `COMMIT` itself returned an error (its
    /// reduced text is the field). The one failure whose outcome is not
    /// known here: a connection that drops after the server applied the
    /// commit and before its answer arrived leaves the whole copy in the
    /// target. Nobody may be told "nothing was committed".
    #[error(
        "the commit of the copy failed ({0}), so it is not known whether the copy was committed: check the PostgreSQL database before another attempt (if it holds rows it holds the whole copy, every letter included: drop and recreate it first, since a transfer refuses a database that holds rows)"
    )]
    CommitUnknown(String),
}

// ───────────────────────────── entry points ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Plan,
    Run,
}

/// The dry run: every check that needs no write, and one full read of the
/// source for the row counts and the row checks. Nothing is written
/// anywhere, and a target without tables is not migrated.
pub async fn plan(source: &Path, target: &StorageConfig) -> Result<TransferReport, TransferError> {
    transfer(source, target, Mode::Plan).await
}

/// Copies every row of the embedded database at `source` into the empty
/// PostgreSQL database `target` (creating its schema when it has no tables)
/// in one transaction, verifies the copy and commits. A refusal or an error
/// rolls everything back.
pub async fn run(source: &Path, target: &StorageConfig) -> Result<TransferReport, TransferError> {
    transfer(source, target, Mode::Run).await
}

async fn transfer(
    source: &Path,
    target: &StorageConfig,
    mode: Mode,
) -> Result<TransferReport, TransferError> {
    if !matches!(target, StorageConfig::Postgres { .. }) {
        return Err(TransferError::TargetNotPostgres);
    }
    let Some(size_bytes) = source_size(source) else {
        return Err(TransferError::MissingSource(source.to_path_buf()));
    };
    let mut report = TransferReport::new(source, size_bytes, mode == Mode::Plan);
    let mut snapshot = Snapshot::open(source).await?;
    let outcome = steps(&mut snapshot, target, mode, &mut report).await;
    snapshot.close().await;
    outcome?;
    if !report.ok() {
        report.committed = false;
        return Err(TransferError::Refused(Box::new(report)));
    }
    // "Done" always means committed: a path that ends a real transfer
    // without a failed check and without a commit would be a bug here, and
    // must not read as a success.
    if mode == Mode::Run && !report.committed {
        return Err(TransferError::Failed(
            "the transfer ended without a commit although no check failed: nothing was copied"
                .to_owned(),
        ));
    }
    Ok(report)
}

async fn steps(
    snapshot: &mut Snapshot,
    target: &StorageConfig,
    mode: Mode,
    report: &mut TransferReport,
) -> Result<(), TransferError> {
    let readable = source_checks(&mut snapshot.conn, report).await?;
    // A real transfer touches the target only after the source passed.
    if !readable || (mode == Mode::Run && !report.ok()) {
        return Ok(());
    }
    let StorageConfig::Postgres {
        url,
        max_connections,
        connect_timeout,
        idle_timeout,
        schema,
    } = target
    else {
        return Err(TransferError::TargetNotPostgres);
    };
    let storage = connect_postgres(
        url,
        *max_connections,
        *connect_timeout,
        *idle_timeout,
        schema.as_deref(),
    )
    .await
    .map_err(|error| TransferError::Failed(connect_failure(&error)))?;
    let outcome = with_target(snapshot, &storage, mode, report).await;
    storage.close().await;
    outcome
}

async fn with_target(
    snapshot: &mut Snapshot,
    storage: &SqlStorage,
    mode: Mode,
    report: &mut TransferReport,
) -> Result<(), TransferError> {
    let state = target_checks(storage, mode, report).await?;
    match mode {
        Mode::Plan => {
            let mut issues = RowIssues::default();
            let mut reads = Vec::with_capacity(TABLES.len());
            for spec in TABLES {
                reads.push(pass_table(&mut snapshot.conn, spec, &mut issues, None).await?);
            }
            record_rows(report, &reads);
            issues.record(report);
            Ok(())
        }
        Mode::Run => {
            if !report.ok() {
                return Ok(());
            }
            if state == TargetState::Unmigrated {
                storage.run_migrations().await.map_err(|error| {
                    TransferError::Failed(format!(
                        "the schema could not be created in the PostgreSQL database: {}",
                        storage_text(&error)
                    ))
                })?;
                report.target.schema_created = true;
                let created = target_checks(storage, mode, report).await?;
                if created != TargetState::Migrated || !report.ok() {
                    return Ok(());
                }
            }
            copy(snapshot, storage, report).await
        }
    }
}

// ───────────────────────────── the source ─────────────────────────────

/// The one connection to the source, inside the one read transaction every
/// source read happens in.
struct Snapshot {
    conn: AnyConnection,
    /// `PRAGMA data_version` when the snapshot was taken.
    data_version: i64,
}

impl Snapshot {
    /// Opens the database file as it is. `mode=rw`: an existing file only
    /// (never created), and a WAL database whose `-shm` is gone can still be
    /// opened (`mode=ro` could not make it). Never `immutable=1`: after an
    /// unclean stop the newest commits live only in the `-wal` file. No
    /// `journal_mode` pragma: a rollback-journal file (a `hz-server backup`
    /// copy) stays one.
    async fn open(path: &Path) -> Result<Self, TransferError> {
        install_drivers();
        let mut conn = AnyConnection::connect(&sqlite_url_with_mode(path, "rw"))
            .await
            .map_err(|error| {
                source_failure(
                    "the database file could not be opened (the data folder of a Windows service is open to the service and Administrators only: use an elevated shell)",
                    &error,
                )
            })?;
        let begun = async {
            sqlx::raw_sql("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON; BEGIN")
                .execute(&mut conn)
                .await?;
            // A deferred `BEGIN` takes its snapshot at the first read.
            sqlx::query("SELECT COUNT(*) AS n FROM sqlite_master")
                .fetch_one(&mut conn)
                .await?;
            data_version(&mut conn).await
        }
        .await;
        match begun {
            Ok(data_version) => Ok(Self { conn, data_version }),
            Err(error) => {
                let _ = conn.close().await;
                Err(source_failure(
                    "the database file could not be read",
                    &error,
                ))
            }
        }
    }

    /// Ends the read transaction and says whether no other connection
    /// committed to the database since the snapshot was taken (inside the
    /// transaction the value cannot change, so this is the last source
    /// read).
    async fn unchanged(&mut self) -> Result<bool, TransferError> {
        let now = async {
            sqlx::raw_sql("ROLLBACK").execute(&mut self.conn).await?;
            data_version(&mut self.conn).await
        }
        .await
        .map_err(|error| source_failure("the database file could not be read again", &error))?;
        Ok(now == self.data_version)
    }

    async fn close(self) {
        // Closing ends an open read transaction; nothing was written.
        let _ = self.conn.close().await;
    }
}

async fn data_version(conn: &mut AnyConnection) -> Result<i64, sqlx::Error> {
    sqlx::query("SELECT data_version AS v FROM pragma_data_version")
        .fetch_one(&mut *conn)
        .await?
        .try_get::<i64, _>("v")
}

/// The checks of the source that read no application row. `false`: the
/// schema is not the one [`TABLES`] describes, so no row can be read.
async fn source_checks(
    conn: &mut AnyConnection,
    report: &mut TransferReport,
) -> Result<bool, TransferError> {
    use check_code::*;
    let failed = |error: sqlx::Error| source_failure("the source schema could not be read", &error);

    // The schema ledger.
    let tables: BTreeSet<String> = sqlx::query(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed)?
    .iter()
    .map(|row| row.try_get::<String, _>("name"))
    .collect::<Result<_, _>>()
    .map_err(failed)?;
    let latest = migrate::latest_version(Dialect::Sqlite);
    let applied = if tables.contains(LEDGER_TABLE) {
        ledger(conn).await.map_err(failed)?
    } else {
        Vec::new()
    };
    let version = applied
        .iter()
        .map(|(version, _)| *version)
        .max()
        .unwrap_or(0);
    report.source.schema_version = Some(version);
    match ledger_verdict(Dialect::Sqlite, &applied) {
        Ok(()) => report.check(
            SOURCE_SCHEMA_VERSION,
            true,
            format!("schema version {version}, the one this build writes"),
        ),
        Err(why) => {
            let remedy = if version < latest {
                "run `hz-server migrate` on the embedded database first"
            } else {
                "use the hz-server build this database belongs to"
            };
            report.check(SOURCE_SCHEMA_VERSION, false, format!("{why}: {remedy}"));
            return Ok(false);
        }
    }

    // The file itself.
    let problems: Vec<String> = sqlx::query("PRAGMA integrity_check")
        .fetch_all(&mut *conn)
        .await
        .map_err(failed)?
        .iter()
        .map(|row| row.try_get::<String, _>(0))
        .collect::<Result<_, _>>()
        .map_err(failed)?;
    if problems == ["ok"] {
        report.check(SOURCE_INTEGRITY, true, "PRAGMA integrity_check: ok");
    } else {
        report.check(
            SOURCE_INTEGRITY,
            false,
            format!(
                "PRAGMA integrity_check found {} problems ({}): the database file is damaged; restore a backup before a transfer",
                problems.len(),
                shown(&problems)
            ),
        );
    }
    let orphans: Vec<String> = sqlx::query(
        "SELECT \"table\" AS t, COUNT(*) AS n FROM pragma_foreign_key_check GROUP BY \"table\" ORDER BY \"table\"",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed)?
    .iter()
    .map(|row| {
        Ok(format!(
            "{}: {}",
            row.try_get::<String, _>("t")?,
            rows(row.try_get::<i64, _>("n")?)
        ))
    })
    .collect::<Result<_, sqlx::Error>>()
    .map_err(failed)?;
    if orphans.is_empty() {
        report.check(
            SOURCE_FOREIGN_KEYS,
            true,
            "PRAGMA foreign_key_check: no row",
        );
    } else {
        report.check(
            SOURCE_FOREIGN_KEYS,
            false,
            format!(
                "rows refer to a row that does not exist ({}): PostgreSQL would refuse them",
                orphans.join(", ")
            ),
        );
    }

    // The table list.
    let mut live = LiveSchema::new();
    for name in tables.iter().filter(|name| name.as_str() != LEDGER_TABLE) {
        let columns = match TABLES.iter().find(|spec| spec.name == name) {
            // The name is one of the compiled-in list, never input.
            Some(spec) => sqlx::query(&format!(
                "SELECT name, type FROM pragma_table_info('{}')",
                spec.name
            ))
            .fetch_all(&mut *conn)
            .await
            .map_err(failed)?
            .iter()
            .map(|row| {
                Ok((
                    row.try_get::<String, _>("name")?,
                    LiveType::of_sqlite(&row.try_get::<String, _>("type")?),
                ))
            })
            .collect::<Result<BTreeMap<_, _>, sqlx::Error>>()
            .map_err(failed)?,
            None => BTreeMap::new(),
        };
        live.insert(name.clone(), columns);
    }
    let differences = list_differences(&live, Dialect::Sqlite);
    if differences.is_empty() {
        report.check(
            TABLE_LIST,
            true,
            format!(
                "the {} tables and their columns are the ones this build copies",
                TABLES.len()
            ),
        );
    } else {
        report.check(
            TABLE_LIST,
            false,
            format!(
                "the embedded database does not have the tables this build copies ({})",
                shown(&differences)
            ),
        );
        return Ok(false);
    }

    // The disclosure register, on the snapshot connection.
    let verification = verify_register_on(conn)
        .await
        .map_err(|error| storage_failure("the disclosure register could not be read", &error))?;
    report.register = Some(RegisterReport::new(&verification));
    if verification.ok() {
        report.check(
            SOURCE_REGISTER,
            true,
            format!(
                "the disclosure register verifies: {} entries, head entry {}",
                verification.verified, verification.head.seq
            ),
        );
    } else {
        report.check(
            SOURCE_REGISTER,
            false,
            format!(
                "the disclosure register does not verify at entry {} ({}): run `hz-server verify-register` and settle that first",
                verification.fault_seq.unwrap_or(verification.head.seq + 1),
                verification.fault.as_deref().unwrap_or("unknown fault")
            ),
        );
    }
    Ok(true)
}

/// `(version, checksum)` of every applied migration.
async fn ledger(conn: &mut AnyConnection) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query("SELECT version, checksum FROM _hz_schema_migrations ORDER BY version ASC")
        .fetch_all(&mut *conn)
        .await?
        .iter()
        .map(|row| {
            Ok((
                row.try_get::<i64, _>("version")?,
                row.try_get::<String, _>("checksum")?,
            ))
        })
        .collect()
}

/// `Ok` when exactly the migrations of this build are applied, unchanged.
fn ledger_verdict(dialect: Dialect, applied: &[(i64, String)]) -> Result<(), String> {
    let migrations = migrate::embedded(dialect);
    let latest = migrate::latest_version(dialect);
    for (version, stored) in applied {
        match migrations.iter().find(|m| m.version == *version) {
            None => {
                return Err(format!(
                    "schema version {version} is newer than this build writes ({latest})"
                ));
            }
            Some(migration) if migrate::checksum(migration.sql) != *stored => {
                return Err(format!(
                    "migration {:04}_{} was modified after it was applied (checksum mismatch)",
                    migration.version, migration.name
                ));
            }
            Some(_) => {}
        }
    }
    let version = applied
        .iter()
        .map(|(version, _)| *version)
        .max()
        .unwrap_or(0);
    let pending = migrations
        .iter()
        .filter(|m| !applied.iter().any(|(version, _)| *version == m.version))
        .count();
    if pending > 0 {
        return Err(format!(
            "schema version {version} is not the one this build writes ({latest}; {pending} migrations are not applied)"
        ));
    }
    Ok(())
}

/// The declared type of a live column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiveType {
    Text,
    /// `INTEGER` on SQLite (an integer or a 0/1 flag); `BIGINT`, `SMALLINT`
    /// or `INTEGER` on PostgreSQL.
    Integer,
    /// PostgreSQL `BOOLEAN`.
    Boolean,
    Bytes,
    /// A type this program does not write.
    Other,
}

impl LiveType {
    fn of_sqlite(declared: &str) -> Self {
        match declared.to_ascii_uppercase().as_str() {
            "TEXT" => LiveType::Text,
            "INTEGER" => LiveType::Integer,
            "BLOB" => LiveType::Bytes,
            _ => LiveType::Other,
        }
    }

    fn of_postgres(data_type: &str) -> Self {
        match data_type {
            "text" => LiveType::Text,
            "bigint" | "smallint" | "integer" => LiveType::Integer,
            "boolean" => LiveType::Boolean,
            "bytea" => LiveType::Bytes,
            _ => LiveType::Other,
        }
    }

    /// A column of this type holds values of `kind` on the engine.
    fn holds(self, kind: ColumnKind, dialect: Dialect) -> bool {
        match (self, kind) {
            (LiveType::Text, ColumnKind::Text)
            | (LiveType::Integer, ColumnKind::Int)
            | (LiveType::Bytes, ColumnKind::Bytes) => true,
            (LiveType::Integer, ColumnKind::Flag) => dialect == Dialect::Sqlite,
            (LiveType::Boolean, ColumnKind::Flag) => dialect == Dialect::Postgres,
            _ => false,
        }
    }
}

/// The live application tables of one database: table, column, type.
type LiveSchema = BTreeMap<String, BTreeMap<String, LiveType>>;

/// How the live tables and columns of one database differ from [`TABLES`]
/// (empty: they are the same). PostgreSQL has the identity column of
/// [`TableSpec::identity_seq`] besides.
fn list_differences(live: &LiveSchema, dialect: Dialect) -> Vec<String> {
    let mut differences = Vec::new();
    for name in live.keys() {
        if !TABLES.iter().any(|spec| spec.name == name) {
            differences.push(format!("unknown table {name}"));
        }
    }
    for spec in TABLES {
        let Some(columns) = live.get(spec.name) else {
            differences.push(format!("missing table {}", spec.name));
            continue;
        };
        let mut expected: Vec<ColumnSpec> = spec.columns.to_vec();
        if spec.identity_seq && dialect == Dialect::Postgres {
            expected.push(int(IDENTITY_SEQ_COLUMN));
        }
        for column in &expected {
            match columns.get(column.name) {
                None => differences.push(format!("missing column {}.{}", spec.name, column.name)),
                Some(live) if !live.holds(column.kind, dialect) => differences.push(format!(
                    "column {}.{} is not of the expected type",
                    spec.name, column.name
                )),
                Some(_) => {}
            }
        }
        for column in columns.keys() {
            if !expected.iter().any(|c| c.name == column) {
                differences.push(format!("unknown column {}.{column}", spec.name));
            }
        }
    }
    differences
}

// ───────────────────────────── the target ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetState {
    /// No table at all: [`run`] creates the schema.
    Unmigrated,
    /// This build's schema, complete.
    Migrated,
    /// Anything else (a failed `TARGET_SCHEMA` check).
    Refused,
}

/// The checks of the target that need no transaction. In a dry run this
/// includes the emptiness of every table (a real transfer checks it inside
/// its transaction, after locking the tables).
async fn target_checks(
    storage: &SqlStorage,
    mode: Mode,
    report: &mut TransferReport,
) -> Result<TargetState, TransferError> {
    use check_code::*;
    let mut conn = storage
        .pool()
        .acquire()
        .await
        .map_err(|error| TransferError::Failed(connect_failure(&error.into())))?;
    let failed = |error: sqlx::Error| target_failure("the target schema could not be read", &error);

    let encoding = sqlx::query("SELECT current_setting('server_encoding') AS v")
        .fetch_one(&mut *conn)
        .await
        .map_err(failed)?
        .try_get::<String, _>("v")
        .map_err(failed)?;
    if encoding == "UTF8" {
        report.check(TARGET_ENCODING, true, "server encoding UTF8");
    } else {
        // An encoding name is an ASCII identifier of the server, not data.
        report.check(
            TARGET_ENCODING,
            false,
            format!(
                "the database's server encoding is {encoding}, not UTF8: letters are Korean, Chinese and emoji; create the database with ENCODING 'UTF8'"
            ),
        );
    }

    let tables: BTreeSet<String> = sqlx::query(
        "SELECT table_name::text AS name FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed)?
    .iter()
    .map(|row| row.try_get::<String, _>("name"))
    .collect::<Result<_, _>>()
    .map_err(failed)?;
    let latest = migrate::latest_version(Dialect::Postgres);
    let recreate = "recreate the database (or schema) and do not start the server against it before the transfer";

    let state = if tables.is_empty() {
        report.target.schema_version = Some(0);
        report.check(
            TARGET_SCHEMA,
            true,
            match mode {
                Mode::Plan => {
                    format!("no tables yet: the transfer will create schema version {latest}")
                }
                Mode::Run => format!("no tables yet: creating schema version {latest}"),
            },
        );
        TargetState::Unmigrated
    } else if !tables.contains(LEDGER_TABLE) {
        report.check(
            TARGET_SCHEMA,
            false,
            format!(
                "the database holds {} but no migration ledger: it is neither empty nor one this program made; {recreate}",
                count(tables.len(), "table")
            ),
        );
        TargetState::Refused
    } else {
        let applied = ledger(&mut conn).await.map_err(failed)?;
        let version = applied
            .iter()
            .map(|(version, _)| *version)
            .max()
            .unwrap_or(0);
        report.target.schema_version = Some(version);
        let mut live: LiveSchema = tables
            .iter()
            .filter(|name| name.as_str() != LEDGER_TABLE)
            .map(|name| (name.clone(), BTreeMap::new()))
            .collect();
        let columns = sqlx::query(
            "SELECT table_name::text AS t, column_name::text AS c, data_type::text AS d \
             FROM information_schema.columns WHERE table_schema = current_schema()",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(failed)?;
        for row in &columns {
            let table = row.try_get::<String, _>("t").map_err(failed)?;
            if let Some(known) = live.get_mut(&table) {
                known.insert(
                    row.try_get::<String, _>("c").map_err(failed)?,
                    LiveType::of_postgres(&row.try_get::<String, _>("d").map_err(failed)?),
                );
            }
        }
        match ledger_verdict(Dialect::Postgres, &applied) {
            Err(why) => {
                report.check(TARGET_SCHEMA, false, format!("{why}; {recreate}"));
                TargetState::Refused
            }
            Ok(()) => {
                let differences = list_differences(&live, Dialect::Postgres);
                if differences.is_empty() {
                    report.check(
                        TARGET_SCHEMA,
                        true,
                        if report.target.schema_created {
                            format!("schema version {version}, created by this run")
                        } else {
                            format!("schema version {version}, the one this build writes")
                        },
                    );
                    TargetState::Migrated
                } else {
                    report.check(
                        TARGET_SCHEMA,
                        false,
                        format!(
                            "the database does not have exactly the tables this build writes ({}); {recreate}",
                            shown(&differences)
                        ),
                    );
                    TargetState::Refused
                }
            }
        }
    };

    match state {
        TargetState::Migrated => {
            // The contract check takes its own pooled connection.
            drop(conn);
            let contract = storage.verify_data_contract().await.map_err(|error| {
                storage_failure("the target's data contract could not be read", &error)
            })?;
            if contract.ok {
                report.check(TARGET_CONTRACT, true, "the data contract verifies");
            } else {
                report.check(
                    TARGET_CONTRACT,
                    false,
                    format!(
                        "the data contract does not verify ({}); {recreate}",
                        shown(&contract.errors)
                    ),
                );
            }
            if mode == Mode::Plan {
                let mut conn = storage
                    .pool()
                    .acquire()
                    .await
                    .map_err(|error| TransferError::Failed(connect_failure(&error.into())))?;
                let filled = filled_tables(&mut conn).await?;
                record_empty(report, &filled);
            }
        }
        TargetState::Unmigrated if mode == Mode::Plan => {
            report.check(
                TARGET_CONTRACT,
                true,
                "no schema yet: checked by the transfer after it creates the schema",
            );
            report.check(TARGET_EMPTY, true, "no tables yet");
        }
        TargetState::Unmigrated | TargetState::Refused => {}
    }
    Ok(state)
}

/// `(table, rows)` of every application table of the target that holds a
/// row.
async fn filled_tables(
    conn: &mut AnyConnection,
) -> Result<Vec<(&'static str, i64)>, TransferError> {
    let mut filled = Vec::new();
    for spec in TABLES {
        let n = count_rows(conn, spec).await?;
        if n != 0 {
            filled.push((spec.name, n));
        }
    }
    Ok(filled)
}

async fn count_rows(conn: &mut AnyConnection, spec: &TableSpec) -> Result<i64, TransferError> {
    sqlx::query(&format!("SELECT COUNT(*) AS n FROM \"{}\"", spec.name))
        .fetch_one(&mut *conn)
        .await
        .and_then(|row| row.try_get::<i64, _>("n"))
        .map_err(|error| target_table_failure(spec.name, "could not be counted", &error))
}

fn record_empty(report: &mut TransferReport, filled: &[(&'static str, i64)]) {
    if filled.is_empty() {
        report.check(
            check_code::TARGET_EMPTY,
            true,
            format!("all {} tables are empty", TABLES.len()),
        );
    } else {
        let named: Vec<String> = filled
            .iter()
            .map(|(table, n)| format!("{table}: {}", rows(*n)))
            .collect();
        report.check(
            check_code::TARGET_EMPTY,
            false,
            format!(
                "the database already holds rows ({}). A server that was started against it seeds rows of its own, so it is not empty: recreate the database (or schema) and do not start the server against it before the transfer",
                named.join(", ")
            ),
        );
    }
}

// ───────────────────────────── the copy ─────────────────────────────

/// The one transaction on the target: lock, require empty, copy, verify,
/// commit.
async fn copy(
    snapshot: &mut Snapshot,
    storage: &SqlStorage,
    report: &mut TransferReport,
) -> Result<(), TransferError> {
    let mut tx = storage
        .begin_write("transfer")
        .await
        .map_err(|error| storage_failure("the copy transaction could not be started", &error))?;
    let outcome = copy_in_tx(snapshot, tx.conn(), report).await;
    let rolled_back = || StorageError::Conflict("transfer rolled back".to_owned());
    match outcome {
        Ok(()) if report.ok() => {
            // The only place a failure may leave the copy behind.
            tx.finish(Ok(()))
                .await
                .map_err(|error| TransferError::CommitUnknown(storage_text(&error)))?;
            report.committed = true;
            Ok(())
        }
        Ok(()) => {
            let _ = tx.finish::<()>(Err(rolled_back())).await;
            Ok(())
        }
        Err(error) => {
            let _ = tx.finish::<()>(Err(rolled_back())).await;
            Err(error)
        }
    }
}

async fn copy_in_tx(
    snapshot: &mut Snapshot,
    target: &mut AnyConnection,
    report: &mut TransferReport,
) -> Result<(), TransferError> {
    use check_code::*;
    // From here until COMMIT nobody else reads or writes these tables: a
    // server started against the target now waits, and cannot seed rows
    // between the emptiness check and the commit.
    let names: Vec<String> = TABLES
        .iter()
        .map(|spec| format!("\"{}\"", spec.name))
        .collect();
    sqlx::raw_sql(&format!(
        "{LOCK_TIMEOUT}; LOCK TABLE {} IN ACCESS EXCLUSIVE MODE",
        names.join(", ")
    ))
    .execute(&mut *target)
    .await
    .map_err(|error| {
        target_failure(
            "the tables could not be locked (is a server or another session using the database?)",
            &error,
        )
    })?;
    let filled = filled_tables(target).await?;
    record_empty(report, &filled);
    if !filled.is_empty() {
        return Ok(());
    }

    // Copy. Once a row check failed nothing more is inserted (the
    // transaction is rolled back anyway), but every table is still read, so
    // the report counts every problem.
    let mut issues = RowIssues::default();
    let mut reads = Vec::with_capacity(TABLES.len());
    for spec in TABLES {
        reads.push(pass_table(&mut snapshot.conn, spec, &mut issues, Some(&mut *target)).await?);
    }
    record_rows(report, &reads);
    issues.record(report);
    if !issues.is_empty() {
        return Ok(());
    }

    // Verify, before COMMIT.
    let mut counts = Vec::new();
    let mut digests = Vec::new();
    let mut orders = Vec::new();
    for (spec, read) in TABLES.iter().zip(&reads) {
        let stored = count_rows(target, spec).await?;
        if stored != read.rows {
            counts.push(format!(
                "{}: {} in the source, {stored} in the target",
                spec.name, read.rows
            ));
        }
        let back = read_back(target, spec).await?;
        if back.rows != read.rows || back.digest != read.digest {
            digests.push(spec.name.to_owned());
        }
        // The identity values the inserts returned: see [`SeqOrder`].
        if spec.identity_seq && !read.order.kept() {
            orders.push(spec.name.to_owned());
        }
    }
    report.check(
        ROW_COUNTS,
        counts.is_empty(),
        if counts.is_empty() {
            format!(
                "{} in {} tables, the same on both sides",
                rows(report.total_rows),
                TABLES.len()
            )
        } else {
            format!("the row counts differ ({})", counts.join(", "))
        },
    );
    report.check(
        CONTENT_DIGESTS,
        digests.is_empty(),
        if digests.is_empty() {
            "every table reads back with the content digest of the source".to_owned()
        } else {
            format!(
                "the rows read back from PostgreSQL differ from the source in {}",
                digests.join(", ")
            )
        },
    );
    report.check(
        EVENT_ORDER,
        orders.is_empty(),
        if orders.is_empty() {
            "the event tables keep their order".to_owned()
        } else {
            format!(
                "the order of the rows differs in {} (PostgreSQL did not number the rows in the order they were inserted)",
                orders.join(", ")
            )
        },
    );

    let source = report.register.clone();
    let stored = verify_register_on(target).await.map_err(|error| {
        storage_failure(
            "the disclosure register could not be read back from PostgreSQL",
            &error,
        )
    })?;
    let stored = RegisterReport::new(&stored);
    let same = source.as_ref() == Some(&stored) && stored.verified;
    report.check(
        REGISTER_HEAD,
        same,
        if same {
            format!(
                "the disclosure register verifies in PostgreSQL: {} entries, head entry {} {}",
                stored.entries, stored.head_seq, stored.head_hash
            )
        } else {
            "the disclosure register read back from PostgreSQL is not the source's (entries, head or chain differ)".to_owned()
        },
    );

    let unchanged = snapshot.unchanged().await?;
    report.check(
        SOURCE_UNCHANGED,
        unchanged,
        if unchanged {
            "no other process wrote to the embedded database during the copy"
        } else {
            "another process wrote to the embedded database during the copy (is the server still running?): rows written after the snapshot would be lost, so nothing was committed; stop the service and run the transfer again"
        },
    );
    Ok(())
}

fn record_rows(report: &mut TransferReport, reads: &[TableRead]) {
    report.tables = TABLES
        .iter()
        .zip(reads)
        .map(|(spec, read)| TableRows {
            name: spec.name.to_owned(),
            rows: read.rows,
        })
        .collect();
    report.total_rows = reads.iter().map(|read| read.rows).sum();
}

/// One value of a row, typed by its column's kind (also when NULL: the
/// `Any` driver types a NULL parameter by its Rust type).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Text(Option<String>),
    Int(Option<i64>),
    Flag(Option<bool>),
    Bytes(Option<Vec<u8>>),
}

/// What one pass over a table found.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TableRead {
    rows: i64,
    digest: TableDigest,
    /// Tables with [`TableSpec::identity_seq`], in the pass that inserts
    /// the rows: the identity values PostgreSQL returned. Nothing is
    /// recorded otherwise.
    order: SeqOrder,
}

/// The order proof of a table with [`TableSpec::identity_seq`], taken from
/// the write itself: every `INSERT` returns the identity value PostgreSQL
/// gave its row, and each value must be greater than the one before. The
/// event queries order by that column, so rows inserted in the order of the
/// source are then listed in the order of the source. (Reading the order
/// back would need an index on the identity column, which the schema does
/// not have.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct SeqOrder {
    /// The identity value of the row inserted last.
    last: Option<i64>,
    /// Rows whose value was not greater than the one before.
    out_of_order: i64,
}

impl SeqOrder {
    fn record(&mut self, seq: i64) {
        if self.last.is_some_and(|last| seq <= last) {
            self.out_of_order += 1;
        }
        self.last = Some(seq);
    }

    /// Every value recorded so far was greater than the one before it.
    fn kept(&self) -> bool {
        self.out_of_order == 0
    }
}

/// Order-independent digest of the rows of a table: the sum (modulo 2^256)
/// of the SHA-256 of each row's canonical encoding ([`row_digest`]). A sum,
/// not an XOR, so a row stored twice does not cancel out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct TableDigest([u8; 32]);

impl TableDigest {
    fn add(&mut self, row: &[u8; 32]) {
        let mut carry = 0u16;
        for (sum, byte) in self.0.iter_mut().zip(row) {
            let total = u16::from(*sum) + u16::from(*byte) + carry;
            *sum = total.to_le_bytes()[0];
            carry = total >> 8;
        }
    }
}

fn feed(hash: &mut Sha256Stream, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

/// A type tag, a NULL marker and the length-prefixed value: integers as 8
/// little-endian bytes, flags as one byte 0/1, text as UTF-8, bytes as they
/// are.
fn feed_value(hash: &mut Sha256Stream, value: &Value) {
    let int;
    let flag;
    let (tag, bytes): (u8, Option<&[u8]>) = match value {
        Value::Text(v) => (b'T', v.as_deref().map(str::as_bytes)),
        Value::Int(v) => {
            int = v.map(i64::to_le_bytes);
            (b'I', int.as_ref().map(|bytes| &bytes[..]))
        }
        Value::Flag(v) => {
            flag = v.map(|flag| [u8::from(flag)]);
            (b'F', flag.as_ref().map(|bytes| &bytes[..]))
        }
        Value::Bytes(v) => (b'B', v.as_deref()),
    };
    hash.update(&[tag]);
    match bytes {
        None => hash.update(&[0]),
        Some(bytes) => {
            hash.update(&[1]);
            feed(hash, bytes);
        }
    }
}

/// SHA-256 of one row in a canonical encoding both engines produce: per
/// column, in list order, the length-prefixed column name and the value
/// ([`feed_value`]).
fn row_digest(spec: &TableSpec, values: &[Value]) -> [u8; 32] {
    let mut hash = Sha256Stream::new();
    for (column, value) in spec.columns.iter().zip(values) {
        feed(&mut hash, column.name.as_bytes());
        feed_value(&mut hash, value);
    }
    hash.finish()
}

/// The problems of single values that PostgreSQL would refuse (or accept
/// and then fail on): counted per column, never shown.
#[derive(Debug, Default)]
struct RowIssues {
    /// TEXT values that contain U+0000 (PostgreSQL TEXT cannot hold it).
    nul: BTreeMap<(&'static str, &'static str), i64>,
    /// Flag values other than 0 and 1.
    flags: BTreeMap<(&'static str, &'static str), i64>,
    /// Tag columns that are not a JSON array.
    tags: BTreeMap<(&'static str, &'static str), i64>,
}

impl RowIssues {
    fn is_empty(&self) -> bool {
        self.nul.is_empty() && self.flags.is_empty() && self.tags.is_empty()
    }

    fn record(&self, report: &mut TransferReport) {
        use check_code::*;
        let named = |found: &BTreeMap<(&'static str, &'static str), i64>| {
            found
                .iter()
                .map(|((table, column), n)| format!("{table}.{column}: {}", count_i64(*n, "value")))
                .collect::<Vec<_>>()
                .join(", ")
        };
        report.check(
            SOURCE_TEXT_NUL,
            self.nul.is_empty(),
            if self.nul.is_empty() {
                "no text holds a NUL character".to_owned()
            } else {
                format!(
                    "text with a NUL character (U+0000), which PostgreSQL cannot store ({}): remove the character from those rows in the embedded database first",
                    named(&self.nul)
                )
            },
        );
        report.check(
            SOURCE_FLAGS,
            self.flags.is_empty(),
            if self.flags.is_empty() {
                "every flag is 0 or 1".to_owned()
            } else {
                format!("flags that are neither 0 nor 1 ({})", named(&self.flags))
            },
        );
        report.check(
            SOURCE_TAGS,
            self.tags.is_empty(),
            if self.tags.is_empty() {
                "every tag list is a JSON array".to_owned()
            } else {
                format!(
                    "tag lists that are not a JSON array, which would break tag filters on PostgreSQL ({})",
                    named(&self.tags)
                )
            },
        );
    }
}

fn quoted_columns(spec: &TableSpec) -> String {
    spec.columns
        .iter()
        .map(|column| format!("\"{}\"", column.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One keyset page of the source: the order key first, then every column.
fn source_select(spec: &TableSpec) -> String {
    let key = match spec.read_order {
        ReadOrder::Rowid => "rowid".to_owned(),
        ReadOrder::Seq => format!("\"{IDENTITY_SEQ_COLUMN}\""),
    };
    format!(
        "SELECT {key} AS \"_hz_key\", {} FROM \"{}\" WHERE {key} > $1 ORDER BY {key} LIMIT $2",
        quoted_columns(spec),
        spec.name
    )
}

/// One row per statement and one SQL text per table: the identity order is
/// exact and the statement cache stays small. A table with
/// [`TableSpec::identity_seq`] returns the identity value its row was given
/// (the column is never in the column list).
fn insert_sql(spec: &TableSpec) -> String {
    let placeholders: Vec<String> = (1..=spec.columns.len()).map(|n| format!("${n}")).collect();
    let returning = if spec.identity_seq {
        format!(" RETURNING \"{IDENTITY_SEQ_COLUMN}\"")
    } else {
        String::new()
    };
    format!(
        "INSERT INTO \"{}\" ({}) VALUES ({}){returning}",
        spec.name,
        quoted_columns(spec),
        placeholders.join(", ")
    )
}

/// Reads one table of the source in keyset pages, checks every value,
/// digests every row and, with a `target`, inserts it there.
async fn pass_table(
    source: &mut AnyConnection,
    spec: &'static TableSpec,
    issues: &mut RowIssues,
    mut target: Option<&mut AnyConnection>,
) -> Result<TableRead, TransferError> {
    let select = source_select(spec);
    let insert = insert_sql(spec);
    let mut read = TableRead {
        rows: 0,
        digest: TableDigest::default(),
        order: SeqOrder::default(),
    };
    let mut last = i64::MIN;
    loop {
        let page = sqlx::query(&select)
            .bind(last)
            .bind(SOURCE_PAGE)
            .fetch_all(&mut *source)
            .await
            .map_err(|error| source_table_failure(spec.name, &error))?;
        for row in &page {
            last = row
                .try_get::<i64, _>(0)
                .map_err(|error| source_table_failure(spec.name, &error))?;
            let values = source_row(row, spec, issues)?;
            read.digest.add(&row_digest(spec, &values));
            read.rows += 1;
            if let Some(target) = target.as_mut()
                && issues.is_empty()
            {
                let returned = insert_row(target, spec, &insert, values).await?;
                if let Some(seq) = returned {
                    read.order.record(seq);
                }
            }
        }
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < SOURCE_PAGE {
            break;
        }
    }
    Ok(read)
}

/// The values of a source row (column `n` of the list is result column
/// `n + 1`), with the value checks.
fn source_row(
    row: &AnyRow,
    spec: &'static TableSpec,
    issues: &mut RowIssues,
) -> Result<Vec<Value>, TransferError> {
    let mut values = Vec::with_capacity(spec.columns.len());
    for (index, column) in spec.columns.iter().enumerate() {
        let at = index + 1;
        let unreadable = |_: sqlx::Error| unreadable_value("the embedded database", spec, column);
        let slot = (spec.name, column.name);
        values.push(match column.kind {
            ColumnKind::Text => {
                let value = row.try_get::<Option<String>, _>(at).map_err(unreadable)?;
                if let Some(text) = &value {
                    if text.contains('\0') {
                        *issues.nul.entry(slot).or_default() += 1;
                    }
                    if JSON_ARRAY_COLUMNS.contains(&slot)
                        && serde_json::from_str::<Vec<serde_json::Value>>(text).is_err()
                    {
                        *issues.tags.entry(slot).or_default() += 1;
                    }
                }
                Value::Text(value)
            }
            ColumnKind::Int => Value::Int(row.try_get::<Option<i64>, _>(at).map_err(unreadable)?),
            // SQLite never yields a bool: a flag is an INTEGER.
            ColumnKind::Flag => Value::Flag(
                match row.try_get::<Option<i64>, _>(at).map_err(unreadable)? {
                    None => None,
                    Some(0) => Some(false),
                    Some(1) => Some(true),
                    Some(_) => {
                        *issues.flags.entry(slot).or_default() += 1;
                        // Never inserted: an issue stops the copy.
                        Some(true)
                    }
                },
            ),
            ColumnKind::Bytes => {
                Value::Bytes(row.try_get::<Option<Vec<u8>>, _>(at).map_err(unreadable)?)
            }
        });
    }
    Ok(values)
}

/// Inserts one row. For a table with [`TableSpec::identity_seq`] the answer
/// is the identity value PostgreSQL gave the row (`None` when the table did
/// not keep the row: the row counts then differ).
async fn insert_row(
    target: &mut AnyConnection,
    spec: &TableSpec,
    insert: &str,
    values: Vec<Value>,
) -> Result<Option<i64>, TransferError> {
    let mut query = sqlx::query(insert);
    for value in values {
        query = match value {
            Value::Text(v) => query.bind(v),
            Value::Int(v) => query.bind(v),
            Value::Flag(v) => query.bind(v),
            Value::Bytes(v) => query.bind(v),
        };
    }
    let failed =
        |error: sqlx::Error| target_table_failure(spec.name, "could not be written", &error);
    if !spec.identity_seq {
        query.execute(&mut *target).await.map_err(failed)?;
        return Ok(None);
    }
    query
        .fetch_optional(&mut *target)
        .await
        .map_err(failed)?
        .map(|row| row.try_get::<i64, _>(0))
        .transpose()
        .map_err(|_| {
            TransferError::Failed(format!(
                "PostgreSQL: table {} did not return the identity value of a row it stored",
                spec.name
            ))
        })
}

/// A column the read-back pages of a table are ordered by.
struct KeyColumn {
    name: &'static str,
    /// Its position in the select list.
    index: usize,
    kind: ColumnKind,
}

#[derive(Debug, Clone)]
enum KeyValue {
    Text(String),
    Int(i64),
}

/// The keyset of the read-back: the primary key of every table, also of the
/// four with an identity column (nothing indexes that column, so paging by
/// it would scan the whole table for every page). Text keys are compared in
/// the database's own collation: the content digest needs no particular
/// order, only one total order that the WHERE and the ORDER BY share, and
/// this one is served by the primary-key index.
fn read_back_key(spec: &TableSpec) -> Vec<KeyColumn> {
    spec.primary_key
        .iter()
        .filter_map(|name| {
            let index = spec.columns.iter().position(|c| c.name == *name)?;
            Some(KeyColumn {
                name,
                index,
                kind: spec.columns[index].kind,
            })
        })
        .collect()
}

/// `(first page, next page)` of the read-back of a table.
fn read_back_sql(spec: &TableSpec, key: &[KeyColumn]) -> (String, String) {
    let list = quoted_columns(spec);
    let names: Vec<String> = key.iter().map(|k| format!("\"{}\"", k.name)).collect();
    let order = names.join(", ");
    let after = if let [name] = names.as_slice() {
        format!("{name} > $1")
    } else {
        let placeholders: Vec<String> = (1..=names.len()).map(|n| format!("${n}")).collect();
        format!("({order}) > ({})", placeholders.join(", "))
    };
    let table = spec.name;
    (
        format!("SELECT {list} FROM \"{table}\" ORDER BY {order} LIMIT $1"),
        format!(
            "SELECT {list} FROM \"{table}\" WHERE {after} ORDER BY {order} LIMIT ${}",
            names.len() + 1
        ),
    )
}

/// Reads a table of the target back in keyset pages on the transaction's
/// connection and digests it the way the source pass does.
async fn read_back(
    target: &mut AnyConnection,
    spec: &'static TableSpec,
) -> Result<TableRead, TransferError> {
    let key = read_back_key(spec);
    let (first, next) = read_back_sql(spec, &key);
    let failed =
        |error: sqlx::Error| target_table_failure(spec.name, "could not be read back", &error);
    let mut read = TableRead {
        rows: 0,
        digest: TableDigest::default(),
        order: SeqOrder::default(),
    };
    let mut last: Option<Vec<KeyValue>> = None;
    loop {
        let page = match &last {
            None => sqlx::query(&first).bind(TARGET_PAGE),
            Some(values) => {
                let mut query = sqlx::query(&next);
                for value in values {
                    query = match value {
                        KeyValue::Text(v) => query.bind(v.clone()),
                        KeyValue::Int(v) => query.bind(*v),
                    };
                }
                query.bind(TARGET_PAGE)
            }
        }
        .fetch_all(&mut *target)
        .await
        .map_err(failed)?;
        for row in &page {
            let values = target_row(row, spec)?;
            read.digest.add(&row_digest(spec, &values));
            read.rows += 1;
        }
        let Some(row) = page.last() else { break };
        let mut values = Vec::with_capacity(key.len());
        for column in &key {
            let unreadable = |_: sqlx::Error| {
                TransferError::Failed(format!(
                    "{}.{} could not be read back from PostgreSQL",
                    spec.name, column.name
                ))
            };
            values.push(match column.kind {
                ColumnKind::Int => {
                    KeyValue::Int(row.try_get::<i64, _>(column.index).map_err(unreadable)?)
                }
                _ => KeyValue::Text(row.try_get::<String, _>(column.index).map_err(unreadable)?),
            });
        }
        last = Some(values);
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < TARGET_PAGE {
            break;
        }
    }
    Ok(read)
}

/// The values of a row read back from PostgreSQL (column `n` of the list is
/// result column `n`).
fn target_row(row: &AnyRow, spec: &'static TableSpec) -> Result<Vec<Value>, TransferError> {
    let mut values = Vec::with_capacity(spec.columns.len());
    for (at, column) in spec.columns.iter().enumerate() {
        let unreadable = |_: sqlx::Error| unreadable_value("PostgreSQL", spec, column);
        values.push(match column.kind {
            ColumnKind::Text => {
                Value::Text(row.try_get::<Option<String>, _>(at).map_err(unreadable)?)
            }
            ColumnKind::Int => Value::Int(row.try_get::<Option<i64>, _>(at).map_err(unreadable)?),
            ColumnKind::Flag => {
                Value::Flag(row.try_get::<Option<bool>, _>(at).map_err(unreadable)?)
            }
            ColumnKind::Bytes => {
                Value::Bytes(row.try_get::<Option<Vec<u8>>, _>(at).map_err(unreadable)?)
            }
        });
    }
    Ok(values)
}

// ───────────────────────────── error text ─────────────────────────────

/// A driver error without anything a row or the connection URL holds: a
/// database error is its primary message only (PostgreSQL's `DETAIL` is the
/// failing row, and `Debug` prints it), and a decoding error never shows
/// the value it could not decode.
fn driver_text(error: &sqlx::Error) -> String {
    match error {
        sqlx::Error::Database(db) => db.message().to_owned(),
        sqlx::Error::RowNotFound => "no row was returned".to_owned(),
        sqlx::Error::ColumnNotFound(name) => format!("no column {name}"),
        sqlx::Error::ColumnDecode { .. } | sqlx::Error::Decode(_) => {
            "a stored value has an unexpected type".to_owned()
        }
        sqlx::Error::Io(error) => format!("the connection failed ({})", error.kind()),
        sqlx::Error::PoolTimedOut => "no connection became free in time".to_owned(),
        sqlx::Error::PoolClosed => "the connection pool is closed".to_owned(),
        _ => "the database driver reported an error".to_owned(),
    }
}

/// [`StorageError`] carries primary messages only (see its `From<sqlx::Error>`).
fn storage_text(error: &StorageError) -> String {
    error.to_string()
}

fn source_failure(what: &str, error: &sqlx::Error) -> TransferError {
    TransferError::Failed(format!("{what}: {}", driver_text(error)))
}

fn source_table_failure(table: &str, error: &sqlx::Error) -> TransferError {
    TransferError::Failed(format!(
        "table {table} of the embedded database could not be read: {}",
        driver_text(error)
    ))
}

fn target_failure(what: &str, error: &sqlx::Error) -> TransferError {
    TransferError::Failed(format!("PostgreSQL: {what}: {}", driver_text(error)))
}

fn target_table_failure(table: &str, what: &str, error: &sqlx::Error) -> TransferError {
    TransferError::Failed(format!(
        "PostgreSQL: table {table} {what}: {}",
        driver_text(error)
    ))
}

fn storage_failure(what: &str, error: &StorageError) -> TransferError {
    TransferError::Failed(format!("{what}: {}", storage_text(error)))
}

fn unreadable_value(side: &str, spec: &TableSpec, column: &ColumnSpec) -> TransferError {
    let expected = match column.kind {
        ColumnKind::Text => "text",
        ColumnKind::Int | ColumnKind::Flag => "an integer",
        ColumnKind::Bytes => "bytes",
    };
    TransferError::Failed(format!(
        "{}.{} holds a value in {side} that is not {expected}",
        spec.name, column.name
    ))
}

/// Why the target could not be connected, without the URL or any name the
/// server's message repeats from it (the user, the database).
fn connect_failure(error: &PostgresConnectError) -> String {
    let reason = match error {
        PostgresConnectError::Invalid(_) => "the schema name is not valid".to_owned(),
        PostgresConnectError::Driver(sqlx::Error::Database(db)) => {
            let code = db.code();
            match code.as_deref() {
                Some("28P01" | "28000") => {
                    "the server refused the user name or the password".to_owned()
                }
                Some("3D000") => "the database named in the URL does not exist".to_owned(),
                Some("42501") => "the user may not use this database".to_owned(),
                Some("53300") => "the server has no free connection".to_owned(),
                Some(code) => format!("the server refused the connection (SQLSTATE {code})"),
                None => "the server refused the connection".to_owned(),
            }
        }
        PostgresConnectError::Driver(sqlx::Error::PoolTimedOut) => {
            "no connection within the connect timeout (is PostgreSQL running and reachable from this machine?)".to_owned()
        }
        PostgresConnectError::Driver(sqlx::Error::Io(error)) => {
            format!("the server could not be reached ({})", error.kind())
        }
        PostgresConnectError::Driver(sqlx::Error::Tls(_)) => {
            "the TLS handshake failed (check sslmode and the server's certificate)".to_owned()
        }
        PostgresConnectError::Driver(sqlx::Error::Configuration(_)) => {
            "the URL is not a valid PostgreSQL connection URL".to_owned()
        }
        PostgresConnectError::Driver(_) => "the driver could not open a connection".to_owned(),
    };
    format!("cannot connect to the PostgreSQL database of DATABASE_URL: {reason}")
}

fn shown(problems: &[String]) -> String {
    let mut text = problems
        .iter()
        .take(PROBLEMS_SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if problems.len() > PROBLEMS_SHOWN {
        text.push_str(&format!("; and {} more", problems.len() - PROBLEMS_SHOWN));
    }
    text
}

fn count(n: usize, noun: &str) -> String {
    count_i64(i64::try_from(n).unwrap_or(i64::MAX), noun)
}

fn count_i64(n: i64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn rows(n: i64) -> String {
    count_i64(n, "row")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chrono::Utc;
    use hz_core::crypto::sha256_hex;
    use hz_core::{RiskLevel, StaffRole};

    use super::*;
    use crate::backup::backup_embedded;
    use crate::engine::{NewDraft, SupportResourceInput};
    use crate::testing::{
        base_time, close_and_settle, create_approved_letter, create_user, draft_input,
        temp_storage, temp_storage_at, test_actor,
    };

    fn spec(name: &str) -> &'static TableSpec {
        TABLES
            .iter()
            .find(|spec| spec.name == name)
            .expect("a table of the list")
    }

    /// A plain second connection to a SQLite file, for writes a server
    /// would never make.
    async fn second_connection(path: &Path) -> AnyConnection {
        install_drivers();
        AnyConnection::connect(&sqlite_url_with_mode(path, "rw"))
            .await
            .expect("open the file")
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("read the folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    /// Every table of the source, read as a dry run does.
    async fn read_all(snapshot: &mut Snapshot) -> (Vec<TableRead>, RowIssues) {
        let mut issues = RowIssues::default();
        let mut reads = Vec::new();
        for spec in TABLES {
            reads.push(
                pass_table(&mut snapshot.conn, spec, &mut issues, None)
                    .await
                    .expect("read the table"),
            );
        }
        (reads, issues)
    }

    fn report_for(path: &Path) -> TransferReport {
        TransferReport::new(path, 0, true)
    }

    fn failed<'a>(report: &'a TransferReport, code: &str) -> &'a Check {
        let check = report
            .checks
            .iter()
            .find(|check| check.code == code)
            .unwrap_or_else(|| panic!("no {code} check in {:?}", report.checks));
        assert!(!check.ok, "{code} passed: {}", check.detail);
        check
    }

    #[test]
    fn the_table_list_is_well_formed() {
        assert_eq!(TABLES.len(), 32);
        let names: BTreeSet<&str> = TABLES.iter().map(|spec| spec.name).collect();
        assert_eq!(names.len(), TABLES.len(), "a table is listed twice");
        assert!(!names.contains(LEDGER_TABLE), "the ledger is never copied");
        for spec in TABLES {
            let columns: BTreeSet<&str> = spec.columns.iter().map(|c| c.name).collect();
            assert_eq!(columns.len(), spec.columns.len(), "{}", spec.name);
            assert!(!spec.primary_key.is_empty(), "{}", spec.name);
            for key in spec.primary_key {
                let column = spec
                    .columns
                    .iter()
                    .find(|c| c.name == *key)
                    .unwrap_or_else(|| panic!("{}.{key} is not a column", spec.name));
                assert!(
                    matches!(column.kind, ColumnKind::Text | ColumnKind::Int),
                    "{}.{key}",
                    spec.name
                );
            }
            // Every table is read back by its primary key, whose columns
            // are in the select list.
            let key = read_back_key(spec);
            assert_eq!(
                key.iter().map(|k| k.name).collect::<Vec<_>>(),
                spec.primary_key,
                "{}",
                spec.name
            );
            for column in &key {
                assert_eq!(
                    spec.columns[column.index].name, column.name,
                    "{}",
                    spec.name
                );
            }
            // The identity column exists on PostgreSQL only: it is not a
            // listed column, the INSERT returns it and nothing else names it.
            let insert = insert_sql(spec);
            let (first, next) = read_back_sql(spec, &key);
            if spec.identity_seq {
                assert!(!columns.contains(IDENTITY_SEQ_COLUMN), "{}", spec.name);
                let (written, returned) = insert.split_once(" RETURNING ").unwrap();
                assert!(!written.contains("\"seq\""), "{insert}");
                assert_eq!(returned, "\"seq\"", "{insert}");
                assert!(!first.contains("\"seq\"") && !next.contains("\"seq\""));
            } else {
                assert!(!insert.contains("RETURNING"), "{insert}");
            }
            assert_eq!(
                spec.read_order == ReadOrder::Seq,
                spec.name == "disclosure_register",
                "{}",
                spec.name
            );
        }
        let identity: Vec<&str> = TABLES
            .iter()
            .filter(|spec| spec.identity_seq)
            .map(|spec| spec.name)
            .collect();
        assert_eq!(
            identity,
            [
                "moderation_events",
                "staff_account_events",
                "staff_access_log",
                "staff_access_log_reviews"
            ]
        );
        let flags = TABLES
            .iter()
            .flat_map(|spec| spec.columns)
            .filter(|column| column.kind == ColumnKind::Flag)
            .count();
        assert_eq!(flags, 10);
        for (table, column) in JSON_ARRAY_COLUMNS {
            assert!(
                spec(table)
                    .columns
                    .iter()
                    .any(|c| c.name == *column && c.kind == ColumnKind::Text),
                "{table}.{column}"
            );
        }
        // The statements name every column; an event table is written in
        // the order of the source, answers with its identity value and is
        // read back by its primary key (nothing indexes the identity).
        let events = spec("staff_account_events");
        assert_eq!(
            insert_sql(events),
            "INSERT INTO \"staff_account_events\" (\"id\", \"account_id\", \"action\", \"actor_id\", \
             \"detail\", \"created_at\") VALUES ($1, $2, $3, $4, $5, $6) RETURNING \"seq\""
        );
        assert_eq!(
            read_back_sql(events, &read_back_key(events)),
            (
                "SELECT \"id\", \"account_id\", \"action\", \"actor_id\", \"detail\", \"created_at\" \
                 FROM \"staff_account_events\" ORDER BY \"id\" LIMIT $1"
                    .to_owned(),
                "SELECT \"id\", \"account_id\", \"action\", \"actor_id\", \"detail\", \"created_at\" \
                 FROM \"staff_account_events\" WHERE \"id\" > $1 ORDER BY \"id\" LIMIT $2"
                    .to_owned()
            )
        );
        assert!(source_select(events).contains("WHERE rowid > $1 ORDER BY rowid LIMIT $2"));
        let register = spec("disclosure_register");
        assert!(insert_sql(register).contains("(\"seq\", \"id\""));
        assert!(source_select(register).contains("WHERE \"seq\" > $1 ORDER BY \"seq\" LIMIT $2"));
        let hold_items = spec("hold_items");
        assert!(
            read_back_sql(hold_items, &read_back_key(hold_items))
                .1
                .contains(
                    "WHERE (\"hold_id\", \"target_type\", \"target_id\") > ($1, $2, $3) \
                 ORDER BY \"hold_id\", \"target_type\", \"target_id\" LIMIT $4"
                )
        );
        assert!(insert_sql(spec("system_settings")).contains("\"json\""));
    }

    /// `column IN (0, 1)` in a table's DDL: the CHECK of a flag.
    fn is_flag(ddl: &str, column: &str) -> bool {
        let needle = format!("{column} IN (0, 1)");
        ddl.match_indices(&needle).any(|(at, _)| {
            !ddl[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    }

    /// The guard that runs without PostgreSQL: a migration that adds a table
    /// or a column fails here until the list knows it.
    #[tokio::test]
    async fn the_table_list_is_the_sqlite_schema() {
        let (storage, dir) = temp_storage().await;
        let pool = storage.pool();
        let tables: BTreeMap<String, String> = sqlx::query(
            "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.try_get::<String, _>("name").unwrap(),
                row.try_get::<String, _>("sql").unwrap(),
            )
        })
        .filter(|(name, _)| name != LEDGER_TABLE)
        .collect();
        assert_eq!(
            tables.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            TABLES.iter().map(|spec| spec.name).collect::<BTreeSet<_>>(),
            "the transfer list and the migrated schema name different tables"
        );
        for (position, spec) in TABLES.iter().enumerate() {
            let ddl = &tables[spec.name];
            assert!(
                !ddl.to_ascii_uppercase().contains("WITHOUT ROWID"),
                "{} has no rowid to read by",
                spec.name
            );
            let info = sqlx::query(&format!(
                "SELECT name, type, pk FROM pragma_table_info('{}')",
                spec.name
            ))
            .fetch_all(pool)
            .await
            .unwrap();
            let mut live = BTreeMap::new();
            let mut key = Vec::new();
            for row in &info {
                let name = row.try_get::<String, _>("name").unwrap();
                let kind = match row.try_get::<String, _>("type").unwrap().as_str() {
                    "TEXT" => ColumnKind::Text,
                    "BLOB" => ColumnKind::Bytes,
                    "INTEGER" if is_flag(ddl, &name) => ColumnKind::Flag,
                    "INTEGER" => ColumnKind::Int,
                    other => panic!("{}.{name} has the unknown type {other}", spec.name),
                };
                let pk = row.try_get::<i64, _>("pk").unwrap();
                if pk > 0 {
                    key.push((pk, name.clone()));
                }
                live.insert(name, kind);
            }
            let listed: BTreeMap<String, ColumnKind> = spec
                .columns
                .iter()
                .map(|column| (column.name.to_owned(), column.kind))
                .collect();
            assert_eq!(live, listed, "columns of {}", spec.name);
            key.sort();
            assert_eq!(
                key.iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>(),
                spec.primary_key,
                "primary key of {}",
                spec.name
            );
            // A parent is copied before its children.
            let parents = sqlx::query(&format!(
                "SELECT \"table\" AS parent FROM pragma_foreign_key_list('{}')",
                spec.name
            ))
            .fetch_all(pool)
            .await
            .unwrap();
            for row in &parents {
                let parent = row.try_get::<String, _>("parent").unwrap();
                let at = TABLES
                    .iter()
                    .position(|other| other.name == parent)
                    .unwrap_or_else(|| panic!("{} refers to the unlisted {parent}", spec.name));
                assert!(
                    at < position,
                    "{parent} must be copied before {}",
                    spec.name
                );
            }
        }
        // The run-time check agrees.
        let database = dir.path().join("46hz-test.db");
        storage.close().await;
        let mut snapshot = Snapshot::open(&database).await.unwrap();
        let mut report = report_for(&database);
        assert!(
            source_checks(&mut snapshot.conn, &mut report)
                .await
                .unwrap()
        );
        assert!(report.ok(), "{:?}", report.checks);
        assert_eq!(
            report.source.schema_version,
            Some(migrate::latest_version(Dialect::Sqlite))
        );
        snapshot.close().await;
    }

    /// The same guard against a migrated PostgreSQL schema, plus what only
    /// PostgreSQL has: the four identity columns.
    #[tokio::test]
    async fn the_table_list_is_the_postgres_schema() {
        let Some(storage) = crate::testing::postgres_storage().await else {
            eprintln!(
                "skipped the_table_list_is_the_postgres_schema: HZ_TEST_DATABASE_URL is not set"
            );
            return;
        };
        let pool = storage.pool();
        let rows = sqlx::query(
            "SELECT table_name::text AS t, column_name::text AS c, data_type::text AS d, \
             is_identity::text AS i FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name <> $1",
        )
        .bind(LEDGER_TABLE)
        .fetch_all(pool)
        .await
        .unwrap();
        let mut live: BTreeMap<String, BTreeMap<String, ColumnKind>> = BTreeMap::new();
        let mut identity = BTreeSet::new();
        for row in &rows {
            let table = row.try_get::<String, _>("t").unwrap();
            let column = row.try_get::<String, _>("c").unwrap();
            if row.try_get::<String, _>("i").unwrap() == "YES" {
                assert_eq!(row.try_get::<String, _>("d").unwrap(), "bigint");
                identity.insert((table, column));
                continue;
            }
            let kind = match row.try_get::<String, _>("d").unwrap().as_str() {
                "text" => ColumnKind::Text,
                "bigint" | "smallint" => ColumnKind::Int,
                "boolean" => ColumnKind::Flag,
                "bytea" => ColumnKind::Bytes,
                other => panic!("{table}.{column} has the unknown type {other}"),
            };
            live.entry(table).or_default().insert(column, kind);
        }
        let listed: BTreeMap<String, BTreeMap<String, ColumnKind>> = TABLES
            .iter()
            .map(|spec| {
                (
                    spec.name.to_owned(),
                    spec.columns
                        .iter()
                        .map(|column| (column.name.to_owned(), column.kind))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(live, listed);
        assert_eq!(
            identity,
            TABLES
                .iter()
                .filter(|spec| spec.identity_seq)
                .map(|spec| (spec.name.to_owned(), IDENTITY_SEQ_COLUMN.to_owned()))
                .collect::<BTreeSet<_>>()
        );
        let keys = sqlx::query(
            "SELECT k.table_name::text AS t, k.column_name::text AS c, k.ordinal_position::bigint AS p \
             FROM information_schema.table_constraints tc \
             JOIN information_schema.key_column_usage k \
               ON k.constraint_schema = tc.constraint_schema AND k.constraint_name = tc.constraint_name \
              AND k.table_name = tc.table_name \
             WHERE tc.table_schema = current_schema() AND tc.constraint_type = 'PRIMARY KEY' \
               AND tc.table_name <> $1 \
             ORDER BY k.ordinal_position",
        )
        .bind(LEDGER_TABLE)
        .fetch_all(pool)
        .await
        .unwrap();
        let mut primary: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in &keys {
            primary
                .entry(row.try_get::<String, _>("t").unwrap())
                .or_default()
                .push(row.try_get::<String, _>("c").unwrap());
        }
        for spec in TABLES {
            assert_eq!(primary[spec.name], spec.primary_key, "{}", spec.name);
        }
        // The run-time check agrees, on a migrated and empty target.
        let mut report = report_for(Path::new("unused"));
        let state = target_checks(&storage, Mode::Plan, &mut report)
            .await
            .unwrap();
        assert_eq!(state, TargetState::Migrated);
        assert!(report.ok(), "{:?}", report.checks);
        assert_eq!(
            report.target.schema_version,
            Some(migrate::latest_version(Dialect::Postgres))
        );
        crate::testing::drop_test_schema(storage).await;
    }

    #[test]
    fn live_schemas_are_compared_with_the_list() {
        let full = |dialect: Dialect| -> LiveSchema {
            TABLES
                .iter()
                .map(|spec| {
                    let mut columns: BTreeMap<String, LiveType> = spec
                        .columns
                        .iter()
                        .map(|column| {
                            let live = match (column.kind, dialect) {
                                (ColumnKind::Text, _) => LiveType::Text,
                                (ColumnKind::Bytes, _) => LiveType::Bytes,
                                (ColumnKind::Flag, Dialect::Postgres) => LiveType::Boolean,
                                (ColumnKind::Int | ColumnKind::Flag, _) => LiveType::Integer,
                            };
                            (column.name.to_owned(), live)
                        })
                        .collect();
                    if spec.identity_seq && dialect == Dialect::Postgres {
                        columns.insert(IDENTITY_SEQ_COLUMN.to_owned(), LiveType::Integer);
                    }
                    (spec.name.to_owned(), columns)
                })
                .collect()
        };
        for dialect in [Dialect::Sqlite, Dialect::Postgres] {
            assert_eq!(
                list_differences(&full(dialect), dialect),
                Vec::<String>::new()
            );
        }
        // SQLite has no identity column; PostgreSQL must have it.
        assert_eq!(
            list_differences(&full(Dialect::Sqlite), Dialect::Postgres).len(),
            4 + 10,
            "four identity columns and ten flags of the wrong type"
        );
        let mut live = full(Dialect::Postgres);
        live.remove("matches");
        live.insert("coupons".to_owned(), BTreeMap::new());
        live.get_mut("users").unwrap().remove("kind");
        live.get_mut("users")
            .unwrap()
            .insert("nickname".to_owned(), LiveType::Text);
        live.get_mut("letters")
            .unwrap()
            .insert("max_replies".to_owned(), LiveType::Other);
        live.get_mut("feedback")
            .unwrap()
            .insert("helpful".to_owned(), LiveType::Integer);
        assert_eq!(
            list_differences(&live, Dialect::Postgres),
            [
                "unknown table coupons",
                "missing column users.kind",
                "unknown column users.nickname",
                "column letters.max_replies is not of the expected type",
                "missing table matches",
                "column feedback.helpful is not of the expected type",
            ]
        );
        assert_eq!(LiveType::of_sqlite("integer"), LiveType::Integer);
        assert_eq!(LiveType::of_sqlite("NUMERIC"), LiveType::Other);
        assert_eq!(LiveType::of_postgres("smallint"), LiveType::Integer);
        assert_eq!(LiveType::of_postgres("character varying"), LiveType::Other);
    }

    #[test]
    fn row_digests_tell_rows_apart() {
        let settings = spec("system_settings");
        let row = |id: Option<&str>, json: Option<&str>, at: Option<i64>| {
            row_digest(
                settings,
                &[
                    Value::Text(id.map(str::to_owned)),
                    Value::Text(json.map(str::to_owned)),
                    Value::Int(at),
                ],
            )
        };
        let base = row(Some("singleton"), Some("{}"), Some(7));
        assert_eq!(base, row(Some("singleton"), Some("{}"), Some(7)));
        // A value, a NULL instead of an empty value, and where one value
        // ends and the next begins.
        assert_ne!(base, row(Some("singleton"), Some("{}"), Some(8)));
        assert_ne!(base, row(Some("singleton"), Some("{}"), None));
        assert_ne!(row(Some("a"), Some(""), None), row(Some("a"), None, None));
        assert_ne!(
            row(Some("ab"), Some("c"), None),
            row(Some("a"), Some("bc"), None)
        );
        assert_ne!(
            row(Some("singleton"), Some("{}"), Some(0)),
            row(Some("singleton"), Some("{}"), Some(i64::MIN))
        );
        // The same values under other column names, and under another kind.
        let revocations = spec("staff_token_revocations");
        let scheduler = spec("scheduler_clock");
        let pair = [Value::Int(Some(1)), Value::Int(Some(1))];
        assert_ne!(
            row_digest(scheduler, &pair),
            row_digest(
                revocations,
                &[Value::Text(Some("1".into())), Value::Int(Some(1))]
            )
        );
        let one = [Value::Text(None), Value::Int(Some(1))];
        let flag = [Value::Text(None), Value::Flag(Some(true))];
        let bytes = [
            Value::Text(None),
            Value::Bytes(Some(vec![1, 0, 0, 0, 0, 0, 0, 0])),
        ];
        assert_ne!(
            row_digest(revocations, &one),
            row_digest(revocations, &flag)
        );
        assert_ne!(
            row_digest(revocations, &one),
            row_digest(revocations, &bytes)
        );
        assert_ne!(
            row_digest(revocations, &[Value::Text(None), Value::Flag(Some(false))]),
            row_digest(revocations, &flag)
        );
        assert_ne!(
            row_digest(
                revocations,
                &[Value::Text(Some("\u{0}".into())), Value::Int(None)]
            ),
            row_digest(
                revocations,
                &[Value::Text(Some(String::new())), Value::Int(None)]
            )
        );
    }

    #[test]
    fn table_digests_ignore_order_and_count_every_row() {
        let a = [0x11u8; 32];
        let b = [0xF0u8; 32];
        let c = {
            let mut c = [0u8; 32];
            c[0] = 0xFF;
            c
        };
        let sum = |rows: &[[u8; 32]]| {
            let mut digest = TableDigest::default();
            for row in rows {
                digest.add(row);
            }
            digest
        };
        assert_eq!(sum(&[a, b, c]), sum(&[c, a, b]));
        assert_ne!(sum(&[a, b]), sum(&[a, c]));
        assert_ne!(sum(&[a]), sum(&[a, b]));
        // A row stored twice does not cancel out (an XOR would).
        assert_ne!(sum(&[a, a]), TableDigest::default());
        assert_ne!(sum(&[a, b, b]), sum(&[a]));
        // The carry moves up, and the sum wraps at 2^256.
        let mut carried = [0u8; 32];
        carried[0] = 0xFE;
        carried[1] = 0x01;
        assert_eq!(sum(&[c, c]).0, carried);
        assert_eq!(
            sum(&[[0xFF; 32], {
                let mut one = [0u8; 32];
                one[0] = 1;
                one
            }]),
            TableDigest::default()
        );
    }

    /// The EVENT_ORDER rule, which needs no database: the identity values
    /// the inserts return must go up, row after row.
    #[test]
    fn identity_values_must_go_up_row_after_row() {
        let order = |values: &[i64]| {
            let mut order = SeqOrder::default();
            for value in values {
                order.record(*value);
            }
            order
        };
        // No row, one row, and what an identity column hands out: with
        // gaps too (a sequence never reuses a value, it may skip some).
        assert!(order(&[]).kept());
        assert!(order(&[1]).kept());
        assert!(order(&[1, 2, 3]).kept());
        assert!(order(&[5, 9, 10, 4_000_000_000]).kept());
        assert!(order(&[-3, -2, 0]).kept());
        // The same value twice, a value below the one before, a reversed
        // table: each row that broke the order is counted.
        assert!(!order(&[1, 1]).kept());
        assert_eq!(order(&[1, 2, 2, 3]).out_of_order, 1);
        assert_eq!(order(&[1, 3, 2, 4]).out_of_order, 1);
        assert_eq!(order(&[3, 2, 1]).out_of_order, 2);
        assert!(!order(&[2, 1]).kept());
        // A later ascending row does not make an earlier break good.
        let mut broken = order(&[2, 1]);
        broken.record(7);
        broken.record(8);
        assert!(!broken.kept());
        assert_eq!(broken.last, Some(8));
        // A pass that inserted nothing recorded nothing.
        assert_eq!(SeqOrder::default().last, None);
    }

    #[tokio::test]
    async fn a_missing_source_is_refused_and_never_created() {
        let dir = tempfile::TempDir::new().unwrap();
        let missing = dir.path().join("data").join("46hz.db");
        let target = StorageConfig::postgres("postgres://unused@127.0.0.1:9/unused");
        for outcome in [plan(&missing, &target).await, run(&missing, &target).await] {
            assert!(
                matches!(&outcome, Err(TransferError::MissingSource(path)) if *path == missing),
                "{outcome:?}"
            );
        }
        // A folder is not a database either.
        assert!(matches!(
            plan(dir.path(), &target).await,
            Err(TransferError::MissingSource(_))
        ));
        assert!(listing(dir.path()).is_empty(), "nothing was created");
        assert!(matches!(
            Snapshot::open(&missing).await,
            Err(TransferError::Failed(_))
        ));
        assert!(listing(dir.path()).is_empty(), "nothing was created");
        // A missing file in a folder that exists, where SQLite could make
        // one: the opener must not (`mode=rw`, never `mode=rwc`). This is
        // what protects a file that vanished after the entry points looked.
        let gone = dir.path().join("46hz.db");
        for outcome in [plan(&gone, &target).await, run(&gone, &target).await] {
            assert!(
                matches!(&outcome, Err(TransferError::MissingSource(path)) if *path == gone),
                "{outcome:?}"
            );
        }
        assert!(matches!(
            Snapshot::open(&gone).await,
            Err(TransferError::Failed(_))
        ));
        assert!(!gone.exists(), "the opener created the database");
        assert!(listing(dir.path()).is_empty(), "nothing was created");
        // The embedded engine is never a target.
        let (storage, source_dir) = temp_storage().await;
        storage.close().await;
        let source = source_dir.path().join("46hz-test.db");
        assert!(matches!(
            run(
                &source,
                &StorageConfig::embedded(dir.path().join("other.db"))
            )
            .await,
            Err(TransferError::TargetNotPostgres)
        ));
        assert!(listing(dir.path()).is_empty());
    }

    /// The reported size counts the write-ahead log: a running or uncleanly
    /// stopped server keeps its newest rows there, and the main file alone
    /// would look almost empty.
    #[test]
    fn the_source_size_counts_the_write_ahead_log() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("46hz.db");
        assert_eq!(source_size(&database), None, "no file");
        assert_eq!(source_size(dir.path()), None, "a folder is not a database");
        std::fs::write(&database, [0u8; 4096]).unwrap();
        assert_eq!(source_size(&database), Some(4096));
        std::fs::write(dir.path().join("46hz.db-wal"), [0u8; 1000]).unwrap();
        assert_eq!(source_size(&database), Some(5096));
        // Only the log of this file counts.
        std::fs::write(dir.path().join("46hz.db-shm"), [0u8; 32768]).unwrap();
        std::fs::write(dir.path().join("other.db-wal"), [0u8; 7]).unwrap();
        assert_eq!(source_size(&database), Some(5096));
    }

    /// The whole source side on a rollback-journal file (a `hz-server
    /// backup` copy) and on the WAL file a stopped server leaves: every
    /// byte stays, and no `-wal`, `-shm` or `-journal` file stays beside it.
    #[tokio::test]
    async fn reading_the_source_leaves_its_bytes_alone() {
        let (storage, dir) = temp_storage().await;
        let author = create_user(&storage, base_time()).await;
        create_approved_letter(&storage, &author.id, base_time()).await;
        let live = dir.path().join("46hz-test.db");
        let out = dir.path().join("backups");
        let backup = backup_embedded(&live, &out, Utc::now()).await.unwrap();
        close_and_settle(storage, &live).await;

        for database in [backup.path.clone(), live] {
            let before = std::fs::read(&database).unwrap();
            let folder = database.parent().unwrap().to_path_buf();
            let files = listing(&folder);
            let journal_mode = (before[18], before[19]);

            let mut snapshot = Snapshot::open(&database).await.unwrap();
            let mut report = report_for(&database);
            assert!(
                source_checks(&mut snapshot.conn, &mut report)
                    .await
                    .unwrap()
            );
            assert!(report.ok(), "{:?}", report.checks);
            let (reads, issues) = read_all(&mut snapshot).await;
            assert!(issues.is_empty());
            let by_name = |name: &str| {
                let at = TABLES.iter().position(|spec| spec.name == name).unwrap();
                reads[at].rows
            };
            assert_eq!((by_name("users"), by_name("letters")), (1, 1));
            assert_eq!(by_name("origin_records"), 1);
            assert!(by_name("moderation_events") >= 1);
            assert!(snapshot.unchanged().await.unwrap());
            snapshot.close().await;

            let after = std::fs::read(&database).unwrap();
            assert_eq!(
                sha256_hex(&after),
                sha256_hex(&before),
                "{}",
                database.display()
            );
            assert_eq!(
                (after[18], after[19]),
                journal_mode,
                "the journal mode stays"
            );
            assert_eq!(
                listing(&folder),
                files,
                "no file appeared beside the database"
            );
        }
        // The backup's checksum file still describes it.
        let line = std::fs::read_to_string(&backup.checksum_path).unwrap();
        assert!(line.starts_with(&sha256_hex(std::fs::read(&backup.path).unwrap())));
    }

    #[tokio::test]
    async fn every_read_is_one_snapshot_and_a_later_commit_is_noticed() {
        let (storage, dir) = temp_storage().await;
        create_user(&storage, base_time()).await;
        let database = dir.path().join("46hz-test.db");
        let users = spec("users");

        // Nobody writes: unchanged.
        let mut quiet = Snapshot::open(&database).await.unwrap();
        let mut issues = RowIssues::default();
        let first = pass_table(&mut quiet.conn, users, &mut issues, None)
            .await
            .unwrap();
        assert_eq!(first.rows, 1);
        assert!(quiet.unchanged().await.unwrap());
        quiet.close().await;

        // A server that still runs commits during the copy: the snapshot
        // does not see the row, and the end of the copy notices the commit.
        let mut snapshot = Snapshot::open(&database).await.unwrap();
        create_user(&storage, base_time()).await;
        let read = pass_table(&mut snapshot.conn, users, &mut issues, None)
            .await
            .unwrap();
        assert_eq!(read.rows, 1, "the snapshot was taken before the commit");
        assert_eq!(read.digest, first.digest);
        assert!(!snapshot.unchanged().await.unwrap());
        snapshot.close().await;
        storage.close().await;
    }

    #[tokio::test]
    async fn an_older_or_altered_source_schema_is_refused_before_any_row_is_read() {
        let latest = migrate::latest_version(Dialect::Sqlite);
        let (older, dir) = temp_storage_at(latest - 1).await;
        older.close().await;
        let database = dir.path().join("46hz-test.db");
        let mut snapshot = Snapshot::open(&database).await.unwrap();
        let mut report = report_for(&database);
        assert!(
            !source_checks(&mut snapshot.conn, &mut report)
                .await
                .unwrap()
        );
        snapshot.close().await;
        assert_eq!(report.source.schema_version, Some(latest - 1));
        let check = failed(&report, check_code::SOURCE_SCHEMA_VERSION);
        assert!(
            check.detail.contains("hz-server migrate"),
            "{}",
            check.detail
        );
        assert_eq!(report.checks.len(), 1, "nothing else was looked at");

        // A file that was never migrated (an empty database).
        let empty = dir.path().join("empty.db");
        std::fs::write(&empty, b"").unwrap();
        let mut snapshot = Snapshot::open(&empty).await.unwrap();
        let mut report = report_for(&empty);
        assert!(
            !source_checks(&mut snapshot.conn, &mut report)
                .await
                .unwrap()
        );
        snapshot.close().await;
        assert_eq!(report.source.schema_version, Some(0));
        failed(&report, check_code::SOURCE_SCHEMA_VERSION);
        assert_eq!(
            std::fs::read(&empty).unwrap(),
            b"",
            "an empty file stays empty"
        );

        // A file that is no database at all.
        let text = dir.path().join("notes.db");
        std::fs::write(&text, "this is not a database, it is a note ".repeat(40)).unwrap();
        let opened = Snapshot::open(&text).await;
        assert!(matches!(opened, Err(TransferError::Failed(_))));

        // The right version with a column this build does not know.
        let (storage, dir) = temp_storage().await;
        sqlx::raw_sql("ALTER TABLE users ADD COLUMN nickname TEXT; CREATE TABLE coupons (id TEXT)")
            .execute(storage.pool())
            .await
            .unwrap();
        storage.close().await;
        let database = dir.path().join("46hz-test.db");
        let mut snapshot = Snapshot::open(&database).await.unwrap();
        let mut report = report_for(&database);
        assert!(
            !source_checks(&mut snapshot.conn, &mut report)
                .await
                .unwrap()
        );
        snapshot.close().await;
        let check = failed(&report, check_code::TABLE_LIST);
        assert!(
            check.detail.contains("unknown table coupons"),
            "{}",
            check.detail
        );
        assert!(
            check.detail.contains("unknown column users.nickname"),
            "{}",
            check.detail
        );
    }

    #[tokio::test]
    async fn values_postgres_would_refuse_are_counted_and_never_shown() {
        let (storage, dir) = temp_storage().await;
        let author = create_user(&storage, base_time()).await;
        let secret = "SENTINEL-letter-text";
        for (raw, emotion) in [
            (
                format!("{secret}\u{0}with a NUL character inside the text of the letter"),
                None,
            ),
            (
                format!("{secret} whose tag list is not a list, written by another program"),
                Some("{\"a\":1}"),
            ),
            (
                format!("{secret} whose tag list is not JSON at all, written by another program"),
                Some("oops"),
            ),
        ] {
            let draft = storage
                .create_draft(
                    NewDraft {
                        processed_text: raw.clone(),
                        raw_text: raw,
                        ..draft_input(&author.id, RiskLevel::Normal)
                    },
                    base_time(),
                )
                .await
                .unwrap();
            if let Some(emotion) = emotion {
                sqlx::query("UPDATE letters SET emotion_tags = $1 WHERE id = $2")
                    .bind(emotion)
                    .bind(&draft.id)
                    .execute(storage.pool())
                    .await
                    .unwrap();
            }
        }
        storage
            .save_support_resource(
                SupportResourceInput {
                    id: None,
                    title: "자살예방상담전화".into(),
                    description: "24시간".into(),
                    region: "KR".into(),
                    language: "ko_KR".into(),
                    url: None,
                    phone: Some("109".into()),
                    active: true,
                },
                &test_actor(StaffRole::Admin),
                base_time(),
            )
            .await
            .unwrap();
        storage.close().await;
        let database = dir.path().join("46hz-test.db");
        // Only a program that switches the CHECKs off can store such a flag.
        let mut other = second_connection(&database).await;
        sqlx::raw_sql(
            "PRAGMA ignore_check_constraints = ON; UPDATE support_resources SET active = 2",
        )
        .execute(&mut other)
        .await
        .unwrap();
        other.close().await.unwrap();

        let mut snapshot = Snapshot::open(&database).await.unwrap();
        let (reads, issues) = read_all(&mut snapshot).await;
        snapshot.close().await;
        assert_eq!(reads[1].rows, 3, "every letter is still counted");
        assert_eq!(
            issues.nul,
            BTreeMap::from([
                (("letters", "processed_text"), 1),
                (("letters", "raw_text"), 1)
            ])
        );
        assert_eq!(
            issues.tags,
            BTreeMap::from([(("letters", "emotion_tags"), 2)])
        );
        assert_eq!(
            issues.flags,
            BTreeMap::from([(("support_resources", "active"), 1)])
        );
        let mut report = report_for(&database);
        issues.record(&mut report);
        assert_eq!(
            report.failed_codes(),
            [
                check_code::SOURCE_TEXT_NUL,
                check_code::SOURCE_FLAGS,
                check_code::SOURCE_TAGS
            ]
        );
        let nul = failed(&report, check_code::SOURCE_TEXT_NUL);
        assert!(
            nul.detail.contains("letters.raw_text: 1 value"),
            "{}",
            nul.detail
        );
        let tags = failed(&report, check_code::SOURCE_TAGS);
        assert!(
            tags.detail.contains("letters.emotion_tags: 2 values"),
            "{}",
            tags.detail
        );
        let flags = failed(&report, check_code::SOURCE_FLAGS);
        assert!(
            flags.detail.contains("support_resources.active: 1 value"),
            "{}",
            flags.detail
        );
        let printed = serde_json::to_string(&report).unwrap();
        assert!(
            !printed.contains("SENTINEL") && !printed.contains("oops"),
            "{printed}"
        );

        // The file check sees the flag too (a CHECK the row breaks).
        let mut snapshot = Snapshot::open(&database).await.unwrap();
        let mut report = report_for(&database);
        assert!(
            source_checks(&mut snapshot.conn, &mut report)
                .await
                .unwrap()
        );
        snapshot.close().await;
        assert_eq!(report.failed_codes(), [check_code::SOURCE_INTEGRITY]);
    }

    #[tokio::test]
    async fn orphan_rows_are_found_before_postgres_meets_them() {
        let (storage, dir) = temp_storage().await;
        let author = create_user(&storage, base_time()).await;
        create_approved_letter(&storage, &author.id, base_time()).await;
        storage.close().await;
        let database = dir.path().join("46hz-test.db");
        // As the sqlite3 shell does it: foreign keys are off there.
        let mut other = second_connection(&database).await;
        sqlx::raw_sql("PRAGMA foreign_keys = OFF; DELETE FROM users")
            .execute(&mut other)
            .await
            .unwrap();
        other.close().await.unwrap();

        let mut snapshot = Snapshot::open(&database).await.unwrap();
        let mut report = report_for(&database);
        assert!(
            source_checks(&mut snapshot.conn, &mut report)
                .await
                .unwrap()
        );
        snapshot.close().await;
        assert_eq!(report.failed_codes(), [check_code::SOURCE_FOREIGN_KEYS]);
        let check = failed(&report, check_code::SOURCE_FOREIGN_KEYS);
        assert!(check.detail.contains("letters: 1 row"), "{}", check.detail);
        assert!(!check.detail.contains(&author.id), "{}", check.detail);
    }

    /// No PostgreSQL is needed to see that a failed connection names
    /// nothing of the URL.
    #[tokio::test]
    async fn a_target_that_cannot_be_reached_names_nothing_of_the_url() {
        let (storage, dir) = temp_storage().await;
        let source = dir.path().join("46hz-test.db");
        close_and_settle(storage, &source).await;
        let before = std::fs::read(&source).unwrap();
        // Port 9 (discard) answers on no development PC.
        let target = StorageConfig::Postgres {
            url: "postgres://transferuser:very-secret-password@127.0.0.1:9/transferdb".into(),
            max_connections: 2,
            connect_timeout: Duration::from_millis(400),
            idle_timeout: Duration::from_secs(1),
            schema: None,
        };
        for outcome in [plan(&source, &target).await, run(&source, &target).await] {
            let Err(TransferError::Failed(message)) = &outcome else {
                panic!("expected a failed connection, got {outcome:?}");
            };
            assert!(
                message.starts_with("cannot connect to the PostgreSQL database"),
                "{message}"
            );
            for part in [
                "very-secret-password",
                "transferuser",
                "transferdb",
                "127.0.0.1",
                "postgres://",
            ] {
                assert!(!message.contains(part), "{part} is in: {message}");
            }
        }
        assert_eq!(std::fs::read(&source).unwrap(), before);
        // A URL the driver cannot even parse is not repeated either.
        let broken =
            StorageConfig::postgres("postgres://transferuser:very-secret-password@[::1/transferdb");
        let Err(TransferError::Failed(message)) = plan(&source, &broken).await else {
            panic!("expected a refused URL");
        };
        assert!(
            !message.contains("very-secret-password") && !message.contains("transferuser"),
            "{message}"
        );
    }

    #[test]
    fn driver_errors_never_carry_a_value() {
        let decode = sqlx::Error::ColumnDecode {
            index: "3".into(),
            source: "expected BIGINT, got Text(\"SENTINEL letter text\")".into(),
        };
        let failure = source_table_failure("letters", &decode).to_string();
        assert!(
            failure.contains("letters") && !failure.contains("SENTINEL"),
            "{failure}"
        );
        let decode = sqlx::Error::Decode("got Text(\"SENTINEL\")".into());
        assert!(!driver_text(&decode).contains("SENTINEL"));
        let config = sqlx::Error::Configuration("unknown value \"SENTINEL\" for `sslmode`".into());
        assert!(!driver_text(&config).contains("SENTINEL"));
        assert!(!connect_failure(&PostgresConnectError::Driver(config)).contains("SENTINEL"));
        let protocol = sqlx::Error::Protocol("SENTINEL".into());
        assert!(!driver_text(&protocol).contains("SENTINEL"));
        let io = sqlx::Error::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "SENTINEL host",
        ));
        assert_eq!(
            driver_text(&io),
            "the connection failed (connection refused)"
        );
        assert!(!connect_failure(&PostgresConnectError::Driver(io)).contains("SENTINEL"));
        let refused = TransferError::Refused(Box::new({
            let mut report = report_for(Path::new("source.db"));
            report.check(check_code::TARGET_EMPTY, false, "users: 2 rows");
            report.check(check_code::TARGET_ENCODING, true, "server encoding UTF8");
            report.check(
                check_code::SOURCE_TAGS,
                false,
                "letters.emotion_tags: 1 value",
            );
            report
        }));
        assert_eq!(
            refused.to_string(),
            "the transfer was refused (TARGET_EMPTY, SOURCE_TAGS): nothing was committed"
        );
        // A failed COMMIT is the one error that must not say so.
        let unknown = TransferError::CommitUnknown(
            "database error: error communicating with database".to_owned(),
        )
        .to_string();
        assert!(
            unknown.starts_with(
                "the commit of the copy failed (database error: error communicating with database), \
                 so it is not known whether the copy was committed: check the PostgreSQL database \
                 before another attempt"
            ),
            "{unknown}"
        );
        assert!(unknown.contains("drop and recreate it first"), "{unknown}");
        assert!(!unknown.contains("nothing was committed"), "{unknown}");
    }

    /// A real PostgreSQL error through the reducers: the server puts the
    /// conflicting key into `DETAIL` (and a failing row into the `DETAIL`
    /// of a CHECK violation), and only the primary message may be repeated.
    #[tokio::test]
    async fn a_postgres_error_is_reduced_to_its_primary_message() {
        let Some(storage) = crate::testing::postgres_storage().await else {
            eprintln!(
                "skipped a_postgres_error_is_reduced_to_its_primary_message: HZ_TEST_DATABASE_URL is not set"
            );
            return;
        };
        const SENTINEL: &str = "SENTINEL-key-0123456789abcdef";
        let revocations = spec("staff_token_revocations");
        let insert = insert_sql(revocations);
        let mut conn = storage.pool().acquire().await.unwrap();
        let row = || vec![Value::Text(Some(SENTINEL.to_owned())), Value::Int(Some(1))];
        insert_row(&mut conn, revocations, &insert, row())
            .await
            .unwrap();
        // The same key again, as the copy would write it.
        let Err(TransferError::Failed(message)) =
            insert_row(&mut conn, revocations, &insert, row()).await
        else {
            panic!("a second row with the same key was stored");
        };
        assert!(
            message.starts_with(
                "PostgreSQL: table staff_token_revocations could not be written: duplicate key value"
            ),
            "{message}"
        );
        assert!(!message.contains(SENTINEL), "{message}");

        // The driver's own error, to see what the reducers are given: the
        // key is in it, and in none of the texts made from it.
        let error = sqlx::query(&insert)
            .bind(SENTINEL)
            .bind(1i64)
            .execute(&mut *conn)
            .await
            .unwrap_err();
        assert!(
            format!("{error:?}").contains(SENTINEL),
            "the server no longer reports the key, so this test proves nothing: {error:?}"
        );
        for text in [
            driver_text(&error),
            target_table_failure(revocations.name, "could not be written", &error).to_string(),
            target_failure("the row could not be written", &error).to_string(),
        ] {
            assert!(!text.contains(SENTINEL), "{text}");
        }
        assert!(!storage_text(&StorageError::from(error)).contains(SENTINEL));

        // A CHECK violation: `DETAIL` is the start of the failing row.
        let error = sqlx::query(
            "INSERT INTO support_resources (id, title, description, region, language, active, created_at, updated_at) \
             VALUES ($1, $2, $2, $3, $4, TRUE, 1, 1)",
        )
        .bind(SENTINEL)
        .bind(format!("{SENTINEL} title"))
        .bind("XX")
        .bind("ko_KR")
        .execute(&mut *conn)
        .await
        .unwrap_err();
        assert!(
            format!("{error:?}").contains(SENTINEL),
            "the server no longer reports the failing row, so this test proves nothing: {error:?}"
        );
        let text = target_table_failure("support_resources", "could not be written", &error);
        assert!(!text.to_string().contains(SENTINEL), "{text}");
        assert!(!storage_text(&StorageError::from(error)).contains(SENTINEL));
        drop(conn);
        crate::testing::drop_test_schema(storage).await;
    }

    #[test]
    fn a_report_replaces_a_check_made_again() {
        let mut report = report_for(Path::new("source.db"));
        assert!(report.ok(), "no check, no refusal");
        report.check(check_code::TARGET_SCHEMA, true, "no tables yet");
        report.check(check_code::TARGET_EMPTY, false, "users: 1 row");
        report.check(
            check_code::TARGET_SCHEMA,
            true,
            "schema version 17, created by this run",
        );
        assert_eq!(report.checks.len(), 2);
        assert_eq!(
            report.checks[0].detail,
            "schema version 17, created by this run"
        );
        assert!(!report.ok());
        assert_eq!(report.failed_codes(), [check_code::TARGET_EMPTY]);
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "dryRun": true,
                "committed": false,
                "source": { "path": "source.db", "schemaVersion": null, "sizeBytes": 0 },
                "target": {
                    "engine": "postgres",
                    "urlSource": null,
                    "schemaVersion": null,
                    "schemaCreated": false,
                },
                "tables": [],
                "totalRows": 0,
                "register": null,
                "checks": [
                    { "code": "TARGET_SCHEMA", "ok": true, "detail": "schema version 17, created by this run" },
                    { "code": "TARGET_EMPTY", "ok": false, "detail": "users: 1 row" },
                ],
            })
        );
        // Where the URL came from is the caller's to say, in two fixed words.
        for (source, words) in [
            (UrlSource::EnvironmentFile, "environment file"),
            (UrlSource::ProcessEnvironment, "process environment"),
        ] {
            report.target.url_source = Some(source);
            assert_eq!(source.as_str(), words);
            assert_eq!(
                serde_json::to_value(&report).unwrap()["target"]["urlSource"],
                words
            );
        }
        assert_eq!(count(1, "table"), "1 table");
        assert_eq!(rows(0), "0 rows");
        let many: Vec<String> = (1..=7).map(|n| format!("p{n}")).collect();
        assert_eq!(shown(&many), "p1; p2; p3; p4; p5; and 2 more");
    }
}
