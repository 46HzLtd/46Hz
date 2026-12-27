//! Staff sessions (spec-api §7.20, contract §4): personal accounts that sign
//! in with three generated words (no login id) and the six digits of their
//! authenticator app, and the idle lock of a console.
//!
//! | route | auth |
//! |---|---|
//! | `POST /api/v1/admin/login` | public, `admin_login:<ip>` (adminLogin limits plus the IPv6 /48 aggregate), or `admin_login:staff:<account>` on a browser that account signed in on last and lately; checked before the body is read. Right words count for `staff_words:<account>` instead |
//! | `POST /api/v1/admin/login/code` | the ticket of the first step, `staff_code:<account>`; without one the code alone, within the limits of [`crate::staff::code_alone`]. A staff token presented with it is revoked, it is replaced by the new one |
//! | `POST /api/v1/admin/logout` | optional staff, locked too; revokes the presented token server-side and clears the staff cookie (`__Host-46hz_admin`, and `46hz_admin`) |
//! | `GET /api/v1/admin/session` | optional staff, locked too; never 401 |
//! | `POST /api/v1/admin/session/activity` | staff |
//! | `POST /api/v1/admin/session/lock` | staff, locked too |
//! | `POST /api/v1/admin/session/unlock` | staff, locked too, `staff_code:<account>` |
//!
//! **Words.** The account is looked up by the keyed digest of the normalized
//! words. One answer (`INVALID_CREDENTIALS`) for unknown or malformed words, a
//! disabled account, and a development account in production; newly issued or
//! reset words past `enrollment_expires_at` answer `ENROLLMENT_EXPIRED`. The
//! first completed sign-in clears `enrollment_expires_at`, so the words keep
//! working until the holder rotates them on `/admin/account` or an admin
//! resets the account. A body of the retired passkey sign-in (`credential`)
//! is `422 CLIENT_UPDATE_REQUIRED` with the localized text, one of the older
//! passcode sign-in (`passcode` alone) `401 INVALID_PASSCODE`, so an old app
//! or page can say it is out of date.
//!
//! **Code.** Right words answer `202` with a ticket
//! ([`crate::staff::authenticator`]); an account without an authenticator app
//! gets one to register along with it, stored with its first right code. Only
//! then is a token issued. Whoever has an app signs in with its code alone
//! ([`crate::staff::code_alone`], `staffCodeAlone`), unless too many wrong
//! codes came from their connection: `401 STAFF_WORDS_REQUIRED`.
//! Development accounts have no app and are signed in by the words alone.
//!
//! **Idle lock.** See [`crate::auth`]. Locking keeps the page, its token and
//! its alerts: one code opens it again.
//!
//! `staffToken` is in the JSON only for non-web clients
//! ([`crate::auth::tokens_in_body`]); browsers get the HttpOnly cookie only.
//! Revocations are persisted and reloaded at boot (see [`crate::auth::StaffTokens`]).

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use hz_core::ErrorCode;
use hz_core::totp::TotpSecret;
use hz_storage::{StaffAccount, StaffCodeUse, StaffLoginSuccess};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    AdminLoginCodeRequest, AdminLoginRequest, AdminLoginResponse, AdminSessionResponse,
    AuthenticatorEnrollment, StaffCapabilities, StaffCodeAlone, StaffCodeRequest,
    StaffCodeStepResponse, StaffLockState, StaffSessionAccount, StaffTicketCodeRequest,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::auth::{
    AnyStaff, Staff, StaffLock, StaffSession, digest_hex, token_digest, tokens_in_body,
};
use crate::client_ip::ClientIp;
use crate::cookies::{Credential, PendingCookies, clear_credential, is_https, staff_cookie};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::rate_limit::{RateRule, keys};
use crate::sse::Revocation;
use crate::staff::authenticator::{TicketPurpose, check_code, code_step, registered_app};
use crate::staff::code_alone::{self, Caller};
use crate::staff::{authenticate_passphrase, idle_lock, may_sign_in, needs_code};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/login", post(login))
        .route("/api/v1/admin/login/code", post(login_code))
        .route("/api/v1/admin/logout", post(logout))
        .route("/api/v1/admin/session", get(session))
        .route("/api/v1/admin/session/activity", post(activity))
        .route("/api/v1/admin/session/lock", post(lock))
        .route("/api/v1/admin/session/unlock", post(unlock))
}

