//! The signed-in staff member's own account ("My account"; any role) and
//! their passkeys.
//!
//! | route | auth |
//! |---|---|
//! | `GET /api/v1/admin/account` | staff |
//! | `GET /api/v1/admin/account/passkeys` | staff |
//! | `POST /api/v1/admin/account/passkeys/options` | staff (a challenge, no change) |
//! | `POST /api/v1/admin/account/passkeys` | staff, `admin_login:<ip>` |
//! | `PATCH /api/v1/admin/account/passkeys/{id}` | staff |
//! | `DELETE /api/v1/admin/account/passkeys/{id}` | staff |
//!
//! A session alone adds no passkey: adding one takes a fresh check of an
//! existing passkey of the account in the same ceremony (`stepUp`, answering
//! the same challenge as the new passkey). Adding ends no session. Removing
//! one bumps the account's credential version, which ends every other
//! session of the account at once (their event streams too); the caller gets
//! a fresh token in the same response (new cookie, `staffToken` for non-web
//! clients) that ends when the token it replaces would have: no call here
//! extends a session. The holder can never remove their last passkey
//! (`LAST_PASSKEY`: an admin resets the account instead). Nobody chooses
//! enrollment words here: only an admin or the server console issues them.
//! These routes are web-only by product decision: the native apps never call
//! them.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use hz_core::ErrorCode;
use hz_core::passkey::{self as webauthn, ChallengePurpose};
use hz_storage::{NewStaffPasskey, StaffAccount, StorageError};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{AdminLoginResponse, StaffOwnAccountResponse, StaffSessionAccount};
use crate::api::common::ErrorBody;
use crate::api::passkey::{
    AddPasskeyOptionsResponse, AddPasskeyRequest, RenamePasskeyRequest, StaffPasskeyDto,
    StaffPasskeyLimits, StaffPasskeyListResponse,
};
use crate::api::{rfc3339, rfc3339_opt};
use crate::auth::{Staff, StaffSession};
use crate::client_ip::ClientIp;
use crate::cookies::PendingCookies;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::passkey::{
    AssertionJson, RegistrationJson, consume_challenge, creation_options, credential_field,
    default_nickname, log_refusal, nickname_field, open_challenge, request_options,
    verify_assertion,
};
use crate::rate_limit::{RateRule, keys};
use crate::routes::admin::session::sign_in;
use crate::sse::Revocation;
use crate::staff::may_sign_in;
use crate::state::AppState;

