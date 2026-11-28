//! Enrolling a staff account's first passkey with its enrollment words.
//!
//! | route | auth |
//! |---|---|
//! | `POST /api/v1/admin/enroll/options` | public, `admin_login:<ip>` (the words are checked) |
//! | `POST /api/v1/admin/enroll` | public, `admin_login:<ip>`; a staff token presented with a successful enrollment is revoked, it is replaced by the new one |
//!
//! An admin (`POST /admin/staff`, `/admin/staff/{id}/reset`) or the server
//! console (`hz-server staff add|reset`) issues three enrollment words. The
//! holder types them once more here: `options` finds the account by them and
//! answers the creation options of a discoverable passkey with user
//! verification; `enroll` checks the words again, verifies the new passkey
//! against the challenge (bound to that account), stores it, uses the words
//! up (a development account keeps its public words) and signs the holder
//! in. The words never sign anyone in by themselves.
//!
//! Unknown or used-up words, a disabled account and in production a
//! development account are `INVALID_CREDENTIALS`, and count against no
//! account (there is no login id); the right words past their expiry are
//! `ENROLLMENT_EXPIRED`. The options answer is `Cache-Control: no-store`.
//! Nothing here logs the words, the credential or the client address.

use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use hz_core::ErrorCode;
use hz_core::passkey::{self as webauthn, ChallengePurpose};
use hz_storage::NewStaffPasskey;
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::AdminLoginResponse;
use crate::api::common::ErrorBody;
use crate::api::passkey::{
    EnrollOptionsRequest, EnrollRequest, PasskeyAttestationResponse, PasskeyAuthenticatorSelection,
    PasskeyCreationOptions, PasskeyCredentialParameter, PasskeyRegistration, PasskeyRelyingParty,
    PasskeyUser,
};
use crate::auth::MaybeStaff;
use crate::client_ip::ClientIp;
use crate::cookies::PendingCookies;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::passkey::{
    RegistrationJson, consume_challenge, creation_options, credential_field, default_nickname,
    log_refusal, nickname_field, open_challenge,
};
use crate::rate_limit::{RateRule, keys};
use crate::routes::admin::session::{revoke, sign_in};
use crate::staff::enrollment_account;
use crate::state::AppState;

const CEREMONY: &str = "enrollment";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/enroll/options", post(enroll_options))
        .route("/api/v1/admin/enroll", post(enroll))
}

