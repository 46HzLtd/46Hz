//! The signed-in staff member's own account ("My account"; any role):
//! rotating their three-word passphrase and moving to another authenticator
//! app.
//!
//! | route | auth |
//! |---|---|
//! | `GET /api/v1/admin/account` | staff |
//! | `POST /api/v1/admin/account/passphrase` | staff, `admin_login:<ip>` |
//! | `POST /api/v1/admin/account/authenticator` | staff, `staff_code:<account>` |
//! | `POST /api/v1/admin/account/authenticator/confirm` | staff, the ticket of the call above, `staff_code:<account>` |
//!
//! A signed-in staff member can generate three fresh words for their own
//! account at any time after confirming their current three words. Rotation
//! clears any initial expiry and development flag, bumps the account's
//! credential version so every other session of the account ends at once
//! (their event streams too), and returns the new words once
//! (`Cache-Control: no-store`) along with a fresh token/cookie that keeps the
//! expiry of the token it replaces: no call here extends a session. These
//! routes are web-only by product decision: the native apps never call them.
//!
//! A new phone: a code of the app they have earns a ticket and a new app to
//! register ([`crate::staff::authenticator`]); its first code puts it in the
//! old one's place, with the same effect on the other sessions. Someone who
//! lost the old one asks an admin (or the server console) for a reset.

use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_core::ErrorCode;
use hz_core::crypto::constant_time_eq;
use hz_core::staff::{normalize_passphrase, stored_iterations};
use hz_core::totp::TotpSecret;
use hz_storage::{StaffAccount, StorageError};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    AdminLoginResponse, RotateStaffPassphraseRequest, RotateStaffPassphraseResponse,
    StaffCodeRequest, StaffCodeStepResponse, StaffOwnAccountResponse, StaffSessionAccount,
    StaffTicketCodeRequest,
};
use crate::api::common::ErrorBody;
use crate::api::{rfc3339, rfc3339_opt};
use crate::auth::{Staff, StaffSession};
use crate::client_ip::ClientIp;
use crate::cookies::PendingCookies;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::rate_limit::{RateRule, keys};
use crate::routes::admin::session::{only_code, sign_in, ticket_and_code};
use crate::sse::Revocation;
use crate::staff::authenticator::{TicketPurpose, check_code, code_step, registered_app};
use crate::staff::{IssueError, issue_passphrase, may_sign_in};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/account", get(account))
        .route("/api/v1/admin/account/passphrase", post(rotate_passphrase))
        .route(
            "/api/v1/admin/account/authenticator",
            post(replace_authenticator),
        )
        .route(
            "/api/v1/admin/account/authenticator/confirm",
            post(confirm_authenticator),
        )
}

/// The caller's account row (it was ACTIVE with this version a moment ago).
async fn own_account(state: &AppState, session: &StaffSession) -> ApiResult<StaffAccount> {
    let production = state.config.env.is_production();
    state
        .storage
        .get_staff_account(&session.account_id)
        .await?
        .filter(|a| {
            may_sign_in(a, production) && a.credential_version == session.credential_version
        })
        .ok_or_else(ApiError::unauthenticated)
}

