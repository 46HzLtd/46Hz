//! Wrong codes at the staff sign-in that takes the code of an authenticator
//! app alone (migration 0027), and the browsers staff signed in on lately. One
//! row per wrong code: how many there are decides which connection has to give
//! the three words first ([`StaffCodeBan`]).
//!
//! A try is counted as wrong *before* its code is looked at and taken back
//! when it was right ([`SqlStorage::begin_staff_code_try_impl`]), one try
//! after the other: neither requests that arrive together, nor a connection
//! dropped in between, nor a second server on the same database gets a guess
//! that is not counted.

use chrono::{DateTime, Utc};
use hz_core::new_id;

use super::{Conn, Dialect, RowExt, SqlStorage, ms};
use crate::engine::{
    StaffCodeBan, StaffCodeBanEntry, StaffCodeBanKind, StaffCodeBans, StaffCodeLimits,
    StaffCodeTry, StaffCodeTryBegun,
};
use crate::error::{StorageError, StorageResult};

/// Serializes the tries on Postgres (`pg_advisory_xact_lock`); the embedded
/// engine has a single writer.
const PG_TRY_LOCK_KEY: i64 = 46_046_048;

/// Bans of each kind an admin's list reads.
const MAX_LISTED: i64 = 200;

/// Wrong codes on a browser. A sign-in takes them off it ([`signed_in_tx`]),
/// so these are the ones in a row.
const ON_DEVICE: &str =
    "SELECT COUNT(*) AS n FROM staff_wrong_codes WHERE at > $1 AND device_id = $2";
/// Wrong codes on the browsers of an account.
const OF_ACCOUNT: &str =
    "SELECT COUNT(*) AS n FROM staff_wrong_codes WHERE at > $1 AND account_id = $2";
/// Wrong codes from an address that are nobody's.
const FROM_ADDRESS: &str = "SELECT COUNT(*) AS n FROM staff_wrong_codes \
     WHERE at > $1 AND address_id = $2 AND account_id IS NULL";
/// Wrong codes that are nobody's, from everywhere.
const NOBODYS: &str =
    "SELECT COUNT(*) AS n FROM staff_wrong_codes WHERE at > $1 AND account_id IS NULL";

async fn one_try_at_a_time(conn: &mut Conn, d: Dialect) -> StorageResult<()> {
    if d == Dialect::Postgres {
        // The next statements then see what the previous try committed (READ
        // COMMITTED).
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PG_TRY_LOCK_KEY)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

async fn number(
    conn: &mut Conn,
    sql: &str,
    since: DateTime<Utc>,
    id: Option<&str>,
) -> StorageResult<i64> {
    let query = sqlx::query(sql).bind(ms(since));
    let query = match id {
        Some(id) => query.bind(id),
        None => query,
    };
    query.fetch_one(&mut *conn).await?.int("n")
}

/// Who signed in on a browser lately and still may, whoever did last first.
async fn known_on(
    conn: &mut Conn,
    device_id: &str,
    since: DateTime<Utc>,
) -> StorageResult<Vec<String>> {
    sqlx::query(
        "SELECT k.account_id FROM staff_known_browsers k \
         JOIN staff_accounts a ON a.id = k.account_id \
         WHERE k.device_id = $1 AND k.last_at > $2 AND a.status = 'ACTIVE' \
         ORDER BY k.last_at DESC, k.account_id ASC",
    )
    .bind(device_id)
    .bind(ms(since))
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|row| row.text("account_id"))
    .collect()
}

/// How a connection stands: whose wrong codes the next one would be, or what
/// keeps it from trying.
enum Standing {
    /// These signed in on this browser lately, whoever did last first: the
    /// next wrong code is that one's.
    Theirs(Vec<String>),
    /// Nobody known: the next one counts for the address and in total.
    Nobody,
    Banned(StaffCodeBan),
}