const CEREMONY: &str = "add-passkey";
/// The access log's kind for one of the caller's own passkeys.
const PASSKEY_TARGET: &str = "STAFF_PASSKEY";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/account", get(account))
        .route(
            "/api/v1/admin/account/passkeys",
            get(list_passkeys).post(add_passkey),
        )
        .route(
            "/api/v1/admin/account/passkeys/options",
            post(add_passkey_options),
        )
        .route(
            "/api/v1/admin/account/passkeys/{id}",
            patch(rename_passkey).delete(remove_passkey),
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

/// After removing one of their passkeys: the account's other sessions are
/// dead (their streams end now), the caller continues with a fresh token
/// that keeps the expiry of the one it replaces.
fn reissue(
    state: &AppState,
    session: &StaffSession,
    account: &StaffAccount,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> AdminLoginResponse {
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
}

/// The account's passkeys with the form rules.
pub(crate) async fn passkey_list(
    state: &AppState,
    account_id: &str,
) -> ApiResult<StaffPasskeyListResponse> {
    let passkeys = state.storage.list_staff_passkeys(account_id).await?;
    Ok(StaffPasskeyListResponse {
        items: passkeys.iter().map(StaffPasskeyDto::from_passkey).collect(),
        limits: StaffPasskeyLimits::new(state.settings().staff_passkeys_max),
    })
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
        passkeys: account.passkeys,
        last_login_at: rfc3339_opt(account.last_login_at),
        created_at: rfc3339(account.created_at),
        session_expires_at: rfc3339(staff.expires_at),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/account/passkeys",
    tag = "admin",
    operation_id = "listOwnStaffPasskeys",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The caller's passkeys, oldest first (names and dates only), with the form rules", body = StaffPasskeyListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody)
    )
)]
pub async fn list_passkeys(
    Staff(staff): Staff,
    State(state): State<AppState>,
) -> ApiResult<Json<StaffPasskeyListResponse>> {
    let account = own_account(&state, &staff).await?;
    Ok(Json(passkey_list(&state, &account.id).await?))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/passkeys/options",
    tag = "admin",
    operation_id = "addStaffPasskeyOptions",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "One challenge for adding a passkey (`Cache-Control: no-store`): `stepUp` (`navigator.credentials.get()` with the caller's passkeys) first, then `creation` (`navigator.credentials.create()`); both answer the same challenge, once, within `timeout` milliseconds. Nothing changes yet", body = AddPasskeyOptionsResponse),
        (status = 400, description = "PASSKEY_REFUSED (the account holds no passkey to check)", body = ErrorBody),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 409, description = "PASSKEY_LIMIT_REACHED (the account already holds `staffPasskeysMax` passkeys)", body = ErrorBody)
    )
)]
pub async fn add_passkey_options(
    Staff(staff): Staff,
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    let account = own_account(&state, &staff).await?;
    let settings = state.settings();
    if account.passkeys >= i64::from(settings.staff_passkeys_max) {
        return Err(ErrorCode::PasskeyLimitReached.into());
    }
    let existing = state.storage.list_staff_passkeys(&account.id).await?;
    if existing.is_empty() {
        return Err(ErrorCode::PasskeyRefused.into());
    }
    let challenge = state.passkeys.issue(
        ChallengePurpose::AddPasskey,
        account.id.as_bytes(),
        state.now(),
    );
    let rp = state.passkeys.rp();
    let response = AddPasskeyOptionsResponse {
        step_up: request_options(rp, &challenge, &existing),
        creation: creation_options(rp, &settings.brand_name, &account, &challenge, &existing),
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(response)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/account/passkeys",
    tag = "admin",
    operation_id = "addStaffPasskey",
    request_body = AddPasskeyRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "The new passkey. No session ends", body = StaffPasskeyDto),
        (status = 400, description = "PASSKEY_REFUSED (the fresh check is not one of the caller's passkeys or does not verify, or the new passkey does not verify: origin, relying party, a challenge that is not this account's, expired or already answered, user verification, algorithm, signature, a counter that went backwards)", body = ErrorBody),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 409, description = "PASSKEY_LIMIT_REACHED, CONFLICT (this passkey is already registered, or the account changed meanwhile)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`stepUp`: `type`, `invalid` when it is not an AuthenticationResponseJSON; `credential`: `type`, `invalid` when it is not a RegistrationResponseJSON; `nickname`: `length_1_40`, `control_chars`)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (admin_login)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn add_passkey(
    Staff(staff): Staff,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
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
    let step_up = credential_field(&mut f, "stepUp", AssertionJson::parse);
    let registration = credential_field(&mut f, "credential", RegistrationJson::parse);
    let nickname = nickname_field(&mut f, false);
    f.finish()?;
    let (Some(step_up), Some(registration)) = (step_up, registration) else {
        return Err(ApiError::bad_request());
    };
    let account = own_account(&state, &staff).await?;
    let refused = || ApiError::new(ErrorCode::PasskeyRefused);
    let (challenge, opened) = open_challenge(
        &state,
        CEREMONY,
        &registration.client_data_json,
        ChallengePurpose::AddPasskey,
        account.id.as_bytes(),
        ErrorCode::PasskeyRefused,
    )?;
    // The fresh check: one of the caller's own passkeys, answering the same
    // challenge.
    let Some((checked, owner)) = state.storage.find_staff_passkey(&step_up.raw_id).await? else {
        tracing::info!(
            ceremony = CEREMONY,
            reason = "unknown_credential",
            "passkey ceremony refused"
        );
        return Err(refused());
    };
    if owner.id != account.id {
        tracing::info!(
            ceremony = CEREMONY,
            reason = "foreign_credential",
            "passkey ceremony refused"
        );
        return Err(refused());
    }
    let used = verify_assertion(
        &state,
        CEREMONY,
        &challenge,
        &checked,
        &owner,
        &step_up,
        false,
        ErrorCode::PasskeyRefused,
    )?;
    let verified =
        webauthn::verify_registration(state.passkeys.rp(), &challenge, &registration.response())
            .map_err(|error| {
                log_refusal(CEREMONY, error, Some(&account.id));
                refused()
            })?;
    consume_challenge(&state, CEREMONY, opened, ErrorCode::PasskeyRefused)?;
    let settings = state.settings();
    let nickname = nickname.unwrap_or_else(|| {
        let locale = resolve_request_locale(None, &headers, false, &settings.default_locale);
        default_nickname(&locale, account.passkeys)
    });
    let (account, passkey) = state
        .storage
        .add_staff_passkey(
            &account.id,
            staff.credential_version,
            used,
            NewStaffPasskey::from_registration(verified, nickname),
            settings.staff_passkeys_max,
            state.now(),
        )
        .await?;
    tracked.set_target(PASSKEY_TARGET, Some(&passkey.id), None);
    tracing::info!(account = %account.id, passkey = %passkey.id, "staff added a passkey");
    Ok((
        StatusCode::CREATED,
        Json(StaffPasskeyDto::from_passkey(&passkey)),
    ))
}

