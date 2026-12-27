//! The single SQL implementation of [`StorageEngine`] over `sqlx::AnyPool`,
//! shared by the embedded SQLite engine and PostgreSQL.
//!
//! Portability rules (the `Any` driver only moves bool/ints/floats/text/blob):
//! timestamps are BIGINT epoch milliseconds, tag arrays are JSON text, enums
//! are TEXT wire values, booleans are `INTEGER 0/1` on SQLite and
//! `BOOLEAN` on Postgres (decoded by [`RowExt::flag`]). Placeholders are
//! positional `$n` on both engines.
//! `crate::transfer` is the one place that converts rows from the SQLite
//! representation into the PostgreSQL one (`hz-server transfer`).
//!
//! Write transactions go through [`SqlStorage::begin_write`]: the embedded
//! engine serializes every writer with one in-process mutex taken *before*
//! `BEGIN IMMEDIATE` (which also takes SQLite's write lock up front, so
//! writers outside this instance are waited for instead of failing with
//! `SQLITE_BUSY_SNAPSHOT`); Postgres pins `READ COMMITTED` and relies on
//! `FOR NO KEY UPDATE` row locks ([`Dialect::lock`]) on the letter / reply
//! being changed — every lock-then-read in this crate needs a fresh snapshot
//! per statement.

mod access_log;
mod admin;
mod ai_usage;
mod contract;
mod counsel;
mod disclosure;
mod dispatch;
mod feedback;
mod held;
mod lease;
mod letters;
mod mailbox;
mod moderation;
mod origins;
mod raw_seal;
mod records;
mod replies;
mod sessions;
mod settings;
mod staff;
mod staff_push;
mod staff_wrong_codes;
mod support;
mod translations;
mod users;

pub(crate) use disclosure::verify_register_on;
pub(crate) use support::insert_resource;

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hz_core::compliance::{IncidentSource, IncidentTargetType};
use hz_core::lease::ClaimGrant;
use hz_core::{
    ActorRole, ContentTranslation, Letter, LetterComment, LetterRetentionInfo, Match,
    ModerationEvent, ModerationTargetType, OriginTargetType, Reply, ReplyType, StaffActor,
    SupportResource, TranslationTargetType, User, new_id,
};
use sqlx::any::AnyRow;
use sqlx::error::ErrorKind;
use sqlx::{Any, AnyConnection, AnyPool, Row};
use tokio::sync::{Mutex, MutexGuard};

use crate::engine::*;
use crate::error::{StorageError, StorageResult};

pub(crate) type Conn = AnyConnection;

/// SQL flavour of the connected engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    pub const fn kind(self) -> EngineKind {
        match self {
            Dialect::Sqlite => EngineKind::Embedded,
            Dialect::Postgres => EngineKind::Postgres,
        }
    }

    /// Statement that opens a write transaction.
    ///
    /// - SQLite: `BEGIN IMMEDIATE` takes the database write lock at `BEGIN`,
    ///   where `busy_timeout` applies. A deferred `BEGIN` would read first and
    ///   then fail the upgrade with `SQLITE_BUSY(_SNAPSHOT)` whenever another
    ///   connection outside the in-process mutex (a second process, a CLI
    ///   seed/migrate run) committed in between.
    /// - Postgres: pins `READ COMMITTED` whatever the server / role default.
    ///   Lock-then-read (`FOR NO KEY UPDATE` on the letter, then reading its
    ///   matches / replies) must see rows committed by the previous lock
    ///   holder; `REPEATABLE READ` would hide them (double leases) and
    ///   `SERIALIZABLE` would turn refusals into serialization failures.
    pub(crate) const fn begin_write_sql(self) -> &'static str {
        match self {
            Dialect::Sqlite => "BEGIN IMMEDIATE",
            Dialect::Postgres => "BEGIN ISOLATION LEVEL READ COMMITTED",
        }
    }

    /// Row lock for single-table `SELECT`s inside write transactions. SQLite
    /// needs none: its writers are already serialized.
    pub(crate) const fn lock(self) -> &'static str {
        match self {
            Dialect::Sqlite => "",
            Dialect::Postgres => " FOR NO KEY UPDATE",
        }
    }

    /// Row lock restricted to one alias of a joined `SELECT`.
    pub(crate) fn lock_of(self, alias: &str) -> String {
        match self {
            Dialect::Sqlite => String::new(),
            Dialect::Postgres => format!(" FOR NO KEY UPDATE OF {alias}"),
        }
    }

    /// Queue-style claim used by the dispatch / expiry daemons.
    pub(crate) fn skip_locked_of(self, alias: &str) -> String {
        match self {
            Dialect::Sqlite => String::new(),
            Dialect::Postgres => format!(" FOR UPDATE OF {alias} SKIP LOCKED"),
        }
    }

    /// Insertion-order tiebreaker for moderation events sharing a timestamp.
    pub(crate) const fn event_seq(self) -> &'static str {
        match self {
            Dialect::Sqlite => "rowid",
            Dialect::Postgres => "seq",
        }
    }

    /// Byte-order collation so both engines sort text identically.
    pub(crate) const fn collate_c(self) -> &'static str {
        match self {
            Dialect::Sqlite => "",
            Dialect::Postgres => " COLLATE \"C\"",
        }
    }

    /// `EXISTS` predicate: the JSON tag array in `column` contains the value
    /// bound at `$param`, which the caller lowercases in Rust (full Unicode).
    ///
    /// Tags are stored lowercased by [`tags_json`], so the comparison is a
    /// plain equality on both engines. SQL `lower()` cannot be trusted for
    /// that: SQLite's built-in one folds ASCII only, Postgres' depends on the
    /// database ctype. It is kept only as a fallback for ASCII mixed-case
    /// rows written before tags were normalized.
    pub(crate) fn tag_exists(self, column: &str, param: usize) -> String {
        match self {
            Dialect::Sqlite => {
                format!(
                    "EXISTS (SELECT 1 FROM json_each({column}) AS je \
                     WHERE je.value = ${param} OR lower(je.value) = ${param})"
                )
            }
            Dialect::Postgres => format!(
                "EXISTS (SELECT 1 FROM json_array_elements_text(({column})::json) AS je(value) \
                 WHERE je.value = ${param} OR lower(je.value) = ${param})"
            ),
        }
    }
}

/// [`StorageEngine`] implementation for both engines.
#[derive(Clone)]
pub struct SqlStorage {
    pool: AnyPool,
    dialect: Dialect,
    writer: Arc<Mutex<()>>,
}

impl fmt::Debug for SqlStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqlStorage")
            .field("dialect", &self.dialect)
            .finish_non_exhaustive()
    }
}

impl SqlStorage {
    pub(crate) fn new(pool: AnyPool, dialect: Dialect) -> Self {
        Self {
            pool,
            dialect,
            writer: Arc::new(Mutex::new(())),
        }
    }

    /// The underlying pool (diagnostics and tests).
    pub fn pool(&self) -> &AnyPool {
        &self.pool
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Applies pending embedded migrations; fails when an applied migration's
    /// checksum changed. [`crate::connect`] calls this automatically.
    pub async fn run_migrations(&self) -> StorageResult<i64> {
        crate::migrate::run(self).await
    }

    /// What [`Self::run_migrations`] would do, read without changing
    /// anything (`hz-server migrate --dry-run`).
    pub async fn migration_plan(&self) -> StorageResult<crate::migrate::MigrationPlan> {
        crate::migrate::plan(self).await
    }

    /// Closes every pooled connection.
    pub async fn close(&self) {
        self.pool.close().await;
    }

    /// Starts a write transaction (embedded: after taking the writer lock)
    /// with [`Dialect::begin_write_sql`].
    pub(crate) async fn begin_write(&self, op: &'static str) -> StorageResult<WriteTx<'_>> {
        let guard = match self.dialect {
            Dialect::Sqlite => Some(self.writer.lock().await),
            Dialect::Postgres => None,
        };
        let tx = self.pool.begin_with(self.dialect.begin_write_sql()).await?;
        Ok(WriteTx {
            tx: Some(tx),
            _guard: guard,
            op,
            started: Instant::now(),
        })
    }
}

/// An open write transaction. Field order matters: the transaction is dropped
/// (rolled back) before the writer lock is released.
pub(crate) struct WriteTx<'a> {
    tx: Option<sqlx::Transaction<'static, Any>>,
    _guard: Option<MutexGuard<'a, ()>>,
    op: &'static str,
    started: Instant,
}

impl WriteTx<'_> {
    pub(crate) fn conn(&mut self) -> &mut Conn {
        self.tx
            .as_mut()
            .expect("write transaction already finished")
    }

