//! Users, suspension, reports and the moderation log (spec-api §7.26).
//!
//! | route | guard |
//! |---|---|
//! | `GET /api/v1/admin/users?limit=` (default 80, 1..200) | ADMIN |
//! | `POST /api/v1/admin/users/{id}/suspend` | ADMIN; `404` unknown, `409` already suspended |
//! | `POST /api/v1/admin/users/{id}/unsuspend` | ADMIN; `404` unknown, `409` not suspended |
//! | `GET /api/v1/admin/reports?limit=` (default 50, 1..200) | staff |
//! | `GET /api/v1/admin/moderation-log?limit=&targetType=&targetId=` (default 100, 1..500) | staff |
//!
//! A suspended user keeps their device sessions (so clients can show the
//! support page) but every active-user route answers `403 SUSPENDED` from
//! the next request on, and recovery treats them as an unknown code.

use axum::extract::State;
use axum::http::Uri;
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_core::settings::FieldError;
use hz_core::{ErrorCode, ModerationTargetType};
use hz_storage::ModerationLogQuery;
use utoipa::OpenApi;

use crate::api::admin::{
    AdminUserItem, AdminUserListResponse, LimitQuery, ModerationEventDto, ModerationLogQueryParams,
    ModerationLogResponse, ReportItem, ReportListResponse, SuspensionRequest, SuspensionResponse,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339_opt;
use crate::auth::{Admin, Moderator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody, query_pairs};
use crate::routes::admin::content::enum_param;
use crate::routes::admin::opt_reason;
use crate::routes::letters::{ID_MAX, query_u32};
use crate::sse::Revocation;
use crate::state::AppState;

/// Audit reason when an admin lifts a suspension without one.
pub const UNSUSPENSION_REASON_DEFAULT: &str = "Admin unsuspension";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/users", get(list_users))
        .route("/api/v1/admin/users/{id}/suspend", post(suspend))
        .route("/api/v1/admin/users/{id}/unsuspend", post(unsuspend))
        .route("/api/v1/admin/reports", get(list_reports))
        .route("/api/v1/admin/moderation-log", get(moderation_log))
}

fn limit(uri: &Uri, default: u32, max: u32) -> ApiResult<u32> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let limit = query_u32(&pairs, "limit", default, (1, max), &mut errors);
    if errors.is_empty() {
        Ok(limit)
    } else {
        Err(ApiError::validation(errors))
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/users",
    tag = "admin",
    operation_id = "listAdminUsers",
    params(LimitQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Newest users with trust scores, activity counts and the summary of their newest origin record (never an address)", body = AdminUserListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`limit` range_1_200)", body = ErrorBody)
    )
)]
pub async fn list_users(
    Admin(_admin): Admin,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<AdminUserListResponse>> {
    let limit = limit(&uri, 80, 200)?;
    let settings = state.settings();
    let rows = state.storage.list_users(limit).await?;
    Ok(Json(AdminUserListResponse {
        items: rows
            .iter()
            .map(|row| {
                AdminUserItem::from_row(
                    row,
                    settings.origin_retention_months,
                    settings.troubling_retention_months,
                )
            })
            .collect(),
    }))
}

fn suspension_reason(body: &crate::extract::JsonObject) -> ApiResult<Option<String>> {
    let mut f = Fields::new(body);
    let reason = opt_reason(&mut f);
    f.finish()?;
    Ok(reason)
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/users/{id}/suspend",
    tag = "admin",
    operation_id = "suspendUser",
    params(("id" = String, Path, description = "User id")),
    request_body(content = SuspensionRequest, description = "Optional body"),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Suspended; audit `SUSPENDED` (ACTIVE → SUSPENDED)", body = SuspensionResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (already suspended)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`reason` length_0_800)", body = ErrorBody)
    )
)]
pub async fn suspend(
    Admin(admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<SuspensionResponse>> {
    let reason = suspension_reason(&body)?;
    if id.len() > ID_MAX {
        return Err(ApiError::not_found());
    }
    let user = state
        .storage
        .get_user(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if user.suspended_at.is_some() {
        return Err(ErrorCode::Conflict.into());
    }
    let user = state
        .storage
        .suspend_user(&id, reason, &admin.actor(), state.now())
        .await?;
    // Suspended users keep no live event streams.
    state.revocations.publish(Revocation::User(user.id.clone()));
    Ok(Json(SuspensionResponse {
        id: user.id,
        suspended: user.suspended_at.is_some(),
        suspended_at: rfc3339_opt(user.suspended_at),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/users/{id}/unsuspend",
    tag = "admin",
    operation_id = "unsuspendUser",
    params(("id" = String, Path, description = "User id")),
    request_body(content = SuspensionRequest, description = "Optional body"),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Active again; audit `UNSUSPENDED` (SUSPENDED → ACTIVE)", body = SuspensionResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (not suspended)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`reason` length_0_800)", body = ErrorBody)
    )
)]
pub async fn unsuspend(
    Admin(admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<SuspensionResponse>> {
    let reason =
        suspension_reason(&body)?.unwrap_or_else(|| UNSUSPENSION_REASON_DEFAULT.to_owned());
    if id.len() > ID_MAX {
        return Err(ApiError::not_found());
    }
    let user = state
        .storage
        .get_user(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if user.suspended_at.is_none() {
        return Err(ErrorCode::Conflict.into());
    }
    let user = state
        .storage
        .unsuspend_user(&id, Some(reason), &admin.actor(), state.now())
        .await?;
    Ok(Json(SuspensionResponse {
        id: user.id,
        suspended: user.suspended_at.is_some(),
        suspended_at: rfc3339_opt(user.suspended_at),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/reports",
    tag = "admin",
    operation_id = "listReports",
    params(LimitQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Feedback rows carrying a report reason, newest first", body = ReportListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`limit` range_1_200)", body = ErrorBody)
    )
)]
pub async fn list_reports(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<ReportListResponse>> {
    let limit = limit(&uri, 50, 200)?;
    let rows = state.storage.list_reports(limit).await?;
    Ok(Json(ReportListResponse {
        items: rows.iter().map(ReportItem::from_row).collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/moderation-log",
    tag = "admin",
    operation_id = "getModerationLog",
    params(ModerationLogQueryParams),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Audit rows, newest first", body = ModerationLogResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`limit` range_1_500, `targetType` enum, `targetId` length_1_128)", body = ErrorBody)
    )
)]
pub async fn moderation_log(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<ModerationLogResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let limit = query_u32(&pairs, "limit", 100, (1, 500), &mut errors);
    let target_type = enum_param(
        &pairs,
        "targetType",
        ModerationTargetType::parse,
        &mut errors,
    );
    let target_id = pairs
        .get("targetId")
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    if target_id.as_ref().is_some_and(|id| id.len() > ID_MAX) {
        errors.push(FieldError::new("targetId", &format!("length_1_{ID_MAX}")));
    }
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let events = state
        .storage
        .list_moderation_events(ModerationLogQuery {
            target_type,
            target_id,
            limit,
        })
        .await?;
    Ok(Json(ModerationLogResponse {
        items: events.iter().map(ModerationEventDto::from_event).collect(),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(list_users, suspend, unsuspend, list_reports, moderation_log),
    components(schemas(
        AdminUserListResponse,
        AdminUserItem,
        SuspensionRequest,
        SuspensionResponse,
        ReportListResponse,
        ReportItem,
        ModerationLogResponse
    ))
)]
pub struct UsersApi;
