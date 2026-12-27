//! `GET /api/v1/admin/dashboard` (spec-api §7.21): moderation metrics and the
//! letter calendar. Staff (ADMIN | MODERATOR).

use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use chrono::Datelike;
use hz_core::LetterPool;
use hz_storage::DashboardMetrics;
use utoipa::OpenApi;

use crate::api::admin::{
    CalendarMonth, DashboardFeedback, DashboardLetters, DashboardQuery, DashboardRates,
    DashboardReplies, DashboardResponse, DayStats, EmotionRadar, EmotionRadarItem,
    OperationsAuditSummary, OperationsLatencySummary, OperationsReportQuery,
    OperationsReportResponse, OperationsSatisfactionSummary,
};
use crate::api::common::ErrorBody;
use crate::api::{rfc3339, rfc3339_opt};
use crate::auth::Moderator;
use crate::error::{ApiError, ApiResult};
use crate::extract::query_pairs;
use crate::routes::admin::calendar::{
    date_key, letter_calendar, local_date, local_day_start, month_param, parse_date, today_start,
    zone_param,
};
use crate::state::AppState;

/// Maximum number of inclusive days accepted by `GET /admin/operations-report`.
pub const OPERATIONS_REPORT_MAX_SPAN_DAYS: i64 = 366;
/// Minimum non-zero active-participant count required before exposing `activeParticipants`.
pub const PARTICIPANT_SUPPRESSION_FLOOR: i64 = 5;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/dashboard", get(dashboard))
        .route("/api/v1/admin/operations-report", get(operations_report))
}

/// `round(part / whole * 100)` (JS `Math.round` for non-negative values).
pub fn percent(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        return 0;
    }
    // Integer arithmetic: (200·part + whole) / (2·whole) rounds half up.
    (200 * part + whole) / (2 * whole)
}

/// Retired Emotion Climate Radar placeholder kept empty for wire compatibility.
pub fn retired_emotion_radar() -> EmotionRadar {
    EmotionRadar {
        sample_size: 0,
        items: Vec::new(),
    }
}