    /// Commits on `Ok`, rolls back on `Err` — always before the lock is released.
    pub(crate) async fn finish<T>(mut self, result: StorageResult<T>) -> StorageResult<T> {
        let tx = self.tx.take().expect("write transaction already finished");
        let elapsed_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match result {
            Ok(value) => {
                tx.commit().await?;
                tracing::debug!(op = self.op, elapsed_ms, "storage write committed");
                Ok(value)
            }
            Err(err) => {
                if tx.rollback().await.is_err() {
                    tracing::debug!(op = self.op, "storage rollback failed");
                }
                tracing::debug!(op = self.op, elapsed_ms, "storage write rolled back");
                Err(err)
            }
        }
    }
}

// ───────────────────────────── errors ─────────────────────────────

impl From<sqlx::Error> for StorageError {
    fn from(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::Database(db) => {
                let message = db.message().to_owned();
                let hint = db
                    .constraint()
                    .map(str::to_owned)
                    .unwrap_or_else(|| message.clone());
                match db.kind() {
                    ErrorKind::UniqueViolation => StorageError::Conflict(hint),
                    ErrorKind::ForeignKeyViolation => StorageError::NotFound,
                    ErrorKind::CheckViolation => StorageError::Validation {
                        field: hint,
                        code: "check_violation".into(),
                    },
                    _ if message.starts_with("UNIQUE constraint failed") => {
                        StorageError::Conflict(hint)
                    }
                    _ if message.starts_with("FOREIGN KEY constraint failed") => {
                        StorageError::NotFound
                    }
                    _ => StorageError::Database(message),
                }
            }
            sqlx::Error::RowNotFound => StorageError::NotFound,
            sqlx::Error::ColumnDecode { index, .. } => {
                StorageError::Corrupt(format!("cannot decode column {index}"))
            }
            other => StorageError::Database(other.to_string()),
        }
    }
}

// ───────────────────────────── codecs ─────────────────────────────

pub(crate) fn ms(t: DateTime<Utc>) -> i64 {
    t.timestamp_millis()
}

pub(crate) fn from_ms(value: i64) -> StorageResult<DateTime<Utc>> {
    DateTime::from_timestamp_millis(value)
        .ok_or_else(|| StorageError::Corrupt("timestamp out of range".into()))
}

/// Millisecond precision — the resolution every timestamp is stored with.
pub(crate) fn trunc(t: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(t.timestamp_millis()).unwrap_or(t)
}

/// Tags as stored: trimmed, blanks dropped and lowercased with full Unicode
/// case folding (in Rust, so both engines filter them identically).
pub(crate) fn tags_json(tags: &[String]) -> String {
    let cleaned: Vec<String> = hz_core::text::clean_tags(tags.iter().cloned())
        .into_iter()
        .map(|tag| tag.to_lowercase())
        .collect();
    serde_json::to_string(&cleaned).unwrap_or_else(|_| "[]".to_owned())
}

