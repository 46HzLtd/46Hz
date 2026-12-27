//! Pillar A — one opaque session per device (`user_sessions`, migration 0002).
//!
//! Only SHA-256 digests of the session tokens are stored. Lookups are plain
//! reads; `last_seen_at` is rewritten at most once per
//! [`SESSION_TOUCH_INTERVAL_SECONDS`] so an authenticated request does not
//! take the write lock every time.

use chrono::{DateTime, Duration, Utc};
use hz_core::User;
use sqlx::any::AnyRow;

use super::{Conn, Dialect, RowExt, SqlStorage, USER_COLS, ms, user_from_row};
use crate::engine::{
    SESSION_TOUCH_INTERVAL_SECONDS, SessionClient, StaffTokenRevocation, UserSession,
};
use crate::error::{StorageError, StorageResult};

const SESSION_COLS: &str = "s.token_hash AS s_token_hash, s.user_id AS s_user_id, s.client AS s_client, \
     s.created_at AS s_created_at, s.last_seen_at AS s_last_seen_at";

fn session_from_row(row: &AnyRow) -> StorageResult<UserSession> {
    Ok(UserSession {
        token_hash: row.text("s_token_hash")?,
        user_id: row.text("s_user_id")?,
        client: row.wire("s_client")?,
        created_at: row.ts("s_created_at")?,
        last_seen_at: row.ts("s_last_seen_at")?,
    })
}

pub(super) fn required_hash(token_hash: &str) -> StorageResult<&str> {
    let trimmed = token_hash.trim();
    if trimmed.is_empty() {
        Err(StorageError::validation("tokenHash", "required"))
    } else {
        Ok(trimmed)
    }
}

