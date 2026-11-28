//! Staff access log viewer and append-only dated review marks (P6).
//!
//! | route | guard |
//! |---|---|
//! | `GET /api/v1/admin/access-log` | ADMIN |
//! | `POST /api/v1/admin/access-log/reviews` | ADMIN |

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use hz_core::settings::FieldError;
use hz_storage::{NewStaffAccessLogReview, StaffAccessLogQuery};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    AccessLogItem, AccessLogListResponse, AccessLogQueryParams, AccessLogReviewItem,
    CreateAccessLogReviewRequest,
};
use crate::api::common::ErrorBody;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody, query_pairs};
use crate::routes::admin::content::{PAGE_SIZE_DEFAULT, PAGE_SIZE_MAX};
use crate::routes::admin::{opt_reason, total_pages};
use crate::routes::letters::query_u32;
use crate::state::AppState;

const REVIEWS_LIST_LIMIT: u32 = 50;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/access-log", get(list))
        .route("/api/v1/admin/access-log/reviews", post(create_review))
}

fn opt_filter(pairs: &BTreeMap<String, String>, key: &str) -> Option<String> {
    pairs
        .get(key)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn rfc3339_param(
    pairs: &BTreeMap<String, String>,
    key: &str,
    errors: &mut Vec<FieldError>,
) -> Option<DateTime<Utc>> {
    let raw = pairs.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())?;
    match DateTime::parse_from_rfc3339(raw) {
        Ok(dt) => Some(dt.with_timezone(&Utc)),
        Err(_) => {
            errors.push(FieldError::new(key, "datetime"));
            None
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/access-log",
    tag = "admin",
    operation_id = "listAccessLogs",
    params(AccessLogQueryParams),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Paged staff access log entries, recent review marks and the live retention window", body = AccessLogListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`from` / `to` datetime, `pageSize` range_1_100)", body = ErrorBody)
    )
)]
pub async fn list(
    Admin(_admin): Admin,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<AccessLogListResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let staff_id = opt_filter(&pairs, "staffId");
    let login_id = opt_filter(&pairs, "loginId");
    let from = rfc3339_param(&pairs, "from", &mut errors);
    let to = rfc3339_param(&pairs, "to", &mut errors);
    let page = pairs
        .get("page")
        .and_then(|p| p.trim().parse::<u32>().ok())
        .filter(|p| *p >= 1)
        .unwrap_or(1);
    let page_size = query_u32(
        &pairs,
        "pageSize",
        PAGE_SIZE_DEFAULT,
        (1, PAGE_SIZE_MAX),
        &mut errors,
    );
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }

    let (logs, reviews) = tokio::try_join!(
        state.storage.list_staff_access_logs(StaffAccessLogQuery {
            staff_id,
            login_id,
            from,
            to,
            page: page - 1,
            page_size,
        }),
        state
            .storage
            .list_staff_access_log_reviews(REVIEWS_LIST_LIMIT),
    )?;
    let retention_months = state.settings().staff_access_log_retention_months;
    Ok(Json(AccessLogListResponse {
        items: logs.rows.iter().map(AccessLogItem::from_entry).collect(),
        page,
        page_size,
        total_count: logs.total_count,
        total_pages: total_pages(logs.total_count, page_size),
        retention_months,
        reviews: reviews
            .iter()
            .map(AccessLogReviewItem::from_review)
            .collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/access-log/reviews",
    tag = "admin",
    operation_id = "createAccessLogReview",
    request_body(content = CreateAccessLogReviewRequest, description = "Optional review note"),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Append-only dated review mark saved", body = AccessLogReviewItem),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`note` length_0_800)", body = ErrorBody)
    )
)]
pub async fn create_review(
    Admin(admin): Admin,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<(StatusCode, Json<AccessLogReviewItem>)> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let note = opt_reason_or_note(&mut f);
    f.finish()?;

    let review = state
        .storage
        .create_staff_access_log_review(NewStaffAccessLogReview {
            staff_id: admin.account_id,
            login_id: admin.login_id,
            reviewed_at: state.now(),
            note,
        })
        .await?;
    tracked.set_target("ACCESS_LOG_REVIEW", Some(&review.id), None);
    Ok((
        StatusCode::CREATED,
        Json(AccessLogReviewItem::from_review(&review)),
    ))
}

fn opt_reason_or_note(f: &mut Fields<'_>) -> Option<String> {
    if f.has("note") {
        f.opt_string_len("note", 0, crate::api::limits::STAFF_REASON_MAX)
            .filter(|n| !n.is_empty())
    } else {
        opt_reason(f)
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(list, create_review),
    components(schemas(
        AccessLogListResponse,
        AccessLogItem,
        AccessLogReviewItem,
        CreateAccessLogReviewRequest
    ))
)]
pub struct AccessLogApi;
