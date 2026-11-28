//! Append-only staff access log and dated review marks (P6).
//!
//! No update or single-row delete exists here; only [`SqlStorage::purge_staff_access_logs_impl`]
//! removes rows older than the configured retention cutoff, and review marks
//! are never purged.

use chrono::{DateTime, Utc};
use hz_core::{AccessLogOutcome, new_id};
use sqlx::any::AnyRow;

use super::admin::page_window;
use super::{Arg, Filters, RowExt, SqlStorage, bind_args, clean_reason, limit_or, ms, trunc};
use crate::engine::{
    NewStaffAccessLog, NewStaffAccessLogReview, StaffAccessLogEntry, StaffAccessLogPage,
    StaffAccessLogQuery, StaffAccessLogReview,
};
use crate::error::{StorageError, StorageResult};

const PURGE_BATCH: i64 = 500;
const DEFAULT_REVIEWS: u32 = 50;
const MAX_REVIEWS: u32 = 500;

fn opt_trimmed(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn entry_from_row(row: &AnyRow) -> StorageResult<StaffAccessLogEntry> {
    Ok(StaffAccessLogEntry {
        id: row.text("id")?,
        staff_id: row.text("staff_id")?,
        login_id: row.text("login_id")?,
        accessed_at: row.ts("accessed_at")?,
        client_ip: row.text("client_ip")?,
        task: row.text("task")?,
        target_kind: row.opt_text("target_kind")?,
        target_id: row.opt_text("target_id")?,
        target_user_id: row.opt_text("target_user_id")?,
        outcome: row.wire::<AccessLogOutcome>("outcome")?,
    })
}

fn review_from_row(row: &AnyRow) -> StorageResult<StaffAccessLogReview> {
    Ok(StaffAccessLogReview {
        id: row.text("id")?,
        staff_id: row.text("staff_id")?,
        login_id: row.text("login_id")?,
        reviewed_at: row.ts("reviewed_at")?,
        note: row.opt_text("note")?,
    })
}

impl SqlStorage {
    pub(crate) async fn record_staff_access_impl(
        &self,
        new: NewStaffAccessLog,
    ) -> StorageResult<StaffAccessLogEntry> {
        let id = new_id();
        let accessed_at = trunc(new.accessed_at);
        let target_kind = opt_trimmed(new.target_kind);
        let target_id = opt_trimmed(new.target_id);
        let target_user_id = opt_trimmed(new.target_user_id);
        let mut w = self.begin_write("record_staff_access").await?;
        let res = sqlx::query(
            "INSERT INTO staff_access_log \
             (id, staff_id, login_id, accessed_at, client_ip, task, target_kind, target_id, target_user_id, outcome) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(id.as_str())
        .bind(new.staff_id.as_str())
        .bind(new.login_id.as_str())
        .bind(ms(accessed_at))
        .bind(new.client_ip.as_str())
        .bind(new.task.as_str())
        .bind(target_kind.as_deref())
        .bind(target_id.as_deref())
        .bind(target_user_id.as_deref())
        .bind(new.outcome.as_str())
        .execute(&mut *w.conn())
        .await
        .map(|_| ())
        .map_err(StorageError::from);
        w.finish(res).await?;
        Ok(StaffAccessLogEntry {
            id,
            staff_id: new.staff_id,
            login_id: new.login_id,
            accessed_at,
            client_ip: new.client_ip,
            task: new.task,
            target_kind,
            target_id,
            target_user_id,
            outcome: new.outcome,
        })
    }

    pub(crate) async fn list_staff_access_logs_impl(
        &self,
        query: StaffAccessLogQuery,
    ) -> StorageResult<StaffAccessLogPage> {
        let mut f = Filters::default();
        if let Some(staff_id) = opt_trimmed(query.staff_id) {
            let p = f.arg(Arg::Text(staff_id));
            f.clause(format!("l.staff_id = ${p}"));
        }
        if let Some(login_id) = opt_trimmed(query.login_id) {
            let p = f.arg(Arg::Text(login_id.to_ascii_lowercase()));
            f.clause(format!("LOWER(l.login_id) = ${p}"));
        }
        if let Some(from) = query.from {
            let p = f.arg(Arg::Int(ms(from)));
            f.clause(format!("l.accessed_at >= ${p}"));
        }
        if let Some(to) = query.to {
            let p = f.arg(Arg::Int(ms(to)));
            f.clause(format!("l.accessed_at <= ${p}"));
        }
        let where_sql = f.where_sql();
        let count_sql = format!("SELECT COUNT(*) AS n FROM staff_access_log l{where_sql}");
        let mut conn = self.pool.acquire().await?;
        let total_count = bind_args(sqlx::query(&count_sql), &f.args)
            .fetch_one(&mut *conn)
            .await?
            .int("n")?;

        let (limit, offset) = page_window(query.page, query.page_size);
        let lim_p = f.arg(Arg::Int(limit));
        let off_p = f.arg(Arg::Int(offset));
        let rows_sql = format!(
            "SELECT l.id, l.staff_id, l.login_id, l.accessed_at, l.client_ip, l.task, \
             l.target_kind, l.target_id, l.target_user_id, l.outcome \
             FROM staff_access_log l{where_sql} \
             ORDER BY l.accessed_at DESC, l.{} DESC LIMIT ${lim_p} OFFSET ${off_p}",
            self.dialect.event_seq()
        );
        let raw_rows = bind_args(sqlx::query(&rows_sql), &f.args)
            .fetch_all(&mut *conn)
            .await?;
        let rows = raw_rows
            .iter()
            .map(entry_from_row)
            .collect::<StorageResult<Vec<_>>>()?;
        Ok(StaffAccessLogPage { rows, total_count })
    }

    pub(crate) async fn create_staff_access_log_review_impl(
        &self,
        new: NewStaffAccessLogReview,
    ) -> StorageResult<StaffAccessLogReview> {
        let id = new_id();
        let reviewed_at = trunc(new.reviewed_at);
        let note = clean_reason(new.note);
        let mut w = self.begin_write("create_staff_access_log_review").await?;
        let res = sqlx::query(
            "INSERT INTO staff_access_log_reviews (id, staff_id, login_id, reviewed_at, note) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id.as_str())
        .bind(new.staff_id.as_str())
        .bind(new.login_id.as_str())
        .bind(ms(reviewed_at))
        .bind(note.as_deref())
        .execute(&mut *w.conn())
        .await
        .map(|_| ())
        .map_err(StorageError::from);
        w.finish(res).await?;
        Ok(StaffAccessLogReview {
            id,
            staff_id: new.staff_id,
            login_id: new.login_id,
            reviewed_at,
            note,
        })
    }

    pub(crate) async fn list_staff_access_log_reviews_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccessLogReview>> {
        let mut conn = self.pool.acquire().await?;
        let sql = format!(
            "SELECT id, staff_id, login_id, reviewed_at, note \
             FROM staff_access_log_reviews \
             ORDER BY reviewed_at DESC, {} DESC LIMIT $1",
            self.dialect.event_seq()
        );
        let rows = sqlx::query(&sql)
            .bind(limit_or(limit, DEFAULT_REVIEWS, MAX_REVIEWS))
            .fetch_all(&mut *conn)
            .await?;
        rows.iter().map(review_from_row).collect()
    }

    pub(crate) async fn purge_staff_access_logs_impl(
        &self,
        accessed_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        let cutoff = ms(trunc(accessed_before));
        let mut total = 0u64;
        loop {
            let mut w = self.begin_write("purge_staff_access_logs").await?;
            let res = sqlx::query(
                "DELETE FROM staff_access_log WHERE id IN (\
                    SELECT id FROM staff_access_log WHERE accessed_at < $1 ORDER BY accessed_at LIMIT $2\
                 )",
            )
            .bind(cutoff)
            .bind(PURGE_BATCH)
            .execute(&mut *w.conn())
            .await
            .map(|r| r.rows_affected())
            .map_err(StorageError::from);
            let removed = w.finish(res).await?;
            total += removed;
            if removed < PURGE_BATCH as u64 {
                return Ok(total);
            }
        }
    }
}