/// Inserts one session row inside the caller's write transaction. An unknown
/// user is `NotFound` (foreign key), a digest already in use is `Conflict`.
pub(crate) async fn insert_session(
    conn: &mut Conn,
    user_id: &str,
    token_hash: &str,
    client: SessionClient,
    now: DateTime<Utc>,
) -> StorageResult<UserSession> {
    let token_hash = required_hash(token_hash)?;
    sqlx::query(
        "INSERT INTO user_sessions (token_hash, user_id, created_at, last_seen_at, client) \
         VALUES ($1, $2, $3, $3, $4)",
    )
    .bind(token_hash)
    .bind(user_id)
    .bind(ms(now))
    .bind(client.as_str())
    .execute(&mut *conn)
    .await?;
    // A live session again: the mailbox is no longer counting towards the
    // deletion of its letters (`StorageEngine::delete_expired_mailbox_letters`).
    sqlx::query(
        "UPDATE users SET sessions_expired_at = NULL WHERE id = $1 AND sessions_expired_at IS NOT NULL",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    Ok(UserSession {
        token_hash: token_hash.to_owned(),
        user_id: user_id.to_owned(),
        client,
        created_at: now,
        last_seen_at: now,
    })
}

/// Holds `user_sessions` against concurrent writers until the caller's
/// transaction ends (PostgreSQL only; SQLite serializes every writer already),
/// so its statements see every committed session and a session being created
/// meanwhile waits for it.
pub(crate) async fn hold_sessions_steady(conn: &mut Conn, dialect: Dialect) -> StorageResult<()> {
    if dialect == Dialect::Postgres {
        sqlx::query("LOCK TABLE user_sessions IN SHARE MODE")
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Daemon 3's stamp pass inside the caller's write transaction.
async fn mark_sessionless_mailboxes_tx(
    conn: &mut Conn,
    dialect: Dialect,
    now: DateTime<Utc>,
) -> StorageResult<u64> {
    // READ COMMITTED would otherwise stamp a mailbox that is being reopened,
    // leaving a session and a stamp together.
    hold_sessions_steady(conn, dialect).await?;
    // A stamp left on a mailbox that has a session again goes: the count
    // starts afresh when that session ends.
    sqlx::query(
        "UPDATE users SET sessions_expired_at = NULL WHERE sessions_expired_at IS NOT NULL \
         AND EXISTS (SELECT 1 FROM user_sessions s WHERE s.user_id = users.id)",
    )
    .execute(&mut *conn)
    .await?;
    // A counselor's row never has a session and is not a mailbox.
    let done = sqlx::query(
        "UPDATE users SET sessions_expired_at = $1 WHERE sessions_expired_at IS NULL \
         AND kind = 'PERSON' \
         AND NOT EXISTS (SELECT 1 FROM user_sessions s WHERE s.user_id = users.id)",
    )
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected())
}

/// Revokes every session of `user_id` inside the caller's transaction.
pub(crate) async fn delete_user_sessions(conn: &mut Conn, user_id: &str) -> StorageResult<u64> {
    let done = sqlx::query("DELETE FROM user_sessions WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    Ok(done.rows_affected())
}

impl SqlStorage {
    pub(super) async fn create_session_impl(
        &self,
        user_id: &str,
        token_hash: &str,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<UserSession> {
        required_hash(token_hash)?;
        let mut w = self.begin_write("create_session").await?;
        let result = insert_session(w.conn(), user_id, token_hash, client, now).await;
        w.finish(result).await
    }

    pub(super) async fn resolve_session_impl(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<(User, UserSession)>> {
        self.resolve_with_idle_limit(token_hash, now, None).await
    }

    pub(super) async fn resolve_active_session_impl(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        max_idle: Duration,
    ) -> StorageResult<Option<(User, UserSession)>> {
        self.resolve_with_idle_limit(token_hash, now, Some(max_idle))
            .await
    }

    async fn resolve_with_idle_limit(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        max_idle: Option<Duration>,
    ) -> StorageResult<Option<(User, UserSession)>> {
        let token_hash = token_hash.trim();
        if token_hash.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {USER_COLS}, {SESSION_COLS} FROM user_sessions s \
             JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(token_hash)
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        let user = user_from_row(&row)?;
        let mut session = session_from_row(&row)?;
        if let Some(max_idle) = max_idle
            && session.last_seen_at < now - max_idle
        {
            // Idle too long: refused and never touched back to life, but not
            // deleted here. `now` is the request's wall clock, which may have
            // jumped ahead; the purge daemon deletes it by the time it keeps
            // (hz_scheduler::kept_time), so a session refused while the clock
            // was wrong works again once it is put right.
            return Ok(None);
        }
        let threshold = now - Duration::seconds(SESSION_TOUCH_INTERVAL_SECONDS);
        if session.last_seen_at <= threshold {
            match self.touch_session(token_hash, now, threshold).await {
                Ok(true) => session.last_seen_at = now,
                Ok(false) => {}
                // Best effort: a failed touch never fails the request.
                Err(error) => tracing::debug!(%error, "session touch skipped"),
            }
        }
        Ok(Some((user, session)))
    }

    /// Compare-and-set so concurrent requests of one device write once.
    async fn touch_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        threshold: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("touch_session").await?;
        let result = sqlx::query(
            "UPDATE user_sessions SET last_seen_at = $1 WHERE token_hash = $2 AND last_seen_at <= $3",
        )
        .bind(ms(now))
        .bind(token_hash)
        .bind(ms(threshold))
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn revoke_session_impl(&self, token_hash: &str) -> StorageResult<bool> {
        let token_hash = token_hash.trim();
        if token_hash.is_empty() {
            return Ok(false);
        }
        let mut w = self.begin_write("revoke_session").await?;
        let result = sqlx::query("DELETE FROM user_sessions WHERE token_hash = $1")
            .bind(token_hash)
            .execute(w.conn())
            .await
            .map(|done| done.rows_affected() > 0)
            .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn purge_idle_sessions_impl(
        &self,
        idle_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let mut w = self.begin_write("purge_idle_sessions").await?;
        let result = sqlx::query("DELETE FROM user_sessions WHERE last_seen_at < $1")
            .bind(ms(idle_before))
            .execute(w.conn())
            .await
            .map(|done| done.rows_affected())
            .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn mark_sessionless_mailboxes_impl(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let mut w = self.begin_write("mark_sessionless_mailboxes").await?;
        let result = mark_sessionless_mailboxes_tx(w.conn(), self.dialect, now).await;
        w.finish(result).await
    }

    pub(super) async fn revoke_all_sessions_impl(&self, user_id: &str) -> StorageResult<u64> {
        let mut w = self.begin_write("revoke_all_sessions").await?;
        let result = delete_user_sessions(w.conn(), user_id).await;
        w.finish(result).await
    }

    pub(super) async fn revoke_staff_token_impl(
        &self,
        token_digest: &str,
        expires_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        let token_digest = required_hash(token_digest)?;
        let mut w = self.begin_write("revoke_staff_token").await?;
        // The token's expiry is fixed: a second logout of it changes nothing.
        let result = sqlx::query(
            "INSERT INTO staff_token_revocations (token_digest, expires_at) VALUES ($1, $2) \
             ON CONFLICT (token_digest) DO NOTHING",
        )
        .bind(token_digest)
        .bind(ms(expires_at))
        .execute(w.conn())
        .await
        .map(|_| ())
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn list_staff_token_revocations_impl(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffTokenRevocation>> {
        let rows = sqlx::query(
            "SELECT token_digest, expires_at FROM staff_token_revocations \
             WHERE expires_at > $1 ORDER BY expires_at ASC, token_digest ASC",
        )
        .bind(ms(now))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(StaffTokenRevocation {
                    token_digest: row.text("token_digest")?,
                    expires_at: row.ts("expires_at")?,
                })
            })
            .collect()
    }

    pub(super) async fn purge_staff_token_revocations_impl(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let mut w = self.begin_write("purge_staff_token_revocations").await?;
        // The idle state of a token goes with the token too.
        let mut result = sqlx::query("DELETE FROM staff_sessions WHERE expires_at <= $1")
            .bind(ms(now))
            .execute(w.conn())
            .await
            .map(|_| 0)
            .map_err(StorageError::from);
        if result.is_ok() {
            result = sqlx::query("DELETE FROM staff_token_revocations WHERE expires_at <= $1")
                .bind(ms(now))
                .execute(w.conn())
                .await
                .map(|done| done.rows_affected())
                .map_err(StorageError::from);
        }
        w.finish(result).await
    }

    pub(super) async fn list_sessions_impl(
        &self,
        user_id: &str,
    ) -> StorageResult<Vec<UserSession>> {
        let sql = format!(
            "SELECT {SESSION_COLS} FROM user_sessions s WHERE s.user_id = $1 \
             ORDER BY s.created_at DESC, s.token_hash DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(session_from_row).collect()
    }
}
