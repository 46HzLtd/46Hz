//! Daemon 1 — Schumann delayed-delivery dispatch. Each matured row is handed
//! out exactly once: rows are claimed with `FOR UPDATE SKIP LOCKED` on
//! Postgres (serialized writer on SQLite) and the `dispatched_at IS NULL`
//! guard on the stamping UPDATE.
//!
//! Letters are handed out at any risk level and in either pool, together with
//! the risk level and the pool read under the same row lock; the caller
//! (hz-scheduler) publishes `letter.available` only for peer-visible ones
//! (`PEER`, NORMAL): a counselor-pool letter is never announced to peers. Moderation
//! clears `dispatched_at` again when an APPROVED letter's risk returns to
//! NORMAL, so a letter cleared after maturing is still announced.

use chrono::{DateTime, Utc};

use super::{Conn, Dialect, RowExt, SqlStorage, limit_or, ms};
use crate::engine::{LetterDispatch, ReplyDispatch};
use crate::error::StorageResult;

const DEFAULT_BATCH: u32 = 100;
const MAX_BATCH: u32 = 1000;

impl SqlStorage {
    pub(super) async fn take_due_letter_dispatches_impl(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<LetterDispatch>> {
        let mut w = self.begin_write("take_due_letter_dispatches").await?;
        let result = letters_tx(w.conn(), self.dialect, now, limit).await;
        w.finish(result).await
    }

    pub(super) async fn take_due_reply_dispatches_impl(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReplyDispatch>> {
        let mut w = self.begin_write("take_due_reply_dispatches").await?;
        let result = replies_tx(w.conn(), self.dialect, now, limit).await;
        w.finish(result).await
    }
}

async fn letters_tx(
    conn: &mut Conn,
    d: Dialect,
    now: DateTime<Utc>,
    limit: u32,
) -> StorageResult<Vec<LetterDispatch>> {
    let sql = format!(
        "SELECT l.id, l.author_id, l.available_at, l.risk_level, l.pool FROM letters l \
         WHERE l.status = 'APPROVED' AND l.mask_state = 'FULL' AND l.dispatched_at IS NULL AND l.available_at <= $1 \
         ORDER BY l.available_at ASC, l.id ASC LIMIT $2{}",
        d.skip_locked_of("l")
    );
    let rows = sqlx::query(&sql)
        .bind(ms(now))
        .bind(limit_or(limit, DEFAULT_BATCH, MAX_BATCH))
        .fetch_all(&mut *conn)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let letter_id = row.text("id")?;
        let done = sqlx::query(
            "UPDATE letters SET dispatched_at = $1 WHERE id = $2 AND dispatched_at IS NULL",
        )
        .bind(ms(now))
        .bind(letter_id.as_str())
        .execute(&mut *conn)
        .await?;
        if done.rows_affected() == 1 {
            out.push(LetterDispatch {
                letter_id,
                author_id: row.text("author_id")?,
                available_at: row.ts("available_at")?,
                risk_level: row.wire("risk_level")?,
                pool: row.wire("pool")?,
            });
        }
    }
    Ok(out)
}

async fn replies_tx(
    conn: &mut Conn,
    d: Dialect,
    now: DateTime<Utc>,
    limit: u32,
) -> StorageResult<Vec<ReplyDispatch>> {
    let sql = format!(
        "SELECT r.id, r.letter_id, l.author_id, r.delivered_at FROM replies r JOIN letters l ON l.id = r.letter_id \
         WHERE r.status = 'APPROVED' AND r.mask_state = 'FULL' AND r.dispatched_at IS NULL AND r.delivered_at IS NOT NULL \
         AND r.delivered_at <= $1 ORDER BY r.delivered_at ASC, r.id ASC LIMIT $2{}",
        d.skip_locked_of("r")
    );
    let rows = sqlx::query(&sql)
        .bind(ms(now))
        .bind(limit_or(limit, DEFAULT_BATCH, MAX_BATCH))
        .fetch_all(&mut *conn)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let reply_id = row.text("id")?;
        let done = sqlx::query(
            "UPDATE replies SET dispatched_at = $1 WHERE id = $2 AND dispatched_at IS NULL",
        )
        .bind(ms(now))
        .bind(reply_id.as_str())
        .execute(&mut *conn)
        .await?;
        if done.rows_affected() == 1 {
            out.push(ReplyDispatch {
                reply_id,
                letter_id: row.text("letter_id")?,
                letter_author_id: row.text("author_id")?,
                delivered_at: row.ts("delivered_at")?,
            });
        }
    }
    Ok(out)
}
