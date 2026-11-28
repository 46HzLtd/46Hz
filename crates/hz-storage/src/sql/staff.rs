//! Personal staff accounts, their passkeys and their event trail
//! (`staff_accounts`, `staff_passkeys`, `staff_account_events`; migrations
//! 0006 and 0014).
//!
//! Staff sign in only with a passkey: `staff_passkeys` keeps the public half
//! of each credential (credential id, COSE public key, algorithm, counter,
//! backup flags, the holder's nickname) and nothing about the device. A new
//! or reset account gets three enrollment words; only their digest is
//! stored (`passphrase_digest`, unique: it is what the enrollment looks the
//! account up by), they expire at `enrollment_expires_at`, and the first
//! passkey uses them up in the same transaction that stores it. The words
//! themselves never reach this module.
//!
//! Every change and its event commit together. The guards that protect the
//! console from locking itself out (no actor changes their own role or
//! status, at least one ACTIVE ADMIN remains) run inside the write
//! transaction, after the ACTIVE ADMIN rows are locked in id order and
//! before the target row: on Postgres two admins disabling each other at
//! once wait for each other instead of deadlocking (`READ COMMITTED`
//! re-checks the locked rows), on the embedded engine the single writer
//! serializes them. Passkey changes lock their account row first, so two
//! enrollments with the same words, or two additions racing the cap, are
//! serialized too. No client address is ever written here.

use chrono::{DateTime, Utc};
use hz_core::staff::generate_webauthn_user_handle;
use hz_core::{StaffAccountStatus, StaffActor, StaffEventAction, StaffRole, new_id};
use sqlx::any::AnyRow;

use super::{Conn, Dialect, RowExt, SqlStorage, limit_or, ms};
use crate::engine::{
    NewStaffAccount, NewStaffPasskey, StaffAccount, StaffAccountEvent, StaffAccountUpdate,
    StaffLoginSuccess, StaffPasskey, StaffPasskeyUse, StaffPassphrase,
};
use crate::error::{StorageError, StorageResult};

const STAFF_COLS: &str = "a.id, a.login_id, a.display_name, a.role, a.status, a.passphrase_digest, \
     a.passphrase_iterations, a.enrollment_expires_at, a.webauthn_user_handle, \
     (SELECT COUNT(*) FROM staff_passkeys k WHERE k.account_id = a.id) AS passkeys, \
     a.credential_version, a.dev_seeded, a.created_at, a.updated_at, a.last_login_at, a.created_by, \
     a.is_representative";

const PASSKEY_COLS: &str = "p.id, p.account_id, p.credential_id, p.public_key_cose, p.alg, p.sign_count, \
     p.backup_eligible, p.backup_state, p.nickname, p.created_at, p.last_used_at";

const DEFAULT_EVENTS: u32 = 100;
const MAX_EVENTS: u32 = 500;

fn account_from_row(row: &AnyRow) -> StorageResult<StaffAccount> {
    Ok(StaffAccount {
        id: row.text("id")?,
        login_id: row.text("login_id")?,
        display_name: row.text("display_name")?,
        role: row.wire("role")?,
        status: row.wire("status")?,
        passphrase_digest: row.opt_text("passphrase_digest")?,
        passphrase_iterations: row.opt_int("passphrase_iterations")?,
        enrollment_expires_at: row.opt_ts("enrollment_expires_at")?,
        webauthn_user_handle: row.text("webauthn_user_handle")?,
        passkeys: row.int("passkeys")?,
        credential_version: row.int("credential_version")?,
        dev_seeded: row.flag("dev_seeded")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
        last_login_at: row.opt_ts("last_login_at")?,
        created_by: row.opt_text("created_by")?,
        is_representative: row.flag("is_representative")?,
    })
}

