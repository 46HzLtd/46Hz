//! Staff read models: moderation queues, dashboard, reports, audit log and
//! law-enforcement compliance sources.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use hz_core::compliance::{IncidentSource, IncidentTargetType};
use hz_core::{
    LetterPool, LetterStatus, ModerationEvent, ModerationTargetType, OriginTargetType, ReplyStatus,
    UserKind,
};

use super::counsel::{ANSWERED, QUEUE_STATUSES};
use super::letters::{ACTIVE_COUNT, delivered_count, preview_from_row};
use super::origins::{of_target, summary_columns, summary_from_row};
use super::{
    Arg, EVENT_COLS, Filters, LETTER_COLS, REPLY_COLS, RowExt, SqlStorage, bind_args,
    event_from_row, letter_from_row, limit_or, ms, reply_from_row,
};
use crate::engine::{
    AdminLetterDetail, AdminLetterPage, AdminLetterQuery, AdminLetterRow, AdminListOrder,
    AdminReplyDetail, AdminReplyPage, AdminReplyQuery, AdminReplyRow, ComplianceCandidate,
    DashboardMetrics, LetterAttention, ModerationLogQuery, OperationsReportCounts, ReplyRow,
    ReportRow,
};
use crate::error::StorageResult;

const DEFAULT_PAGE_SIZE: u32 = 50;
const MAX_PAGE_SIZE: u32 = 500;
const DEFAULT_REPORTS: u32 = 50;
const DEFAULT_EVENTS: u32 = 100;
const DEFAULT_COMPLIANCE: u32 = 10;
const MAX_LIST: u32 = 1000;
const ALL: &str = "ALL";

pub(super) fn page_window(page: u32, page_size: u32) -> (i64, i64) {
    let size = i64::from(if page_size == 0 {
        DEFAULT_PAGE_SIZE
    } else {
        page_size.min(MAX_PAGE_SIZE)
    });
    (size, i64::from(page).saturating_mul(size))
}

/// Letters `l` that their writer sent. A `DRAFT` (a preview never confirmed)
/// belongs to its writer alone: staff neither see nor count one (the size of
/// the masking queue, which is work left for this server, includes it).
const SENT: &str = "l.status <> 'DRAFT'";

/// Letters `l` of [`LetterAttention::Unreviewed`]. Every staff decision writes
/// a staff row to `moderation_events`, also one that keeps the status and the
/// risk; a counselor's reply answers a counselor-pool letter without one.
fn unreviewed() -> String {
    format!(
        "(l.risk_level IN ('HIGH', 'BLOCKED') AND l.status <> 'DRAFT' AND l.mask_state = 'FULL' \
         AND NOT EXISTS (SELECT 1 FROM moderation_events me WHERE me.target_type = 'LETTER' \
         AND me.target_id = l.id AND me.actor_role <> 'SYSTEM') AND NOT {ANSWERED})"
    )
}

/// Letters `l` of [`LetterAttention::Withheld`].
const WITHHELD: &str = "(l.pool = 'PEER' AND l.status = 'APPROVED' AND l.risk_level <> 'NORMAL' AND l.mask_state = 'FULL')";

/// The `ORDER BY` of a staff list over the table `alias`. `urgent` and `waiting`
/// are the conditions of the first two groups of
/// [`AdminListOrder::AttentionFirst`].
fn order_by(order: AdminListOrder, alias: &str, urgent: &str, waiting: &str) -> String {
    match order {
        AdminListOrder::NewestFirst => format!("{alias}.created_at DESC, {alias}.id DESC"),
        AdminListOrder::OldestFirst => format!("{alias}.created_at ASC, {alias}.id ASC"),
        AdminListOrder::AttentionFirst => format!(
            "CASE WHEN {urgent} THEN 0 WHEN {waiting} THEN 1 ELSE 2 END ASC, \
             CASE WHEN {urgent} OR {waiting} THEN {alias}.created_at ELSE -{alias}.created_at END ASC, \
             {alias}.id ASC"
        ),
    }
}

fn reply_row_from(row: &sqlx::any::AnyRow) -> StorageResult<ReplyRow> {
    Ok(ReplyRow {
        id: row.text("id")?,
        letter_id: row.text("letter_id")?,
        raw_text: row.text("raw_text")?,
        coached_text: row.text("coached_text")?,
        status: row.wire("status")?,
        risk_level: row.opt_wire("risk_level")?,
        delivered_at: row.opt_ts("delivered_at")?,
        created_at: row.ts("created_at")?,
        updated_at: row.ts("updated_at")?,
    })
}