/// After the holder changed their own words or app: the account's other
/// sessions are dead (their streams end now), the caller continues with a
/// fresh token that keeps the expiry of the one it replaces.
async fn reissue(
    state: &AppState,
    session: &StaffSession,
    account: &StaffAccount,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> ApiResult<AdminLoginResponse> {
    state
        .revocations
        .publish(Revocation::StaffAccount(account.id.clone()));
    sign_in(
        state,
        account,
        Some(session.expires_at),
        headers,
        uri,
        cookies,
    )
    .await
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/account",
    tag = "admin",
    operation_id = "getStaffAccount",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The caller's own account", body = StaffOwnAccountResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody)
    )
)]
pub async fn account(
    Staff(staff): Staff,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffOwnAccountResponse>> {
    let account = own_account(&state, &staff).await?;
    Ok(Json(StaffOwnAccountResponse {
        account: StaffSessionAccount::from_account(&account),
        status: account.status,
        last_login_at: rfc3339_opt(account.last_login_at),
        created_at: rfc3339(account.created_at),
        authenticator_since: rfc3339_opt(account.authenticator.as_ref().map(|a| a.enabled_at)),
        session_expires_at: rfc3339(staff.expires_at),
    }))
}

async fn rotate_own_passphrase(
    state: &AppState,
    staff: &StaffSession,
    account: &StaffAccount,
    current_passphrase: &str,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> ApiResult<RotateStaffPassphraseResponse> {
    let refused = || ApiError::new(ErrorCode::InvalidCredentials);
    let Some(words) = normalize_passphrase(current_passphrase) else {
        return Err(refused());
    };
    let (Some(stored_digest), Some(iterations)) = (
        account.passphrase_digest.as_deref(),
        account.passphrase_iterations.and_then(stored_iterations),
    ) else {
        return Err(refused());
    };
    let current_digest = state.staff_crypto.digest_async(&words, iterations).await?;
    if !constant_time_eq(current_digest.as_bytes(), stored_digest.as_bytes()) {
        return Err(refused());
    }
    let now = state.now();
    if account.words_expired(now) {
        return Err(ErrorCode::EnrollmentExpired.into());
    }
    let (storage, account_id, expected_version, current_digest) = (
        &state.storage,
        account.id.as_str(),
        staff.credential_version,
        current_digest.as_str(),
    );
    let (passphrase, changed) = issue_passphrase(&state.staff_crypto, |next| async move {
        storage
            .rotate_own_staff_passphrase(account_id, expected_version, current_digest, next, now)
            .await
    })
    .await
    .map_err(|err| match err {
        IssueError::Storage(StorageError::Conflict(_)) => ApiError::unauthenticated(),
        other => ApiError::from(other),
    })?;
    tracing::info!(account = %changed.id, "staff rotated their own passphrase");
    let session = reissue(state, staff, &changed, headers, uri, cookies).await?;
    Ok(RotateStaffPassphraseResponse {
        passphrase,
        session,
    })
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/passphrase",
    tag = "admin",
    operation_id = "rotateOwnStaffPassphrase",
    request_body = RotateStaffPassphraseRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Three new words generated for the caller's own account, shown this once (`Cache-Control: no-store`). The old words stop working immediately, the account's other sessions end, and the caller gets a fresh token (cookie; `staffToken` for non-web clients) with the expiry of the one it replaces", body = RotateStaffPassphraseResponse),
        (status = 401, description = "UNAUTHENTICATED (expired or superseded session), INVALID_CREDENTIALS (current three words do not match), ENROLLMENT_EXPIRED (current unused words expired)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`currentPassphrase`: `type` when missing or not a string)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (admin_login)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn rotate_passphrase(
    Staff(staff): Staff,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<impl IntoResponse> {
    state.rate_limiter.enforce_client(
        keys::admin_login,
        &client,
        RateRule::AdminLogin,
        &state.settings(),
    )?;
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let current = f.verbatim_string("currentPassphrase");
    f.finish()?;
    let Some(current) = current else {
        return Err(ApiError::bad_request());
    };
    let account = own_account(&state, &staff).await?;
    let response =
        rotate_own_passphrase(&state, &staff, &account, &current, &headers, &uri, &cookies).await?;
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(response)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/authenticator",
    tag = "admin",
    operation_id = "replaceStaffAuthenticator",
    request_body = StaffCodeRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Another authenticator app to register, shown this once (`Cache-Control: no-store`). Nothing changes until its first code reaches `/admin/account/authenticator/confirm` with `ticket`", body = StaffCodeStepResponse),
        (status = 401, description = "UNAUTHENTICATED, STAFF_CODE_INVALID (not the code of now of the app the account has, or one that was used already), STAFF_SIGN_IN_EXPIRED (the account has no app: it registers one at its next sign-in)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`code`: `type` when missing or not a string)", body = ErrorBody),
        (status = 423, description = "STAFF_LOCKED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (staff_code of the account; wrong codes count for a day)", body = ErrorBody)
    )
)]
pub async fn replace_authenticator(
    Staff(staff): Staff,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<impl IntoResponse> {
    let code = only_code(body)?;
    let account = own_account(&state, &staff).await?;
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    let Some((secret, last_step)) = registered_app(&state, &account)? else {
        return Err(ErrorCode::StaffSignInExpired.into());
    };
    let step = check_code(&state, &account, &secret, &code, Some(last_step))?;
    if !state
        .storage
        .use_staff_code(&account.id, staff.credential_version, step)
        .await?
    {
        return Err(ErrorCode::StaffCodeInvalid.into());
    }
    let next = code_step(
        &state,
        &account,
        TicketPurpose::ReplaceApp,
        Some(TotpSecret::generate()),
        None,
    );
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(next)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/authenticator/confirm",
    tag = "admin",
    operation_id = "confirmStaffAuthenticator",
    request_body = StaffTicketCodeRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The new app is registered and the old one's codes stop working. The account's other sessions end, and the caller gets a fresh token (cookie; `staffToken` for non-web clients) with the expiry of the one it replaces", body = AdminLoginResponse),
        (status = 401, description = "UNAUTHENTICATED (also a session the account moved on from), STAFF_CODE_INVALID (not the new app's code of now; the ticket keeps working), STAFF_SIGN_IN_EXPIRED (the ticket expired: start again)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`ticket`, `code`: `type` when missing or not a string)", body = ErrorBody),
        (status = 423, description = "STAFF_LOCKED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (staff_code of the account; wrong codes count for a day)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn confirm_authenticator(
    Staff(staff): Staff,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<AdminLoginResponse>> {
    let (sealed, code) = ticket_and_code(body)?;
    let account = own_account(&state, &staff).await?;
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    let secret = state
        .staff_crypto
        .open_ticket(&sealed, TicketPurpose::ReplaceApp, state.now())
        .filter(|t| {
            t.account_id == account.id && t.credential_version == account.credential_version
        })
        .and_then(|t| t.new_app)
        .ok_or_else(|| ApiError::new(ErrorCode::StaffSignInExpired))?;
    let step = check_code(&state, &account, &secret, &code, None)?;
    let sealed = state.staff_crypto.seal_authenticator(&account.id, &secret);
    let changed = state
        .storage
        .replace_staff_authenticator(
            &account.id,
            staff.credential_version,
            &sealed,
            step,
            state.now(),
        )
        .await
        .map_err(|error| match error {
            StorageError::Conflict(_) | StorageError::NotFound => ApiError::unauthenticated(),
            other => other.into(),
        })?;
    tracing::info!(account = %changed.id, "staff registered another authenticator app");
    reissue(&state, &staff, &changed, &headers, &uri, &cookies)
        .await
        .map(Json)
}

#[derive(OpenApi)]
#[openapi(
    paths(
        account,
        rotate_passphrase,
        replace_authenticator,
        confirm_authenticator
    ),
    components(schemas(
        StaffOwnAccountResponse,
        RotateStaffPassphraseRequest,
        RotateStaffPassphraseResponse
    ))
)]
pub struct AccountApi;

#[cfg(test)]
mod tests {
    use hz_core::StaffRole;

    use super::*;
    use crate::auth::StaffLock;

    #[tokio::test]
    async fn rotate_own_passphrase_refuses_stale_version_without_rotating_or_reissuing() {
        let app = crate::testing::TestApp::builder().build().await;
        let admin = app.dev_staff(StaffRole::Admin).clone();
        let account = app
            .create_staff("race.one", StaffRole::Moderator, "abacus river stone")
            .await;
        let stale_version = account.credential_version;
        let token = app.token_for(&account).await;
        let claims = app.state.staff_tokens.verify(&token, app.now()).unwrap();
        let open = StaffLock::OpenUntil(app.now() + chrono::Duration::minutes(30));
        let stale_session = StaffSession::new(&claims, &account, open);

        // Another admin changes the role concurrently, bumping credential_version.
        let bumped = app
            .storage()
            .update_staff_account(
                &account.id,
                hz_storage::StaffAccountUpdate {
                    role: Some(StaffRole::Admin),
                    ..Default::default()
                },
                Some(&admin.actor()),
                app.now(),
            )
            .await
            .unwrap();
        assert_eq!(bumped.credential_version, stale_version + 1);

        let cookies = PendingCookies::default();
        let err = rotate_own_passphrase(
            &app.state,
            &stale_session,
            &account,
            "abacus river stone",
            &HeaderMap::new(),
            &Uri::from_static("/api/v1/admin/account/passphrase"),
            &cookies,
        )
        .await
        .unwrap_err();
        assert_eq!(err, ApiError::unauthenticated());
        assert_eq!(format!("{cookies:?}"), "PendingCookies { queued: 0 }");

        let stored = app
            .storage()
            .get_staff_account(&account.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.credential_version, stale_version + 1);
        assert_eq!(stored.passphrase_digest, account.passphrase_digest);
        app.close().await;
    }
}
