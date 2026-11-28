//! Staff sessions (spec-api §7.20, contract §4): personal accounts that sign
//! in with a passkey.
//!
//! | route | auth |
//! |---|---|
//! | `POST /api/v1/admin/login/options` | public, not limited (a challenge, no account) |
//! | `POST /api/v1/admin/login` | public, `admin_login:<ip>` (adminLogin limits plus the IPv6 /48 aggregate, checked first; successes count too); a staff token presented with a successful sign-in is revoked, it is replaced by the new one |
//! | `POST /api/v1/admin/logout` | optional staff; revokes the presented token server-side and clears the staff cookie (`__Host-46hz_admin`, and `46hz_admin`) |
//! | `GET /api/v1/admin/session` | optional staff; never 401 |
//!
//! A staff member signs in with a passkey alone: a discoverable credential
//! with user verification answers the challenge of `login/options`, and the
//! passkey names its account (no login id). One answer
//! (`INVALID_CREDENTIALS`) for an unknown passkey, an assertion that does
//! not verify, a challenge expired or already answered, and a disabled
//! account. The first passkey of an account is enrolled with its enrollment
//! words ([`super::enroll`]); the words never sign anyone in. A body of the
//! retired words sign-in (`passphrase`) is `422 CLIENT_UPDATE_REQUIRED`
//! with the localized text, one of the older passcode sign-in (`passcode`
//! alone) `401 INVALID_PASSCODE`, so an old app or page can say it is out of
//! date.
//!
//! `staffToken` is in the JSON only for non-web clients
//! ([`crate::auth::tokens_in_body`]); browsers get the HttpOnly cookie only.
//! Revocations are persisted and reloaded at boot (see [`crate::auth::StaffTokens`]).

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use hz_core::ErrorCode;
use hz_core::passkey::ChallengePurpose;
use hz_storage::{StaffAccount, StaffLoginSuccess};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    AdminLoginRequest, AdminLoginResponse, AdminSessionResponse, StaffCapabilities,
    StaffSessionAccount,
};
use crate::api::common::ErrorBody;
use crate::api::passkey::{
    PasskeyAssertion, PasskeyAssertionResponse, PasskeyCredentialDescriptor, PasskeyRequestOptions,
};
use crate::api::rfc3339;
use crate::auth::{MaybeStaff, StaffSession, digest_hex, tokens_in_body};
use crate::client_ip::ClientIp;
use crate::cookies::{Credential, PendingCookies, clear_credential, is_https, staff_cookie};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::passkey::{
    AssertionJson, consume_challenge, credential_field, open_challenge, request_options,
    verify_assertion,
};
use crate::rate_limit::{RateRule, keys};
use crate::sse::Revocation;
use crate::staff::may_sign_in;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/login/options", post(login_options))
        .route("/api/v1/admin/login", post(login))
        .route("/api/v1/admin/logout", post(logout))
        .route("/api/v1/admin/session", get(session))
}

fn secure(state: &AppState, headers: &HeaderMap, uri: &Uri) -> bool {
    state.config.cookie_secure || is_https(headers, uri)
}

/// Revokes `session` server-side, durably (it stays revoked across a server
/// restart until it expires); event streams opened with it end too. The
/// token dies in this process at once even when the write fails (logged: the
/// revocation then lasts only until the next restart).
pub(crate) async fn revoke(state: &AppState, session: &StaffSession) {
    state
        .staff_tokens
        .revoke(session.token_digest, session.expires_at, state.now());
    state
        .revocations
        .publish(Revocation::Staff(session.token_digest));
    if let Err(error) = state
        .storage
        .revoke_staff_token(&digest_hex(&session.token_digest), session.expires_at)
        .await
    {
        tracing::error!(%error, "staff token revocation was not persisted");
    }
}