pub(super) fn secure(state: &AppState, headers: &HeaderMap, uri: &Uri) -> bool {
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

/// Issues a token for `account` (as stored now), opens its idle record, sets
/// the staff cookie and builds the response every sign-in and re-issue
/// returns. `until` is the expiry of the token a re-issue replaces: the new
/// one ends when that one would have, so no call made with a session extends
/// it. A sign-in (`None`) starts a fresh 12 hours.
pub(crate) async fn sign_in(
    state: &AppState,
    account: &StaffAccount,
    until: Option<DateTime<Utc>>,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> ApiResult<AdminLoginResponse> {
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
    state
        .storage
        .start_staff_session(
            &digest_hex(&token_digest(&token)),
            &account.id,
            expires_at,
            now,
        )
        .await?;
    cookies.push(staff_cookie(
        &token,
        (expires_at - now).num_seconds(),
        secure(state, headers, uri),
    ));
    Ok(AdminLoginResponse {
        role: account.role,
        expires_at: rfc3339(expires_at),
        staff_token: tokens_in_body(headers).then_some(token),
        capabilities: StaffCapabilities::for_staff(
            Some(account.role),
            account.may_receive_requests(),
        ),
        account: Some(StaffSessionAccount::from_account(account)),
    })
}

/// Records a proven sign-in and issues its token. The token this request
/// presented (the cookie it overwrites included) is replaced: it can no
/// longer be used or logged out. `refused` is the answer when the account
/// changed since it was read (disabled, rotated, reset, expired, another role
/// or app) or the code was used meanwhile. The browser is known from then on
/// ([`code_alone::remember`]).
#[allow(clippy::too_many_arguments)]
async fn complete_sign_in(
    state: &AppState,
    caller: &Caller,
    account: &StaffAccount,
    success: StaffLoginSuccess,
    refused: ErrorCode,
    previous: Option<StaffSession>,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> ApiResult<AdminLoginResponse> {
    let recorded = state
        .storage
        .record_staff_login_success(&account.id, success, state.now())
        .await?;
    if !recorded {
        return Err(refused.into());
    }
    if let Some(previous) = previous {
        revoke(state, &previous).await;
    }
    tracing::info!(account = %account.id, role = account.role.as_str(), "staff signed in");
    let signed_in = sign_in(state, account, None, headers, uri, cookies).await?;
    let known_as = code_alone::remember(state, caller, account).await;
    if let Some(cookie) = known_as.filter(|_| !tokens_in_body(headers)) {
        cookies.push(cookie);
    }
    Ok(signed_in)
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/login",
    tag = "admin",
    operation_id = "adminLogin",
    request_body = AdminLoginRequest,
    responses(
        (status = 200, description = "A development account (never in production), which has no authenticator app: signed in at once, as `POST /admin/login/code` answers", body = AdminLoginResponse),
        (status = 202, description = "The words are right; nobody is signed in yet. Send `ticket` with the six digits to `POST /admin/login/code` before `expiresAt`. With `enrollment`, the account has no authenticator app: register that one first and send its code (`Cache-Control: no-store`)", body = StaffCodeStepResponse),
        (status = 401, description = "INVALID_CREDENTIALS (unknown or malformed words, a disabled account, a development account in production; one answer for all), ENROLLMENT_EXPIRED (newly issued or reset words expired without a first sign-in), INVALID_PASSCODE (a retired `{passcode}` body from a very old app or page)", body = ErrorBody),
        (status = 422, description = "CLIENT_UPDATE_REQUIRED (a body of the retired passkey sign-in, `credential`, from an outdated app or page; `message` carries the localized text), VALIDATION_FAILED (`passphrase`: `type` when missing or not a string)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (admin_login of the address, or of the account that signed in on this browser last, checked before the body is read; staff_words of the account when the words are right)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn login(
    State(state): State<AppState>,
    AnyStaff(previous): AnyStaff,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Response> {
    let settings = state.settings();
    // The limiter runs before the body is read: even right words are refused
    // while limited. A browser staff use has a limit of its own, so nobody on
    // its network can use it up.
    let caller = Caller::of(&state, &headers, &client, secure(&state, &headers, &uri));
    let own_limit = caller
        .staff_here(&state)
        .await?
        .map(|account| keys::admin_login(&keys::staff_browser(&account)));
    let limiter = &state.rate_limiter;
    match &own_limit {
        Some(key) => limiter.enforce(key, RateRule::AdminLogin, &settings)?,
        None => {
            limiter.enforce_client(keys::admin_login, &client, RateRule::AdminLogin, &settings)?
        }
    };
    let JsonBody(body) = body?;
    if !body.contains_key("passphrase") {
        if body.contains_key("credential") {
            tracing::info!(
                "staff login refused: a retired passkey sign-in from an outdated client"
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
    let passphrase = f.verbatim_string("passphrase");
    f.finish()?;
    let Some(passphrase) = passphrase else {
        return Err(ApiError::bad_request());
    };
    let (account, upgraded_passphrase) = authenticate_passphrase(&state, &passphrase).await?;
    if needs_code(&account) {
        // Whoever knows somebody's words but has no code cannot go on for ever.
        let words = keys::staff_words(&account.id, account.credential_version);
        limiter.enforce(&words, RateRule::AdminLogin, &settings)?;
    }
    // Only wrong words count for the address, or a centre whose staff sign in
    // one after the other in the morning would stop itself. (Never a reset: the
    // wrong ones stay.)
    match &own_limit {
        Some(key) => limiter.give_back(key),
        None => limiter.give_back_client(keys::admin_login, &client),
    }
    if needs_code(&account) {
        // Whoever this is knows the words: that is worth an entry whether or
        // not the code follows.
        tracked.set_actor(&account.id, &account.login_id);
        tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
        let new_app = account.authenticator.is_none().then(TotpSecret::generate);
        let step = code_step(
            &state,
            &account,
            TicketPurpose::SignIn,
            new_app,
            upgraded_passphrase,
        );
        return Ok((
            StatusCode::ACCEPTED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(step),
        )
            .into_response());
    }
    let success = StaffLoginSuccess {
        credential_version: account.credential_version,
        upgraded_passphrase,
        code: StaffCodeUse::NotAsked,
    };
    let signed_in = complete_sign_in(
        &state,
        &caller,
        &account,
        success,
        ErrorCode::InvalidCredentials,
        previous,
        &headers,
        &uri,
        &cookies,
    )
    .await?;
    tracked.set_actor(&account.id, &account.login_id);
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    Ok(Json(signed_in).into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/login/code",
    tag = "admin",
    operation_id = "adminLoginCode",
    request_body = AdminLoginCodeRequest,
    responses(
        (status = 200, description = "Signed 12-hour staff token for the account; sets the 46hz_admin cookie (`staffToken` in the body for non-web clients only). A staff token presented with the request is revoked: the new one replaces it. With `ticket`, a newly registered app is stored with this code, and the first sign-in clears the unused-word expiry. Without it the account is the one whose app shows the code", body = AdminLoginResponse),
        (status = 401, description = "STAFF_CODE_INVALID (not the code of now, or one that was used already; the ticket keeps working), STAFF_SIGN_IN_EXPIRED (the ticket expired, or the account changed since: start again with the words), STAFF_WORDS_REQUIRED (without `ticket`: the code alone signs nobody in here now, because the operator asks for both or because too many wrong codes came from this connection, perhaps this one: start with the words)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`code`: `type` when missing or not a string; `ticket`: `type` when not a string)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (staff_code of the account; wrong codes count for a day. Without `ticket`, staff_code_alone of the address, or of the account that signed in on this browser last)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn login_code(
    State(state): State<AppState>,
    AnyStaff(previous): AnyStaff,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<AdminLoginResponse>> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let ticket = f.opt_verbatim_string("ticket");
    let code = f.verbatim_string("code");
    f.finish()?;
    let code = code.ok_or_else(ApiError::bad_request)?;
    let caller = Caller::of(&state, &headers, &client, secure(&state, &headers, &uri));
    let proven = match ticket {
        Some(ticket) => after_words(&state, &tracked, &ticket, &code).await?,
        None => match by_code_alone(&state, &tracked, &caller, &client, &code).await {
            Ok(proven) => proven,
            Err(refused) => {
                // Recognised again from its first try on.
                if let Some(cookie) = caller.first_cookie().filter(|_| !tokens_in_body(&headers)) {
                    cookies.push(cookie);
                }
                return Err(refused);
            }
        },
    };
    complete_sign_in(
        &state,
        &caller,
        &proven.account,
        proven.success,
        proven.refused,
        previous,
        &headers,
        &uri,
        &cookies,
    )
    .await
    .map(Json)
}

/// Who signs in, what storage records of it, and the answer when that is
/// refused because something changed since.
struct Proven {
    account: StaffAccount,
    success: StaffLoginSuccess,
    refused: ErrorCode,
}

/// The six digits alone: they say whose they are.
async fn by_code_alone(
    state: &AppState,
    tracked: &TrackedAccess,
    caller: &Caller,
    client: &ClientIp,
    code: &str,
) -> ApiResult<Proven> {
    let (account, step) = code_alone::account_of_code(state, caller, client, code).await?;
    tracked.set_actor(&account.id, &account.login_id);
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    Ok(Proven {
        success: StaffLoginSuccess {
            credential_version: account.credential_version,
            upgraded_passphrase: None,
            code: StaffCodeUse::Registered { step },
        },
        account,
        refused: ErrorCode::StaffCodeInvalid,
    })
}

/// The six digits after the three words, whose ticket names the account.
async fn after_words(
    state: &AppState,
    tracked: &TrackedAccess,
    sealed: &str,
    code: &str,
) -> ApiResult<Proven> {
    let expired = || ApiError::new(ErrorCode::StaffSignInExpired);
    let ticket = state
        .staff_crypto
        .open_ticket(sealed, TicketPurpose::SignIn, state.now())
        .ok_or_else(expired)?;
    let production = state.config.env.is_production();
    let account = state
        .storage
        .get_staff_account(&ticket.account_id)
        .await?
        .filter(|a| may_sign_in(a, production) && a.credential_version == ticket.credential_version)
        .ok_or_else(expired)?;
    // From here the caller is known to hold the words: a wrong code is an
    // entry of that account's, not a stranger's.
    tracked.set_actor(&account.id, &account.login_id);
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    let code = match (registered_app(state, &account)?, ticket.new_app) {
        (Some((secret, last_step)), None) => StaffCodeUse::Registered {
            step: check_code(state, &account, &secret, code, Some(last_step))?,
        },
        (None, Some(secret)) => StaffCodeUse::NewApp {
            step: check_code(state, &account, &secret, code, None)?,
            secret: state.staff_crypto.seal_authenticator(&account.id, &secret),
        },
        // An app was registered or taken away since the first step.
        _ => return Err(expired()),
    };
    Ok(Proven {
        account,
        success: StaffLoginSuccess {
            credential_version: ticket.credential_version,
            upgraded_passphrase: ticket.upgraded_passphrase,
            code,
        },
        refused: ErrorCode::StaffSignInExpired,
    })
}

/// The two fields of a second step.
pub(crate) fn ticket_and_code(body: Result<JsonBody, ApiError>) -> ApiResult<(String, String)> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let (ticket, code) = (f.verbatim_string("ticket"), f.verbatim_string("code"));
    f.finish()?;
    ticket.zip(code).ok_or_else(ApiError::bad_request)
}

/// The `code` of a request that brings nothing else.
pub(crate) fn only_code(body: Result<JsonBody, ApiError>) -> ApiResult<String> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let code = f.verbatim_string("code");
    f.finish()?;
    code.ok_or_else(ApiError::bad_request)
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
    AnyStaff(staff): AnyStaff,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
) -> Response {
    if let Some(session) = staff {
        revoke(&state, &session).await;
        tracing::info!(account = %session.account_id, "staff signed out");
    }
    // A legacy `46hz_admin_role` cookie is cleared by `cookie_layer`.
    for cleared in clear_credential(Credential::Staff, secure(&state, &headers, &uri)) {
        cookies.push(cleared);
    }
    crate::security::staff_logout_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/session",
    tag = "admin",
    operation_id = "getAdminSession",
    security((), ("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses((status = 200, description = "The staff role (or null), its capabilities, the signed-in account (or null), whether the console is locked, and for somebody signed out what this connection signs in with (`codeAlone`). Reading it is no activity", body = AdminSessionResponse))
)]
pub async fn session(
    AnyStaff(staff): AnyStaff,
    State(state): State<AppState>,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
) -> Json<AdminSessionResponse> {
    let code_alone = match &staff {
        Some(_) => None,
        None => {
            let caller = Caller::of(&state, &headers, &client, secure(&state, &headers, &uri));
            // The words always work: never an error for this.
            let offered = code_alone::offer(&state, &caller).await;
            Some(offered.unwrap_or(StaffCodeAlone::Off))
        }
    };
    let role = staff.as_ref().map(|s| s.role);
    let lock = staff.as_ref().map_or(StaffLock::Never, |s| s.lock);
    let lock = StaffLockState::new(lock, state.now());
    Json(AdminSessionResponse {
        role,
        expires_at: staff.as_ref().map(|s| rfc3339(s.expires_at)),
        capabilities: StaffCapabilities::for_staff(
            role,
            staff.as_ref().is_some_and(StaffSession::is_representative),
        ),
        account: staff.as_ref().map(StaffSessionAccount::from_session),
        locked: lock.locked,
        lock_in_seconds: lock.lock_in_seconds,
        code_alone,
    })
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/session/activity",
    tag = "admin",
    operation_id = "touchAdminSession",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The holder did something in the console: it locks `staffIdleLockMinutes` from now. Pages send it at most once a minute, and only for a person's own pointer, key or scroll", body = StaffLockState),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 423, description = "STAFF_LOCKED (too late: a code opens it)", body = ErrorBody)
    )
)]
pub async fn activity(
    Staff(staff): Staff,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffLockState>> {
    let (now, idle) = (state.now(), idle_lock(&state.settings));
    if staff.lock == StaffLock::Never {
        return Ok(Json(StaffLockState::new(staff.lock, now)));
    }
    let moved = state
        .storage
        .touch_staff_session(&digest_hex(&staff.token_digest), now - idle, now)
        .await?;
    if !moved {
        return Err(ErrorCode::StaffLocked.into());
    }
    Ok(Json(StaffLockState::new(
        StaffLock::OpenUntil(now + idle),
        now,
    )))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/session/lock",
    tag = "admin",
    operation_id = "lockAdminSession",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The console is locked now; alerts go on (a development account's never locks: `locked` stays false)", body = StaffLockState),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody)
    )
)]
pub async fn lock(
    AnyStaff(staff): AnyStaff,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffLockState>> {
    let staff = staff.ok_or_else(ApiError::unauthenticated)?;
    let now = state.now();
    if staff.lock == StaffLock::Never {
        return Ok(Json(StaffLockState::new(staff.lock, now)));
    }
    state
        .storage
        .lock_staff_session(&digest_hex(&staff.token_digest), now)
        .await?;
    Ok(Json(StaffLockState::new(StaffLock::Locked, now)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/session/unlock",
    tag = "admin",
    operation_id = "unlockAdminSession",
    request_body = StaffCodeRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The console is open again, with the token and the expiry it had. An open one stays open whatever the code (another tab was faster)", body = StaffLockState),
        (status = 401, description = "UNAUTHENTICATED, STAFF_CODE_INVALID (not the code of now, or one that was used already), STAFF_SIGN_IN_EXPIRED (nothing a code could open: sign in again)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`code`: `type` when missing or not a string)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (staff_code of the account; wrong codes count for a day)", body = ErrorBody)
    )
)]
pub async fn unlock(
    AnyStaff(staff): AnyStaff,
    State(state): State<AppState>,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<StaffLockState>> {
    let staff = staff.ok_or_else(ApiError::unauthenticated)?;
    let code = only_code(body)?;
    let now = state.now();
    if !staff.is_locked() {
        return Ok(Json(StaffLockState::new(staff.lock, now)));
    }
    let (digest, expired) = (
        digest_hex(&staff.token_digest),
        ErrorCode::StaffSignInExpired,
    );
    let account = state
        .storage
        .get_staff_account(&staff.account_id)
        .await?
        .ok_or_else(ApiError::unauthenticated)?;
    // An account that gave up its development words has no app yet, and a
    // token without an idle record has nothing to open: the words are next.
    let (Some((secret, last_step)), Some(_)) = (
        registered_app(&state, &account)?,
        state.storage.get_staff_session(&digest).await?,
    ) else {
        return Err(expired.into());
    };
    let step = check_code(&state, &account, &secret, &code, Some(last_step))?;
    let opened = state
        .storage
        .unlock_staff_session(&digest, &account.id, staff.credential_version, step, now)
        .await?;
    if !opened {
        return Err(ErrorCode::StaffCodeInvalid.into());
    }
    tracing::info!(account = %account.id, "staff console unlocked");
    let open = StaffLock::OpenUntil(now + idle_lock(&state.settings));
    Ok(Json(StaffLockState::new(open, now)))
}

#[derive(OpenApi)]
#[openapi(
    paths(login, login_code, logout, session, activity, lock, unlock),
    components(schemas(
        AdminLoginCodeRequest,
        AdminLoginRequest,
        AdminLoginResponse,
        AdminSessionResponse,
        AuthenticatorEnrollment,
        StaffCapabilities,
        StaffCodeAlone,
        StaffCodeRequest,
        StaffCodeStepResponse,
        StaffLockState,
        StaffSessionAccount,
        StaffTicketCodeRequest
    )),
    tags((name = "admin", description = "Staff console (ADMIN ⊇ MODERATOR)"))
)]
pub struct AdminSessionApi;
