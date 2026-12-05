//! `GET /api/v1/admin/dashboard` (spec-api §7.21): moderation metrics, the
//! Emotion Climate Radar and the letter calendar. Staff (ADMIN | MODERATOR).

use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use hz_core::LetterPool;
use hz_storage::DashboardMetrics;
use utoipa::OpenApi;

use crate::api::admin::{
    CalendarMonth, DashboardFeedback, DashboardLetters, DashboardQuery, DashboardRates,
    DashboardReplies, DashboardResponse, DayStats, EmotionRadar, EmotionRadarItem,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::auth::Moderator;
use crate::error::{ApiError, ApiResult};
use crate::extract::query_pairs;
use crate::routes::admin::calendar::{letter_calendar, month_param, today_start, zone_param};
use crate::state::AppState;

/// Emotion Climate Radar axes, in display order.
pub const RADAR_KEYS: [&str; 4] = ["lonely", "anxious", "overwhelmed", "sad"];

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/admin/dashboard", get(dashboard))
}

/// `round(part / whole * 100)` (JS `Math.round` for non-negative values).
pub fn percent(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        return 0;
    }
    // Integer arithmetic: (200·part + whole) / (2·whole) rounds half up.
    (200 * part + whole) / (2 * whole)
}

/// Counts of the radar tags (duplicates within one letter count twice).
pub fn emotion_radar(recent_tags: &[Vec<String>]) -> EmotionRadar {
    let sample_size = i64::try_from(recent_tags.len()).unwrap_or(i64::MAX);
    let items = RADAR_KEYS
        .iter()
        .map(|key| {
            let count = recent_tags
                .iter()
                .flatten()
                .filter(|tag| tag.to_lowercase() == *key)
                .count();
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            EmotionRadarItem {
                key: (*key).to_owned(),
                count,
                percent: percent(count, sample_size.max(1)),
            }
        })
        .collect();
    EmotionRadar { sample_size, items }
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
        (status = 200, description = "Moderation metrics, Emotion Climate Radar and the letter calendar", body = DashboardResponse),
        (status = 401, description = "UNAUTHENTICATED (no staff session)", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (COUNSELOR)", body = ErrorBody),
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
        emotion_radar: emotion_radar(&metrics.recent_emotion_tags),
        calendar,
        generated_at: rfc3339(now),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(dashboard),
    components(schemas(
        DashboardResponse,
        DashboardLetters,
        DashboardReplies,
        DashboardFeedback,
        DashboardRates,
        EmotionRadar,
        EmotionRadarItem,
        CalendarMonth,
        DayStats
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
    fn radar_counts_duplicates_and_keeps_axis_order() {
        let tags = vec![
            vec!["lonely".to_owned(), "Lonely".to_owned()],
            vec!["sad".to_owned(), "hopeful".to_owned()],
            vec![],
        ];
        let radar = emotion_radar(&tags);
        assert_eq!(radar.sample_size, 3);
        let keys: Vec<_> = radar.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, RADAR_KEYS);
        assert_eq!((radar.items[0].count, radar.items[0].percent), (2, 67));
        assert_eq!((radar.items[3].count, radar.items[3].percent), (1, 33));
        let empty = emotion_radar(&[]);
        assert_eq!(empty.sample_size, 0);
        assert!(empty.items.iter().all(|i| i.percent == 0));
    }
}