#[utoipa::path(
    patch,
    path = "/api/v1/admin/account/passkeys/{id}",
    tag = "admin",
    operation_id = "renameOwnStaffPasskey",
    params(("id" = String, Path, description = "Passkey id")),
    request_body = RenamePasskeyRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The renamed passkey (the same name is no change). No session ends", body = StaffPasskeyDto),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (not one of the caller's passkeys)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`nickname`: `type`, `length_1_40`, `control_chars`)", body = ErrorBody)
    )
)]
pub async fn rename_passkey(
    Staff(staff): Staff,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<StaffPasskeyDto>> {
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let nickname = nickname_field(&mut f, true);
    f.finish()?;
    let Some(nickname) = nickname else {
        return Err(ApiError::bad_request());
    };
    let account = own_account(&state, &staff).await?;
    let passkey = state
        .storage
        .rename_staff_passkey(
            &account.id,
            &id,
            &nickname,
            Some(&staff.actor()),
            state.now(),
        )
        .await?;
    Ok(Json(StaffPasskeyDto::from_passkey(&passkey)))
}

async fn remove_own_passkey(
    state: &AppState,
    staff: &StaffSession,
    passkey_id: &str,
    headers: &HeaderMap,
    uri: &Uri,
    cookies: &PendingCookies,
) -> ApiResult<Json<AdminLoginResponse>> {
    let changed = state
        .storage
        .remove_staff_passkey(
            &staff.account_id,
            passkey_id,
            Some(staff.credential_version),
            Some(&staff.actor()),
            state.now(),
        )
        .await
        .map_err(|err| match err {
            StorageError::Conflict(_) => ApiError::unauthenticated(),
            other => ApiError::from(other),
        })?;
    tracing::info!(
        account = %changed.id,
        passkey = %passkey_id,
        "staff removed one of their passkeys"
    );
    Ok(Json(reissue(state, staff, &changed, headers, uri, cookies)))
}

#[utoipa::path(
    delete,
    path = "/api/v1/admin/account/passkeys/{id}",
    tag = "admin",
    operation_id = "removeOwnStaffPasskey",
    params(("id" = String, Path, description = "Passkey id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The passkey is removed: the account's other sessions end and the caller gets a fresh token (cookie; `staffToken` for non-web clients) with the expiry of the one it replaces", body = AdminLoginResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (not one of the caller's passkeys)", body = ErrorBody),
        (status = 409, description = "LAST_PASSKEY (the caller's last passkey: an admin resets the account instead)", body = ErrorBody)
    )
)]
pub async fn remove_passkey(
    Staff(staff): Staff,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
) -> ApiResult<Json<AdminLoginResponse>> {
    let _account = own_account(&state, &staff).await?;
    remove_own_passkey(&state, &staff, &id, &headers, &uri, &cookies).await
}

#[derive(OpenApi)]
#[openapi(
    paths(
        account,
        list_passkeys,
        add_passkey_options,
        add_passkey,
        rename_passkey,
        remove_passkey
    ),
    components(schemas(
        StaffOwnAccountResponse,
        StaffPasskeyDto,
        StaffPasskeyLimits,
        StaffPasskeyListResponse,
        AddPasskeyOptionsResponse,
        AddPasskeyRequest,
        RenamePasskeyRequest
    ))
)]
pub struct AccountApi;