impl SqlStorage {
    async fn status_counts(
        &self,
        table: &str,
        statuses: &[&'static str],
    ) -> StorageResult<BTreeMap<String, i64>> {
        let rows = sqlx::query(&format!(
            "SELECT status, COUNT(*) AS n FROM {table} WHERE mask_state = 'FULL' GROUP BY status"
        ))
        .fetch_all(&self.pool)
        .await?;
        let mut counts: BTreeMap<String, i64> =
            statuses.iter().map(|s| ((*s).to_owned(), 0)).collect();
        let mut total = 0;
        for row in &rows {
            let n = row.int("n")?;
            total += n;
            counts.insert(row.text("status")?, n);
        }
        counts.insert(ALL.to_owned(), total);
        Ok(counts)
    }

    /// [`Self::status_counts`] of the letters of one pool.
    async fn letter_status_counts(
        &self,
        pool: LetterPool,
        statuses: &[&'static str],
    ) -> StorageResult<BTreeMap<String, i64>> {
        let rows = sqlx::query(&format!(
            "SELECT l.status, COUNT(*) AS n FROM letters l \
             WHERE l.pool = $1 AND l.mask_state = 'FULL' AND {SENT} GROUP BY l.status"
        ))
        .bind(pool.as_str())
        .fetch_all(&self.pool)
        .await?;
        let mut counts: BTreeMap<String, i64> =
            statuses.iter().map(|s| ((*s).to_owned(), 0)).collect();
        let mut total = 0;
        for row in &rows {
            let n = row.int("n")?;
            total += n;
            counts.insert(row.text("status")?, n);
        }
        counts.insert(ALL.to_owned(), total);
        Ok(counts)
    }

    pub(super) async fn admin_list_letters_impl(
        &self,
        query: AdminLetterQuery,
    ) -> StorageResult<AdminLetterPage> {
        let mut f = Filters::default();
        // The counselor pool is listed only when asked for; pending-masking
        // rows stay hidden from staff queues until masking completes.
        let pool = query.pool.unwrap_or(LetterPool::Peer);
        let n = f.arg(Arg::Text(pool.as_str().to_owned()));
        f.clause(format!("l.pool = ${n}"));
        f.clause("l.mask_state = 'FULL'".to_owned());
        f.clause(SENT.to_owned());
        if let Some(status) = query.status {
            let n = f.arg(Arg::Text(status.as_str().to_owned()));
            f.clause(format!("l.status = ${n}"));
        }
        if let Some(risk) = query.risk_level {
            let n = f.arg(Arg::Text(risk.as_str().to_owned()));
            f.clause(format!("l.risk_level = ${n}"));
        }
        if let Some(tag) = query
            .emotion_tag
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            let n = f.arg(Arg::Text(tag.to_lowercase()));
            f.clause(self.dialect.tag_exists("l.emotion_tags", n));
        }
        if let Some(from) = query.created_from {
            let n = f.arg(Arg::Int(ms(from)));
            f.clause(format!("l.created_at >= ${n}"));
        }
        if let Some(to) = query.created_to {
            let n = f.arg(Arg::Int(ms(to)));
            f.clause(format!("l.created_at < ${n}"));
        }
        let unreviewed = unreviewed();
        match query.attention {
            None => {}
            Some(LetterAttention::Unreviewed) => f.clause(unreviewed.clone()),
            Some(LetterAttention::Withheld) => f.clause(WITHHELD.to_owned()),
        }
        let where_sql = f.where_sql();
        let count_sql = format!("SELECT COUNT(*) AS n FROM letters l{where_sql}");
        let total_filtered = bind_args(sqlx::query(&count_sql), &f.args)
            .fetch_one(&self.pool)
            .await?
            .int("n")?;

        let (size, offset) = page_window(query.page, query.page_size);
        let mut args = f.args.clone();
        args.push(Arg::Int(ms(Utc::now())));
        let now_param = args.len();
        args.push(Arg::Int(size));
        let limit_param = args.len();
        args.push(Arg::Int(offset));
        let offset_param = args.len();
        // A letter staff raised to HIGH while it still waits is as urgent as one
        // the screen found, though staff have already acted on it.
        let urgent = format!(
            "({unreviewed} OR (l.status = 'PENDING' AND l.risk_level IN ('HIGH', 'BLOCKED')))"
        );
        let order = order_by(query.order, "l", &urgent, "l.status = 'PENDING'");
        let rows_sql = format!(
            "SELECT {LETTER_COLS}, u.anonymous_handle AS author_handle, u.trust_score AS author_trust_score, \
             {}, {ACTIVE_COUNT}, \
             (SELECT COUNT(*) FROM replies rt WHERE rt.letter_id = l.id) AS total_reply_count, \
             {unreviewed} AS needs_review \
             FROM letters l JOIN users u ON u.id = l.author_id{where_sql} \
             ORDER BY {order} LIMIT ${limit_param} OFFSET ${offset_param}",
            delivered_count(now_param)
        );
        let rows = bind_args(sqlx::query(&rows_sql), &args)
            .fetch_all(&self.pool)
            .await?;
        let rows = rows
            .iter()
            .map(|row| {
                Ok(AdminLetterRow {
                    letter: preview_from_row(row)?,
                    raw_text: row.text("raw_text")?,
                    author_handle: row.text("author_handle")?,
                    author_trust_score: row.int32("author_trust_score")?,
                    total_reply_count: row.int("total_reply_count")?,
                    needs_review: row.flag("needs_review")?,
                })
            })
            .collect::<StorageResult<Vec<_>>>()?;
        let statuses: Vec<&'static str> = LetterStatus::ALL.iter().map(|s| s.as_str()).collect();
        let status_counts = self.letter_status_counts(pool, &statuses).await?;
        Ok(AdminLetterPage {
            rows,
            total_filtered,
            status_counts,
        })
    }

    pub(super) async fn admin_list_replies_impl(
        &self,
        query: AdminReplyQuery,
    ) -> StorageResult<AdminReplyPage> {
        let mut f = Filters::default();
        f.clause("r.mask_state = 'FULL'".to_owned());
        if let Some(status) = query.status {
            let n = f.arg(Arg::Text(status.as_str().to_owned()));
            f.clause(format!("r.status = ${n}"));
        }
        if let Some(risk) = query.risk_level {
            let n = f.arg(Arg::Text(risk.as_str().to_owned()));
            f.clause(format!("r.risk_level = ${n}"));
        }
        if let Some(from) = query.created_from {
            let n = f.arg(Arg::Int(ms(from)));
            f.clause(format!("r.created_at >= ${n}"));
        }
        if let Some(to) = query.created_to {
            let n = f.arg(Arg::Int(ms(to)));
            f.clause(format!("r.created_at < ${n}"));
        }
        let where_sql = f.where_sql();
        let count_sql = format!("SELECT COUNT(*) AS n FROM replies r{where_sql}");
        let total_filtered = bind_args(sqlx::query(&count_sql), &f.args)
            .fetch_one(&self.pool)
            .await?
            .int("n")?;

        let (size, offset) = page_window(query.page, query.page_size);
        let mut args = f.args.clone();
        args.push(Arg::Int(size));
        let limit_param = args.len();
        args.push(Arg::Int(offset));
        let offset_param = args.len();
        // A reply the screen found HIGH waits as PENDING; a BLOCKED one is
        // already rejected and waits for nobody (a moderator may restore it).
        let order = order_by(
            query.order,
            "r",
            "(r.status = 'PENDING' AND r.risk_level = 'HIGH')",
            "r.status = 'PENDING'",
        );
        let rows_sql = format!(
            "SELECT {REPLY_COLS}, l.processed_text AS letter_processed_text, \
             u.anonymous_handle AS responder_handle, u.trust_score AS responder_trust_score \
             FROM replies r JOIN letters l ON l.id = r.letter_id JOIN users u ON u.id = r.responder_id{where_sql} \
             ORDER BY {order} LIMIT ${limit_param} OFFSET ${offset_param}"
        );
        let rows = bind_args(sqlx::query(&rows_sql), &args)
            .fetch_all(&self.pool)
            .await?;
        let rows = rows
            .iter()
            .map(|row| {
                Ok(AdminReplyRow {
                    reply: reply_row_from(row)?,
                    letter_processed_text: row.text("letter_processed_text")?,
                    responder_handle: row.text("responder_handle")?,
                    responder_trust_score: row.int32("responder_trust_score")?,
                })
            })
            .collect::<StorageResult<Vec<_>>>()?;
        let statuses: Vec<&'static str> = ReplyStatus::ALL.iter().map(|s| s.as_str()).collect();
        let status_counts = self.status_counts("replies", &statuses).await?;
        Ok(AdminReplyPage {
            rows,
            total_filtered,
            status_counts,
        })
    }

    pub(super) async fn admin_letter_detail_impl(
        &self,
        letter_id: &str,
    ) -> StorageResult<Option<AdminLetterDetail>> {
        let sql = format!(
            "SELECT {LETTER_COLS}, u.anonymous_handle AS author_handle, u.trust_score AS author_trust_score, \
             (SELECT COUNT(*) FROM replies rt WHERE rt.letter_id = l.id) AS total_reply_count, \
             {} AS needs_review \
             FROM letters l JOIN users u ON u.id = l.author_id \
             WHERE l.id = $1 AND l.mask_state = 'FULL' AND {SENT}",
            unreviewed()
        );
        let Some(row) = sqlx::query(&sql)
            .bind(letter_id)
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(AdminLetterDetail {
            letter: letter_from_row(&row)?,
            author_handle: row.text("author_handle")?,
            author_trust_score: row.int32("author_trust_score")?,
            total_reply_count: row.int("total_reply_count")?,
            needs_review: row.flag("needs_review")?,
        }))
    }

