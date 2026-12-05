//! Staff account management (ADMIN). Accounts are never deleted: they are
//! disabled. Creating an account and resetting one both generate three words
//! and answer them once.
//!
//! | route | auth |
//! |---|---|
//! | `GET /api/v1/admin/staff` | ADMIN |
//! | `POST /api/v1/admin/staff` | ADMIN |
//! | `PATCH /api/v1/admin/staff/{id}` | ADMIN |
//! | `POST /api/v1/admin/staff/{id}/reset` | ADMIN |
//! | `GET /api/v1/admin/staff/{id}/events` | ADMIN |
//!
//! The three words are returned once (`Cache-Control: no-store`), never
//! logged and stored only as a digest; unused initial or reset words expire
//! after `staffEnrollmentDays`, and stay valid once the holder signs in (or
//! rotates them on `/admin/account`). The login id is the account's handle
//! (server console, this list, records); it is never typed at sign-in. A role
//! or status change and a reset (new words) end the account's sessions at
//! once (credential version + 1, their event streams are told). Inside the
//! write transaction an admin cannot change their own role or status or reset
//! themselves (`409 SELF_CHANGE_REFUSED`; their own words are rotated in My
//! account), and no change may leave the console without an ACTIVE ADMIN
//! (`409 LAST_ADMIN`). An account without working words (`needsReset`) cannot
//! be enabled before it is reset.

use std::collections::HashMap;

use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use hz_core::staff::{LOGIN_ID_PATTERN, normalize_display_name, normalize_login_id};
use hz_core::{StaffAccountStatus, StaffRole};
use hz_storage::{NewStaffAccount, StaffAccount, StaffAccountUpdate};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    CreateStaffRequest, StaffAccountEventDto, StaffAccountLimits, StaffAccountSummary,
    StaffEventListResponse, StaffListResponse, StaffPassphraseResponse, UpdateStaffRequest,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody};
use crate::sse::Revocation;
use crate::staff::{enrollment_expiry, issue_passphrase};
use crate::state::AppState;

/// Events listed per account.
pub const EVENTS_LIMIT: u32 = 100;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/staff", get(list).post(create))
        .route("/api/v1/admin/staff/{id}", patch(update))
        .route("/api/v1/admin/staff/{id}/reset", post(reset))
        .route("/api/v1/admin/staff/{id}/events", get(events))
}

fn summary(state: &AppState, account: &StaffAccount) -> StaffAccountSummary {
    StaffAccountSummary::from_account(account, state.now())
}

/// Reads `loginId` (normalized) and `displayName`.
fn login_id_field(f: &mut Fields<'_>) -> Option<String> {
    let raw = f.string("loginId")?;
    let id = normalize_login_id(&raw);
    if id.is_none() {
        f.push("loginId", LOGIN_ID_PATTERN);
    }
    id
}

fn display_name_field(f: &mut Fields<'_>, required: bool) -> Option<String> {
    let raw = if required {
        f.string("displayName")?
    } else {
        f.opt_string("displayName")?
    };
    match normalize_display_name(&raw) {
        Ok(name) => Some(name),
        Err(code) => {
            f.push("displayName", &code);
            None
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/staff",
    tag = "admin",
    operation_id = "listStaffAccounts",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Every staff account (never deleted, so disabled ones too), by login id, with the form rules", body = StaffListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody)
    )
)]
pub async fn list(
    Admin(_admin): Admin,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffListResponse>> {
    let accounts = state.storage.list_staff_accounts().await?;
    Ok(Json(StaffListResponse {
        items: accounts.iter().map(|a| summary(&state, a)).collect(),
        limits: StaffAccountLimits::default(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/staff",
    tag = "admin",
    operation_id = "createStaffAccount",
    request_body = CreateStaffRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "The new account (ACTIVE at once) and its three-word passphrase, shown this once (`Cache-Control: no-store`): unused words expire at `account.enrollmentExpiresAt` (`staffEnrollmentDays`), and stay valid once used to sign in", body = StaffPassphraseResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 409, description = "LOGIN_ID_TAKEN", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`loginId`: `pattern`; `displayName`: `length_{min}_{max}`, `control_chars`; `role`: `enum`)", body = ErrorBody)
    )
)]
pub async fn create(
    Admin(admin): Admin,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<impl IntoResponse> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let login_id = login_id_field(&mut f);
    let display_name = display_name_field(&mut f, true);
    let role = f.enum_value("role", StaffRole::parse);
    f.finish()?;
    let (Some(login_id), Some(display_name), Some(role)) = (login_id, display_name, role) else {
        return Err(ApiError::bad_request());
    };
    let now = state.now();
    let enrollment_expires_at = enrollment_expiry(state.settings().staff_enrollment_days, now);
    let actor = admin.actor();
    let (storage, actor, login_id, display_name) = (
        &state.storage,
        &actor,
        login_id.as_str(),
        display_name.as_str(),
    );
    let (passphrase, account) = issue_passphrase(&state.staff_crypto, |passphrase| async move {
        storage
            .create_staff_account(
                NewStaffAccount {
                    login_id: login_id.to_owned(),
                    display_name: display_name.to_owned(),
                    role,
                    passphrase,
                    enrollment_expires_at: Some(enrollment_expires_at),
                    dev_seeded: false,
                },
                Some(actor),
                now,
            )
            .await
    })
    .await?;
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    tracing::info!(account = %account.id, role = role.as_str(), by = %admin.account_id, "staff account created");
    let response = StaffPassphraseResponse {
        account: summary(&state, &account),
        passphrase,
    };
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(response),
    ))
}

