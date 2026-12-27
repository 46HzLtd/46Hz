//! Personal staff accounts and their event trail (`staff_accounts`,
//! `staff_account_events`; migrations 0006, 0014, 0019 and 0024) and the idle
//! state of their sessions (`staff_sessions`, 0024).
//!
//! Staff sign in with a generated three-word passphrase: only its keyed
//! PBKDF2 digest is stored (`passphrase_digest`, unique: sign-in looks the
//! account up by it). Words issued by `staff add` or `staff reset` expire at
//! `enrollment_expires_at` if never used; the first sign-in (or a rotation by
//! the signed-in holder on `/admin/account`) clears `enrollment_expires_at`
//! so the words stay valid until rotated or reset. The words themselves never
//! reach this module.
//!
//! Every change and its event commit together. The guards that protect the
//! console from locking itself out (no actor changes their own role or
//! status, at least one ACTIVE ADMIN remains) run inside the write
//! transaction, after the ACTIVE ADMIN rows are locked in id order and
//! before the target row: on Postgres two admins disabling each other at
//! once wait for each other instead of deadlocking (`READ COMMITTED`
//! re-checks the locked rows), on the embedded engine the single writer
//! serializes them. No client address is ever written here.

use chrono::{DateTime, Utc};
use hz_core::{StaffAccountStatus, StaffActor, StaffEventAction, StaffRole, new_id};
use sqlx::any::AnyRow;

use super::sessions::required_hash;
use super::staff_push::forget_account;
use super::staff_wrong_codes::forget_browsers;
use super::{Conn, Dialect, RowExt, SqlStorage, limit_or, ms};
use crate::engine::{
    NewStaffAccount, StaffAccount, StaffAccountEvent, StaffAccountUpdate, StaffAuthenticator,
    StaffCodeUse, StaffLoginSuccess, StaffPassphrase, StaffSessionState,
};
use crate::error::{StorageError, StorageResult};

const STAFF_COLS: &str = "a.id, a.login_id, a.display_name, a.role, a.status, a.passphrase_digest, \
     a.passphrase_iterations, a.enrollment_expires_at, \
     a.credential_version, a.dev_seeded, a.created_at, a.updated_at, a.last_login_at, a.created_by, \
     a.is_representative, a.totp_secret, a.totp_enabled_at, a.totp_last_step";

const DEFAULT_EVENTS: u32 = 100;
const MAX_EVENTS: u32 = 500;

fn account_from_row(row: &AnyRow) -> StorageResult<StaffAccount> {
    let authenticator = match (
        row.opt_text("totp_secret")?,
        row.opt_ts("totp_enabled_at")?,
        row.opt_int("totp_last_step")?,
    ) {
        (Some(secret), Some(enabled_at), Some(last_step)) => Some(StaffAuthenticator {
            secret,
            enabled_at,
            last_step,
        }),
        _ => None,
    };
    Ok(StaffAccount {
        id: row.text("id")?,
        login_id: row.text("login_id")?,
        display_name: row.text("display_name")?,
        role: row.wire("role")?,
        status: row.wire("status")?,
        passphrase_digest: row.opt_text("passphrase_digest")?,
        passphrase_iterations: row.opt_int("passphrase_iterations")?,
        enrollment_expires_at: row.opt_ts("enrollment_expires_at")?,
        credential_version: row.int("credential_version")?,
        dev_seeded: row.flag("dev_seeded")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
        last_login_at: row.opt_ts("last_login_at")?,
        created_by: row.opt_text("created_by")?,
        is_representative: row.flag("is_representative")?,
        authenticator,
    })
}

fn event_from_row(row: &AnyRow) -> StorageResult<StaffAccountEvent> {
    Ok(StaffAccountEvent {
        id: row.text("id")?,
        account_id: row.text("account_id")?,
        action: row.wire("action")?,
        actor_id: row.opt_text("actor_id")?,
        detail: row.opt_text("detail")?,
        created_at: row.ts("created_at")?,
    })
}