    pub(super) async fn admin_reply_detail_impl(
        &self,
        reply_id: &str,
    ) -> StorageResult<Option<AdminReplyDetail>> {
        let sql = format!(
            "SELECT {REPLY_COLS}, l.processed_text AS letter_processed_text, \
             u.anonymous_handle AS responder_handle, u.trust_score AS responder_trust_score, \
             u.kind AS responder_kind \
             FROM replies r JOIN letters l ON l.id = r.letter_id JOIN users u ON u.id = r.responder_id \
             WHERE r.id = $1 AND r.mask_state = 'FULL'"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(reply_id)
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(AdminReplyDetail {
            reply: reply_from_row(&row)?,
            letter_processed_text: row.text("letter_processed_text")?,
            responder_handle: row.text("responder_handle")?,
            responder_trust_score: row.int32("responder_trust_score")?,
            from_counselor: row.wire::<UserKind>("responder_kind")? == UserKind::Counselor,
        }))
    }

    pub(super) async fn letter_created_times_impl(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<Vec<DateTime<Utc>>> {
        let rows = sqlx::query(
            "SELECT created_at FROM letters WHERE status <> 'DRAFT' AND created_at >= $1 AND created_at < $2 ORDER BY created_at ASC",
        )
        .bind(ms(from))
        .bind(ms(to))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| row.ts("created_at")).collect()
    }