fn rates(m: &DashboardMetrics) -> DashboardRates {
    DashboardRates {
        understood_percent: (m.feedback_count > 0)
            .then(|| percent(m.understood_count, m.feedback_count)),
        rejected_percent: (m.reply_count > 0).then(|| percent(m.rejected_replies, m.reply_count)),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/dashboard",
    tag = "admin",
    operation_id = "getAdminDashboard",
    params(DashboardQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Moderation metrics and the letter calendar", body = DashboardResponse),
        (status = 401, description = "UNAUTHENTICATED (no staff session)", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`tz` timezone)", body = ErrorBody)
    )
)]
pub async fn dashboard(
    Moderator(staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<DashboardResponse>> {
    let pairs = query_pairs(uri.query());
    let tz = zone_param(pairs.get("tz"))?;
    let now = state.now();
    let start = today_start(tz, now);
    let month = month_param(pairs.get("month"), tz, now);
    let (metrics, calendar) = tokio::try_join!(
        async {
            state
                .storage
                .dashboard_metrics(start)
                .await
                .map_err(ApiError::from)
        },
        // The moderation dashboard's calendar: the peer pool (moderators'
        // queue), like its pending counts.
        letter_calendar(state.storage.as_ref(), tz, month, LetterPool::Peer),
    )?;
    Ok(Json(DashboardResponse {
        role: staff.role,
        time_zone: tz.name().to_owned(),
        today_start: rfc3339(start),
        letters: DashboardLetters {
            letters_today: metrics.letters_today,
            pending_letters: metrics.pending_letters,
            high_risk: metrics.high_risk,
            unreviewed: Some(metrics.unreviewed_letters),
            withheld: Some(metrics.withheld_letters),
        },
        replies: DashboardReplies {
            reply_count: metrics.reply_count,
            replies_today: metrics.replies_today,
            pending_replies: metrics.pending_replies,
            rejected_reply_count: metrics.rejected_replies,
        },
        feedback: DashboardFeedback {
            feedback_count: metrics.feedback_count,
            reports: metrics.reports,
            understood_count: metrics.understood_count,
        },
        rates: rates(&metrics),
        pending_moderation: metrics.pending_letters + metrics.pending_replies,
        total_users: metrics.total_users,
        counselor_queue: Some(metrics.counselor_queue),
        active_counselors: Some(metrics.active_counselors),
        pending_masking_count: Some(metrics.pending_masking_count),
        pending_masking_crisis: Some(metrics.pending_masking_crisis),
        ai_paused_until: rfc3339_opt(state.ai_paused_until()),
        emotion_radar: retired_emotion_radar(),
        calendar,
        generated_at: rfc3339(now),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/operations-report",
    tag = "admin",
    operation_id = "getAdminOperationsReport",
    params(OperationsReportQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Content-free operational summary counts over `[fromDate, toDate]` (no letter text, tags or user records)", body = OperationsReportResponse),
        (status = 401, description = "UNAUTHENTICATED (no staff session)", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`tz` timezone, `from`/`to` date or range)", body = ErrorBody)
    )
)]
pub async fn operations_report(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<OperationsReportResponse>> {
    let pairs = query_pairs(uri.query());
    let tz = zone_param(pairs.get("tz"))?;
    let now = state.now();
    let today = local_date(tz, now);

    let date = |key: &str| {
        pairs
            .get(key)
            .map(|value| parse_date(value).ok_or_else(|| ApiError::field(key, "date")))
            .transpose()
    };
    let to_date = date("to")?.unwrap_or(today);
    let from_date = date("from")?.unwrap_or_else(|| to_date.with_day(1).unwrap_or(to_date));
    if from_date > to_date {
        return Err(ApiError::field("from", "after_to"));
    }
    if (to_date - from_date).num_days() >= OPERATIONS_REPORT_MAX_SPAN_DAYS {
        return Err(ApiError::field("to", "range_max_366_days"));
    }

    let from_key = date_key(from_date);
    let to_key = date_key(to_date);
    let from_utc = local_day_start(tz, from_date);
    let to_exclusive_utc = local_day_start(tz, to_date.succ_opt().unwrap_or(to_date));
    let counts = state
        .storage
        .operations_report(from_utc, to_exclusive_utc, &from_key, &to_key, now)
        .await?;
    let settings = state.settings();
    let (active_participants, participants_suppressed) = if counts.active_participants_raw == 0 {
        (Some(0), false)
    } else if counts.active_participants_raw < PARTICIPANT_SUPPRESSION_FLOOR {
        (None, true)
    } else {
        (Some(counts.active_participants_raw), false)
    };

    let satisfaction = summarize_satisfaction(counts.satisfaction_score_counts);
    let first_reply_latency = summarize_latency(counts.first_reply_latencies_ms);
    let audit_summary = OperationsAuditSummary {
        moderation_total: counts.moderation_actions,
        moderation_staff_actions: counts.moderation_staff_actions,
        moderation_system_actions: counts.moderation_system_actions,
        moderation_letter_actions: counts.moderation_letter_actions,
        moderation_reply_actions: counts.moderation_reply_actions,
        access_log_total: counts.access_log_total,
        access_log_allowed: counts.access_log_allowed,
        access_log_denied: counts.access_log_denied,
        access_log_reviews: counts.access_log_reviews,
    };

    Ok(Json(OperationsReportResponse {
        brand_name: settings.brand_name.clone(),
        time_zone: tz.name().to_owned(),
        from_date: from_key,
        to_date: to_key,
        generated_at: rfc3339(now),
        submitted_letters: counts.submitted_letters,
        peer_pool_letters: counts.peer_pool_letters,
        counselor_pool_letters: counts.counselor_pool_letters,
        approved_letters: counts.approved_letters,
        routed_to_support_letters: counts.routed_to_support_letters,
        rejected_letters: counts.rejected_letters,
        pending_letters: counts.pending_letters,
        answered_letters: counts.answered_letters,
        submitted_replies: counts.submitted_replies,
        approved_peer_replies: counts.approved_peer_replies,
        counselor_replies: counts.counselor_replies,
        delivered_replies: counts.delivered_replies,
        rejected_replies: counts.rejected_replies,
        moderation_actions: counts.moderation_actions,
        created_mailboxes: counts.created_mailboxes,
        active_participants,
        participants_suppressed,
        participant_suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
        satisfaction: Some(satisfaction),
        first_reply_latency: Some(first_reply_latency),
        audit_summary: Some(audit_summary),
    }))
}

fn summarize_satisfaction(score_counts: [i64; 5]) -> OperationsSatisfactionSummary {
    let total: i64 = score_counts.iter().sum();
    if total == 0 {
        return OperationsSatisfactionSummary {
            response_count: Some(0),
            average_score: None,
            score_counts: Some(vec![0, 0, 0, 0, 0]),
            suppressed: false,
            suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
        };
    }
    if total < PARTICIPANT_SUPPRESSION_FLOOR {
        return OperationsSatisfactionSummary {
            response_count: None,
            average_score: None,
            score_counts: None,
            suppressed: true,
            suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
        };
    }
    let weighted_sum: i64 = score_counts
        .iter()
        .enumerate()
        .map(|(idx, count)| i64::try_from(idx + 1).unwrap_or(0) * *count)
        .sum();
    let average = ((weighted_sum as f64 / total as f64) * 100.0).round() / 100.0;
    OperationsSatisfactionSummary {
        response_count: Some(total),
        average_score: Some(average),
        score_counts: Some(score_counts.to_vec()),
        suppressed: false,
        suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
    }
}

fn summarize_latency(mut latencies_ms: Vec<i64>) -> OperationsLatencySummary {
    let total = i64::try_from(latencies_ms.len()).unwrap_or(0);
    if total == 0 {
        return OperationsLatencySummary {
            sample_count: Some(0),
            average_minutes: None,
            median_minutes: None,
            suppressed: false,
            suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
        };
    }
    if total < PARTICIPANT_SUPPRESSION_FLOOR {
        return OperationsLatencySummary {
            sample_count: None,
            average_minutes: None,
            median_minutes: None,
            suppressed: true,
            suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
        };
    }
    latencies_ms.sort_unstable();
    let sum_ms: i128 = latencies_ms.iter().map(|v| i128::from(*v)).sum();
    let count_128 = i128::from(total);
    let avg_ms = (sum_ms + count_128 / 2) / count_128;
    let mid = latencies_ms.len() / 2;
    let median_ms = if latencies_ms.len().is_multiple_of(2) {
        (i128::from(latencies_ms[mid - 1]) + i128::from(latencies_ms[mid]) + 1) / 2
    } else {
        i128::from(latencies_ms[mid])
    };
    let to_minutes = |ms: i128| i64::try_from((ms + 30_000) / 60_000).unwrap_or(i64::MAX);
    OperationsLatencySummary {
        sample_count: Some(total),
        average_minutes: Some(to_minutes(avg_ms)),
        median_minutes: Some(to_minutes(median_ms)),
        suppressed: false,
        suppression_floor: PARTICIPANT_SUPPRESSION_FLOOR,
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(dashboard, operations_report),
    components(schemas(
        DashboardResponse,
        DashboardLetters,
        DashboardReplies,
        DashboardFeedback,
        DashboardRates,
        EmotionRadar,
        EmotionRadarItem,
        CalendarMonth,
        DayStats,
        OperationsSatisfactionSummary,
        OperationsLatencySummary,
        OperationsAuditSummary,
        OperationsReportResponse
    ))
)]
pub struct DashboardApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_round_half_up() {
        assert_eq!(percent(1, 3), 33);
        assert_eq!(percent(2, 3), 67);
        assert_eq!(percent(1, 8), 13, "12.5 rounds up");
        assert_eq!(percent(0, 5), 0);
        assert_eq!(percent(5, 0), 0);
    }

    #[test]
    fn retired_radar_is_always_empty() {
        let radar = retired_emotion_radar();
        assert_eq!(radar.sample_size, 0);
        assert!(radar.items.is_empty());
    }
}
