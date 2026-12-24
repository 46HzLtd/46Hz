//! Sealed origin records (`origin_records`, migrations 0004 and 0007).
//!
//! One row per confirmed letter, per submitted reply and per passage comment,
//! inserted by the letter, reply and comment transactions through
//! [`insert_origin`]. The network origin, and the exact device model and OS
//! the client reported, are only inside `sealed` (crate `hz-seal`); nothing
//! here can read it. The clear columns are coarse (client kind, OS family).
//! Ordinary rows are deleted in short batches by daemon 3. A record or sealed
//! copy that an active preservation request covers is skipped by every purge
//! until the request ends; the purge marks it `hold_only`, and from then on
//! only the requests screen knows it: everybody else, the person above all,
//! is told what they would be told if it had been deleted.

use chrono::{DateTime, Utc};
use hz_core::moderation::troubling_reason::AUTOMATIC_REPLY_REASONS;
use hz_core::{OriginTargetType, OriginTier, OsFamily, SealState};
use sqlx::any::AnyRow;

use super::disclosure::{ORIGIN_HELD, SEALED_ITEM_HELD};
use super::{Conn, Dialect, RowExt, SqlStorage, limit_or, ms, trunc};
use crate::engine::{
    NewOriginRecord, OriginRecord, OriginStateCount, OriginStats, OriginSummary, SealedItemRecord,
};
use crate::error::{StorageError, StorageResult};

/// Review history `e` that outlives its period, for as long as each reason
/// lasts ([`crate::StorageEngine::purge_moderation_events`]). A record that
/// only a preservation request keeps is no reason of its own: the last branch
/// keeps the history of what the request covers.
const EVENT_NEEDED: &str = "( \
     (e.target_type = 'LETTER' AND EXISTS (SELECT 1 FROM letters l WHERE l.id = e.target_id \
         AND (l.risk_level IN ('HIGH', 'BLOCKED') OR l.status = 'REJECTED'))) \
     OR (e.target_type = 'REPLY' AND EXISTS (SELECT 1 FROM replies r WHERE r.id = e.target_id \
         AND r.status = 'REJECTED')) \
     OR (e.target_type = 'USER' AND EXISTS (SELECT 1 FROM users u WHERE u.id = e.target_id \
         AND u.suspended_at IS NOT NULL)) \
     OR EXISTS (SELECT 1 FROM origin_records o WHERE o.tier = 'TROUBLING' AND o.hold_only = FALSE \
         AND o.target_type = e.target_type AND o.target_id = e.target_id) \
     OR (e.target_type = 'USER' AND EXISTS (SELECT 1 FROM origin_records o \
         WHERE o.tier = 'TROUBLING' AND o.hold_only = FALSE AND o.user_id = e.target_id)) \
     OR EXISTS (SELECT 1 FROM sealed_items s \
         WHERE s.hold_only = FALSE AND e.target_id IN (s.id, s.letter_id, s.user_id)) \
     OR EXISTS (SELECT 1 FROM hold_items hi JOIN preservation_holds ph ON ph.id = hi.hold_id \
         WHERE ph.released_at IS NULL AND ( \
             (hi.target_type = e.target_type AND hi.target_id = e.target_id) \
             OR (hi.target_type = 'USER' AND hi.target_id IN ( \
                 SELECT l.author_id FROM letters l \
                     WHERE e.target_type = 'LETTER' AND l.id = e.target_id \
                 UNION ALL SELECT r.responder_id FROM replies r \
                     WHERE e.target_type = 'REPLY' AND r.id = e.target_id \
                 UNION ALL SELECT o.user_id FROM origin_records o \
                     WHERE o.target_type = e.target_type AND o.target_id = e.target_id)))))";

/// Rows deleted per purge transaction (each batch takes the writer briefly).
const PURGE_BATCH: i64 = 500;
const DEFAULT_LIST: u32 = 100;
const MAX_LIST: u32 = 1000;