#[cfg(test)]
mod tests {
    use hz_core::StaffRole;
    use hz_storage::StaffPasskeyUse;

    use super::*;

    #[tokio::test]
    async fn remove_own_passkey_refuses_stale_version_without_deleting_or_reissuing() {
        let app = crate::testing::TestApp::builder().build().await;
        let admin = app.dev_staff(StaffRole::Admin).clone();
        let (account, _) = app
            .staff_with_passkey("race.one", StaffRole::Moderator)
            .await;
        let first = app
            .storage()
            .list_staff_passkeys(&account.id)
            .await
            .unwrap()[0]
            .clone();

        let add_key = |challenge_byte: u8, step_count: u32, nickname: &str, acc: &StaffAccount| {
            let mut auth = app.authenticator();
            let challenge = [challenge_byte; 32];
            let reg = auth.register(
                &challenge,
                crate::testing::TEST_ORIGIN,
                acc.webauthn_user_id(),
            );
            let verified =
                webauthn::verify_registration(app.state.passkeys.rp(), &challenge, &reg.response())
                    .unwrap();
            let storage = app.storage();
            let acc_id = acc.id.clone();
            let acc_ver = acc.credential_version;
            let first_id = first.id.clone();
            let max_keys = app.state.settings().staff_passkeys_max;
            let now = app.now();
            let nick = nickname.to_owned();
            async move {
                storage
                    .add_staff_passkey(
                        &acc_id,
                        acc_ver,
                        StaffPasskeyUse {
                            passkey_id: first_id,
                            sign_count: step_count,
                            backup_state: false,
                        },
                        NewStaffPasskey::from_registration(verified, nick),
                        max_keys,
                        now,
                    )
                    .await
                    .unwrap()
            }
        };

        let (account, second) = add_key(2, 1, "Backup", &account).await;
        let (account, third) = add_key(3, 2, "Spare", &account).await;
        let stale_version = account.credential_version;
        let token = app.token_for(&account);
        let claims = app.state.staff_tokens.verify(&token, app.now()).unwrap();
        let stale_session = StaffSession::new(&claims, &account);

        let bumped = app
            .storage()
            .remove_staff_passkey(
                &account.id,
                &third.id,
                None,
                Some(&admin.actor()),
                app.now(),
            )
            .await
            .unwrap();
        assert_eq!(bumped.credential_version, stale_version + 1);

        let cookies = PendingCookies::default();
        let err = remove_own_passkey(
            &app.state,
            &stale_session,
            &second.id,
            &HeaderMap::new(),
            &Uri::from_static("/api/v1/admin/account/passkeys/id"),
            &cookies,
        )
        .await
        .unwrap_err();
        assert_eq!(err, ApiError::unauthenticated());
        assert_eq!(format!("{cookies:?}"), "PendingCookies { queued: 0 }");

        let remaining = app
            .storage()
            .list_staff_passkeys(&account.id)
            .await
            .unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|p| p.id == second.id));
        assert_eq!(
            app.storage()
                .get_staff_account(&account.id)
                .await
                .unwrap()
                .unwrap()
                .credential_version,
            stale_version + 1
        );
        app.close().await;
    }
}