#[utoipa::path(
    patch,
    path = "/api/v1/admin/staff/{id}",
    tag = "admin",
    operation_id = "updateStaffAccount",
    params(("id" = String, Path, description = "Staff account id")),
    request_body = UpdateStaffRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The account after the change (a role or status change ends its sessions)", body = StaffAccountSummary),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "SELF_CHANGE_REFUSED (your own role or status), LAST_ADMIN (no ACTIVE ADMIN would remain)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`displayName`: `length_{min}_{max}`, `control_chars`; `role`: `enum`; `status`: `enum`, or `needs_reset` when an account with no working three-word passphrase is enabled: reset it first)", body = ErrorBody)
    )
)]
pub async fn update(
    Admin(admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<StaffAccountSummary>> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let display_name = display_name_field(&mut f, false);
    let role = f.opt_enum("role", StaffRole::parse);
    let status = f.opt_enum("status", StaffAccountStatus::parse);
    f.finish()?;
    let before = state
        .storage
        .get_staff_account(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let account = state
        .storage
        .update_staff_account(
            &id,
            StaffAccountUpdate {
                display_name,
                role,
                status,
            },
            Some(&admin.actor()),
            state.now(),
        )
        .await?;
    if account.credential_version != before.credential_version {
        state
            .revocations
            .publish(Revocation::StaffAccount(account.id.clone()));
        tracing::info!(
            account = %account.id,
            role = account.role.as_str(),
            status = account.status.as_str(),
            by = %admin.account_id,
            "staff account role or status changed"
        );
    }
    Ok(Json(summary(&state, &account)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/staff/{id}/reset",
    tag = "admin",
    operation_id = "resetStaffAccount",
    params(("id" = String, Path, description = "Staff account id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Three new words for the account, shown this once (`Cache-Control: no-store`): older words stop working and every live session ends; unused words expire at `account.enrollmentExpiresAt` and stay valid once used to sign in. The status is kept: a DISABLED account stays DISABLED until it is enabled", body = StaffPassphraseResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "SELF_CHANGE_REFUSED (yourself), LAST_ADMIN (the last ACTIVE ADMIN)", body = ErrorBody)
    )
)]
pub async fn reset(
    Admin(admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<impl IntoResponse> {
    let now = state.now();
    let enrollment_expires_at = enrollment_expiry(state.settings().staff_enrollment_days, now);
    let actor = admin.actor();
    let (storage, actor, target) = (&state.storage, &actor, id.as_str());
    let (passphrase, account) = issue_passphrase(&state.staff_crypto, |passphrase| async move {
        storage
            .reset_staff_account(target, passphrase, enrollment_expires_at, Some(actor), now)
            .await
    })
    .await?;
    state
        .revocations
        .publish(Revocation::StaffAccount(account.id.clone()));
    tracing::info!(account = %account.id, by = %admin.account_id, "staff account reset");
    let response = StaffPassphraseResponse {
        account: summary(&state, &account),
        passphrase,
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(response)))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/staff/{id}/events",
    tag = "admin",
    operation_id = "listStaffAccountEvents",
    params(("id" = String, Path, description = "Staff account id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The account's events, newest first (at most 100)", body = StaffEventListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody)
    )
)]
pub async fn events(
    Admin(_admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<StaffEventListResponse>> {
    let accounts = state.storage.list_staff_accounts().await?;
    if !accounts.iter().any(|a| a.id == id) {
        return Err(ApiError::not_found());
    }
    let names: HashMap<&str, &str> = accounts
        .iter()
        .map(|a| (a.id.as_str(), a.display_name.as_str()))
        .collect();
    let events = state
        .storage
        .list_staff_account_events(&id, EVENTS_LIMIT)
        .await?;
    Ok(Json(StaffEventListResponse {
        items: events
            .into_iter()
            .map(|e| StaffAccountEventDto {
                actor_name: e
                    .actor_id
                    .as_deref()
                    .and_then(|actor| names.get(actor))
                    .map(|name| (*name).to_owned()),
                id: e.id,
                account_id: e.account_id,
                action: e.action,
                actor_id: e.actor_id,
                detail: e.detail,
                created_at: rfc3339(e.created_at),
            })
            .collect(),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(list, create, update, reset, events),
    components(schemas(
        StaffListResponse,
        StaffAccountSummary,
        StaffAccountLimits,
        CreateStaffRequest,
        UpdateStaffRequest,
        StaffPassphraseResponse,
        StaffAccountEventDto,
        StaffEventListResponse,
        hz_core::StaffAccountStatus,
        hz_core::StaffEventAction
    ))
)]
pub struct StaffApi;
