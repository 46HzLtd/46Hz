//! Alerts outside the console, for the signed-in staff member's own browsers
//! ([`crate::staff::alerts`]).
//!
//! | route | auth |
//! |---|---|
//! | `GET /api/v1/admin/account/push` | staff |
//! | `POST /api/v1/admin/account/push` | staff, `staff_push:<account>` |
//! | `POST /api/v1/admin/account/push/remove` | staff |
//! | `POST /api/v1/admin/account/push/test` | staff, `staff_push:<account>` |
//!
//! The address a browser gives is only ever one of a push service that
//! browsers use, and no answer repeats it.

use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_core::crypto::sha256_hex;
use hz_core::domain::is_supported_locale;
use utoipa::OpenApi;

use crate::api::admin::{
    StaffPushRemoveRequest, StaffPushRequest, StaffPushResponse, StaffPushTestResponse,
};
use crate::api::common::ErrorBody;
use crate::auth::{Staff, StaffSession};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::rate_limit::keys;
use crate::staff::alerts;
use crate::state::AppState;
use crate::web_push::{Delivery, Subscription};

/// Calls one account may make in a minute: each may reach a push service.
const CALLS_PER_MINUTE: u32 = 20;
const FIELD_MAX: usize = 2_048;
const ORIGIN_MAX: usize = 255;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/account/push",
            get(push_state).post(subscribe),
        )
        .route("/api/v1/admin/account/push/remove", post(remove))
        .route("/api/v1/admin/account/push/test", post(send_test))
}

fn limited(state: &AppState, staff: &StaffSession) -> ApiResult<()> {
    let decision =
        state
            .rate_limiter
            .check(&keys::staff_push(&staff.account_id), CALLS_PER_MINUTE, 60);
    if decision.allowed {
        Ok(())
    } else {
        Err(ApiError::rate_limited(decision.reset_ms.div_ceil(1000)))
    }
}

async fn answer(state: &AppState, browsers: i64) -> ApiResult<Json<StaffPushResponse>> {
    Ok(Json(StaffPushResponse {
        public_key: alerts::server_key(state).await?.public_key(),
        browsers,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/account/push",
    tag = "admin",
    operation_id = "getStaffPush",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "What a browser subscribes with, and how many of the caller's browsers take alerts", body = StaffPushResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody)
    )
)]
pub async fn push_state(
    Staff(staff): Staff,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffPushResponse>> {
    let browsers = state
        .storage
        .count_staff_push_subscriptions(&staff.account_id)
        .await?;
    answer(&state, browsers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/push",
    tag = "admin",
    operation_id = "subscribeStaffPush",
    request_body = StaffPushRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The browser takes alerts for the caller's account (again: the same browser counts once)", body = StaffPushResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`endpoint` push_service, `p256dh` | `auth` key, `locale` enum)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED", body = ErrorBody)
    )
)]
pub async fn subscribe(
    Staff(staff): Staff,
    State(state): State<AppState>,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<StaffPushResponse>> {
    limited(&state, &staff)?;
    let mut f = Fields::new(&body);
    let endpoint = f.string_len("endpoint", 1, FIELD_MAX);
    let p256dh = f.string_len("p256dh", 1, FIELD_MAX);
    let auth = f.string_len("auth", 1, FIELD_MAX);
    let locale = f.string_len("locale", 1, 16);
    f.finish()?;
    let (Some(endpoint), Some(p256dh), Some(auth), Some(locale)) = (endpoint, p256dh, auth, locale)
    else {
        return Err(ApiError::field("*", "type"));
    };
    if !is_supported_locale(&locale) {
        return Err(ApiError::field("locale", "enum"));
    }
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .filter(|origin| origin.len() <= ORIGIN_MAX)
        .unwrap_or_default();
    let development = !state.config.env.is_production();
    let subscription =
        Subscription::new(&endpoint, &p256dh, &auth, origin, development).map_err(|field| {
            match field {
                "endpoint" => ApiError::field(field, "push_service"),
                _ => ApiError::field(field, "key"),
            }
        })?;
    let browsers = alerts::remember(&state, &staff.account_id, &subscription, &locale).await?;
    answer(&state, browsers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/push/remove",
    tag = "admin",
    operation_id = "unsubscribeStaffPush",
    request_body = StaffPushRemoveRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The browser with that address, or every browser of the caller, takes no more alerts", body = StaffPushResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`endpoint` length_1_2048)", body = ErrorBody)
    )
)]
pub async fn remove(
    Staff(staff): Staff,
    State(state): State<AppState>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<StaffPushResponse>> {
    let mut f = Fields::new(&body);
    let endpoint = f.opt_string_len("endpoint", 1, FIELD_MAX);
    f.finish()?;
    match endpoint {
        // Whoever knows the secret address is that browser, whichever account
        // switched the alerts on in it.
        Some(endpoint) => {
            state
                .storage
                .delete_staff_push_subscription(&sha256_hex(&endpoint))
                .await?;
        }
        None => {
            state
                .storage
                .delete_staff_push_subscriptions_of(&staff.account_id)
                .await?;
        }
    }
    let browsers = state
        .storage
        .count_staff_push_subscriptions(&staff.account_id)
        .await?;
    answer(&state, browsers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/push/test",
    tag = "admin",
    operation_id = "testStaffPush",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "A message that says the alerts work went to every browser of the caller: how many push services took it, and why the others did not (`HTTP_403`, `NETWORK`, `TIMEOUT`, `GONE`)", body = StaffPushTestResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED", body = ErrorBody)
    )
)]
pub async fn send_test(
    Staff(staff): Staff,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffPushTestResponse>> {
    limited(&state, &staff)?;
    let deliveries = alerts::send_test(&state, &staff.account_id).await?;
    let (mut sent, mut failures) = (0, Vec::new());
    for delivery in deliveries {
        match delivery {
            Delivery::Taken => sent += 1,
            Delivery::Gone => failures.push("GONE".to_owned()),
            Delivery::Failed(code) => failures.push(code),
        }
    }
    Ok(Json(StaffPushTestResponse { sent, failures }))
}

#[derive(OpenApi)]
#[openapi(
    paths(push_state, subscribe, remove, send_test),
    components(schemas(
        StaffPushResponse,
        StaffPushRequest,
        StaffPushRemoveRequest,
        StaffPushTestResponse
    ))
)]
pub struct PushApi;