/// Lenient tag decoding: NULL / malformed → `[]`, non-string elements dropped.
pub(crate) fn parse_tags(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw else { return Vec::new() };
    match serde_json::from_str::<Vec<serde_json::Value>>(raw) {
        Ok(values) => values
            .into_iter()
            .filter_map(|v| match v {
                serde_json::Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Trims an optional free-text reason; blank becomes `None`.
pub(crate) fn clean_reason(reason: Option<String>) -> Option<String> {
    reason
        .map(|r| r.trim().to_owned())
        .filter(|r| !r.is_empty())
}

pub(crate) fn limit_or(limit: u32, default: u32, max: u32) -> i64 {
    i64::from(if limit == 0 { default } else { limit.min(max) })
}

fn decode_err(col: &str) -> impl FnOnce(sqlx::Error) -> StorageError + '_ {
    move |e| match e {
        sqlx::Error::ColumnNotFound(_) => StorageError::Corrupt(format!("missing column {col}")),
        _ => StorageError::Corrupt(format!("cannot decode column {col}")),
    }
}

/// Typed, dialect-neutral accessors for `AnyRow`.
pub(crate) trait RowExt {
    fn text(&self, col: &str) -> StorageResult<String>;
    fn opt_text(&self, col: &str) -> StorageResult<Option<String>>;
    fn int(&self, col: &str) -> StorageResult<i64>;
    fn opt_int(&self, col: &str) -> StorageResult<Option<i64>>;
    fn int32(&self, col: &str) -> StorageResult<i32>;
    fn flag(&self, col: &str) -> StorageResult<bool>;
    fn ts(&self, col: &str) -> StorageResult<DateTime<Utc>>;
    fn opt_ts(&self, col: &str) -> StorageResult<Option<DateTime<Utc>>>;
    fn wire<E: FromStr>(&self, col: &str) -> StorageResult<E>;
    /// [`wire`](Self::wire) of a nullable column.
    fn opt_wire<E: FromStr>(&self, col: &str) -> StorageResult<Option<E>>;
    fn tags(&self, col: &str) -> StorageResult<Vec<String>>;
}

impl RowExt for AnyRow {
    fn text(&self, col: &str) -> StorageResult<String> {
        self.try_get::<String, _>(col).map_err(decode_err(col))
    }

    fn opt_text(&self, col: &str) -> StorageResult<Option<String>> {
        self.try_get::<Option<String>, _>(col)
            .map_err(decode_err(col))
    }

    fn int(&self, col: &str) -> StorageResult<i64> {
        self.try_get::<i64, _>(col).map_err(decode_err(col))
    }

    fn opt_int(&self, col: &str) -> StorageResult<Option<i64>> {
        self.try_get::<Option<i64>, _>(col).map_err(decode_err(col))
    }

    fn int32(&self, col: &str) -> StorageResult<i32> {
        i32::try_from(self.int(col)?)
            .map_err(|_| StorageError::Corrupt(format!("column {col} out of range")))
    }

    /// `BOOLEAN` on Postgres, `INTEGER 0/1` on SQLite.
    fn flag(&self, col: &str) -> StorageResult<bool> {
        match self.try_get::<bool, _>(col) {
            Ok(value) => Ok(value),
            Err(_) => Ok(self.try_get::<i64, _>(col).map_err(decode_err(col))? != 0),
        }
    }

    fn ts(&self, col: &str) -> StorageResult<DateTime<Utc>> {
        from_ms(self.int(col)?)
    }

    fn opt_ts(&self, col: &str) -> StorageResult<Option<DateTime<Utc>>> {
        self.try_get::<Option<i64>, _>(col)
            .map_err(decode_err(col))?
            .map(from_ms)
            .transpose()
    }

    fn wire<E: FromStr>(&self, col: &str) -> StorageResult<E> {
        self.text(col)?
            .parse::<E>()
            .map_err(|_| StorageError::Corrupt(format!("unexpected value in column {col}")))
    }

    fn opt_wire<E: FromStr>(&self, col: &str) -> StorageResult<Option<E>> {
        self.opt_text(col)?
            .map(|value| {
                value
                    .parse::<E>()
                    .map_err(|_| StorageError::Corrupt(format!("unexpected value in column {col}")))
            })
            .transpose()
    }

    fn tags(&self, col: &str) -> StorageResult<Vec<String>> {
        Ok(parse_tags(self.opt_text(col)?.as_deref()))
    }
}

// ─────────────────────────── row decoders ───────────────────────────

pub(crate) const USER_COLS: &str = "u.id, u.anonymous_handle, u.migration_code_hash, u.session_token_hash, u.language, \
     u.theme_preference, u.age_range, u.preferred_reply_type, u.trust_score, u.suspended_at, u.created_at, \
     u.sensitive_consent_at, u.consent_version";

pub(crate) const LETTER_COLS: &str = "l.id, l.author_id, l.raw_text, l.processed_text, l.emotion_tags, l.situation_tags, \
     l.desired_reply_type, l.risk_level, l.language, l.status, l.max_replies, l.pool, l.mask_state, l.available_at, \
     l.dispatched_at, l.created_at, l.updated_at";

pub(crate) const REPLY_COLS: &str = "r.id, r.letter_id, r.responder_id, r.raw_text, r.coached_text, r.status, \
     r.risk_level, r.mask_state, r.delivered_at, r.dispatched_at, r.created_at, r.updated_at";

pub(crate) const MATCH_COLS: &str =
    "m.id, m.letter_id, m.responder_id, m.status, m.match_reason, m.created_at";

/// Moderation events with the acting account's display name: select from
/// `moderation_events e LEFT JOIN staff_accounts sa ON sa.id = e.actor_id`.
pub(crate) const EVENT_COLS: &str = "e.id, e.target_type, e.target_id, e.actor_role, e.actor_id, \
     sa.display_name AS actor_name, e.action, e.reason, e.previous_status, e.new_status, e.created_at";

pub(crate) const RESOURCE_COLS: &str = "s.id, s.title, s.description, s.region, s.language, s.url, s.phone, s.active, \
     s.created_at, s.updated_at";

pub(crate) const COMMENT_COLS: &str = "c.id, c.letter_id, c.author_id, c.selected_text, c.content, c.mask_state, c.created_at, c.updated_at";

pub(crate) fn user_from_row(row: &AnyRow) -> StorageResult<User> {
    Ok(User {
        id: row.text("id")?,
        anonymous_handle: row.text("anonymous_handle")?,
        migration_code_hash: row.opt_text("migration_code_hash")?,
        session_token_hash: row.opt_text("session_token_hash")?,
        language: row.text("language")?,
        theme_preference: row.text("theme_preference")?,
        age_range: row.wire("age_range")?,
        preferred_reply_type: row.wire("preferred_reply_type")?,
        trust_score: row.int32("trust_score")?,
        suspended_at: row.opt_ts("suspended_at")?,
        created_at: row.ts("created_at")?,
        sensitive_consent_at: row.opt_ts("sensitive_consent_at")?,
        consent_version: row.opt_text("consent_version")?,
    })
}

pub(crate) fn letter_from_row(row: &AnyRow) -> StorageResult<Letter> {
    Ok(Letter {
        id: row.text("id")?,
        author_id: row.text("author_id")?,
        raw_text: row.text("raw_text")?,
        processed_text: row.text("processed_text")?,
        emotion_tags: row.tags("emotion_tags")?,
        situation_tags: row.tags("situation_tags")?,
        desired_reply_type: row.wire("desired_reply_type")?,
        risk_level: row.wire("risk_level")?,
        language: row.text("language")?,
        status: row.wire("status")?,
        max_replies: row.int32("max_replies")?,
        pool: row.wire("pool")?,
        mask_state: row.wire("mask_state")?,
        available_at: row.ts("available_at")?,
        dispatched_at: row.opt_ts("dispatched_at")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
    })
}

pub(crate) fn reply_from_row(row: &AnyRow) -> StorageResult<Reply> {
    Ok(Reply {
        id: row.text("id")?,
        letter_id: row.text("letter_id")?,
        responder_id: row.text("responder_id")?,
        raw_text: row.text("raw_text")?,
        coached_text: row.text("coached_text")?,
        status: row.wire("status")?,
        risk_level: row.opt_wire("risk_level")?,
        mask_state: row.wire("mask_state")?,
        delivered_at: row.opt_ts("delivered_at")?,
        dispatched_at: row.opt_ts("dispatched_at")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
    })
}

pub(crate) fn match_from_row(row: &AnyRow) -> StorageResult<Match> {
    Ok(Match {
        id: row.text("id")?,
        letter_id: row.text("letter_id")?,
        responder_id: row.text("responder_id")?,
        status: row.wire("status")?,
        match_reason: row.text("match_reason")?,
        created_at: row.ts("created_at")?,
    })
}

pub(crate) fn event_from_row(row: &AnyRow) -> StorageResult<ModerationEvent> {
    Ok(ModerationEvent {
        id: row.text("id")?,
        target_type: row.wire("target_type")?,
        target_id: row.text("target_id")?,
        actor_role: row.wire("actor_role")?,
        actor_id: row.opt_text("actor_id")?,
        actor_name: row.opt_text("actor_name")?,
        action: row.text("action")?,
        reason: row.opt_text("reason")?,
        previous_status: row.opt_text("previous_status")?,
        new_status: row.opt_text("new_status")?,
        created_at: row.ts("created_at")?,
    })
}

pub(crate) fn resource_from_row(row: &AnyRow) -> StorageResult<SupportResource> {
    Ok(SupportResource {
        id: row.text("id")?,
        title: row.text("title")?,
        description: row.text("description")?,
        region: row.text("region")?,
        language: row.text("language")?,
        url: row.opt_text("url")?,
        phone: row.opt_text("phone")?,
        active: row.flag("active")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
    })
}

pub(crate) fn comment_from_row(row: &AnyRow) -> StorageResult<LetterComment> {
    Ok(LetterComment {
        id: row.text("id")?,
        letter_id: row.text("letter_id")?,
        author_id: row.text("author_id")?,
        selected_text: row.text("selected_text")?,
        content: row.text("content")?,
        mask_state: row.wire("mask_state")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
    })
}

// ───────────────────────────── shared queries ─────────────────────────────

pub(crate) async fn fetch_letter(
    conn: &mut Conn,
    d: Dialect,
    id: &str,
    lock: bool,
) -> StorageResult<Option<Letter>> {
    let sql = format!(
        "SELECT {LETTER_COLS} FROM letters l WHERE l.id = $1{}",
        if lock { d.lock() } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(letter_from_row).transpose()
}

pub(crate) async fn fetch_reply(
    conn: &mut Conn,
    d: Dialect,
    id: &str,
    lock: bool,
) -> StorageResult<Option<Reply>> {
    let sql = format!(
        "SELECT {REPLY_COLS} FROM replies r WHERE r.id = $1{}",
        if lock { d.lock() } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(reply_from_row).transpose()
}

pub(crate) async fn fetch_user(
    conn: &mut Conn,
    d: Dialect,
    id: &str,
    lock: bool,
) -> StorageResult<Option<User>> {
    let sql = format!(
        "SELECT {USER_COLS} FROM users u WHERE u.id = $1{}",
        if lock { d.lock() } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(user_from_row).transpose()
}

/// Who an audit row names. A staff action always carries its account (there
/// is no way to write a staff role without one, except demo data).
#[derive(Debug, Clone, Copy)]
pub(crate) enum AuditActor<'a> {
    /// `SYSTEM`, no account.
    System,
    /// A staff account: its role and `actor_id`.
    Staff(&'a StaffActor),
    /// Demo data only (`seed-demo`): a role without an account.
    Demo(ActorRole),
}

impl AuditActor<'_> {
    fn role(&self) -> ActorRole {
        match self {
            AuditActor::System => ActorRole::System,
            AuditActor::Staff(actor) => actor.actor_role(),
            AuditActor::Demo(role) => *role,
        }
    }

    fn account_id(&self) -> Option<&str> {
        match self {
            AuditActor::Staff(actor) => Some(actor.account_id.as_str()),
            AuditActor::System | AuditActor::Demo(_) => None,
        }
    }
}

/// One `moderation_events` row, always written inside the caller's transaction.
pub(crate) struct Audit<'a> {
    pub target_type: ModerationTargetType,
    pub target_id: &'a str,
    pub actor: AuditActor<'a>,
    pub action: &'a str,
    pub reason: Option<&'a str>,
    pub previous_status: Option<&'a str>,
    pub new_status: Option<&'a str>,
}

pub(crate) async fn insert_event(
    conn: &mut Conn,
    audit: Audit<'_>,
    now: DateTime<Utc>,
) -> StorageResult<String> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO moderation_events (id, target_type, target_id, actor_role, actor_id, action, reason, \
         previous_status, new_status, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id.as_str())
    .bind(audit.target_type.as_str())
    .bind(audit.target_id)
    .bind(audit.actor.role().as_str())
    .bind(audit.actor.account_id())
    .bind(audit.action)
    .bind(audit.reason)
    .bind(audit.previous_status)
    .bind(audit.new_status)
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

/// Dynamically bound argument (admin list filters).
#[derive(Debug, Clone)]
pub(crate) enum Arg {
    Text(String),
    Int(i64),
}

/// Collects filter fragments and their positional arguments.
#[derive(Debug, Default)]
pub(crate) struct Filters {
    pub clauses: Vec<String>,
    pub args: Vec<Arg>,
}

impl Filters {
    /// Pushes an argument and returns its `$n` index.
    pub fn arg(&mut self, arg: Arg) -> usize {
        self.args.push(arg);
        self.args.len()
    }

    pub fn clause(&mut self, clause: String) {
        self.clauses.push(clause);
    }

    pub fn where_sql(&self) -> String {
        if self.clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", self.clauses.join(" AND "))
        }
    }
}

pub(crate) fn bind_args<'q>(
    mut query: sqlx::query::Query<'q, Any, sqlx::any::AnyArguments<'q>>,
    args: &'q [Arg],
) -> sqlx::query::Query<'q, Any, sqlx::any::AnyArguments<'q>> {
    for arg in args {
        query = match arg {
            Arg::Text(value) => query.bind(value.as_str()),
            Arg::Int(value) => query.bind(*value),
        };
    }
    query
}

// ───────────────────────────── the engine ─────────────────────────────

#[async_trait]
impl StorageEngine for SqlStorage {
    fn kind(&self) -> EngineKind {
        self.dialect.kind()
    }

    async fn ping(&self) -> StorageResult<()> {
        sqlx::query("SELECT 1 AS ok").fetch_one(&self.pool).await?;
        Ok(())
    }

    async fn schema_version(&self) -> StorageResult<i64> {
        self.schema_version_impl().await
    }

    async fn verify_data_contract(&self) -> StorageResult<DataContractReport> {
        self.verify_data_contract_impl().await
    }

    async fn load_settings_json(&self) -> StorageResult<Option<serde_json::Value>> {
        self.load_settings_json_impl().await
    }

    async fn save_settings_json(
        &self,
        json: &serde_json::Value,
        audit: SettingsAudit,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.save_settings_json_impl(json, audit, trunc(now)).await
    }

    async fn create_user(&self, new: NewUser, now: DateTime<Utc>) -> StorageResult<User> {
        let mut handles = hz_core::crypto::generate_anonymous_handle;
        self.insert_user(new, SessionClient::Other, trunc(now), &mut handles)
            .await
    }

    async fn get_user(&self, user_id: &str) -> StorageResult<Option<User>> {
        self.get_user_impl(user_id).await
    }

    async fn find_user_by_session_hash(&self, token_hash: &str) -> StorageResult<Option<User>> {
        Ok(self
            .resolve_session_impl(token_hash, trunc(Utc::now()))
            .await?
            .map(|(user, _)| user))
    }

    async fn create_user_with_session(
        &self,
        new: NewUser,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        let mut handles = hz_core::crypto::generate_anonymous_handle;
        self.insert_user(new, client, trunc(now), &mut handles)
            .await
    }

    async fn create_session(
        &self,
        user_id: &str,
        token_hash: &str,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<UserSession> {
        self.create_session_impl(user_id, token_hash, client, trunc(now))
            .await
    }

    async fn resolve_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<(User, UserSession)>> {
        self.resolve_session_impl(token_hash, trunc(now)).await
    }

    async fn resolve_active_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        max_idle: chrono::Duration,
    ) -> StorageResult<Option<(User, UserSession)>> {
        self.resolve_active_session_impl(token_hash, trunc(now), max_idle)
            .await
    }

    async fn purge_idle_sessions(&self, idle_before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_idle_sessions_impl(trunc(idle_before)).await
    }

    async fn revoke_session(&self, token_hash: &str) -> StorageResult<bool> {
        self.revoke_session_impl(token_hash).await
    }

    async fn revoke_all_sessions(&self, user_id: &str) -> StorageResult<u64> {
        self.revoke_all_sessions_impl(user_id).await
    }

    async fn list_sessions(&self, user_id: &str) -> StorageResult<Vec<UserSession>> {
        self.list_sessions_impl(user_id).await
    }

    async fn user_activity_counts(&self, user_id: &str) -> StorageResult<UserActivityCounts> {
        self.user_activity_counts_impl(user_id).await
    }

    async fn staff_push_key(&self) -> StorageResult<Option<String>> {
        self.staff_push_key_impl().await
    }

    async fn put_staff_push_key(
        &self,
        sealed: &str,
        replaces: Option<&str>,
        now: DateTime<Utc>,
    ) -> StorageResult<String> {
        self.put_staff_push_key_impl(sealed, replaces, trunc(now))
            .await
    }

    async fn put_staff_push_subscription(
        &self,
        new: NewStaffPushSubscription,
        keep: u32,
        now: DateTime<Utc>,
    ) -> StorageResult<i64> {
        self.put_staff_push_subscription_impl(&new, keep, trunc(now))
            .await
    }

    async fn count_staff_push_subscriptions(&self, account_id: &str) -> StorageResult<i64> {
        self.count_staff_push_subscriptions_impl(account_id).await
    }

    async fn list_staff_push_recipients(&self) -> StorageResult<Vec<StaffPushRecipient>> {
        self.list_staff_push_recipients_impl().await
    }

    async fn delete_staff_push_subscription(&self, id: &str) -> StorageResult<()> {
        self.delete_staff_push_subscription_impl(id).await
    }

    async fn delete_staff_push_subscriptions_of(&self, account_id: &str) -> StorageResult<()> {
        self.delete_staff_push_subscriptions_of_impl(account_id)
            .await
    }

    async fn mark_staff_push_sent(&self, id: &str, now: DateTime<Utc>) -> StorageResult<()> {
        self.mark_staff_push_sent_impl(id, trunc(now)).await
    }

    async fn staff_code_ban(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
    ) -> StorageResult<Option<StaffCodeBan>> {
        self.staff_code_ban_impl(who, limits).await
    }

    async fn begin_staff_code_try(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<Result<StaffCodeTryBegun, StaffCodeBan>> {
        self.begin_staff_code_try_impl(who, limits, trunc(now))
            .await
    }

    async fn take_back_staff_code_try(&self, id: &str) -> StorageResult<()> {
        self.take_back_staff_code_try_impl(id).await
    }

    async fn staff_signed_in_on(
        &self,
        device_id: &str,
        next_device_id: &str,
        account_id: &str,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.staff_signed_in_on_impl(device_id, next_device_id, account_id, limits, trunc(now))
            .await
    }

    async fn is_staff_browser_known(
        &self,
        device_id: &str,
        since: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.is_staff_browser_known_impl(device_id, since).await
    }

    async fn list_staff_code_bans(&self, limits: StaffCodeLimits) -> StorageResult<StaffCodeBans> {
        self.list_staff_code_bans_impl(limits).await
    }

    async fn lift_staff_code_ban(
        &self,
        ban: Option<(StaffCodeBanKind, &str)>,
    ) -> StorageResult<u64> {
        self.lift_staff_code_ban_impl(ban).await
    }

    async fn purge_staff_wrong_codes(&self, before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_staff_wrong_codes_impl(trunc(before)).await
    }

    async fn add_ai_usage(
        &self,
        used: AiUsageMonth,
        now: DateTime<Utc>,
    ) -> StorageResult<AiUsageMonth> {
        self.add_ai_usage_impl(&used, trunc(now)).await
    }

    async fn list_ai_usage(&self, months: u32) -> StorageResult<Vec<AiUsageMonth>> {
        self.list_ai_usage_impl(months).await
    }

    async fn revoke_staff_token(
        &self,
        token_digest: &str,
        expires_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.revoke_staff_token_impl(token_digest, trunc(expires_at))
            .await
    }

    async fn list_staff_token_revocations(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffTokenRevocation>> {
        self.list_staff_token_revocations_impl(trunc(now)).await
    }

    async fn purge_staff_token_revocations(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_staff_token_revocations_impl(trunc(now)).await
    }

    async fn start_staff_session(
        &self,
        token_digest: &str,
        account_id: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.start_staff_session_impl(token_digest, account_id, trunc(expires_at), trunc(now))
            .await
    }

    async fn get_staff_session(
        &self,
        token_digest: &str,
    ) -> StorageResult<Option<StaffSessionState>> {
        self.get_staff_session_impl(token_digest).await
    }

    async fn touch_staff_session(
        &self,
        token_digest: &str,
        idle_since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.touch_staff_session_impl(token_digest, trunc(idle_since), trunc(now))
            .await
    }

    async fn lock_staff_session(
        &self,
        token_digest: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.lock_staff_session_impl(token_digest, trunc(now)).await
    }

    async fn unlock_staff_session(
        &self,
        token_digest: &str,
        account_id: &str,
        credential_version: i64,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.unlock_staff_session_impl(
            token_digest,
            account_id,
            credential_version,
            step,
            trunc(now),
        )
        .await
    }

    async fn find_user_by_migration_hash(&self, code_hash: &str) -> StorageResult<Option<User>> {
        self.find_user_by("migration_code_hash", code_hash).await
    }

    async fn set_session_token_hash(
        &self,
        user_id: &str,
        token_hash: Option<&str>,
    ) -> StorageResult<()> {
        self.set_session_token_hash_impl(user_id, token_hash).await
    }

    async fn rotate_migration_code(
        &self,
        user_id: &str,
        new_code_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.rotate_migration_code_impl(user_id, new_code_hash, trunc(now))
            .await
    }

    async fn update_preferences(
        &self,
        user_id: &str,
        patch: PreferencesPatch,
    ) -> StorageResult<User> {
        self.update_preferences_impl(user_id, patch).await
    }

    async fn renew_consent(
        &self,
        user_id: &str,
        version: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.renew_consent_impl(user_id, version, trunc(now)).await
    }

    async fn suspend_user(
        &self,
        user_id: &str,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.set_suspension(user_id, true, reason, actor, trunc(now))
            .await
    }

    async fn unsuspend_user(
        &self,
        user_id: &str,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.set_suspension(user_id, false, reason, actor, trunc(now))
            .await
    }

    async fn list_users(&self, limit: u32) -> StorageResult<Vec<AdminUserRow>> {
        self.list_users_impl(None, limit).await
    }

    async fn find_users_by_handle(
        &self,
        handle: &str,
        limit: u32,
    ) -> StorageResult<Vec<AdminUserRow>> {
        self.list_users_impl(Some(handle), limit).await
    }

    async fn mailbox_contents(
        &self,
        user_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<MailboxContents> {
        self.mailbox_contents_impl(user_id, troubling_retention_months)
            .await
    }

    async fn delete_mailbox(
        &self,
        user_id: &str,
        by: MailboxDeletion<'_>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
    ) -> StorageResult<DeletedMailbox> {
        self.delete_mailbox_impl(user_id, by, trunc(now), seal_copy)
            .await
    }

    async fn purge_origin_records(&self, collected_before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_origin_records_impl(trunc(collected_before))
            .await
    }

    async fn newest_activity_at(&self) -> StorageResult<Option<DateTime<Utc>>> {
        self.newest_activity_at_impl().await
    }

    async fn load_kept_time(&self) -> StorageResult<Option<DateTime<Utc>>> {
        self.load_kept_time_impl().await
    }

    async fn save_kept_time(&self, kept_at: DateTime<Utc>) -> StorageResult<()> {
        self.save_kept_time_impl(trunc(kept_at)).await
    }

    async fn list_origin_records(
        &self,
        target_type: OriginTargetType,
        target_id: &str,
    ) -> StorageResult<Vec<OriginRecord>> {
        self.list_origin_records_impl(target_type, target_id).await
    }

    async fn origin_stats(&self, now: DateTime<Utc>) -> StorageResult<OriginStats> {
        self.origin_stats_impl(trunc(now)).await
    }

    async fn create_draft(&self, draft: NewDraft, now: DateTime<Utc>) -> StorageResult<Letter> {
        self.create_draft_impl(draft, trunc(now)).await
    }

    async fn get_letter(&self, letter_id: &str) -> StorageResult<Option<Letter>> {
        let mut conn = self.pool.acquire().await?;
        fetch_letter(&mut conn, self.dialect, letter_id, false).await
    }

    async fn get_draft(&self, author_id: &str, letter_id: &str) -> StorageResult<Option<Letter>> {
        self.get_draft_impl(author_id, letter_id).await
    }

    async fn confirm_draft(
        &self,
        input: ConfirmDraft,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        self.confirm_draft_impl(input, trunc(now)).await
    }

    async fn purge_unsent_drafts(&self, created_before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_unsent_drafts_impl(trunc(created_before)).await
    }

    async fn cancel_draft(&self, author_id: &str, letter_id: &str) -> StorageResult<bool> {
        self.cancel_draft_impl(author_id, letter_id).await
    }

    async fn delete_letter(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.delete_letter_impl(author_id, letter_id, trunc(now))
            .await
    }

    async fn expand_resonance(
        &self,
        author_id: &str,
        letter_id: &str,
        expanded_max_replies: i32,
        now: DateTime<Utc>,
    ) -> StorageResult<ExpandOutcome> {
        self.expand_resonance_impl(author_id, letter_id, expanded_max_replies, trunc(now))
            .await
    }

    async fn update_desired_reply_type(
        &self,
        author_id: &str,
        letter_id: &str,
        reply_type: ReplyType,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        self.update_desired_reply_type_impl(author_id, letter_id, reply_type, trunc(now))
            .await
    }

    async fn list_author_letters(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<LetterPreview>> {
        self.list_author_letters_impl(author_id, trunc(now)).await
    }

    async fn list_sent_replies(
        &self,
        responder_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<SentReply>> {
        self.list_sent_replies_impl(responder_id, limit).await
    }

    async fn list_received_replies(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReceivedReply>> {
        self.list_received_replies_impl(author_id, trunc(now), limit)
            .await
    }

    async fn letter_detail(
        &self,
        letter_id: &str,
        viewer_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<LetterDetail>> {
        self.letter_detail_impl(letter_id, viewer_id, trunc(now))
            .await
    }

    async fn find_available_reply_letters(
        &self,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        limit: u32,
    ) -> StorageResult<Vec<PoolLetter>> {
        self.find_available_reply_letters_impl(responder_id, trunc(now), lease_minutes, limit)
            .await
    }

    async fn claim_letter_for_reply(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ClaimGrant> {
        self.claim_letter_impl(
            letter_id,
            responder_id,
            trunc(now),
            lease_minutes,
            false,
            None,
        )
        .await
        .map(|outcome| outcome.grant)
    }

    async fn claim_letter_retiring_elapsed(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ClaimOutcome> {
        self.claim_letter_impl(
            letter_id,
            responder_id,
            trunc(now),
            lease_minutes,
            true,
            None,
        )
        .await
    }

    async fn claim_letter_capped(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        max_active: u32,
    ) -> StorageResult<ClaimOutcome> {
        self.claim_letter_impl(
            letter_id,
            responder_id,
            trunc(now),
            lease_minutes,
            true,
            Some(max_active),
        )
        .await
    }

    async fn release_letter_claim(
        &self,
        letter_id: &str,
        responder_id: &str,
    ) -> StorageResult<bool> {
        self.release_letter_claim_impl(letter_id, responder_id, None)
            .await
    }

    async fn release_active_letter_claim(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<bool> {
        self.release_letter_claim_impl(letter_id, responder_id, Some((trunc(now), lease_minutes)))
            .await
    }

    async fn reply_context(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ReplyContext> {
        self.reply_context_impl(letter_id, responder_id, trunc(now), lease_minutes)
            .await
    }

    async fn submit_reply(
        &self,
        input: SubmitReply,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Reply> {
        self.submit_reply_impl(input, trunc(now), lease_minutes)
            .await
    }

    async fn get_reply(&self, reply_id: &str) -> StorageResult<Option<Reply>> {
        let mut conn = self.pool.acquire().await?;
        fetch_reply(&mut conn, self.dialect, reply_id, false).await
    }

    async fn get_match(&self, letter_id: &str, responder_id: &str) -> StorageResult<Option<Match>> {
        self.get_match_impl(letter_id, responder_id).await
    }

    async fn expire_stale_claims(
        &self,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Vec<ExpiredClaim>> {
        self.expire_stale_claims_impl(trunc(now), lease_minutes)
            .await
    }

    async fn counselor_user_id(&self, account_id: &str) -> StorageResult<Option<String>> {
        self.counselor_user_id_impl(account_id).await
    }

    async fn list_counsel_letters(
        &self,
        query: CounselQuery,
    ) -> StorageResult<Vec<CounselLetterRow>> {
        self.list_counsel_letters_impl(query).await
    }

    async fn counsel_letter_detail(
        &self,
        letter_id: &str,
        account_id: &str,
    ) -> StorageResult<Option<CounselLetterDetail>> {
        self.counsel_letter_detail_impl(letter_id, account_id).await
    }

    async fn submit_counselor_reply(
        &self,
        input: SubmitCounselorReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<SubmittedCounselorReply> {
        self.submit_counselor_reply_impl(input, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn submit_feedback(
        &self,
        input: SubmitFeedback,
        now: DateTime<Utc>,
    ) -> StorageResult<FeedbackOutcome> {
        self.submit_feedback_impl(input, trunc(now)).await
    }

    async fn submit_satisfaction(
        &self,
        reply_id: &str,
        from_user_id: &str,
        score: u8,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.submit_satisfaction_impl(reply_id, from_user_id, score, trunc(now))
            .await
    }

    async fn add_comment(
        &self,
        input: NewComment,
        now: DateTime<Utc>,
    ) -> StorageResult<LetterComment> {
        self.add_comment_impl(input, trunc(now)).await
    }

    async fn delete_comment(&self, comment_id: &str, user_id: &str) -> StorageResult<()> {
        // No seal callback: a comment an active preservation request covers
        // is deleted without a copy (`delete_comment_with_seal` keeps one).
        self.delete_comment_impl(comment_id, user_id, trunc(Utc::now()), None)
            .await
    }

    async fn moderate_letter(
        &self,
        input: ModerateLetter,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        self.moderate_letter_impl(input, false, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn moderate_letter_with_spam(
        &self,
        input: ModerateLetter,
        spam: bool,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        self.moderate_letter_impl(input, spam, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn restore_blocked_letter(
        &self,
        input: RestoreBlockedLetter,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        self.restore_blocked_letter_impl(input, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn override_letter_risk(
        &self,
        input: OverrideLetterRisk,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        self.override_letter_risk_impl(input, trunc(now), None)
            .await
    }

    async fn override_letter_risk_with_delay(
        &self,
        input: OverrideLetterRisk,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        self.override_letter_risk_impl(input, trunc(now), Some(delivery_delay_seconds))
            .await
    }

    async fn moderate_reply(
        &self,
        input: ModerateReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        self.moderate_reply_impl(input, false, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn moderate_reply_with_spam(
        &self,
        input: ModerateReply,
        spam: bool,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        self.moderate_reply_impl(input, spam, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn restore_blocked_reply(
        &self,
        input: RestoreBlockedReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        self.restore_blocked_reply_impl(input, trunc(now), delivery_delay_seconds)
            .await
    }

    async fn correct_trust_score(
        &self,
        input: CorrectTrustScore,
        now: DateTime<Utc>,
    ) -> StorageResult<CorrectedTrustScore> {
        self.correct_trust_score_impl(input, trunc(now)).await
    }

    async fn admin_list_letters(&self, query: AdminLetterQuery) -> StorageResult<AdminLetterPage> {
        self.admin_list_letters_impl(query).await
    }

    async fn admin_list_replies(&self, query: AdminReplyQuery) -> StorageResult<AdminReplyPage> {
        self.admin_list_replies_impl(query).await
    }

    async fn admin_letter_detail(
        &self,
        letter_id: &str,
    ) -> StorageResult<Option<AdminLetterDetail>> {
        self.admin_letter_detail_impl(letter_id).await
    }

    async fn admin_reply_detail(&self, reply_id: &str) -> StorageResult<Option<AdminReplyDetail>> {
        self.admin_reply_detail_impl(reply_id).await
    }

    async fn letter_created_times(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<Vec<DateTime<Utc>>> {
        self.letter_created_times_impl(from, to).await
    }

    async fn dashboard_metrics(
        &self,
        today_start: DateTime<Utc>,
    ) -> StorageResult<DashboardMetrics> {
        self.dashboard_metrics_impl(today_start).await
    }

    async fn operations_report(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        from_bucket_date: &str,
        to_bucket_date: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<OperationsReportCounts> {
        self.operations_report_impl(from, to, from_bucket_date, to_bucket_date, now)
            .await
    }

    async fn list_reports(&self, limit: u32) -> StorageResult<Vec<ReportRow>> {
        self.list_reports_impl(limit).await
    }

    async fn list_moderation_events(
        &self,
        query: ModerationLogQuery,
    ) -> StorageResult<Vec<ModerationEvent>> {
        self.list_moderation_events_impl(query).await
    }

    async fn compliance_candidates(&self, limit: u32) -> StorageResult<Vec<ComplianceCandidate>> {
        self.compliance_candidates_impl(limit).await
    }

    async fn incident_source(
        &self,
        target_type: IncidentTargetType,
        target_id: &str,
    ) -> StorageResult<Option<IncidentSource>> {
        self.incident_source_impl(target_type, target_id).await
    }

    async fn list_support_resources(
        &self,
        order: SupportResourceOrder,
    ) -> StorageResult<Vec<SupportResource>> {
        self.list_support_resources_impl(order).await
    }

    async fn save_support_resource(
        &self,
        input: SupportResourceInput,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<SupportResource> {
        self.save_support_resource_impl(input, actor, trunc(now))
            .await
    }

    async fn delete_support_resource(
        &self,
        resource_id: &str,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.delete_support_resource_impl(resource_id, actor, trunc(now))
            .await
    }

    async fn create_staff_account(
        &self,
        new: NewStaffAccount,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.create_staff_account_impl(new, actor, trunc(now)).await
    }

    async fn get_staff_account(&self, account_id: &str) -> StorageResult<Option<StaffAccount>> {
        self.find_staff_account_by("id", account_id).await
    }

    async fn find_staff_account_by_login(
        &self,
        login_id: &str,
    ) -> StorageResult<Option<StaffAccount>> {
        self.find_staff_account_by("login_id", login_id).await
    }

    async fn find_staff_account_by_passphrase(
        &self,
        digest: &str,
    ) -> StorageResult<Option<StaffAccount>> {
        self.find_staff_account_by("passphrase_digest", digest)
            .await
    }

    async fn list_staff_passphrase_iterations(&self) -> StorageResult<Vec<i64>> {
        self.list_staff_passphrase_iterations_impl().await
    }

    async fn list_staff_accounts(&self) -> StorageResult<Vec<StaffAccount>> {
        self.list_staff_accounts_impl().await
    }

    async fn list_staff_account_events(
        &self,
        account_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccountEvent>> {
        self.list_staff_account_events_impl(account_id, limit).await
    }

    async fn update_staff_account(
        &self,
        account_id: &str,
        update: StaffAccountUpdate,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.update_staff_account_impl(account_id, update, actor, trunc(now))
            .await
    }

    async fn reset_staff_account(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        enrollment_expires_at: DateTime<Utc>,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.reset_staff_account_impl(
            account_id,
            passphrase,
            trunc(enrollment_expires_at),
            actor,
            trunc(now),
        )
        .await
    }

    async fn rotate_own_staff_passphrase(
        &self,
        account_id: &str,
        expected_version: i64,
        current_digest: &str,
        next: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.rotate_own_staff_passphrase_impl(
            account_id,
            expected_version,
            current_digest,
            next,
            trunc(now),
        )
        .await
    }

    async fn record_staff_login_success(
        &self,
        account_id: &str,
        success: StaffLoginSuccess,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.record_staff_login_success_impl(account_id, success, trunc(now))
            .await
    }

    async fn use_staff_code(
        &self,
        account_id: &str,
        credential_version: i64,
        step: i64,
    ) -> StorageResult<bool> {
        self.use_staff_code_impl(account_id, credential_version, step)
            .await
    }

    async fn replace_staff_authenticator(
        &self,
        account_id: &str,
        expected_version: i64,
        secret: &str,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.replace_staff_authenticator_impl(
            account_id,
            expected_version,
            secret,
            step,
            trunc(now),
        )
        .await
    }

    async fn refresh_dev_staff_passphrase(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.refresh_dev_staff_passphrase_impl(account_id, passphrase, trunc(now))
            .await
    }

    async fn disable_dev_staff_accounts(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffAccount>> {
        self.disable_dev_staff_accounts_impl(trunc(now)).await
    }

    async fn take_due_letter_dispatches(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<LetterDispatch>> {
        self.take_due_letter_dispatches_impl(trunc(now), limit)
            .await
    }

    async fn take_due_reply_dispatches(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReplyDispatch>> {
        self.take_due_reply_dispatches_impl(trunc(now), limit).await
    }

    async fn record_staff_access(
        &self,
        new: NewStaffAccessLog,
    ) -> StorageResult<StaffAccessLogEntry> {
        self.record_staff_access_impl(new).await
    }

    async fn list_staff_access_logs(
        &self,
        query: StaffAccessLogQuery,
    ) -> StorageResult<StaffAccessLogPage> {
        self.list_staff_access_logs_impl(query).await
    }

    async fn create_staff_access_log_review(
        &self,
        new: NewStaffAccessLogReview,
    ) -> StorageResult<StaffAccessLogReview> {
        self.create_staff_access_log_review_impl(new).await
    }

    async fn list_staff_access_log_reviews(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccessLogReview>> {
        self.list_staff_access_log_reviews_impl(limit).await
    }

    async fn purge_staff_access_logs(&self, accessed_before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_staff_access_logs_impl(accessed_before).await
    }

    async fn purge_troubling_origin_records(
        &self,
        troubling_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        self.purge_troubling_origin_records_impl(trunc(troubling_before))
            .await
    }

    async fn purge_sealed_items(&self, troubling_before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_sealed_items_impl(trunc(troubling_before)).await
    }

    async fn delete_letter_with_seal(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<DeleteLetterOutcome> {
        self.delete_letter_with_seal_impl(author_id, letter_id, trunc(now), seal_copy)
            .await
    }

    async fn mark_sessionless_mailboxes(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        self.mark_sessionless_mailboxes_impl(trunc(now)).await
    }

    async fn delete_expired_mailbox_letters(
        &self,
        expired_before: DateTime<Utc>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
        limit: u32,
    ) -> StorageResult<ExpiredMailboxDeletion> {
        self.delete_expired_mailbox_letters_impl(
            trunc(expired_before),
            trunc(now),
            seal_copy,
            limit,
        )
        .await
    }

    async fn delete_unused_mailboxes(
        &self,
        unused_before: DateTime<Utc>,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<u64> {
        self.delete_unused_mailboxes_impl(trunc(unused_before), trunc(now), limit)
            .await
    }

    async fn purge_moderation_events(&self, created_before: DateTime<Utc>) -> StorageResult<u64> {
        self.purge_moderation_events_impl(trunc(created_before))
            .await
    }

    async fn letter_retention_info(
        &self,
        letter_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<LetterRetentionInfo> {
        self.letter_retention_info_impl(letter_id, troubling_retention_months)
            .await
    }

    async fn list_troubling_origin_records(&self, limit: u32) -> StorageResult<Vec<OriginRecord>> {
        self.list_troubling_origin_records_impl(limit).await
    }

    async fn list_sealed_items(&self, limit: u32) -> StorageResult<Vec<SealedItemRecord>> {
        self.list_sealed_items_impl(limit).await
    }

    async fn list_sealed_items_for_letter(
        &self,
        letter_id: &str,
    ) -> StorageResult<Vec<SealedItemRecord>> {
        self.list_sealed_items_for_letter_impl(letter_id).await
    }

    async fn user_records(&self, user_id: &str, limit: u32) -> StorageResult<UserRecords> {
        self.user_records_impl(user_id, limit).await
    }

    async fn user_disclosures(
        &self,
        user_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<UserDisclosure>> {
        self.user_disclosures_impl(user_id, trunc(now)).await
    }

    async fn set_staff_representative(
        &self,
        account_id: &str,
        representative: bool,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.set_staff_representative_impl(account_id, representative, trunc(now))
            .await
    }

    async fn create_preservation_hold(
        &self,
        new: NewPreservationHold,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        self.create_preservation_hold_impl(new, trunc(now)).await
    }

    async fn extend_preservation_hold(
        &self,
        hold_id: &str,
        extension_days: u32,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        self.extend_preservation_hold_impl(hold_id, extension_days, actor, trunc(now))
            .await
    }

    async fn release_preservation_hold(
        &self,
        hold_id: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        self.release_preservation_hold_impl(hold_id, actor, trunc(now))
            .await
    }

    async fn expire_preservation_holds(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<PreservationHold>> {
        self.expire_preservation_holds_impl(trunc(now)).await
    }

    async fn get_preservation_hold(
        &self,
        hold_id: &str,
    ) -> StorageResult<Option<PreservationHold>> {
        self.get_preservation_hold_impl(hold_id).await
    }

    async fn list_preservation_holds(&self, limit: u32) -> StorageResult<Vec<PreservationHold>> {
        self.list_preservation_holds_impl(limit).await
    }

    async fn export_disclosure(
        &self,
        new: NewDisclosure,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport> {
        self.export_disclosure_impl(new, build, trunc(now)).await
    }

    async fn export_own_records(
        &self,
        request: OwnRecordsRequest,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport> {
        self.export_own_records_impl(request, build, trunc(now))
            .await
    }

    async fn record_disclosure_receipt(
        &self,
        case_id: &str,
        receipt_sha256: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase> {
        self.record_disclosure_receipt_impl(case_id, receipt_sha256, actor, trunc(now))
            .await
    }

    async fn update_disclosure_notice(
        &self,
        case_id: &str,
        notice: DisclosureNotice,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase> {
        self.update_disclosure_notice_impl(case_id, notice, actor, trunc(now))
            .await
    }

    async fn get_disclosure_case(
        &self,
        case_id: &str,
    ) -> StorageResult<Option<DisclosureCaseDetail>> {
        self.get_disclosure_case_impl(case_id).await
    }

    async fn list_disclosure_cases(&self, limit: u32) -> StorageResult<Vec<DisclosureCase>> {
        self.list_disclosure_cases_impl(limit).await
    }

    async fn list_register_entries(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> StorageResult<Vec<RegisterEntry>> {
        self.list_register_entries_impl(after_seq, limit).await
    }

    async fn verify_disclosure_register(&self) -> StorageResult<RegisterVerification> {
        self.verify_disclosure_register_impl().await
    }

    async fn disclosure_report(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<DisclosureReport> {
        self.disclosure_report_impl(trunc(from), trunc(to)).await
    }

    async fn delete_reply_with_seal(
        &self,
        reply_id: &str,
        writer_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()> {
        self.delete_reply_impl(reply_id, writer_id, trunc(now), seal_copy)
            .await
    }

    async fn delete_comment_with_seal(
        &self,
        comment_id: &str,
        user_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()> {
        self.delete_comment_impl(comment_id, user_id, trunc(now), seal_copy)
            .await
    }

    async fn count_unsealed_raw(&self) -> StorageResult<UnsealedRawCounts> {
        self.count_unsealed_raw_impl().await
    }

    async fn list_unsealed_raw_letters(&self, limit: u32) -> StorageResult<Vec<UnsealedRawLetter>> {
        self.list_unsealed_raw_letters_impl(limit).await
    }

    async fn list_unsealed_raw_replies(&self, limit: u32) -> StorageResult<Vec<UnsealedRawReply>> {
        self.list_unsealed_raw_replies_impl(limit).await
    }

    async fn list_unsealed_raw_comments(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<UnsealedRawComment>> {
        self.list_unsealed_raw_comments_impl(limit).await
    }

    async fn apply_sealed_raw_letter(&self, update: ApplySealedRawLetter) -> StorageResult<bool> {
        self.apply_sealed_raw_letter_impl(update).await
    }

    async fn apply_sealed_raw_reply(&self, update: ApplySealedRawReply) -> StorageResult<bool> {
        self.apply_sealed_raw_reply_impl(update).await
    }

    async fn apply_sealed_raw_comment(&self, update: ApplySealedRawComment) -> StorageResult<bool> {
        self.apply_sealed_raw_comment_impl(update).await
    }

    async fn vacuum_raw_tables(&self) -> StorageResult<()> {
        self.vacuum_raw_tables_impl().await
    }

    async fn get_draft_pending_text(
        &self,
        author_id: &str,
        letter_id: &str,
    ) -> StorageResult<Option<String>> {
        self.get_draft_pending_text_impl(author_id, letter_id).await
    }

    async fn count_pending_masking(&self) -> StorageResult<PendingMaskingCounts> {
        self.count_pending_masking_impl().await
    }

    async fn pending_masking_queue(&self, limit: u32) -> StorageResult<Vec<PendingMaskingItem>> {
        self.pending_masking_queue_impl(limit).await
    }

    async fn pending_masking_letter(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingLetter>> {
        self.pending_masking_letter_impl(id).await
    }

    async fn pending_masking_reply(&self, id: &str) -> StorageResult<Option<PendingMaskingReply>> {
        self.pending_masking_reply_impl(id).await
    }

    async fn pending_masking_comment(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingComment>> {
        self.pending_masking_comment_impl(id).await
    }

    async fn complete_pending_letter_masking(
        &self,
        update: CompletePendingLetter,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Letter>> {
        self.complete_pending_letter_masking_impl(update, trunc(now))
            .await
    }

    async fn complete_pending_reply_masking(
        &self,
        update: CompletePendingReply,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Reply>> {
        self.complete_pending_reply_masking_impl(update, trunc(now))
            .await
    }

    async fn complete_pending_comment_masking(
        &self,
        update: CompletePendingComment,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.complete_pending_comment_masking_impl(update, trunc(now))
            .await
    }

    async fn get_translation(
        &self,
        target_type: TranslationTargetType,
        target_id: &str,
        target_locale: &str,
    ) -> StorageResult<Option<ContentTranslation>> {
        self.get_translation_impl(target_type, target_id, target_locale)
            .await
    }

    async fn list_translations(
        &self,
        target_type: TranslationTargetType,
        target_ids: &[String],
        target_locale: Option<&str>,
    ) -> StorageResult<Vec<ContentTranslation>> {
        self.list_translations_impl(target_type, target_ids, target_locale)
            .await
    }

    async fn upsert_translation(
        &self,
        input: NewContentTranslation,
        now: DateTime<Utc>,
    ) -> StorageResult<ContentTranslation> {
        self.upsert_translation_impl(input, trunc(now)).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::config::{StorageConfig, connect};

    #[tokio::test]
    async fn embedded_write_transactions_take_the_write_lock_at_begin() {
        let (storage, _dir) = crate::testing::temp_storage().await;
        let mut other = storage.pool().acquire().await.unwrap();
        sqlx::raw_sql("PRAGMA busy_timeout = 0")
            .execute(&mut *other)
            .await
            .unwrap();

        // No statement has run yet, but the write lock is already held, so a
        // writer outside this instance's mutex is told to wait (busy) instead
        // of interleaving between our first read and our first write.
        let w = storage.begin_write("test").await.unwrap();
        let blocked = sqlx::raw_sql("BEGIN IMMEDIATE").execute(&mut *other).await;
        assert!(blocked.is_err(), "the write lock must be taken at BEGIN");
        w.finish(Ok(())).await.unwrap();

        sqlx::raw_sql("BEGIN IMMEDIATE")
            .execute(&mut *other)
            .await
            .expect("free again once the transaction finished");
        sqlx::raw_sql("ROLLBACK; PRAGMA busy_timeout = 5000")
            .execute(&mut *other)
            .await
            .unwrap();
        drop(other);
        storage.close().await;
    }

    #[tokio::test]
    async fn postgres_write_transactions_pin_read_committed() {
        let Some(url) = std::env::var(crate::testing::TEST_DATABASE_URL_ENV)
            .ok()
            .filter(|u| !u.trim().is_empty())
        else {
            eprintln!("skipped: HZ_TEST_DATABASE_URL is not set");
            return;
        };
        // A role / server default stricter than READ COMMITTED.
        let sep = if url.contains('?') { '&' } else { '?' };
        let schema = crate::testing::new_test_schema(&url).await;
        let storage = connect(&StorageConfig::Postgres {
            url: format!("{url}{sep}options%5Bdefault_transaction_isolation%5D=serializable"),
            max_connections: 2,
            connect_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(30),
            schema: Some(schema),
        })
        .await
        .expect("open Postgres test schema");
        let level_sql = "SELECT current_setting('transaction_isolation') AS level";
        let session = sqlx::query(level_sql)
            .fetch_one(storage.pool())
            .await
            .unwrap()
            .text("level")
            .unwrap();
        assert_eq!(session, "serializable", "the default really is stricter");

        let mut w = storage.begin_write("test").await.unwrap();
        let pinned = sqlx::query(level_sql)
            .fetch_one(w.conn())
            .await
            .unwrap()
            .text("level")
            .unwrap();
        assert_eq!(pinned, "read committed");
        w.finish(Ok(())).await.unwrap();
        storage.close().await;
    }
}