async fn standing(
    conn: &mut Conn,
    who: &StaffCodeTry,
    limits: StaffCodeLimits,
) -> StorageResult<Standing> {
    let since = limits.since;
    let here = known_on(conn, &who.device_id, since).await?;
    if number(conn, ON_DEVICE, since, Some(&who.device_id)).await? >= i64::from(limits.device) {
        return Ok(Standing::Banned(StaffCodeBan::Device));
    }
    // A staff member must not sign in and guess in turns: beyond the total
    // their browsers count like anybody's.
    if let Some(last) = here.first()
        && number(conn, OF_ACCOUNT, since, Some(last)).await? < i64::from(limits.total)
    {
        return Ok(Standing::Theirs(here));
    }
    let from_here = number(conn, FROM_ADDRESS, since, Some(&who.address_id)).await?;
    if from_here >= i64::from(limits.address) {
        return Ok(Standing::Banned(StaffCodeBan::Address));
    }
    if number(conn, NOBODYS, since, None).await? >= i64::from(limits.total) {
        return Ok(Standing::Banned(StaffCodeBan::Total));
    }
    Ok(Standing::Nobody)
}

async fn begin_tx(
    conn: &mut Conn,
    d: Dialect,
    who: &StaffCodeTry,
    limits: StaffCodeLimits,
    now: DateTime<Utc>,
) -> StorageResult<Result<StaffCodeTryBegun, StaffCodeBan>> {
    one_try_at_a_time(conn, d).await?;
    let accounts = match standing(conn, who, limits).await? {
        Standing::Banned(ban) => return Ok(Err(ban)),
        Standing::Theirs(accounts) => accounts,
        Standing::Nobody => Vec::new(),
    };
    let id = new_id();
    sqlx::query(
        "INSERT INTO staff_wrong_codes (id, device_id, address_id, account_id, at) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id.as_str())
    .bind(who.device_id.as_str())
    .bind(who.address_id.as_str())
    .bind(accounts.first().map(String::as_str))
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    Ok(Ok(StaffCodeTryBegun { id, accounts }))
}

async fn signed_in_tx(
    conn: &mut Conn,
    d: Dialect,
    (device_id, next_device_id): (&str, &str),
    account_id: &str,
    limits: StaffCodeLimits,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    one_try_at_a_time(conn, d).await?;
    // Whoever signs in had mistyped before: those wrong codes are theirs, not
    // the address's, as long as an honest person could have made them.
    let sql = "SELECT COUNT(*) AS n FROM staff_wrong_codes \
               WHERE at > $1 AND device_id = $2 AND account_id IS NULL";
    let before = number(conn, sql, limits.since, Some(device_id)).await?;
    let theirs = number(conn, OF_ACCOUNT, limits.since, Some(account_id)).await?;
    if before > 0 && before + theirs <= i64::from(limits.total) {
        sqlx::query(
            "UPDATE staff_wrong_codes SET account_id = $1 \
             WHERE device_id = $2 AND account_id IS NULL",
        )
        .bind(account_id)
        .bind(device_id)
        .execute(&mut *conn)
        .await?;
    }
    // Its count starts again, and nobody has the old id any more.
    sqlx::query("UPDATE staff_wrong_codes SET device_id = '' WHERE device_id = $1")
        .bind(device_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE staff_known_browsers SET device_id = $1 WHERE device_id = $2")
        .bind(next_device_id)
        .bind(device_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO staff_known_browsers (device_id, account_id, last_at) VALUES ($1, $2, $3) \
         ON CONFLICT (device_id, account_id) DO UPDATE SET last_at = excluded.last_at",
    )
    .bind(next_device_id)
    .bind(account_id)
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The browsers of an account are not known any more: after a reset (a lost
/// device) and once it is disabled. Its wrong codes stay counted.
pub(super) async fn forget_browsers(conn: &mut Conn, account_id: &str) -> StorageResult<()> {
    sqlx::query("DELETE FROM staff_known_browsers WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

impl SqlStorage {
    pub(super) async fn staff_code_ban_impl(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
    ) -> StorageResult<Option<StaffCodeBan>> {
        let mut conn = self.pool.acquire().await?;
        Ok(match standing(&mut conn, who, limits).await? {
            Standing::Banned(ban) => Some(ban),
            Standing::Theirs(_) | Standing::Nobody => None,
        })
    }

    pub(super) async fn begin_staff_code_try_impl(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<Result<StaffCodeTryBegun, StaffCodeBan>> {
        let mut w = self.begin_write("begin_staff_code_try").await?;
        let result = begin_tx(w.conn(), self.dialect, who, limits, now).await;
        w.finish(result).await
    }

    pub(super) async fn take_back_staff_code_try_impl(&self, id: &str) -> StorageResult<()> {
        let mut w = self.begin_write("take_back_staff_code_try").await?;
        let result = sqlx::query("DELETE FROM staff_wrong_codes WHERE id = $1")
            .bind(id)
            .execute(w.conn())
            .await
            .map(|_| ())
            .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn staff_signed_in_on_impl(
        &self,
        device_id: &str,
        next_device_id: &str,
        account_id: &str,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        let mut w = self.begin_write("staff_signed_in_on").await?;
        let devices = (device_id, next_device_id);
        let result = signed_in_tx(w.conn(), self.dialect, devices, account_id, limits, now).await;
        w.finish(result).await
    }

    pub(super) async fn is_staff_browser_known_impl(
        &self,
        device_id: &str,
        since: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut conn = self.pool.acquire().await?;
        Ok(!known_on(&mut conn, device_id, since).await?.is_empty())
    }

    pub(super) async fn list_staff_code_bans_impl(
        &self,
        limits: StaffCodeLimits,
    ) -> StorageResult<StaffCodeBans> {
        let mut conn = self.pool.acquire().await?;
        let mut bans = StaffCodeBans {
            wrong: number(&mut conn, NOBODYS, limits.since, None).await?,
            entries: Vec::new(),
        };
        let of = |column: &str, which: &str| {
            format!(
                "SELECT w.{column} AS id, COUNT(*) AS n, MAX(w.at) AS last_at \
                 FROM staff_wrong_codes w WHERE w.at > $1 AND {which} \
                 GROUP BY w.{column} HAVING COUNT(*) >= $2 \
                 ORDER BY MAX(w.at) DESC, w.{column} ASC LIMIT $3"
            )
        };
        for (kind, sql, most) in [
            (
                StaffCodeBanKind::Address,
                of("address_id", "w.account_id IS NULL AND w.address_id <> ''"),
                limits.address,
            ),
            (
                StaffCodeBanKind::Device,
                of("device_id", "w.device_id <> ''"),
                limits.device,
            ),
            (
                StaffCodeBanKind::Account,
                of("account_id", "w.account_id IS NOT NULL"),
                limits.total,
            ),
        ] {
            let rows = sqlx::query(&sql)
                .bind(ms(limits.since))
                .bind(i64::from(most))
                .bind(MAX_LISTED)
                .fetch_all(&mut *conn)
                .await?;
            for row in rows {
                bans.entries.push(StaffCodeBanEntry {
                    kind,
                    id: row.text("id")?,
                    wrong: row.int("n")?,
                    last_at: row.ts("last_at")?,
                });
            }
        }
        Ok(bans)
    }

    pub(super) async fn lift_staff_code_ban_impl(
        &self,
        ban: Option<(StaffCodeBanKind, &str)>,
    ) -> StorageResult<u64> {
        // What is lifted still counts in total: it is only no longer held
        // against that address or browser.
        let (sql, id) = match ban {
            None => ("DELETE FROM staff_wrong_codes", None),
            Some((StaffCodeBanKind::Address, id)) => (
                "UPDATE staff_wrong_codes SET address_id = '' \
                 WHERE address_id = $1 AND account_id IS NULL",
                Some(id),
            ),
            Some((StaffCodeBanKind::Device, id)) => (
                "UPDATE staff_wrong_codes SET device_id = '' WHERE device_id = $1",
                Some(id),
            ),
            Some((StaffCodeBanKind::Account, id)) => (
                "DELETE FROM staff_wrong_codes WHERE account_id = $1",
                Some(id),
            ),
        };
        let mut w = self.begin_write("lift_staff_code_ban").await?;
        let query = sqlx::query(sql);
        let query = match id {
            Some(id) => query.bind(id),
            None => query,
        };
        let result = query
            .execute(w.conn())
            .await
            .map(|done| done.rows_affected())
            .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn purge_staff_wrong_codes_impl(
        &self,
        before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let mut w = self.begin_write("purge_staff_wrong_codes").await?;
        let result: StorageResult<u64> = async {
            let mut gone = 0;
            for sql in [
                "DELETE FROM staff_wrong_codes WHERE at <= $1",
                "DELETE FROM staff_known_browsers WHERE last_at <= $1",
            ] {
                gone += sqlx::query(sql)
                    .bind(ms(before))
                    .execute(w.conn())
                    .await?
                    .rows_affected();
            }
            Ok(gone)
        }
        .await;
        w.finish(result).await
    }
}