    pub(super) async fn dashboard_metrics_impl(
        &self,
        today_start: DateTime<Utc>,
    ) -> StorageResult<DashboardMetrics> {
        let row = sqlx::query(&format!(
            "SELECT \
             (SELECT COUNT(*) FROM letters l WHERE l.created_at >= $1 AND {SENT}) AS letters_today, \
             (SELECT COUNT(*) FROM letters WHERE status = 'PENDING' AND pool = 'PEER' AND mask_state = 'FULL') AS pending_letters, \
             (SELECT COUNT(*) FROM letters l WHERE l.risk_level = 'HIGH' AND {SENT}) AS high_risk, \
             (SELECT COUNT(*) FROM letters l WHERE l.pool = 'PEER' AND {}) AS unreviewed_letters, \
             (SELECT COUNT(*) FROM letters l WHERE {WITHHELD}) AS withheld_letters, \
             (SELECT COUNT(*) FROM feedback) AS feedback_count, \
             (SELECT COUNT(*) FROM feedback WHERE report_reason IS NOT NULL) AS reports, \
             (SELECT COUNT(*) FROM feedback WHERE felt_understood = TRUE) AS understood_count, \
             (SELECT COUNT(*) FROM replies) AS reply_count, \
             (SELECT COUNT(*) FROM replies WHERE created_at >= $1) AS replies_today, \
             (SELECT COUNT(*) FROM replies WHERE status = 'PENDING' AND mask_state = 'FULL') AS pending_replies, \
             (SELECT COUNT(*) FROM replies WHERE status = 'REJECTED') AS rejected_replies, \
             (SELECT COUNT(*) FROM users WHERE kind = 'PERSON') AS total_users, \
             (SELECT COUNT(*) FROM letters l WHERE l.pool = 'COUNSELOR' AND l.mask_state = 'FULL' \
              AND l.status IN {QUEUE_STATUSES} AND NOT {ANSWERED}) AS counselor_queue, \
             (SELECT COUNT(*) FROM staff_accounts WHERE role IN ('ADMIN', 'MODERATOR') AND status = 'ACTIVE') AS active_counselors, \
             ((SELECT COUNT(*) FROM letters WHERE mask_state = 'PENDING') + \
              (SELECT COUNT(*) FROM replies WHERE mask_state = 'PENDING') + \
              (SELECT COUNT(*) FROM letter_comments WHERE mask_state = 'PENDING')) AS pending_masking_count, \
             ((SELECT COUNT(*) FROM letters l WHERE l.mask_state = 'PENDING' AND l.risk_level IN ('HIGH', 'BLOCKED') AND {SENT}) + \
              (SELECT COUNT(*) FROM replies WHERE mask_state = 'PENDING' AND risk_level IN ('HIGH', 'BLOCKED'))) AS pending_masking_crisis",
            unreviewed()
        ))
        .bind(ms(today_start))
        .fetch_one(&self.pool)
        .await?;
        Ok(DashboardMetrics {
            letters_today: row.int("letters_today")?,
            pending_letters: row.int("pending_letters")?,
            high_risk: row.int("high_risk")?,
            unreviewed_letters: row.int("unreviewed_letters")?,
            withheld_letters: row.int("withheld_letters")?,
            feedback_count: row.int("feedback_count")?,
            reports: row.int("reports")?,
            understood_count: row.int("understood_count")?,
            reply_count: row.int("reply_count")?,
            replies_today: row.int("replies_today")?,
            pending_replies: row.int("pending_replies")?,
            rejected_replies: row.int("rejected_replies")?,
            total_users: row.int("total_users")?,
            recent_emotion_tags: Vec::new(),
            counselor_queue: row.int("counselor_queue")?,
            active_counselors: row.int("active_counselors")?,
            pending_masking_count: row.int("pending_masking_count")?,
            pending_masking_crisis: row.int("pending_masking_crisis")?,
        })
    }