fn limit(state: &AppState, client: &ClientIp) -> ApiResult<()> {
    state.rate_limiter.enforce_client(
        keys::admin_login,
        client,
        RateRule::AdminLogin,
        &state.settings(),
    )?;
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/enroll/options",
    tag = "admin",
    operation_id = "staffEnrollOptions",
    request_body = EnrollOptionsRequest,
    responses(
        (status = 200, description = "The creation options of the account's first passkey (`navigator.credentials.create()`, `Cache-Control: no-store`): a discoverable credential with user verification, ES256/EdDSA/RS256, attestation `none`; the challenge answers once within `timeout` milliseconds, for this account only", body = PasskeyCreationOptions),
        (status = 401, description = "INVALID_CREDENTIALS (words that are not three words, find no account or were used up; a disabled account; a development account in production; one answer for all, counted against no account), ENROLLMENT_EXPIRED (the right words, past their expiry: an admin or the server console issues new ones)", body = ErrorBody),
        (status = 409, description = "PASSKEY_LIMIT_REACHED (the account already holds `staffPasskeysMax` passkeys)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`passphrase` missing or not a string)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (admin_login, checked before anything else)", body = ErrorBody)
    )
)]
pub async fn enroll_options(
    State(state): State<AppState>,
    client: ClientIp,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<impl IntoResponse> {
    limit(&state, &client)?;
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let typed = f.verbatim_string("passphrase");
    f.finish()?;
    let account = enrollment_account(&state, &typed.unwrap_or_default()).await?;
    let settings = state.settings();
    if account.passkeys >= i64::from(settings.staff_passkeys_max) {
        return Err(ErrorCode::PasskeyLimitReached.into());
    }
    let existing = state.storage.list_staff_passkeys(&account.id).await?;
    let challenge =
        state
            .passkeys
            .issue(ChallengePurpose::Enroll, account.id.as_bytes(), state.now());
    let options = creation_options(
        state.passkeys.rp(),
        &settings.brand_name,
        &account,
        &challenge,
        &existing,
    );
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(options)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/enroll",
    tag = "admin",
    operation_id = "staffEnroll",
    request_body = EnrollRequest,
    responses(
        (status = 200, description = "The passkey is stored, the enrollment words are used up (a development account keeps its public words) and the holder is signed in: a 12-hour staff token, the 46hz_admin cookie (`staffToken` in the body for non-web clients only). A staff token presented with the request is revoked", body = AdminLoginResponse),
        (status = 400, description = "PASSKEY_REFUSED (the registration does not verify: origin, relying party, a challenge that is not this account's, expired or already answered, user verification, an algorithm other than ES256, EdDSA or RS256, a malformed attestation)", body = ErrorBody),
        (status = 401, description = "INVALID_CREDENTIALS (as for the options; also words used up by a parallel enrollment), ENROLLMENT_EXPIRED", body = ErrorBody),
        (status = 409, description = "PASSKEY_LIMIT_REACHED, CONFLICT (this passkey is already registered)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`passphrase`: `type`; `credential`: `type`, `invalid` when it is not a RegistrationResponseJSON; `nickname`: `length_1_40`, `control_chars`)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (admin_login, checked before anything else)", body = ErrorBody)
    )
)]
#[allow(clippy::too_many_arguments)] // axum extractors
pub async fn enroll(
    State(state): State<AppState>,
    MaybeStaff(previous): MaybeStaff,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<AdminLoginResponse>> {
    limit(&state, &client)?;
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let typed = f.verbatim_string("passphrase");
    let registration = credential_field(&mut f, "credential", RegistrationJson::parse);
    let nickname = nickname_field(&mut f, false);
    f.finish()?;
    let Some(registration) = registration else {
        return Err(ApiError::bad_request());
    };
    let account = enrollment_account(&state, &typed.unwrap_or_default()).await?;
    let Some(words_digest) = account.passphrase_digest.clone() else {
        return Err(ErrorCode::InvalidCredentials.into());
    };
    let (challenge, opened) = open_challenge(
        &state,
        CEREMONY,
        &registration.client_data_json,
        ChallengePurpose::Enroll,
        account.id.as_bytes(),
        ErrorCode::PasskeyRefused,
    )?;
    let verified =
        webauthn::verify_registration(state.passkeys.rp(), &challenge, &registration.response())
            .map_err(|error| {
                log_refusal(CEREMONY, error, None);
                ApiError::new(ErrorCode::PasskeyRefused)
            })?;
    consume_challenge(&state, CEREMONY, opened, ErrorCode::PasskeyRefused)?;
    let settings = state.settings();
    let nickname = nickname.unwrap_or_else(|| {
        let locale = resolve_request_locale(None, &headers, false, &settings.default_locale);
        default_nickname(&locale, account.passkeys)
    });
    let (account, passkey) = state
        .storage
        .enroll_staff_passkey(
            &account.id,
            &words_digest,
            NewStaffPasskey::from_registration(verified, nickname),
            settings.staff_passkeys_max,
            state.now(),
        )
        .await?;
    // The new token replaces the one this request presented.
    if let Some(previous) = previous {
        revoke(&state, &previous).await;
    }
    tracked.set_actor(&account.id, &account.login_id);
    tracked.set_target("STAFF_ACCOUNT", Some(&account.id), None);
    tracing::info!(
        account = %account.id,
        passkey = %passkey.id,
        role = account.role.as_str(),
        "staff enrolled a passkey and signed in"
    );
    Ok(Json(sign_in(
        &state, &account, None, &headers, &uri, &cookies,
    )))
}

#[derive(OpenApi)]
#[openapi(
    paths(enroll_options, enroll),
    components(schemas(
        EnrollOptionsRequest,
        EnrollRequest,
        PasskeyRegistration,
        PasskeyAttestationResponse,
        PasskeyCreationOptions,
        PasskeyRelyingParty,
        PasskeyUser,
        PasskeyCredentialParameter,
        PasskeyAuthenticatorSelection
    ))
)]
pub struct EnrollApi;