const ORIGIN_COLS: &str = "o.id, o.target_type, o.target_id, o.user_id, o.collected_at, o.client, \
     o.os_family, o.seal_state, o.sealed, o.seal_signer, o.seal_recipients, \
     o.content_sha256, o.tier, o.troubling_since, o.troubling_reason";

const SEALED_ITEM_COLS: &str = "s.id, s.target_type, s.letter_id, s.user_id, s.troubling_since, \
     s.troubling_reason, s.sealed, s.seal_signer, s.seal_recipients, s.content_sha256, s.created_at, \
     s.raw_sealed";

pub(crate) fn whole_seconds(t: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(t.timestamp(), 0).unwrap_or_else(|| trunc(t))
}

pub(crate) fn recipients_text(recipients: &[String]) -> Option<String> {
    (!recipients.is_empty()).then(|| recipients.join(","))
}

pub(crate) fn recipients_from(raw: Option<String>) -> Vec<String> {
    raw.map(|text| {
        text.split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

fn origin_from_row(row: &AnyRow) -> StorageResult<OriginRecord> {
    Ok(OriginRecord {
        id: row.text("id")?,
        target_type: row.wire("target_type")?,
        target_id: row.text("target_id")?,
        user_id: row.text("user_id")?,
        collected_at: row.ts("collected_at")?,
        client: row.wire("client")?,
        os_family: row.opt_wire("os_family")?,
        seal_state: row.wire("seal_state")?,
        sealed: row.opt_text("sealed")?,
        seal_signer: row.opt_text("seal_signer")?,
        seal_recipients: recipients_from(row.opt_text("seal_recipients")?),
        content_sha256: row.text("content_sha256")?,
        tier: row.wire("tier")?,
        troubling_since: row.opt_ts("troubling_since")?,
        troubling_reason: row.opt_text("troubling_reason")?,
    })
}

fn sealed_item_from_row(row: &AnyRow) -> StorageResult<SealedItemRecord> {
    Ok(SealedItemRecord {
        id: row.text("id")?,
        target_type: row.wire("target_type")?,
        letter_id: row.text("letter_id")?,
        user_id: row.text("user_id")?,
        troubling_since: row.ts("troubling_since")?,
        troubling_reason: row.text("troubling_reason")?,
        sealed: row.text("sealed")?,
        seal_signer: row.opt_text("seal_signer")?,
        seal_recipients: recipients_from(row.opt_text("seal_recipients")?),
        content_sha256: row.text("content_sha256")?,
        created_at: row.ts("created_at")?,
        raw_sealed: row.opt_text("raw_sealed")?,
    })
}

/// The summary columns read by the admin views, under `prefix`.
pub(crate) fn summary_from_row(row: &AnyRow, prefix: &str) -> StorageResult<Option<OriginSummary>> {
    let Some(collected_at) = row.opt_ts(&format!("{prefix}collected_at"))? else {
        return Ok(None);
    };
    Ok(Some(OriginSummary {
        collected_at,
        client: row.wire(&format!("{prefix}client"))?,
        os_family: row.opt_wire(&format!("{prefix}os_family"))?,
        seal_state: row.wire(&format!("{prefix}seal_state"))?,
        tier: row.wire(&format!("{prefix}tier"))?,
        troubling_since: row.opt_ts(&format!("{prefix}troubling_since"))?,
        troubling_reason: row.opt_text(&format!("{prefix}troubling_reason"))?,
    }))
}

/// The origin columns [`summary_from_row`] reads, each built by `column`
/// (a correlated subquery or a joined column) and aliased under `prefix`.
pub(crate) fn summary_columns(prefix: &str, column: impl Fn(&str) -> String) -> String {
    [
        "collected_at",
        "client",
        "os_family",
        "seal_state",
        "tier",
        "troubling_since",
        "troubling_reason",
    ]
    .iter()
    .map(|name| format!("{} AS {prefix}{name}", column(name)))
    .collect::<Vec<_>>()
    .join(", ")
}

/// Inserts the origin row for `target_type`/`target_id` inside the caller's
/// write transaction (the letter, reply or comment insert it belongs to).
pub(crate) async fn insert_origin(
    conn: &mut Conn,
    target_type: OriginTargetType,
    target_id: &str,
    origin: &NewOriginRecord,
) -> StorageResult<()> {
    if (origin.seal_state == SealState::Sealed) != origin.sealed.is_some() {
        // `sealed` is present exactly when the state is SEALED.
        return Err(StorageError::validation("origin.sealed", "mismatch"));
    }
    sqlx::query(
        "INSERT INTO origin_records (id, target_type, target_id, user_id, collected_at, client, \
         os_family, seal_state, sealed, seal_signer, seal_recipients, content_sha256, tier) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(origin.id.as_str())
    .bind(target_type.as_str())
    .bind(target_id)
    .bind(origin.user_id.as_str())
    .bind(ms(origin.collected_at))
    .bind(origin.client.as_str())
    .bind(origin.os_family.map(OsFamily::as_str))
    .bind(origin.seal_state.as_str())
    .bind(origin.sealed.clone())
    .bind(origin.seal_signer.clone())
    .bind(recipients_text(&origin.seal_recipients))
    .bind(origin.content_sha256.as_str())
    .bind(OriginTier::Ordinary.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Promotes a target's `ORDINARY` origin record to `TROUBLING`, preserving the
/// first `troubling_since` and `troubling_reason` if already promoted and
/// silently succeeding when the record has already been purged, or would be
/// but for a preservation request.
pub(crate) async fn escalate_origin_to_troubling_tx(
    conn: &mut Conn,
    target_type: OriginTargetType,
    target_id: &str,
    now: DateTime<Utc>,
    troubling_reason: &str,
) -> StorageResult<()> {
    sqlx::query(
        "UPDATE origin_records \
         SET tier = $1, troubling_since = $2, troubling_reason = $3 \
         WHERE target_type = $4 AND target_id = $5 AND tier = $6 AND hold_only = FALSE",
    )
    .bind(OriginTier::Troubling.as_str())
    .bind(ms(now))
    .bind(troubling_reason)
    .bind(target_type.as_str())
    .bind(target_id)
    .bind(OriginTier::Ordinary.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// A human decision on a reply (a moderator's rejection, the author's report):
/// when the reply screen had already escalated the reply's origin on its own
/// ([`AUTOMATIC_REPLY_REASONS`]), the decision's `troubling_reason` replaces
/// the automatic one. The first `troubling_since` is kept (the record's own
/// retention does not grow). Without this the decision would not count for
/// the parent letter, which ignores automatic reasons (see
/// `earliest_troubling_origin_for_letter`), as it did before replies were
/// screened. Any other record is left alone.
pub(crate) async fn supersede_automatic_reply_reason_tx(
    conn: &mut Conn,
    reply_id: &str,
    troubling_reason: &str,
) -> StorageResult<()> {
    sqlx::query(
        "UPDATE origin_records SET troubling_reason = $1 \
         WHERE target_type = $2 AND target_id = $3 AND tier = $4 \
         AND troubling_reason IN ($5, $6)",
    )
    .bind(troubling_reason)
    .bind(OriginTargetType::Reply.as_str())
    .bind(reply_id)
    .bind(OriginTier::Troubling.as_str())
    .bind(AUTOMATIC_REPLY_REASONS[0])
    .bind(AUTOMATIC_REPLY_REASONS[1])
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Promotes every remaining `ORDINARY` origin record belonging to `user_id`
/// (letters, replies, comments) to `TROUBLING`, keeping existing troubling
/// timestamps/reasons unchanged, except that a reply origin the reply screen
/// escalated on its own takes this decision's reason (as in
/// [`supersede_automatic_reply_reason_tx`]).
pub(crate) async fn escalate_user_origins_tx(
    conn: &mut Conn,
    user_id: &str,
    now: DateTime<Utc>,
    troubling_reason: &str,
) -> StorageResult<()> {
    sqlx::query(
        "UPDATE origin_records SET troubling_reason = $1 \
         WHERE user_id = $2 AND target_type = $3 AND tier = $4 \
         AND troubling_reason IN ($5, $6)",
    )
    .bind(troubling_reason)
    .bind(user_id)
    .bind(OriginTargetType::Reply.as_str())
    .bind(OriginTier::Troubling.as_str())
    .bind(AUTOMATIC_REPLY_REASONS[0])
    .bind(AUTOMATIC_REPLY_REASONS[1])
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE origin_records \
         SET tier = $1, troubling_since = $2, troubling_reason = $3 \
         WHERE user_id = $4 AND tier = $5 AND hold_only = FALSE",
    )
    .bind(OriginTier::Troubling.as_str())
    .bind(ms(now))
    .bind(troubling_reason)
    .bind(user_id)
    .bind(OriginTier::Ordinary.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// What a purge leaves past its period: a preservation request covers it.
const MARK_HOLD_ONLY: [&str; 3] = [
    "UPDATE origin_records SET hold_only = TRUE \
     WHERE hold_only = FALSE AND tier = 'ORDINARY' AND collected_at < $1",
    "UPDATE origin_records SET hold_only = TRUE \
     WHERE hold_only = FALSE AND tier = 'TROUBLING' AND troubling_since < $1",
    "UPDATE sealed_items SET hold_only = TRUE \
     WHERE hold_only = FALSE AND troubling_since < $1",
];

impl SqlStorage {
    /// Marks what the purge just left past `before` ([`MARK_HOLD_ONLY`]). A
    /// request that ended in between leaves a marked row that nothing covers:
    /// the next purge deletes it.
    async fn mark_hold_only(&self, sql: &str, before: DateTime<Utc>) -> StorageResult<()> {
        let mut w = self.begin_write("mark_hold_only").await?;
        let result = sqlx::query(sql)
            .bind(ms(before))
            .execute(w.conn())
            .await
            .map(|_| ())
            .map_err(StorageError::from);
        w.finish(result).await
    }

    async fn purge_batched(
        &self,
        op: &'static str,
        sql: &str,
        tier: Option<OriginTier>,
        before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let mut total = 0u64;
        let cutoff = ms(before);
        loop {
            let mut w = self.begin_write(op).await?;
            let mut q = sqlx::query(sql);
            if let Some(tier) = tier {
                q = q.bind(tier.as_str());
            }
            let result = q
                .bind(cutoff)
                .bind(PURGE_BATCH)
                .execute(&mut *w.conn())
                .await
                .map(|r| r.rows_affected())
                .map_err(StorageError::from);
            let removed = w.finish(result).await?;
            total += removed;
            if removed < PURGE_BATCH as u64 {
                return Ok(total);
            }
        }
    }

    pub(crate) async fn purge_moderation_events_impl(
        &self,
        created_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let sql = format!(
            "DELETE FROM moderation_events WHERE id IN (SELECT e.id FROM moderation_events e \
             WHERE e.created_at < $1 AND NOT {EVENT_NEEDED} ORDER BY e.created_at LIMIT $2)"
        );
        self.purge_batched("purge_moderation_events", &sql, None, created_before)
            .await
    }

    pub(crate) async fn newest_activity_at_impl(&self) -> StorageResult<Option<DateTime<Utc>>> {
        // Each MAX is NULL on an empty table; the outer MAX skips NULLs.
        let row = sqlx::query(
            "SELECT MAX(t.at) AS at FROM ( \
             SELECT MAX(created_at) AS at FROM letters \
             UNION ALL SELECT MAX(last_seen_at) FROM user_sessions \
             UNION ALL SELECT MAX(created_at) FROM moderation_events \
             UNION ALL SELECT MAX(accessed_at) FROM staff_access_log) t",
        )
        .fetch_one(&self.pool)
        .await?;
        row.opt_int("at")?.map(super::from_ms).transpose()
    }

    pub(crate) async fn load_kept_time_impl(&self) -> StorageResult<Option<DateTime<Utc>>> {
        let row = sqlx::query("SELECT kept_at FROM scheduler_clock WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| row.int("kept_at").and_then(super::from_ms))
            .transpose()
    }

    pub(crate) async fn save_kept_time_impl(&self, kept_at: DateTime<Utc>) -> StorageResult<()> {
        let mut w = self.begin_write("save_kept_time").await?;
        let result = sqlx::query(
            "INSERT INTO scheduler_clock (id, kept_at) VALUES (1, $1) \
             ON CONFLICT (id) DO UPDATE SET kept_at = excluded.kept_at",
        )
        .bind(ms(kept_at))
        .execute(w.conn())
        .await
        .map(|_| ())
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(crate) async fn purge_origin_records_impl(
        &self,
        collected_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let gone = self
            .purge_batched(
                "purge_origin_records",
                &format!(
                    "DELETE FROM origin_records WHERE id IN (SELECT o.id FROM origin_records o \
                     WHERE o.tier = $1 AND (o.hold_only = TRUE OR o.collected_at < $2) \
                     AND NOT {ORIGIN_HELD} ORDER BY o.collected_at LIMIT $3)"
                ),
                Some(OriginTier::Ordinary),
                collected_before,
            )
            .await?;
        self.mark_hold_only(MARK_HOLD_ONLY[0], collected_before)
            .await?;
        Ok(gone)
    }

    pub(crate) async fn purge_troubling_origin_records_impl(
        &self,
        troubling_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let gone = self
            .purge_batched(
                "purge_troubling_origin_records",
                &format!(
                    "DELETE FROM origin_records WHERE id IN (SELECT o.id FROM origin_records o \
                     WHERE o.tier = $1 AND (o.hold_only = TRUE \
                     OR (o.troubling_since IS NOT NULL AND o.troubling_since < $2)) \
                     AND NOT {ORIGIN_HELD} ORDER BY o.troubling_since LIMIT $3)"
                ),
                Some(OriginTier::Troubling),
                troubling_before,
            )
            .await?;
        self.mark_hold_only(MARK_HOLD_ONLY[1], troubling_before)
            .await?;
        Ok(gone)
    }

    pub(crate) async fn purge_sealed_items_impl(
        &self,
        troubling_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let gone = self
            .purge_batched(
                "purge_sealed_items",
                // A copy kept only for a preservation request goes when its
                // last request ends, whatever its age.
                &format!(
                    "DELETE FROM sealed_items WHERE id IN (SELECT s.id FROM sealed_items s \
                     WHERE (s.hold_only = TRUE OR s.troubling_since < $1) \
                     AND NOT {SEALED_ITEM_HELD} ORDER BY s.troubling_since LIMIT $2)"
                ),
                None,
                troubling_before,
            )
            .await?;
        self.mark_hold_only(MARK_HOLD_ONLY[2], troubling_before)
            .await?;
        Ok(gone)
    }

    pub(crate) async fn list_origin_records_impl(
        &self,
        target_type: OriginTargetType,
        target_id: &str,
    ) -> StorageResult<Vec<OriginRecord>> {
        let mut conn = self.pool.acquire().await?;
        let rows = sqlx::query(&format!(
            "SELECT {ORIGIN_COLS} FROM origin_records o \
             WHERE o.target_type = $1 AND o.target_id = $2 ORDER BY o.collected_at, o.id"
        ))
        .bind(target_type.as_str())
        .bind(target_id)
        .fetch_all(&mut *conn)
        .await?;
        rows.iter().map(origin_from_row).collect()
    }

    pub(crate) async fn list_troubling_origin_records_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<OriginRecord>> {
        let limit = limit_or(limit, DEFAULT_LIST, MAX_LIST);
        let mut conn = self.pool.acquire().await?;
        let rows = sqlx::query(&format!(
            "SELECT {ORIGIN_COLS} FROM origin_records o \
             WHERE o.tier = $1 AND o.hold_only = FALSE \
             ORDER BY CASE WHEN o.troubling_since IS NULL THEN 1 ELSE 0 END, \
                      o.troubling_since DESC, o.collected_at DESC, o.id DESC \
             LIMIT $2"
        ))
        .bind(OriginTier::Troubling.as_str())
        .bind(limit)
        .fetch_all(&mut *conn)
        .await?;
        rows.iter().map(origin_from_row).collect()
    }

    pub(crate) async fn list_sealed_items_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<SealedItemRecord>> {
        let limit = limit_or(limit, DEFAULT_LIST, MAX_LIST);
        let mut conn = self.pool.acquire().await?;
        let rows = sqlx::query(&format!(
            "SELECT {SEALED_ITEM_COLS} FROM sealed_items s WHERE s.hold_only = FALSE \
             ORDER BY s.created_at DESC, s.id DESC LIMIT $1"
        ))
        .bind(limit)
        .fetch_all(&mut *conn)
        .await?;
        rows.iter().map(sealed_item_from_row).collect()
    }

    pub(crate) async fn list_sealed_items_for_letter_impl(
        &self,
        letter_id: &str,
    ) -> StorageResult<Vec<SealedItemRecord>> {
        let mut conn = self.pool.acquire().await?;
        let rows = sqlx::query(&format!(
            "SELECT {SEALED_ITEM_COLS} FROM sealed_items s \
             WHERE s.letter_id = $1 AND s.hold_only = FALSE ORDER BY s.created_at ASC, s.id ASC"
        ))
        .bind(letter_id)
        .fetch_all(&mut *conn)
        .await?;
        rows.iter().map(sealed_item_from_row).collect()
    }

    pub(crate) async fn origin_stats_impl(&self, now: DateTime<Utc>) -> StorageResult<OriginStats> {
        let mut conn = self.pool.acquire().await?;
        // `COUNT(expr)` counts the rows where the CASE is not NULL, and is a
        // 64-bit integer on both engines.
        let rows = sqlx::query(
            "SELECT o.seal_state, COUNT(*) AS all_time, \
             COUNT(CASE WHEN o.collected_at >= $1 THEN 1 END) AS last_24_hours, \
             COUNT(CASE WHEN o.collected_at >= $2 THEN 1 END) AS last_30_days, \
             MAX(o.collected_at) AS newest FROM origin_records o GROUP BY o.seal_state",
        )
        .bind(ms(now - chrono::Duration::hours(24)))
        .bind(ms(now - chrono::Duration::days(30)))
        .fetch_all(&mut *conn)
        .await?;
        let mut counts = Vec::with_capacity(rows.len());
        let mut newest_failed_at = None;
        for row in &rows {
            let seal_state: SealState = row.wire("seal_state")?;
            if seal_state == SealState::Failed {
                newest_failed_at = row.opt_ts("newest")?;
            }
            counts.push(OriginStateCount {
                seal_state,
                last_24_hours: row.int("last_24_hours")?,
                last_30_days: row.int("last_30_days")?,
                all_time: row.int("all_time")?,
            });
        }
        Ok(OriginStats::from_rows(counts, newest_failed_at))
    }
}

/// A correlated subquery for the newest origin column `col` of the user in
/// `user_col` (both engines take `LIMIT` in a scalar subquery).
pub(crate) fn latest_for_user(_dialect: Dialect, col: &str, user_col: &str) -> String {
    format!(
        "(SELECT o.{col} FROM origin_records o WHERE o.user_id = {user_col} AND o.hold_only = FALSE \
         ORDER BY o.collected_at DESC, o.id DESC LIMIT 1)"
    )
}

/// The same for the origin column `col` of one target.
pub(crate) fn of_target(target_type: OriginTargetType, col: &str, target_col: &str) -> String {
    format!(
        "(SELECT o.{col} FROM origin_records o WHERE o.target_type = '{}' AND o.target_id = {target_col} \
         AND o.hold_only = FALSE ORDER BY o.collected_at DESC, o.id DESC LIMIT 1)",
        target_type.as_str()
    )
}