fn passkey_from_row(row: &AnyRow) -> StorageResult<StaffPasskey> {
    let sign_count = u32::try_from(row.int("sign_count")?)
        .map_err(|_| StorageError::Corrupt("column sign_count out of range".into()))?;
    Ok(StaffPasskey {
        id: row.text("id")?,
        account_id: row.text("account_id")?,
        credential_id: row.bytes("credential_id")?,
        public_key_cose: row.bytes("public_key_cose")?,
        alg: row.int("alg")?,
        sign_count,
        backup_eligible: row.flag("backup_eligible")?,
        backup_state: row.flag("backup_state")?,
        nickname: row.text("nickname")?,
        created_at: row.ts("created_at")?,
        last_used_at: row.opt_ts("last_used_at")?,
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

/// The account's passkey `passkey_id`, locked when `lock`.
async fn fetch_passkey(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    passkey_id: &str,
    lock: bool,
) -> StorageResult<Option<StaffPasskey>> {
    let sql = format!(
        "SELECT {PASSKEY_COLS} FROM staff_passkeys p WHERE p.id = $1 AND p.account_id = $2{}",
        if lock { d.lock() } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(passkey_id)
        .bind(account_id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(passkey_from_row).transpose()
}

/// How many passkeys the account holds, read by its own statement (on
/// Postgres it sees what committed while the caller waited for the
/// account's row lock).
async fn count_passkeys(conn: &mut Conn, account_id: &str) -> StorageResult<i64> {
    let row = sqlx::query("SELECT COUNT(*) AS n FROM staff_passkeys k WHERE k.account_id = $1")
        .bind(account_id)
        .fetch_one(&mut *conn)
        .await?;
    row.int("n")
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

/// Stores a passkey for `account_id`. A credential id another passkey
/// already has is `PasskeyTaken` (checked first; the unique constraint is
/// the last word when two writers race).
async fn insert_passkey(
    conn: &mut Conn,
    account_id: &str,
    new: &NewStaffPasskey,
    now: DateTime<Utc>,
) -> StorageResult<StaffPasskey> {
    let taken = sqlx::query("SELECT k.id FROM staff_passkeys k WHERE k.credential_id = $1")
        .bind(new.credential_id.as_slice())
        .fetch_optional(&mut *conn)
        .await?;
    if taken.is_some() {
        return Err(StorageError::PasskeyTaken);
    }
    let id = new_id();
    sqlx::query(
        "INSERT INTO staff_passkeys (id, account_id, credential_id, public_key_cose, alg, sign_count, \
         backup_eligible, backup_state, nickname, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id.as_str())
    .bind(account_id)
    .bind(new.credential_id.as_slice())
    .bind(new.public_key_cose.as_slice())
    .bind(new.alg)
    .bind(i64::from(new.sign_count))
    .bind(new.backup_eligible)
    .bind(new.backup_state)
    .bind(new.nickname.as_str())
    .bind(ms(now))
    .execute(&mut *conn)
    .await
    .map_err(|err| match StorageError::from(err) {
        StorageError::Conflict(_) => StorageError::PasskeyTaken,
        other => other,
    })?;
    Ok(StaffPasskey {
        id,
        account_id: account_id.to_owned(),
        credential_id: new.credential_id.clone(),
        public_key_cose: new.public_key_cose.clone(),
        alg: new.alg,
        sign_count: new.sign_count,
        backup_eligible: new.backup_eligible,
        backup_state: new.backup_state,
        nickname: new.nickname.clone(),
        created_at: now,
        last_used_at: None,
    })
}

/// Writes a verified use back on the account's passkey: the highest counter
/// seen, the backup state and `last_used_at`. Changes nothing and returns
/// `false` when the passkey is not the account's or the counter fails
/// [`hz_core::passkey::sign_count_accepted`] (non-zero must strictly
/// increase; 0 only when the stored counter is still 0).
async fn use_passkey(
    conn: &mut Conn,
    account_id: &str,
    used: &StaffPasskeyUse,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    let done = sqlx::query(
        "UPDATE staff_passkeys SET sign_count = CASE WHEN $1 > sign_count THEN $1 ELSE sign_count END, \
         backup_state = $2, last_used_at = $3 WHERE id = $4 AND account_id = $5 \
         AND ($1 > sign_count OR ($1 = 0 AND sign_count = 0))",
    )
    .bind(i64::from(used.sign_count))
    .bind(used.backup_state)
    .bind(ms(now))
    .bind(used.passkey_id.as_str())
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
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

    pub(super) async fn find_staff_passkey_impl(
        &self,
        credential_id: &[u8],
    ) -> StorageResult<Option<(StaffPasskey, StaffAccount)>> {
        let mut conn = self.pool.acquire().await?;
        let sql = format!("SELECT {PASSKEY_COLS} FROM staff_passkeys p WHERE p.credential_id = $1");
        let row = sqlx::query(&sql)
            .bind(credential_id)
            .fetch_optional(&mut *conn)
            .await?;
        let Some(passkey) = row.as_ref().map(passkey_from_row).transpose()? else {
            return Ok(None);
        };
        let account =
            fetch_account(&mut conn, self.dialect, "id", &passkey.account_id, false).await?;
        Ok(account.map(|account| (passkey, account)))
    }

    pub(super) async fn list_staff_passkeys_impl(
        &self,
        account_id: &str,
    ) -> StorageResult<Vec<StaffPasskey>> {
        let sql = format!(
            "SELECT {PASSKEY_COLS} FROM staff_passkeys p WHERE p.account_id = $1 \
             ORDER BY p.created_at ASC, p.id{} ASC",
            self.dialect.collate_c()
        );
        let rows = sqlx::query(&sql)
            .bind(account_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(passkey_from_row).collect()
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

    pub(super) async fn record_staff_login_success_impl(
        &self,
        account_id: &str,
        success: StaffLoginSuccess,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("record_staff_login_success").await?;
        let result = success_tx(w.conn(), account_id, &success, now).await;
        match w.finish(result).await {
            // The account row was written before the passkey refused: the
            // rollback took it back, so nothing changed.
            Err(StorageError::PasskeyRefused) => Ok(false),
            other => other,
        }
    }

    pub(super) async fn refresh_dev_staff_passphrase_impl(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        enrollment_expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("refresh_dev_staff_passphrase").await?;
        let result = refresh_dev_tx(
            w.conn(),
            account_id,
            &passphrase,
            enrollment_expires_at,
            now,
        )
        .await;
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

    pub(super) async fn enroll_staff_passkey_impl(
        &self,
        account_id: &str,
        words_digest: &str,
        passkey: NewStaffPasskey,
        max_passkeys: u32,
        now: DateTime<Utc>,
    ) -> StorageResult<(StaffAccount, StaffPasskey)> {
        let mut w = self.begin_write("enroll_staff_passkey").await?;
        let result = enroll_tx(
            w.conn(),
            self.dialect,
            account_id,
            words_digest,
            &passkey,
            max_passkeys,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn add_staff_passkey_impl(
        &self,
        account_id: &str,
        expected_version: i64,
        step_up: StaffPasskeyUse,
        passkey: NewStaffPasskey,
        max_passkeys: u32,
        now: DateTime<Utc>,
    ) -> StorageResult<(StaffAccount, StaffPasskey)> {
        let mut w = self.begin_write("add_staff_passkey").await?;
        let result = add_tx(
            w.conn(),
            self.dialect,
            account_id,
            expected_version,
            &step_up,
            &passkey,
            max_passkeys,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn rename_staff_passkey_impl(
        &self,
        account_id: &str,
        passkey_id: &str,
        nickname: &str,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffPasskey> {
        let mut w = self.begin_write("rename_staff_passkey").await?;
        let result = rename_tx(
            w.conn(),
            self.dialect,
            account_id,
            passkey_id,
            nickname,
            actor,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn remove_staff_passkey_impl(
        &self,
        account_id: &str,
        passkey_id: &str,
        expected_version: Option<i64>,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        let mut w = self.begin_write("remove_staff_passkey").await?;
        let result = remove_tx(
            w.conn(),
            self.dialect,
            account_id,
            passkey_id,
            expected_version,
            actor,
            now,
        )
        .await;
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
         passphrase_iterations, enrollment_expires_at, webauthn_user_handle, credential_version, dev_seeded, \
         created_at, updated_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 1, $10, $11, $11, $12) ON CONFLICT (login_id) DO NOTHING",
    )
    .bind(id.as_str())
    .bind(new.login_id.as_str())
    .bind(new.display_name.as_str())
    .bind(new.role.as_str())
    .bind(StaffAccountStatus::Active.as_str())
    .bind(new.passphrase.digest.as_str())
    .bind(i64::from(new.passphrase.iterations))
    .bind(ms(new.enrollment_expires_at))
    .bind(generate_webauthn_user_handle())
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
    // An account with neither a passkey nor enrollment words that still
    // work (a development account a production start emptied, words that
    // expired) could not sign in: it is reset first, which issues words,
    // and enabled after.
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
        // The trail keeps the name past actions were shown under (the log
        // shows the current one): `<old>-><new>`, like the role change.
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
        // Only an ADMIN can be the representative's account: the mark goes
        // with the role (the server console sets it again when needed).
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
    // the recovery path for lost passkeys, and the operator holds the new
    // words.
    if actor.is_some() && is_active_admin(&account) {
        ensure_other_active_admin(&admins, account_id)?;
    }
    if digest_taken(conn, &passphrase.digest, account_id).await? {
        return Err(StorageError::PassphraseTaken);
    }
    sqlx::query("DELETE FROM staff_passkeys WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *conn)
        .await?;
    // The status and the WebAuthn user handle are kept (a DISABLED account
    // stays DISABLED until it is enabled; the next passkey replaces the
    // stale one on the holder's device). The public words of a development
    // account are gone with the reset: from here on it is an ordinary
    // account.
    sqlx::query(
        "UPDATE staff_accounts SET passphrase_digest = $1, passphrase_iterations = $2, \
         enrollment_expires_at = $3, dev_seeded = FALSE, credential_version = credential_version + 1, \
         updated_at = $4 WHERE id = $5",
    )
    .bind(passphrase.digest.as_str())
    .bind(i64::from(passphrase.iterations))
    .bind(ms(enrollment_expires_at))
    .bind(ms(now))
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::Reset,
        actor.map(|a| a.account_id.as_str()),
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
    // The sign-in decided on a row it read before the checks; the write
    // holds only if that row is still the one stored (same credential
    // version: no passkey removed, no reset, no role or status change).
    let done = sqlx::query(
        "UPDATE staff_accounts SET last_login_at = $1 WHERE id = $2 AND status = $3 \
         AND credential_version = $4",
    )
    .bind(ms(now))
    .bind(account_id)
    .bind(StaffAccountStatus::Active.as_str())
    .bind(success.credential_version)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Ok(false);
    }
    // Rolled back by the caller (and answered `false`) when the passkey is
    // gone or its counter went back since the sign-in read it.
    if !use_passkey(conn, account_id, &success.passkey, now).await? {
        return Err(StorageError::PasskeyRefused);
    }
    Ok(true)
}

async fn enroll_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    words_digest: &str,
    passkey: &NewStaffPasskey,
    max_passkeys: u32,
    now: DateTime<Utc>,
) -> StorageResult<(StaffAccount, StaffPasskey)> {
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .ok_or(StorageError::EnrollmentRefused)?;
    if !account.is_active() || account.passphrase_digest.as_deref() != Some(words_digest) {
        return Err(StorageError::EnrollmentRefused);
    }
    if !account.enrollment_open(now) {
        return Err(StorageError::EnrollmentExpired);
    }
    if count_passkeys(conn, account_id).await? >= i64::from(max_passkeys) {
        return Err(StorageError::PasskeyLimitReached);
    }
    let stored = insert_passkey(conn, account_id, passkey, now).await?;
    // The words are used up with the first passkey. A development account
    // keeps its public words, so every development run can enroll again (a
    // production start erases them and every passkey enrolled with them).
    let consumed = if account.dev_seeded {
        sqlx::query("UPDATE staff_accounts SET last_login_at = $1 WHERE id = $2")
            .bind(ms(now))
            .bind(account_id)
            .execute(&mut *conn)
            .await?
    } else {
        sqlx::query(
            "UPDATE staff_accounts SET passphrase_digest = NULL, passphrase_iterations = NULL, \
             enrollment_expires_at = NULL, last_login_at = $1, updated_at = $1 \
             WHERE id = $2 AND passphrase_digest = $3",
        )
        .bind(ms(now))
        .bind(account_id)
        .bind(words_digest)
        .execute(&mut *conn)
        .await?
    };
    if consumed.rows_affected() != 1 {
        return Err(StorageError::EnrollmentRefused);
    }
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::Enrolled,
        Some(account_id),
        Some(&passkey.nickname),
        now,
    )
    .await?;
    let account = fetch_account(conn, d, "id", account_id, false)
        .await?
        .ok_or(StorageError::NotFound)?;
    Ok((account, stored))
}

#[allow(clippy::too_many_arguments)]
async fn add_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    expected_version: i64,
    step_up: &StaffPasskeyUse,
    passkey: &NewStaffPasskey,
    max_passkeys: u32,
    now: DateTime<Utc>,
) -> StorageResult<(StaffAccount, StaffPasskey)> {
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .filter(StaffAccount::is_active)
        .ok_or(StorageError::NotFound)?;
    if account.credential_version != expected_version {
        return Err(StorageError::Conflict(
            "staff_accounts.credential_version".into(),
        ));
    }
    if !use_passkey(conn, account_id, step_up, now).await? {
        return Err(StorageError::PasskeyRefused);
    }
    if count_passkeys(conn, account_id).await? >= i64::from(max_passkeys) {
        return Err(StorageError::PasskeyLimitReached);
    }
    let stored = insert_passkey(conn, account_id, passkey, now).await?;
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::PasskeyAdded,
        Some(account_id),
        Some(&passkey.nickname),
        now,
    )
    .await?;
    let account = fetch_account(conn, d, "id", account_id, false)
        .await?
        .ok_or(StorageError::NotFound)?;
    Ok((account, stored))
}

async fn rename_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    passkey_id: &str,
    nickname: &str,
    actor: Option<&StaffActor>,
    now: DateTime<Utc>,
) -> StorageResult<StaffPasskey> {
    fetch_account(conn, d, "id", account_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    let passkey = fetch_passkey(conn, d, account_id, passkey_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if passkey.nickname == nickname {
        return Ok(passkey);
    }
    sqlx::query("UPDATE staff_passkeys SET nickname = $1 WHERE id = $2 AND account_id = $3")
        .bind(nickname)
        .bind(passkey_id)
        .bind(account_id)
        .execute(&mut *conn)
        .await?;
    let detail = format!("{}->{nickname}", passkey.nickname);
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::PasskeyRenamed,
        actor.map(|a| a.account_id.as_str()),
        Some(&detail),
        now,
    )
    .await?;
    Ok(StaffPasskey {
        nickname: nickname.to_owned(),
        ..passkey
    })
}

async fn remove_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    passkey_id: &str,
    expected_version: Option<i64>,
    actor: Option<&StaffActor>,
    now: DateTime<Utc>,
) -> StorageResult<StaffAccount> {
    let account = fetch_account(conn, d, "id", account_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if expected_version.is_some_and(|v| account.credential_version != v) {
        return Err(StorageError::Conflict(
            "staff_accounts.credential_version".into(),
        ));
    }
    let passkey = fetch_passkey(conn, d, account_id, passkey_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    // The holder never locks themselves out: the last passkey goes only by
    // an admin's hand (or a reset), which issues the way back in.
    if is_self(actor, account_id) {
        if !account.is_active() {
            return Err(StorageError::NotFound);
        }
        if count_passkeys(conn, account_id).await? <= 1 {
            return Err(StorageError::LastPasskey);
        }
    }
    sqlx::query("DELETE FROM staff_passkeys WHERE id = $1 AND account_id = $2")
        .bind(passkey_id)
        .bind(account_id)
        .execute(&mut *conn)
        .await?;
    // Every session of the account ends (whoever held the passkey may have
    // signed in with it).
    sqlx::query(
        "UPDATE staff_accounts SET credential_version = credential_version + 1, updated_at = $1 WHERE id = $2",
    )
    .bind(ms(now))
    .bind(account_id)
    .execute(&mut *conn)
    .await?;
    insert_staff_event(
        conn,
        account_id,
        StaffEventAction::PasskeyRemoved,
        actor.map(|a| a.account_id.as_str()),
        Some(&passkey.nickname),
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
    enrollment_expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    // Only a row that still is a development account, and never onto a
    // digest another account already holds. The same digest again re-arms
    // the expiry.
    let done = sqlx::query(
        "UPDATE staff_accounts SET passphrase_digest = $1, passphrase_iterations = $2, \
         enrollment_expires_at = $3, updated_at = $4 WHERE id = $5 AND dev_seeded = TRUE \
         AND NOT EXISTS (SELECT 1 FROM staff_accounts o WHERE o.passphrase_digest = $1 AND o.id <> $5)",
    )
    .bind(passphrase.digest.as_str())
    .bind(i64::from(passphrase.iterations))
    .bind(ms(enrollment_expires_at))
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
    // Every development account that is ACTIVE or still holds a credential
    // (one disabled earlier keeps its public words and passkeys until now).
    let sql = format!(
        "SELECT a.id, a.status FROM staff_accounts a WHERE a.dev_seeded = TRUE AND (a.status = $1 \
         OR a.passphrase_digest IS NOT NULL \
         OR EXISTS (SELECT 1 FROM staff_passkeys k WHERE k.account_id = a.id)) \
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
        // The public words and every passkey enrolled with them are erased
        // with the disable and every token of the account dies: enabling it
        // later is refused until a reset issues words nobody else knows.
        sqlx::query("DELETE FROM staff_passkeys WHERE account_id = $1")
            .bind(id.as_str())
            .execute(&mut *conn)
            .await?;
        sqlx::query(
            "UPDATE staff_accounts SET status = $1, passphrase_digest = NULL, passphrase_iterations = NULL, \
             enrollment_expires_at = NULL, credential_version = credential_version + 1, updated_at = $2 \
             WHERE id = $3",
        )
        .bind(StaffAccountStatus::Disabled.as_str())
        .bind(ms(now))
        .bind(id.as_str())
        .execute(&mut *conn)
        .await?;
        if status != StaffAccountStatus::Active {
            // Already disabled: only its leftover credentials went.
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