/// The account whose `column` is `value`, with `lock` locked for the rest
/// of the write transaction.
async fn fetch_account(
    conn: &mut Conn,
    d: Dialect,
    column: &'static str,
    value: &str,
    lock: bool,
) -> StorageResult<Option<StaffAccount>> {
    let sql = format!(
        "SELECT {STAFF_COLS} FROM staff_accounts a WHERE a.{column} = $1{}",
        if lock { d.lock() } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(value)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(account_from_row).transpose()
}

/// Whether an account other than `except` holds this passphrase digest. The
/// unique index is the last word (two writers racing to the same digest);
/// this check turns the ordinary case into `PassphraseTaken`, which the
/// caller answers with other words.
async fn digest_taken(conn: &mut Conn, digest: &str, except: &str) -> StorageResult<bool> {
    let row = sqlx::query(
        "SELECT a.id FROM staff_accounts a WHERE a.passphrase_digest = $1 AND a.id <> $2",
    )
    .bind(digest)
    .bind(except)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.is_some())
}

pub(super) async fn insert_staff_event(
    conn: &mut Conn,
    account_id: &str,
    action: StaffEventAction,
    actor_id: Option<&str>,
    detail: Option<&str>,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    sqlx::query(
        "INSERT INTO staff_account_events (id, account_id, action, actor_id, detail, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(new_id())
    .bind(account_id)
    .bind(action.as_str())
    .bind(actor_id)
    .bind(detail)
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The ids of every ACTIVE ADMIN, locked in id order for the rest of the
/// transaction. Taken before the target row, always in the same order, so
/// two admins acting on each other at once wait instead of deadlocking; on
/// Postgres the second waiter re-checks the rows the first one changed.
async fn lock_active_admins(conn: &mut Conn, d: Dialect) -> StorageResult<Vec<String>> {
    let sql = format!(
        "SELECT a.id FROM staff_accounts a WHERE a.role = $1 AND a.status = $2 ORDER BY a.id{}",
        d.lock()
    );
    let rows = sqlx::query(&sql)
        .bind(StaffRole::Admin.as_str())
        .bind(StaffAccountStatus::Active.as_str())
        .fetch_all(&mut *conn)
        .await?;
    rows.iter().map(|row| row.text("id")).collect()
}

/// `LastAdmin` unless an ACTIVE ADMIN other than `except` is in `admins`
/// (from [`lock_active_admins`]).
fn ensure_other_active_admin(admins: &[String], except: &str) -> StorageResult<()> {
    if admins.iter().any(|id| id != except) {
        Ok(())
    } else {
        Err(StorageError::LastAdmin)
    }
}

fn is_active_admin(account: &StaffAccount) -> bool {
    account.role == StaffRole::Admin && account.status == StaffAccountStatus::Active
}

fn is_self(actor: Option<&StaffActor>, account_id: &str) -> bool {
    actor.is_some_and(|a| a.account_id == account_id)
}

impl SqlStorage {
    pub(super) async fn find_staff_account_by(
        &self,
        column: &'static str,
        value: &str,
    ) -> StorageResult<Option<StaffAccount>> {
        let mut conn = self.pool.acquire().await?;
        fetch_account(&mut conn, self.dialect, column, value, false).await
    }

    pub(super) async fn list_staff_passphrase_iterations_impl(&self) -> StorageResult<Vec<i64>> {
        let rows = sqlx::query(
            "SELECT DISTINCT a.passphrase_iterations AS iterations FROM staff_accounts a \
             WHERE a.passphrase_digest IS NOT NULL AND a.passphrase_iterations IS NOT NULL \
             ORDER BY iterations ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| row.int("iterations")).collect()
    }

    pub(super) async fn list_staff_accounts_impl(&self) -> StorageResult<Vec<StaffAccount>> {
        let sql = format!(
            "SELECT {STAFF_COLS} FROM staff_accounts a ORDER BY a.login_id{} ASC",
            self.dialect.collate_c()
        );
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await?;
        rows.iter().map(account_from_row).collect()
    }

    pub(super) async fn list_staff_account_events_impl(
        &self,
        account_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccountEvent>> {
        let sql = format!(
            "SELECT id, account_id, action, actor_id, detail, created_at FROM staff_account_events \
             WHERE account_id = $1 ORDER BY created_at DESC, {} DESC LIMIT $2",
            self.dialect.event_seq()
        );
        let rows = sqlx::query(&sql)
            .bind(account_id)
            .bind(limit_or(limit, DEFAULT_EVENTS, MAX_EVENTS))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(event_from_row).collect()
    }

    pub(super) async fn create_staff_account_impl(
        &self,
        new: NewStaffAccount,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        let mut w = self.begin_write("create_staff_account").await?;
        let result = create_tx(w.conn(), self.dialect, &new, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn update_staff_account_impl(
        &self,
        account_id: &str,
        update: StaffAccountUpdate,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        let mut w = self.begin_write("update_staff_account").await?;
        let result = update_tx(w.conn(), self.dialect, account_id, &update, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn reset_staff_account_impl(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        enrollment_expires_at: DateTime<Utc>,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        let mut w = self.begin_write("reset_staff_account").await?;
        let result = reset_tx(
            w.conn(),
            self.dialect,
            account_id,
            &passphrase,
            enrollment_expires_at,
            actor,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn rotate_own_staff_passphrase_impl(
        &self,
        account_id: &str,
        expected_version: i64,
        current_digest: &str,
        next: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        let mut w = self.begin_write("rotate_own_staff_passphrase").await?;
        let result = rotate_own_tx(
            w.conn(),
            self.dialect,
            account_id,
            expected_version,
            current_digest,
            &next,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn record_staff_login_success_impl(
        &self,
        account_id: &str,
        success: StaffLoginSuccess,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("record_staff_login_success").await?;
        let result = success_tx(w.conn(), account_id, &success, now).await;
        w.finish(result).await
    }

    pub(super) async fn use_staff_code_impl(
        &self,
        account_id: &str,
        credential_version: i64,
        step: i64,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("use_staff_code").await?;
        let result = use_code_tx(w.conn(), account_id, credential_version, step).await;
        w.finish(result).await
    }

    pub(super) async fn replace_staff_authenticator_impl(
        &self,
        account_id: &str,
        expected_version: i64,
        secret: &str,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        let mut w = self.begin_write("replace_staff_authenticator").await?;
        let result = replace_authenticator_tx(
            w.conn(),
            self.dialect,
            account_id,
            expected_version,
            secret,
            step,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn start_staff_session_impl(
        &self,
        token_digest: &str,
        account_id: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        let token_digest = required_hash(token_digest)?;
        let mut w = self.begin_write("start_staff_session").await?;
        let result = sqlx::query(
            "INSERT INTO staff_sessions (token_digest, account_id, created_at, expires_at, last_active_at) \
             SELECT $1, a.id, $3, $4, $3 FROM staff_accounts a WHERE a.id = $2",
        )
        .bind(token_digest)
        .bind(account_id)
        .bind(ms(now))
        .bind(ms(expires_at))
        .execute(w.conn())
        .await
        .map_err(StorageError::from)
        .and_then(|done| match done.rows_affected() {
            0 => Err(StorageError::NotFound),
            _ => Ok(()),
        });
        w.finish(result).await
    }

    pub(super) async fn get_staff_session_impl(
        &self,
        token_digest: &str,
    ) -> StorageResult<Option<StaffSessionState>> {
        let row = sqlx::query(
            "SELECT token_digest, account_id, expires_at, last_active_at, locked_at \
             FROM staff_sessions WHERE token_digest = $1",
        )
        .bind(token_digest)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(StaffSessionState {
                token_digest: row.text("token_digest")?,
                account_id: row.text("account_id")?,
                expires_at: row.ts("expires_at")?,
                last_active_at: row.ts("last_active_at")?,
                locked_at: row.opt_ts("locked_at")?,
            })
        })
        .transpose()
    }

    pub(super) async fn touch_staff_session_impl(
        &self,
        token_digest: &str,
        idle_since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("touch_staff_session").await?;
        let result = sqlx::query(
            "UPDATE staff_sessions SET last_active_at = $1 \
             WHERE token_digest = $2 AND locked_at IS NULL AND last_active_at > $3",
        )
        .bind(ms(now))
        .bind(token_digest)
        .bind(ms(idle_since))
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn lock_staff_session_impl(
        &self,
        token_digest: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("lock_staff_session").await?;
        let result = sqlx::query(
            "UPDATE staff_sessions SET locked_at = COALESCE(locked_at, $1) WHERE token_digest = $2",
        )
        .bind(ms(now))
        .bind(token_digest)
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn unlock_staff_session_impl(
        &self,
        token_digest: &str,
        account_id: &str,
        credential_version: i64,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("unlock_staff_session").await?;
        let result = unlock_tx(
            w.conn(),
            token_digest,
            account_id,
            credential_version,
            step,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn refresh_dev_staff_passphrase_impl(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("refresh_dev_staff_passphrase").await?;
        let result = refresh_dev_tx(w.conn(), account_id, &passphrase, now).await;
        w.finish(result).await
    }

    pub(super) async fn disable_dev_staff_accounts_impl(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffAccount>> {
        let mut w = self.begin_write("disable_dev_staff_accounts").await?;
        let result = disable_dev_tx(w.conn(), self.dialect, now).await;
        w.finish(result).await
    }
}

async fn create_tx(
    conn: &mut Conn,
    d: Dialect,
    new: &NewStaffAccount,
    actor: Option<&StaffActor>,
    now: DateTime<Utc>,
) -> StorageResult<StaffAccount> {
    if digest_taken(conn, &new.passphrase.digest, "").await? {
        return Err(StorageError::PassphraseTaken);
    }
    let id = new_id();
    let inserted = sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest, \
         passphrase_iterations, enrollment_expires_at, credential_version, dev_seeded, \
         created_at, updated_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1, $9, $10, $10, $11) ON CONFLICT (login_id) DO NOTHING",
    )
    .bind(id.as_str())
    .bind(new.login_id.as_str())
    .bind(new.display_name.as_str())
    .bind(new.role.as_str())
    .bind(StaffAccountStatus::Active.as_str())
    .bind(new.passphrase.digest.as_str())
    .bind(i64::from(new.passphrase.iterations))
    .bind(new.enrollment_expires_at.map(ms))
    .bind(new.dev_seeded)
    .bind(ms(now))
    .bind(actor.map(|a| a.account_id.as_str()))
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(StorageError::LoginIdTaken);
    }
    insert_staff_event(
        conn,
        &id,
        StaffEventAction::Created,
        actor.map(|a| a.account_id.as_str()),
        Some(new.role.as_str()),
        now,
    )
    .await?;
    fetch_account(conn, d, "id", &id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn update_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    update: &StaffAccountUpdate,
    actor: Option<&StaffActor>,
    now: DateTime<Utc>,
) -> StorageResult<StaffAccount> {
    let admins = if update.role.is_some() || update.status.is_some() {
        lock_active_admins(conn, d).await?
    } else {
        Vec::new()
    };
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    let new_name = update
        .display_name
        .as_deref()
        .filter(|name| *name != account.display_name);
    let new_role = update.role.filter(|role| *role != account.role);
    let new_status = update.status.filter(|status| *status != account.status);
    if (new_role.is_some() || new_status.is_some()) && is_self(actor, account_id) {
        return Err(StorageError::SelfChangeRefused);
    }
    // An account with no working three-word passphrase (a development
    // account a production start emptied, an account upgraded from passkeys,
    // or one whose initial words expired) could not sign in: reset it first.
    if new_status == Some(StaffAccountStatus::Active) && !account.has_credential(now) {
        return Err(StorageError::validation("status", "needs_reset"));
    }
    let stays_active_admin = new_role.unwrap_or(account.role) == StaffRole::Admin
        && new_status.unwrap_or(account.status) == StaffAccountStatus::Active;
    if is_active_admin(&account) && !stays_active_admin {
        ensure_other_active_admin(&admins, account_id)?;
    }
    if new_name.is_none() && new_role.is_none() && new_status.is_none() {
        return Ok(account);
    }
    let bump = i64::from(new_role.is_some() || new_status.is_some());
    sqlx::query(
        "UPDATE staff_accounts SET display_name = $1, role = $2, status = $3, \
         credential_version = credential_version + $4, updated_at = $5 WHERE id = $6",
    )
    .bind(new_name.unwrap_or(&account.display_name))
    .bind(new_role.unwrap_or(account.role).as_str())
    .bind(new_status.unwrap_or(account.status).as_str())
    .bind(bump)
    .bind(ms(now))
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    let actor_id = actor.map(|a| a.account_id.as_str());
    if let Some(name) = new_name {
        let detail = format!("{}->{name}", account.display_name);
        insert_staff_event(
            conn,
            account_id,
            StaffEventAction::Renamed,
            actor_id,
            Some(&detail),
            now,
        )
        .await?;
    }
    if account.is_representative && new_role.is_some_and(|role| role != StaffRole::Admin) {
        sqlx::query("UPDATE staff_accounts SET is_representative = FALSE WHERE id = $1")
            .bind(account_id)
            .execute(&mut *conn)
            .await?;
        insert_staff_event(
            conn,
            account_id,
            StaffEventAction::RepresentativeCleared,
            actor_id,
            None,
            now,
        )
        .await?;
    }
    if let Some(role) = new_role {
        let detail = format!("{}->{}", account.role.as_str(), role.as_str());
        insert_staff_event(
            conn,
            account_id,
            StaffEventAction::RoleChanged,
            actor_id,
            Some(&detail),
            now,
        )
        .await?;
    }
    if let Some(status) = new_status {
        let action = match status {
            StaffAccountStatus::Disabled => StaffEventAction::Disabled,
            StaffAccountStatus::Active => StaffEventAction::Enabled,
        };
        insert_staff_event(conn, account_id, action, actor_id, None, now).await?;
        if status == StaffAccountStatus::Disabled {
            forget_account(conn, account_id).await?;
            forget_browsers(conn, account_id).await?;
        }
    }
    fetch_account(conn, d, "id", account_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn reset_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    passphrase: &StaffPassphrase,
    enrollment_expires_at: DateTime<Utc>,
    actor: Option<&StaffActor>,
    now: DateTime<Utc>,
) -> StorageResult<StaffAccount> {
    let admins = lock_active_admins(conn, d).await?;
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if is_self(actor, account_id) {
        return Err(StorageError::SelfChangeRefused);
    }
    // The server console (no actor) may reset the last ACTIVE ADMIN: it is
    // the recovery path for lost words, and the operator holds the new
    // words.
    if actor.is_some() && is_active_admin(&account) {
        ensure_other_active_admin(&admins, account_id)?;
    }
    if digest_taken(conn, &passphrase.digest, account_id).await? {
        return Err(StorageError::PassphraseTaken);
    }
    // Status is kept (a DISABLED account stays DISABLED until enabled). The
    // public words of a development account are gone with the reset: from
    // here on it is an ordinary account.
    sqlx::query(
        "UPDATE staff_accounts SET passphrase_digest = $1, passphrase_iterations = $2, \
         enrollment_expires_at = $3, dev_seeded = FALSE, credential_version = credential_version + 1, \
         totp_secret = NULL, totp_enabled_at = NULL, totp_last_step = NULL, \
         updated_at = $4 WHERE id = $5",
    )
    .bind(passphrase.digest.as_str())
    .bind(i64::from(passphrase.iterations))
    .bind(ms(enrollment_expires_at))
    .bind(ms(now))
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    forget_account(conn, account_id).await?;
    forget_browsers(conn, account_id).await?;
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::Reset,
        actor.map(|a| a.account_id.as_str()),
        None,
        now,
    )
    .await?;
    if account.authenticator.is_some() {
        insert_staff_event(
            conn,
            account_id,
            StaffEventAction::TotpDisabled,
            actor.map(|a| a.account_id.as_str()),
            None,
            now,
        )
        .await?;
    }
    fetch_account(conn, d, "id", account_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn rotate_own_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    expected_version: i64,
    current_digest: &str,
    next: &StaffPassphrase,
    now: DateTime<Utc>,
) -> StorageResult<StaffAccount> {
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .ok_or(StorageError::InvalidCredentials)?;
    if !account.is_active() || account.passphrase_digest.as_deref() != Some(current_digest) {
        return Err(StorageError::InvalidCredentials);
    }
    if account.words_expired(now) {
        return Err(StorageError::EnrollmentExpired);
    }
    if account.credential_version != expected_version {
        return Err(StorageError::Conflict(
            "staff_accounts.credential_version".into(),
        ));
    }
    if next.digest == current_digest || digest_taken(conn, &next.digest, account_id).await? {
        return Err(StorageError::PassphraseTaken);
    }
    sqlx::query(
        "UPDATE staff_accounts SET passphrase_digest = $1, passphrase_iterations = $2, \
         enrollment_expires_at = NULL, dev_seeded = FALSE, \
         credential_version = credential_version + 1, updated_at = $3 WHERE id = $4",
    )
    .bind(next.digest.as_str())
    .bind(i64::from(next.iterations))
    .bind(ms(now))
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::PassphraseChanged,
        Some(account_id),
        None,
        now,
    )
    .await?;
    fetch_account(conn, d, "id", account_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn success_tx(
    conn: &mut Conn,
    account_id: &str,
    success: &StaffLoginSuccess,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    // The second step belongs to the same condition: no app for an account
    // that was not asked, a later step of the app it has, or a first app.
    let (set, fits) = match &success.code {
        StaffCodeUse::NotAsked => ("", "totp_secret IS NULL"),
        StaffCodeUse::Registered { .. } => (
            ", totp_last_step = $5",
            "totp_secret IS NOT NULL AND totp_last_step < $5",
        ),
        StaffCodeUse::NewApp { .. } => (
            ", totp_last_step = $5, totp_secret = $6, totp_enabled_at = $1",
            "totp_secret IS NULL",
        ),
    };
    let sql = format!(
        "UPDATE staff_accounts SET last_login_at = $1, enrollment_expires_at = NULL{set} \
         WHERE id = $2 AND status = $3 AND credential_version = $4 \
         AND passphrase_digest IS NOT NULL \
         AND (enrollment_expires_at IS NULL OR enrollment_expires_at > $1) AND {fits}"
    );
    let query = sqlx::query(&sql)
        .bind(ms(now))
        .bind(account_id)
        .bind(StaffAccountStatus::Active.as_str())
        .bind(success.credential_version);
    let query = match &success.code {
        StaffCodeUse::NotAsked => query,
        StaffCodeUse::Registered { step } => query.bind(*step),
        StaffCodeUse::NewApp { secret, step } => query.bind(*step).bind(secret.as_str()),
    };
    if query.execute(&mut *conn).await?.rows_affected() == 0 {
        return Ok(false);
    }
    if let StaffCodeUse::NewApp { .. } = &success.code {
        insert_staff_event(
            conn,
            account_id,
            StaffEventAction::TotpEnabled,
            Some(account_id),
            None,
            now,
        )
        .await?;
    }
    if let Some(next) = &success.upgraded_passphrase
        && !digest_taken(conn, &next.digest, account_id).await?
    {
        sqlx::query(
            "UPDATE staff_accounts SET passphrase_digest = $1, passphrase_iterations = $2 \
             WHERE id = $3",
        )
        .bind(next.digest.as_str())
        .bind(i64::from(next.iterations))
        .bind(account_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(true)
}

/// Uses up the code of `step`: accepted only while the account is ACTIVE at
/// this version and has not seen that step or a later one.
async fn use_code_tx(
    conn: &mut Conn,
    account_id: &str,
    credential_version: i64,
    step: i64,
) -> StorageResult<bool> {
    let done = sqlx::query(
        "UPDATE staff_accounts SET totp_last_step = $1 \
         WHERE id = $2 AND status = $3 AND credential_version = $4 \
         AND totp_secret IS NOT NULL AND totp_last_step < $1",
    )
    .bind(step)
    .bind(account_id)
    .bind(StaffAccountStatus::Active.as_str())
    .bind(credential_version)
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() > 0)
}

async fn unlock_tx(
    conn: &mut Conn,
    token_digest: &str,
    account_id: &str,
    credential_version: i64,
    step: i64,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    let known = sqlx::query(
        "SELECT token_digest FROM staff_sessions WHERE token_digest = $1 AND account_id = $2",
    )
    .bind(token_digest)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await?;
    if known.is_none() || !use_code_tx(conn, account_id, credential_version, step).await? {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE staff_sessions SET locked_at = NULL, last_active_at = $1 WHERE token_digest = $2",
    )
    .bind(ms(now))
    .bind(token_digest)
    .execute(&mut *conn)
    .await?;
    Ok(true)
}

async fn replace_authenticator_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    expected_version: i64,
    secret: &str,
    step: i64,
    now: DateTime<Utc>,
) -> StorageResult<StaffAccount> {
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .filter(StaffAccount::is_active)
        .ok_or(StorageError::NotFound)?;
    if account.credential_version != expected_version {
        return Err(StorageError::Conflict(
            "staff_accounts.credential_version".into(),
        ));
    }
    sqlx::query(
        "UPDATE staff_accounts SET totp_secret = $1, totp_enabled_at = $2, totp_last_step = $3, \
         credential_version = credential_version + 1, updated_at = $2 WHERE id = $4",
    )
    .bind(secret)
    .bind(ms(now))
    .bind(step)
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::TotpEnabled,
        Some(account_id),
        None,
        now,
    )
    .await?;
    fetch_account(conn, d, "id", account_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn refresh_dev_tx(
    conn: &mut Conn,
    account_id: &str,
    passphrase: &StaffPassphrase,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    let done = sqlx::query(
        "UPDATE staff_accounts SET passphrase_digest = $1, passphrase_iterations = $2, \
         enrollment_expires_at = NULL, updated_at = $3 WHERE id = $4 AND dev_seeded = TRUE \
         AND NOT EXISTS (SELECT 1 FROM staff_accounts o WHERE o.passphrase_digest = $1 AND o.id <> $4)",
    )
    .bind(passphrase.digest.as_str())
    .bind(i64::from(passphrase.iterations))
    .bind(ms(now))
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() > 0)
}

async fn disable_dev_tx(
    conn: &mut Conn,
    d: Dialect,
    now: DateTime<Utc>,
) -> StorageResult<Vec<StaffAccount>> {
    let sql = format!(
        "SELECT a.id, a.status FROM staff_accounts a WHERE a.dev_seeded = TRUE \
         AND (a.status = $1 OR a.passphrase_digest IS NOT NULL) \
         ORDER BY a.id{}",
        d.lock_of("a")
    );
    let rows = sqlx::query(&sql)
        .bind(StaffAccountStatus::Active.as_str())
        .fetch_all(&mut *conn)
        .await?;
    let found = rows
        .iter()
        .map(|row| Ok((row.text("id")?, row.wire::<StaffAccountStatus>("status")?)))
        .collect::<StorageResult<Vec<_>>>()?;
    let mut disabled = Vec::with_capacity(found.len());
    for (id, status) in found {
        sqlx::query(
            "UPDATE staff_accounts SET status = $1, passphrase_digest = NULL, passphrase_iterations = NULL, \
             enrollment_expires_at = NULL, totp_secret = NULL, totp_enabled_at = NULL, totp_last_step = NULL, \
             credential_version = credential_version + 1, updated_at = $2 WHERE id = $3",
        )
        .bind(StaffAccountStatus::Disabled.as_str())
        .bind(ms(now))
        .bind(id.as_str())
        .execute(&mut *conn)
        .await?;
        if status != StaffAccountStatus::Active {
            continue;
        }
        insert_staff_event(
            conn,
            &id,
            StaffEventAction::DevAccountDisabled,
            None,
            None,
            now,
        )
        .await?;
        if let Some(account) = fetch_account(conn, d, "id", &id, false).await? {
            disabled.push(account);
        }
    }
    Ok(disabled)
}