    pub(super) async fn operations_report_impl(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        from_bucket_date: &str,
        to_bucket_date: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<OperationsReportCounts> {
        let row = sqlx::query(
            "SELECT \
             (SELECT COUNT(*) FROM letters WHERE status <> 'DRAFT' AND created_at >= $1 AND created_at < $2) AS submitted_letters, \
             (SELECT COUNT(*) FROM letters WHERE status <> 'DRAFT' AND pool = 'PEER' AND created_at >= $1 AND created_at < $2) AS peer_pool_letters, \
             (SELECT COUNT(*) FROM letters WHERE status <> 'DRAFT' AND pool = 'COUNSELOR' AND created_at >= $1 AND created_at < $2) AS counselor_pool_letters, \
             (SELECT COUNT(*) FROM letters WHERE status = 'APPROVED' AND created_at >= $1 AND created_at < $2) AS approved_letters, \
             (SELECT COUNT(*) FROM letters WHERE status = 'ROUTED_TO_SUPPORT' AND created_at >= $1 AND created_at < $2) AS routed_to_support_letters, \
             (SELECT COUNT(*) FROM letters WHERE status = 'REJECTED' AND created_at >= $1 AND created_at < $2) AS rejected_letters, \
             (SELECT COUNT(*) FROM letters WHERE status = 'PENDING' AND created_at >= $1 AND created_at < $2) AS pending_letters, \
             (SELECT COUNT(*) FROM letters l WHERE l.status <> 'DRAFT' AND l.created_at >= $1 AND l.created_at < $2 \
              AND EXISTS (SELECT 1 FROM replies r WHERE r.letter_id = l.id AND r.status = 'APPROVED' \
              AND r.mask_state = 'FULL' AND r.delivered_at IS NOT NULL AND r.delivered_at <= $3)) AS answered_letters, \
             (SELECT COUNT(*) FROM replies WHERE created_at >= $1 AND created_at < $2) AS submitted_replies, \
             (SELECT COUNT(*) FROM replies r JOIN users u ON u.id = r.responder_id \
              WHERE u.kind = 'PERSON' AND r.status = 'APPROVED' AND r.created_at >= $1 AND r.created_at < $2) AS approved_peer_replies, \
             (SELECT COUNT(*) FROM replies r JOIN users u ON u.id = r.responder_id \
              WHERE u.kind = 'COUNSELOR' AND r.status = 'APPROVED' AND r.created_at >= $1 AND r.created_at < $2) AS counselor_replies, \
             (SELECT COUNT(*) FROM replies WHERE status = 'APPROVED' AND mask_state = 'FULL' \
              AND delivered_at IS NOT NULL AND delivered_at <= $3 AND created_at >= $1 AND created_at < $2) AS delivered_replies, \
             (SELECT COUNT(*) FROM replies WHERE status = 'REJECTED' AND created_at >= $1 AND created_at < $2) AS rejected_replies, \
             (SELECT COUNT(*) FROM moderation_events WHERE created_at >= $1 AND created_at < $2) AS moderation_actions, \
             (SELECT COUNT(*) FROM moderation_events WHERE actor_role <> 'SYSTEM' AND created_at >= $1 AND created_at < $2) AS moderation_staff_actions, \
             (SELECT COUNT(*) FROM moderation_events WHERE actor_role = 'SYSTEM' AND created_at >= $1 AND created_at < $2) AS moderation_system_actions, \
             (SELECT COUNT(*) FROM moderation_events WHERE target_type = 'LETTER' AND created_at >= $1 AND created_at < $2) AS moderation_letter_actions, \
             (SELECT COUNT(*) FROM moderation_events WHERE target_type = 'REPLY' AND created_at >= $1 AND created_at < $2) AS moderation_reply_actions, \
             (SELECT COUNT(*) FROM staff_access_log WHERE accessed_at >= $1 AND accessed_at < $2) AS access_log_total, \
             (SELECT COUNT(*) FROM staff_access_log WHERE outcome = 'ALLOWED' AND accessed_at >= $1 AND accessed_at < $2) AS access_log_allowed, \
             (SELECT COUNT(*) FROM staff_access_log WHERE outcome = 'DENIED' AND accessed_at >= $1 AND accessed_at < $2) AS access_log_denied, \
             (SELECT COUNT(*) FROM staff_access_log_reviews WHERE reviewed_at >= $1 AND reviewed_at < $2) AS access_log_reviews, \
             (SELECT COUNT(*) FROM users WHERE kind = 'PERSON' AND created_at >= $1 AND created_at < $2) AS created_mailboxes, \
             (SELECT COUNT(*) FROM ( \
                SELECT l.author_id AS uid FROM letters l JOIN users u ON u.id = l.author_id \
                WHERE u.kind = 'PERSON' AND l.status <> 'DRAFT' AND l.created_at >= $1 AND l.created_at < $2 \
                UNION \
                SELECT r.responder_id AS uid FROM replies r JOIN users u ON u.id = r.responder_id \
                WHERE u.kind = 'PERSON' AND r.created_at >= $1 AND r.created_at < $2 \
              ) active_u) AS active_participants_raw",
        )
        .bind(ms(from))
        .bind(ms(to))
        .bind(ms(now))
        .fetch_one(&self.pool)
        .await?;

        let sat_rows = sqlx::query(
            "SELECT score, response_count FROM anonymous_satisfaction_buckets \
             WHERE bucket_date >= $1 AND bucket_date <= $2",
        )
        .bind(from_bucket_date)
        .bind(to_bucket_date)
        .fetch_all(&self.pool)
        .await?;
        let mut satisfaction_score_counts = [0_i64; 5];
        for srow in &sat_rows {
            let score = srow.int("score")?;
            let count = srow.int("response_count")?;
            if let Ok(idx) = usize::try_from(score - 1)
                && idx < satisfaction_score_counts.len()
            {
                satisfaction_score_counts[idx] += count;
            }
        }

        let latency_rows = sqlx::query(
            "SELECT l.created_at AS letter_at, MIN(r.delivered_at) AS first_reply_at \
             FROM letters l \
             JOIN replies r ON r.letter_id = l.id \
             WHERE l.status <> 'DRAFT' AND l.created_at >= $1 AND l.created_at < $2 \
               AND r.status = 'APPROVED' AND r.mask_state = 'FULL' \
               AND r.delivered_at IS NOT NULL AND r.delivered_at <= $3 \
             GROUP BY l.id, l.created_at",
        )
        .bind(ms(from))
        .bind(ms(to))
        .bind(ms(now))
        .fetch_all(&self.pool)
        .await?;
        let mut first_reply_latencies_ms = Vec::with_capacity(latency_rows.len());
        for lrow in &latency_rows {
            let letter_at = lrow.int("letter_at")?;
            let first_reply_at = lrow.int("first_reply_at")?;
            first_reply_latencies_ms.push((first_reply_at - letter_at).max(0));
        }

        Ok(OperationsReportCounts {
            submitted_letters: row.int("submitted_letters")?,
            peer_pool_letters: row.int("peer_pool_letters")?,
            counselor_pool_letters: row.int("counselor_pool_letters")?,
            approved_letters: row.int("approved_letters")?,
            routed_to_support_letters: row.int("routed_to_support_letters")?,
            rejected_letters: row.int("rejected_letters")?,
            pending_letters: row.int("pending_letters")?,
            answered_letters: row.int("answered_letters")?,
            submitted_replies: row.int("submitted_replies")?,
            approved_peer_replies: row.int("approved_peer_replies")?,
            counselor_replies: row.int("counselor_replies")?,
            delivered_replies: row.int("delivered_replies")?,
            rejected_replies: row.int("rejected_replies")?,
            moderation_actions: row.int("moderation_actions")?,
            created_mailboxes: row.int("created_mailboxes")?,
            active_participants_raw: row.int("active_participants_raw")?,
            satisfaction_score_counts,
            first_reply_latencies_ms,
            moderation_staff_actions: row.int("moderation_staff_actions")?,
            moderation_system_actions: row.int("moderation_system_actions")?,
            moderation_letter_actions: row.int("moderation_letter_actions")?,
            moderation_reply_actions: row.int("moderation_reply_actions")?,
            access_log_total: row.int("access_log_total")?,
            access_log_allowed: row.int("access_log_allowed")?,
            access_log_denied: row.int("access_log_denied")?,
            access_log_reviews: row.int("access_log_reviews")?,
        })
    }

    pub(super) async fn list_reports_impl(&self, limit: u32) -> StorageResult<Vec<ReportRow>> {
        let rows = sqlx::query(
            "SELECT f.id AS feedback_id, f.reply_id, f.report_reason, f.created_at, \
             fu.anonymous_handle AS reporter_handle, ru.anonymous_handle AS responder_handle, \
             ru.trust_score AS responder_trust_score, r.status AS reply_status \
             FROM feedback f JOIN users fu ON fu.id = f.from_user_id \
             JOIN replies r ON r.id = f.reply_id JOIN users ru ON ru.id = r.responder_id \
             WHERE f.report_reason IS NOT NULL ORDER BY f.created_at DESC, f.id DESC LIMIT $1",
        )
        .bind(limit_or(limit, DEFAULT_REPORTS, MAX_LIST))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(ReportRow {
                    feedback_id: row.text("feedback_id")?,
                    reply_id: row.text("reply_id")?,
                    report_reason: row.text("report_reason")?,
                    created_at: row.ts("created_at")?,
                    reporter_handle: row.text("reporter_handle")?,
                    responder_handle: row.text("responder_handle")?,
                    responder_trust_score: row.int32("responder_trust_score")?,
                    reply_status: row.wire("reply_status")?,
                })
            })
            .collect()
    }

    pub(super) async fn list_moderation_events_impl(
        &self,
        query: ModerationLogQuery,
    ) -> StorageResult<Vec<ModerationEvent>> {
        let mut f = Filters::default();
        if let Some(target_type) = query.target_type {
            let n = f.arg(Arg::Text(target_type.as_str().to_owned()));
            f.clause(format!("e.target_type = ${n}"));
        }
        if let Some(target_id) = query.target_id {
            let n = f.arg(Arg::Text(target_id));
            f.clause(format!("e.target_id = ${n}"));
        }
        let limit = f.arg(Arg::Int(limit_or(query.limit, DEFAULT_EVENTS, MAX_LIST)));
        let sql = format!(
            "SELECT {EVENT_COLS} FROM moderation_events e LEFT JOIN staff_accounts sa ON sa.id = e.actor_id{} \
             ORDER BY e.created_at DESC, e.{} DESC LIMIT ${limit}",
            f.where_sql(),
            self.dialect.event_seq()
        );
        let rows = bind_args(sqlx::query(&sql), &f.args)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(event_from_row).collect()
    }

    pub(super) async fn compliance_candidates_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<ComplianceCandidate>> {
        let limit = limit_or(limit, DEFAULT_COMPLIANCE, MAX_LIST);
        let origin_cols = |kind: OriginTargetType, target: &str| {
            summary_columns("origin_", |column| of_target(kind, column, target))
        };
        let letter_rows = sqlx::query(&format!(
            "SELECT l.id, l.raw_text, l.risk_level AS classification, l.created_at, \
             u.anonymous_handle AS author_handle, {} \
             FROM letters l JOIN users u ON u.id = l.author_id \
             WHERE l.mask_state = 'FULL' AND {SENT} \
             AND (l.risk_level IN ('HIGH', 'BLOCKED') OR l.status = 'ROUTED_TO_SUPPORT') \
             ORDER BY l.created_at DESC, l.id DESC LIMIT $1",
            origin_cols(OriginTargetType::Letter, "l.id"),
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let reply_rows = sqlx::query(&format!(
            "SELECT r.id, r.raw_text, r.status AS classification, r.created_at, \
             u.anonymous_handle AS author_handle, {} \
             FROM replies r JOIN users u ON u.id = r.responder_id \
             WHERE r.mask_state = 'FULL' AND (r.status = 'REJECTED' OR r.risk_level IN ('HIGH', 'BLOCKED')) \
             ORDER BY r.created_at DESC, r.id DESC LIMIT $1",
            origin_cols(OriginTargetType::Reply, "r.id"),
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(letter_rows.len() + reply_rows.len());
        for (target_type, rows) in [
            (IncidentTargetType::Letter, &letter_rows),
            (IncidentTargetType::Reply, &reply_rows),
        ] {
            for row in rows {
                out.push(ComplianceCandidate {
                    target_type,
                    id: row.text("id")?,
                    raw_text: row.text("raw_text")?,
                    classification: row.text("classification")?,
                    created_at: row.ts("created_at")?,
                    author_handle: row.text("author_handle")?,
                    origin: summary_from_row(row, "origin_")?,
                });
            }
        }
        // Newest first across both kinds (stable: letters before replies on ties).
        out.sort_by_key(|c| std::cmp::Reverse(c.created_at));
        Ok(out)
    }

    pub(super) async fn incident_source_impl(
        &self,
        target_type: IncidentTargetType,
        target_id: &str,
    ) -> StorageResult<Option<IncidentSource>> {
        let (sql, moderation_type) = match target_type {
            IncidentTargetType::Letter => (
                "SELECT l.id, l.raw_text, l.created_at, l.risk_level AS classification, \
                 u.anonymous_handle AS author_handle \
                 FROM letters l JOIN users u ON u.id = l.author_id \
                 WHERE l.id = $1 AND l.status <> 'DRAFT'",
                ModerationTargetType::Letter,
            ),
            IncidentTargetType::Reply => (
                "SELECT r.id, r.raw_text, r.created_at, r.status AS classification, \
                 u.anonymous_handle AS author_handle \
                 FROM replies r JOIN users u ON u.id = r.responder_id WHERE r.id = $1",
                ModerationTargetType::Reply,
            ),
        };
        let Some(row) = sqlx::query(sql)
            .bind(target_id)
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        let trail_sql = format!(
            "SELECT action, reason, created_at FROM moderation_events WHERE target_type = $1 AND target_id = $2 \
             ORDER BY created_at ASC, {} ASC",
            self.dialect.event_seq()
        );
        let trail_rows = sqlx::query(&trail_sql)
            .bind(moderation_type.as_str())
            .bind(target_id)
            .fetch_all(&self.pool)
            .await?;
        let moderation_trail = trail_rows
            .iter()
            .map(|r| {
                Ok((
                    r.text("action")?,
                    r.opt_text("reason")?,
                    r.ts("created_at")?,
                ))
            })
            .collect::<StorageResult<Vec<_>>>()?;
        Ok(Some(IncidentSource {
            target_type,
            target_id: row.text("id")?,
            author_pseudonym: row.text("author_handle")?,
            created_at: row.ts("created_at")?,
            risk_classification: row.text("classification")?,
            raw_content: row.text("raw_text")?,
            moderation_trail,
        }))
    }
}