/// Issues a token for `account` (as stored now), sets the staff cookie and
/// builds the response every sign-in and re-issue returns. `until` is the
/// expiry of the token a re-issue replaces: the new one ends when that one
/// would have, so no call made with a session extends it. A sign-in (`None`)
/// starts a fresh 12 hours.
pub(crate) fn sign_in(
    state: &AppState,
    account: &StaffAccount,
    until: Option<DateTime<Utc>>,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> AdminLoginResponse {
    let now = state.now();
    let (token, expires_at) = match until {
        Some(until) => state.staff_tokens.issue_until(
            &account.id,
            account.role,
            account.credential_version,
            until,
        ),
        None => state.staff_tokens.issue_for(account, now),
    };
    cookies.push(staff_cookie(
        &token,
        (expires_at - now).num_seconds(),
        secure(state, headers, uri),
    ));
    AdminLoginResponse {
        role: account.role,
        expires_at: rfc3339(expires_at),
        staff_token: tokens_in_body(headers).then_some(token),
        capabilities: StaffCapabilities::for_staff(
            Some(account.role),
            account.may_receive_requests(),
        ),
        account: Some(StaffSessionAccount::from_account(account)),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/login/options",
    tag = "admin",
    operation_id = "adminLoginOptions",
    responses(
        (status = 200, description = "The options of a passkey sign-in (`navigator.credentials.get()`, `Cache-Control: no-store`): a challenge that answers once within `timeout` milliseconds, user verification required, no `allowCredentials` (the authenticator offers its discoverable passkeys). Not rate limited: it touches no account", body = PasskeyRequestOptions)
    )
)]
pub async fn login_options(State(state): State<AppState>) -> impl IntoResponse {
    let challenge = state
        .passkeys
        .issue(ChallengePurpose::Login, &[], state.now());
    let options = request_options(state.passkeys.rp(), &challenge, &[]);
    ([(header::CACHE_CONTROL, "no-store")], Json(options))
}

/// A passkey sign-in: the challenge (verified without consuming its nonce
/// until the assertion and account pass), the passkey by its credential id,
/// the assertion, the account (ACTIVE, and in production not a development
/// account), consuming the nonce, then the write that re-checks the account
/// version and the counter. Every refusal is the same `INVALID_CREDENTIALS`.
async fn authenticate(state: &AppState, assertion: &AssertionJson) -> ApiResult<StaffAccount> {
    let refused = || ApiError::new(ErrorCode::InvalidCredentials);
    let (challenge, opened) = open_challenge(
        state,
        CEREMONY,
        &assertion.client_data_json,
        ChallengePurpose::Login,
        &[],
        ErrorCode::InvalidCredentials,
    )?;
    let Some((passkey, account)) = state.storage.find_staff_passkey(&assertion.raw_id).await?
    else {
        tracing::info!(
            ceremony = CEREMONY,
            reason = "unknown_credential",
            "passkey ceremony refused"
        );
        return Err(refused());
    };
    let used = verify_assertion(
        state,
        CEREMONY,
        &challenge,
        &passkey,
        &account,
        assertion,
        true,
        ErrorCode::InvalidCredentials,
    )?;
    if !may_sign_in(&account, state.config.env.is_production()) {
        tracing::info!(
            ceremony = CEREMONY,
            reason = "account",
            "passkey ceremony refused"
        );
        return Err(refused());
    }
    consume_challenge(state, CEREMONY, opened, ErrorCode::InvalidCredentials)?;
    let recorded = state
        .storage
        .record_staff_login_success(
            &account.id,
            StaffLoginSuccess {
                credential_version: account.credential_version,
                passkey: used,
            },
            state.now(),
        )
        .await?;
    if !recorded {
        // Since the account was read: disabled, changed (a passkey removed,
        // a reset, a role change), the passkey gone, or a parallel sign-in
        // moved its counter past this one.
        tracing::info!(
            ceremony = CEREMONY,
            reason = "changed",
            "passkey ceremony refused"
        );
        return Err(refused());
    }
    Ok(account)
}

const CEREMONY: &str = "sign-in";

#[utoipa::path(
    post,
    path = "/api/v1/admin/login",
    tag = "admin",
    operation_id = "adminLogin",
    request_body = AdminLoginRequest,
    responses(
        (status = 200, description = "Signed 12-hour staff token for the account the passkey belongs to; sets the 46hz_admin cookie (`staffToken` in the body for non-web clients only). A staff token presented with the request is revoked: the new one replaces it", body = AdminLoginResponse),
        (status = 401, description = "INVALID_CREDENTIALS (an unknown passkey, an assertion that does not verify: origin, relying party, challenge expired or already answered, user verification, signature, a counter that went backwards; a disabled account, a development account in production; one answer for all), INVALID_PASSCODE (a retired `{passcode}` body from a very old app or page)", body = ErrorBody),
        (status = 422, description = "CLIENT_UPDATE_REQUIRED (a body of the retired words sign-in, `passphrase`/`code`, from an app or page built before passkeys; `message` carries the localized text), VALIDATION_FAILED (`credential`: `type` when missing or not an object, `invalid` when it is not an AuthenticationResponseJSON)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (admin_login, checked before anything else; every sign-in counts)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn login(
    State(state): State<AppState>,
    MaybeStaff(previous): MaybeStaff,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<AdminLoginResponse>> {
    let settings = state.settings();
    // The limiter runs before anything else: even a good passkey is refused
    // while limited (v0.2.2 parity), and a success never resets it.
    state.rate_limiter.enforce_client(
        keys::admin_login,
        &client,
        RateRule::AdminLogin,
        &settings,
    )?;
    let JsonBody(body) = body?;
    if !body.contains_key("credential") {
        if body.contains_key("passphrase") || body.contains_key("code") {
            tracing::info!(
                "staff login refused: a words sign-in from a client built before passkeys"
            );
            let locale = resolve_request_locale(None, &headers, false, &settings.default_locale);
            return Err(ApiError::localized(
                ErrorCode::ClientUpdateRequired,
                &locale,
            ));
        }
        if body.contains_key("passcode") {
            tracing::info!("staff login refused: a retired passcode login from an outdated client");
            return Err(ErrorCode::InvalidPasscode.into());
        }
    }
    let mut f = Fields::new(&body);
    let assertion = credential_field(&mut f, "credential", AssertionJson::parse);
    f.finish()?;
    let Some(assertion) = assertion else {
        return Err(ApiError::bad_request());
    };
    let account = authenticate(&state, &assertion).await?;
    // The new token replaces the one this request presented (the cookie it
    // overwrites included): that one can no longer be used or logged out.
    if let Some(previous) = previous {
        revoke(&state, &previous).await;
    }
    tracked.set_actor(&account.id, &account.login_id);
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    tracing::info!(account = %account.id, role = account.role.as_str(), "staff signed in with a passkey");
    Ok(Json(sign_in(
        &state, &account, None, &headers, &uri, &cookies,
    )))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/logout",
    tag = "admin",
    operation_id = "adminLogout",
    security((), ("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses((status = 204, description = "The presented staff token is revoked server-side (until it expires) and the staff cookie is cleared"))
)]
pub async fn logout(
    State(state): State<AppState>,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
) -> StatusCode {
    if let Some(session) = staff {
        revoke(&state, &session).await;
        tracing::info!(account = %session.account_id, "staff signed out");
    }
    // A legacy `46hz_admin_role` cookie is cleared by `cookie_layer`.
    for cleared in clear_credential(Credential::Staff, secure(&state, &headers, &uri)) {
        cookies.push(cleared);
    }
    StatusCode::NO_CONTENT
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/session",
    tag = "admin",
    operation_id = "getAdminSession",
    security((), ("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses((status = 200, description = "The staff role (or null), its capabilities and the signed-in account (or null)", body = AdminSessionResponse))
)]
pub async fn session(MaybeStaff(staff): MaybeStaff) -> Json<AdminSessionResponse> {
    let role = staff.as_ref().map(|s| s.role);
    Json(AdminSessionResponse {
        role,
        expires_at: staff.as_ref().map(|s| rfc3339(s.expires_at)),
        capabilities: StaffCapabilities::for_staff(
            role,
            staff.as_ref().is_some_and(StaffSession::is_representative),
        ),
        account: staff.as_ref().map(StaffSessionAccount::from_session),
    })
}

#[derive(OpenApi)]
#[openapi(
    paths(login_options, login, logout, session),
    components(schemas(
        PasskeyRequestOptions,
        PasskeyCredentialDescriptor,
        PasskeyAssertion,
        PasskeyAssertionResponse,
        AdminLoginRequest,
        AdminLoginResponse,
        AdminSessionResponse,
        StaffCapabilities,
        StaffSessionAccount
    )),
    tags((name = "admin", description = "Staff console (ADMIN ⊇ MODERATOR)"))
)]
pub struct AdminSessionApi;
