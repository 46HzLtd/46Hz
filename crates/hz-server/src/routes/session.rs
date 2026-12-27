//! Anonymous sessions (spec-api §6.3–§6.8, contract §9: one session per device).
//!
//! | route | auth |
//! |---|---|
//! | `POST /api/v1/session/onboard` | public, `onboard:<ip>` (adminLogin limits, plus the IPv6 /48 aggregate); needs the sensitive-information consent, refuses `UNDER_14` |
//! | `POST /api/v1/session/recover` | public, `restore_session:<ip>` (adminLogin limits plus the IPv6 /48 aggregate; successes count too) |
//! | `POST /api/v1/session/rotate-code` | active user, `rotate_code:<userId>` (adminLogin limits) |
//! | `PATCH /api/v1/session/preferences` | optional user (locale/theme work anonymously) |
//! | `GET /api/v1/session/me` | optional user + optional staff, never 401; renews the session cookie it came with |
//! | `POST /api/v1/session/logout` | optional user; `?all=true` / `{"all":true}` revokes every device |
//! | `GET /api/v1/session/records` | user session (suspended users too), `my_records:<userId>` (writeLetter limits) |
//! | `GET /api/v1/session/mailbox` | user session (suspended users too), `mailbox:<userId>` (writeLetter limits) |
//! | `POST /api/v1/session/mailbox/delete` | user session (suspended users too), never rate limited; names the mailbox by its handle |
//!
//! Onboarding with `ageRange: UNDER_14` creates nothing: it is refused with
//! `403 UNDER_14` before any other field is looked at and before storage is
//! touched (no user row, no session, no cookie, no origin record).
//!
//! An otherwise valid onboarding body with neither `sensitiveConsent` nor
//! `consentVersion` comes from an app built before the consent (API schema
//! 10). It is refused with `422 CLIENT_UPDATE_REQUIRED` and the localized
//! words in `message`; nothing is created either. Such an app does not know
//! the code and reads no `message`: it falls back on the status and shows its
//! generic text, so this helps only clients that read either (newer builds,
//! third-party clients) and the server's own answer stays truthful.
//!
//! "My records" (`GET /session/records`) reads the caller's own origin
//! records, sealed copies and consent, and the provisions to authorities
//! that are visible to the person (the notice date the representative set
//! has come and no secrecy duty hides them). It never reads a preservation
//! request, and a provision that is not visible leaves no trace: the answer
//! is the same with and without one.
//!
//! Deleting the mailbox (`POST /session/mailbox/delete`) is final: every letter,
//! reply and passage comment of the person, their sessions and the `users` row
//! go in one transaction ([`hz_storage::StorageEngine::delete_mailbox`]). A
//! suspended person may do it too: it takes nothing away from staff that a
//! suspension protects (sealed copies of their letters and the origin records
//! stay for their periods). `GET /session/mailbox` says beforehand what goes
//! and what stays.
//!
//! `sessionToken` is in the JSON only for non-web clients (`X-Hz-Client:
//! maui|winui|other`, see [`crate::auth::tokens_in_body`]); browsers get the
//! HttpOnly session cookie only (`__Host-46hz_session` over https,
//! `46hz_session` over plain http, see [`crate::cookies`]), so page scripts
//! never see the token.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Duration;
use hz_core::crypto::{
    generate_migration_code, generate_session_token, hash_session_token, normalize_migration_code,
};
use hz_core::domain::{
    DEBUG_LOCALE, is_supported_locale, is_supported_theme, is_valid_consent_version,
    needs_consent_renewal,
};
use hz_core::{ErrorCode, MatchStatus, OnboardAgeRange, ReplyType, User};
use hz_storage::{MailboxDeletion, NewUser, PreferencesPatch, SessionClient, StorageError};
use serde_json::Value;
use utoipa::OpenApi;

use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::api::session::{
    DeleteMailboxRequest, LocaleOption, LogoutQuery, LogoutRequest, MailboxResponse, MeResponse,
    MyOriginRecord, MyProvision, MyRecordsResponse, MySealedCopy, OnboardRequest, OnboardResponse,
    PreferencesRequest, PreferencesResponse, RecoverRequest, RecoverResponse, RenewConsentRequest,
    RotateCodeResponse, UserProfile,
};
use crate::auth::{
    AnyStaff, AuthUser, MaybeStaff, MaybeUser, SessionUser, StaffSession, consent_renewal,
    renewed_session_cookie, session_client, tokens_in_body,
};
use crate::client_ip::ClientIp;
use crate::cookies::{
    Credential, LOCALE_COOKIE, PendingCookies, THEME_COOKIE, clear_credential, get_cookie,
    is_https, preference_cookie, session_cookie,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody, parse_bool_param, query_pairs};
use crate::locale::{locale_options, resolve_request_locale};
use crate::rate_limit::{RateRule, keys};
use crate::routes::pool::publish_lease;
use crate::sse::Revocation;
use crate::state::AppState;

/// Prefix of codes issued before `migrationCodePrefix` became editable.
pub const LEGACY_CODE_PREFIX: &str = "46HZ-";
/// Credential generation is retried on the (astronomically unlikely) digest collision.
const MAX_CREDENTIAL_ATTEMPTS: usize = 4;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/session/onboard", post(onboard))
        .route("/api/v1/session/recover", post(recover))
        .route("/api/v1/session/rotate-code", post(rotate_code))
        .route("/api/v1/session/preferences", patch(preferences))
        .route("/api/v1/session/consent", post(renew_consent))
        .route("/api/v1/session/me", get(me))
        .route("/api/v1/session/logout", post(logout))
        .route("/api/v1/session/records", get(records))
        .route("/api/v1/session/mailbox", get(mailbox))
        .route("/api/v1/session/mailbox/delete", post(delete_mailbox))
}

fn secure(state: &AppState, headers: &HeaderMap, uri: &Uri) -> bool {
    state.config.cookie_secure || is_https(headers, uri)
}

/// The caller's profile as their client gets it, with the consent they still
/// have to renew.
fn profile(state: &AppState, user: &User, client: SessionClient) -> UserProfile {
    UserProfile::from_user(user, consent_renewal(state, user), client)
}

fn is_admin(staff: Option<&StaffSession>) -> bool {
    staff.is_some_and(|s| s.is_admin())
}

/// A fresh `prefix`-code and its peppered digest.
fn issue_code(state: &AppState, prefix: &str) -> (String, String) {
    let code = generate_migration_code(prefix);
    let canonical = normalize_migration_code(&code, prefix).unwrap_or_else(|| code.clone());
    let digest = state.code_hasher.hash(&canonical);
    (code, digest)
}

/// Normalized lookup candidates for user input: the live prefix and the
/// legacy `46HZ-` prefix, each also with the dash restored when the user typed
/// the eight symbols without it.
pub fn code_candidates(raw: &str, prefix: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |candidate: String| {
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    for p in [prefix, LEGACY_CODE_PREFIX] {
        let Some(normalized) = normalize_migration_code(raw, p) else {
            continue;
        };
        let upper = p.to_uppercase();
        push(normalized.clone());
        if let Some(body) = normalized.strip_prefix(&upper) {
            let compact: String = body.chars().filter(|c| *c != '-').collect();
            if compact.len() == 8 && compact.chars().all(|c| c.is_ascii_alphanumeric()) {
                push(format!("{upper}{}-{}", &compact[..4], &compact[4..]));
            }
        }
    }
    out
}

fn theme_cookie(headers: &HeaderMap) -> Option<String> {
    get_cookie(headers, THEME_COOKIE).filter(|t| is_supported_theme(t))
}

#[utoipa::path(
    post,
    path = "/api/v1/session/onboard",
    tag = "session",
    operation_id = "onboard",
    request_body = OnboardRequest,
    responses(
        (status = 201, description = "Anonymous user created with their consent to the processing of sensitive information; sets the 46hz_session cookie (`sessionToken` in the body for non-web clients only)", body = OnboardResponse),
        (status = 403, description = "UNDER_14 (`ageRange: UNDER_14`): nothing is created or stored", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`sensitiveConsent`: `required` without the consent; `consentVersion`: `invalid`), or CLIENT_UPDATE_REQUIRED when the body has neither `sensitiveConsent` nor `consentVersion` and nothing else is wrong (an app built before the consent existed): nothing is created, and `message` carries the server's localized request to update the app", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED", body = ErrorBody)
    )
)]
pub async fn onboard(
    State(state): State<AppState>,
    MaybeStaff(staff): MaybeStaff,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<OnboardResponse>)> {
    let settings = state.settings();
    state
        .rate_limiter
        .enforce_client(keys::onboard, &client, RateRule::AdminLogin, &settings)?;

    let mut f = Fields::new(&body);
    let age_range = f.enum_value("ageRange", OnboardAgeRange::parse);
    // Under 14: no account. Refused before any other field is looked at and
    // before storage is touched, so nothing about the person is kept (the
    // clients show the support screen and the youth line without a server).
    if age_range == Some(OnboardAgeRange::Under14) {
        return Err(ErrorCode::Under14.into());
    }
    let requested_language = f.opt_string("language");
    let mut locale_cookie = None;
    let language = match requested_language.clone() {
        None => settings.default_locale.clone(),
        Some(v) if v.is_empty() => settings.default_locale.clone(),
        Some(v) if v == DEBUG_LOCALE => {
            if is_admin(staff.as_ref()) {
                locale_cookie = Some(DEBUG_LOCALE.to_owned());
            } else {
                f.push("language", "debug_requires_admin");
            }
            settings.default_locale.clone()
        }
        Some(v) if is_supported_locale(&v) => v,
        Some(_) => {
            f.push("language", "enum");
            settings.default_locale.clone()
        }
    };
    let preferred_reply_type = f.enum_value("preferredReplyType", ReplyType::parse);
    // An app built before the consent existed (API schema 10) sends neither
    // consent key and can never send them: when nothing else is wrong, the
    // answer says to update (CLIENT_UPDATE_REQUIRED, with the words in
    // `message`) instead of a validation error it cannot fix. That app itself
    // shows its generic error text either way.
    // A body with either key (even `null`) is a current client's and is
    // validated as before; the consent stays required.
    if !body.contains_key("sensitiveConsent")
        && !body.contains_key("consentVersion")
        && !f.has_errors()
    {
        let locale = resolve_request_locale(
            requested_language.as_deref(),
            &headers,
            is_admin(staff.as_ref()),
            &settings.default_locale,
        );
        return Err(ApiError::localized(
            ErrorCode::ClientUpdateRequired,
            &locale,
        ));
    }
    // The separate consent to the processing of sensitive information: an
    // account exists only with it (absent and `false` are the same refusal).
    require_sensitive_consent(&mut f);
    let consent_version = consent_version(&mut f);
    f.finish()?;
    let (Some(age_range), Some(preferred_reply_type), Some(consent_version)) = (
        age_range.and_then(OnboardAgeRange::stored),
        preferred_reply_type,
        consent_version,
    ) else {
        return Err(ApiError::field("*", "type"));
    };

    let theme_preference = theme_cookie(&headers).unwrap_or_else(|| "system".to_owned());
    let client_kind = session_client(&headers);
    let now = state.now();
    let mut attempt = 0;
    let (user, code, token) = loop {
        attempt += 1;
        let (code, code_hash) = issue_code(&state, &settings.migration_code_prefix);
        let token = generate_session_token();
        let created = state
            .storage
            .create_user_with_session(
                NewUser {
                    language: language.clone(),
                    theme_preference: theme_preference.clone(),
                    age_range,
                    preferred_reply_type,
                    migration_code_hash: code_hash,
                    session_token_hash: hash_session_token(&token),
                    consent_version: Some(consent_version.clone()),
                },
                client_kind,
                now,
            )
            .await;
        match created {
            Ok(user) => break (user, code, token),
            Err(StorageError::Conflict(_)) if attempt < MAX_CREDENTIAL_ATTEMPTS => continue,
            Err(e) => return Err(e.into()),
        }
    };

    let secure = secure(&state, &headers, &uri);
    let max_age = settings.cookie_max_age_seconds();
    cookies.push(session_cookie(&token, max_age, secure));
    cookies.push(preference_cookie(
        LOCALE_COOKIE,
        locale_cookie.as_deref().unwrap_or(&user.language),
        secure,
    ));
    Ok((
        StatusCode::CREATED,
        Json(OnboardResponse {
            user: profile(&state, &user, client_kind),
            migration_code: code,
            session_token: tokens_in_body(&headers).then_some(token),
            session_expires_at: rfc3339(now + Duration::seconds(max_age)),
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/session/recover",
    tag = "session",
    operation_id = "recoverSession",
    request_body = RecoverRequest,
    responses(
        (status = 200, description = "New device session for the code's owner (other devices stay signed in); `sessionToken` in the body for non-web clients only", body = RecoverResponse),
        (status = 400, description = "EMPTY_CODE", body = ErrorBody),
        (status = 401, description = "INVALID_CODE (unknown code or suspended user)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED", body = ErrorBody)
    )
)]
pub async fn recover(
    State(state): State<AppState>,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<RecoverResponse>> {
    let settings = state.settings();
    // Every attempt counts, successful ones included: a known code must not
    // be usable to reset the guessing budget of this client.
    state.rate_limiter.enforce_client(
        keys::restore_session,
        &client,
        RateRule::AdminLogin,
        &settings,
    )?;
    let raw = match body.get("migrationCode") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        _ => return Err(ErrorCode::EmptyCode.into()),
    };
    let mut found: Option<User> = None;
    for candidate in code_candidates(&raw, &settings.migration_code_prefix) {
        if let Some(user) = state
            .storage
            .find_user_by_migration_hash(&state.code_hasher.hash(&candidate))
            .await?
        {
            found = Some(user);
            break;
        }
    }
    // Suspension is indistinguishable from an unknown code (parity).
    let Some(user) = found.filter(|u| u.suspended_at.is_none()) else {
        return Err(ErrorCode::InvalidCode.into());
    };

    let now = state.now();
    let client_kind = session_client(&headers);
    let mut attempt = 0;
    let token = loop {
        attempt += 1;
        let token = generate_session_token();
        match state
            .storage
            .create_session(&user.id, &hash_session_token(&token), client_kind, now)
            .await
        {
            Ok(_) => break token,
            Err(StorageError::Conflict(_)) if attempt < MAX_CREDENTIAL_ATTEMPTS => continue,
            Err(e) => return Err(e.into()),
        }
    };

    let secure = secure(&state, &headers, &uri);
    let max_age = settings.cookie_max_age_seconds();
    cookies.push(session_cookie(&token, max_age, secure));
    cookies.push(preference_cookie(LOCALE_COOKIE, &user.language, secure));
    Ok(Json(RecoverResponse {
        user: profile(&state, &user, client_kind),
        session_token: tokens_in_body(&headers).then_some(token),
        session_expires_at: rfc3339(now + Duration::seconds(max_age)),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/session/rotate-code",
    tag = "session",
    operation_id = "rotateMigrationCode",
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "New migration code (shown once); the old code stops working", body = RotateCodeResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (rotate_code, adminLogin limits)", body = ErrorBody)
    )
)]
pub async fn rotate_code(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
) -> ApiResult<Json<RotateCodeResponse>> {
    let settings = state.settings();
    state.rate_limiter.enforce(
        &keys::rotate_code(ctx.user_id()),
        RateRule::AdminLogin,
        &settings,
    )?;
    let prefix = settings.migration_code_prefix;
    let now = state.now();
    let mut attempt = 0;
    let code = loop {
        attempt += 1;
        let (code, digest) = issue_code(&state, &prefix);
        match state
            .storage
            .rotate_migration_code(ctx.user_id(), &digest, now)
            .await
        {
            Ok(()) => break code,
            Err(StorageError::Conflict(_)) if attempt < MAX_CREDENTIAL_ATTEMPTS => continue,
            Err(e) => return Err(e.into()),
        }
    };
    Ok(Json(RotateCodeResponse {
        migration_code: code,
        rotated_at: rfc3339(now),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/session/consent",
    tag = "session",
    operation_id = "renewConsent",
    request_body = RenewConsentRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The caller's profile with the consent they just gave (`consentRenewal` absent); the earlier one stays in the audit log. Repeating it changes nothing. Suspended users may do it too, which does not lift the suspension", body = UserProfile),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`sensitiveConsent`: `required`, `type`; `consentVersion`: `type`, `invalid`, `outdated` when the client's wording is older than the one this server asks for)", body = ErrorBody)
    )
)]
pub async fn renew_consent(
    State(state): State<AppState>,
    SessionUser(ctx): SessionUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<UserProfile>> {
    let mut f = Fields::new(&body);
    require_sensitive_consent(&mut f);
    let version = consent_version(&mut f);
    if version.as_deref().is_some_and(|version| {
        needs_consent_renewal(
            Some(version),
            state.config.required_consent_version.as_deref(),
        )
    }) {
        f.push("consentVersion", "outdated");
    }
    f.finish()?;
    let version = version.ok_or_else(|| ApiError::field("consentVersion", "type"))?;
    let user = state
        .storage
        .renew_consent(ctx.user_id(), &version, state.now())
        .await?;
    Ok(Json(profile(&state, &user, ctx.session.client)))
}

/// `sensitiveConsent` must be `true`: absent and `false` are the same refusal.
fn require_sensitive_consent(f: &mut Fields<'_>) {
    match f.raw("sensitiveConsent") {
        Some(Value::Bool(true)) => {}
        None | Some(Value::Bool(false)) => f.push("sensitiveConsent", "required"),
        Some(_) => f.push("sensitiveConsent", "type"),
    }
}

/// The wording the client showed. Only its shape is checked: a client built
/// with an older or newer text says its own version, and that is what the
/// person agreed to.
fn consent_version(f: &mut Fields<'_>) -> Option<String> {
    match f.string("consentVersion") {
        Some(version) if is_valid_consent_version(&version) => Some(version),
        Some(_) => {
            f.push("consentVersion", "invalid");
            None
        }
        None => None,
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/session/preferences",
    tag = "session",
    operation_id = "updatePreferences",
    request_body = PreferencesRequest,
    security((), ("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Effective preferences; sets 46hz_locale / 46hz_theme cookies", body = PreferencesResponse),
        (status = 401, description = "UNAUTHENTICATED (preferredReplyType without a session)", body = ErrorBody),
        (status = 403, description = "SUSPENDED (preferredReplyType)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED", body = ErrorBody)
    )
)]
pub async fn preferences(
    State(state): State<AppState>,
    MaybeUser(ctx): MaybeUser,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<PreferencesResponse>> {
    let settings = state.settings();
    let admin = is_admin(staff.as_ref());
    let mut f = Fields::new(&body);
    let locale = match f.raw_any(&["locale", "language"]) {
        None => None,
        Some((key, Value::String(v))) => {
            let v = v.trim();
            if v == DEBUG_LOCALE {
                if admin {
                    Some(DEBUG_LOCALE.to_owned())
                } else {
                    f.push(key, "debug_requires_admin");
                    None
                }
            } else if is_supported_locale(v) {
                Some(v.to_owned())
            } else {
                f.push(key, "enum");
                None
            }
        }
        Some((key, _)) => {
            f.push(key, "type");
            None
        }
    };
    let theme = match f.raw_any(&["theme", "themePreference"]) {
        None => None,
        Some((_, Value::String(v))) if is_supported_theme(v.trim()) => Some(v.trim().to_owned()),
        Some((key, Value::String(_))) => {
            f.push(key, "enum");
            None
        }
        Some((key, _)) => {
            f.push(key, "type");
            None
        }
    };
    let reply_type = f.opt_enum("preferredReplyType", ReplyType::parse);
    let any_field = [
        "locale",
        "language",
        "theme",
        "themePreference",
        "preferredReplyType",
    ]
    .iter()
    .any(|k| f.has(k));
    if !any_field {
        f.push("*", "type");
    }
    f.finish()?;
    if reply_type.is_some() {
        match &ctx {
            None => return Err(ApiError::unauthenticated()),
            Some(c) if c.is_suspended() => return Err(ErrorCode::Suspended.into()),
            Some(_) => {}
        }
    }

    let secure = secure(&state, &headers, &uri);
    if let Some(locale) = &locale {
        cookies.push(preference_cookie(LOCALE_COOKIE, locale, secure));
    }
    if let Some(theme) = &theme {
        cookies.push(preference_cookie(THEME_COOKIE, theme, secure));
    }

    let user = match ctx {
        None => None,
        Some(c) => {
            let patch = PreferencesPatch {
                // `debug` is a cookie-only display mode, never stored.
                language: locale.clone().filter(|l| l != DEBUG_LOCALE),
                theme_preference: theme.clone(),
                preferred_reply_type: reply_type,
            };
            if patch.language.is_none()
                && patch.theme_preference.is_none()
                && patch.preferred_reply_type.is_none()
            {
                Some((c.user, c.session.client))
            } else {
                let user = state.storage.update_preferences(c.user_id(), patch).await?;
                Some((user, c.session.client))
            }
        }
    };
    let effective_locale = locale
        .unwrap_or_else(|| resolve_request_locale(None, &headers, admin, &settings.default_locale));
    let effective_theme = theme
        .or_else(|| user.as_ref().map(|(u, _)| u.theme_preference.clone()))
        .or_else(|| theme_cookie(&headers))
        .unwrap_or_else(|| settings.default_theme.clone());
    Ok(Json(PreferencesResponse {
        locale: effective_locale,
        theme: effective_theme,
        user: user.map(|(user, client)| profile(&state, &user, client)),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/session/me",
    tag = "session",
    operation_id = "getMe",
    security((), ("sessionCookie" = []), ("bearerAuth" = []), ("staffToken" = [])),
    responses((status = 200, description = "Current user (or null), staff role, effective locale/theme; a valid session cookie is set again with its whole lifetime", body = MeResponse))
)]
pub async fn me(
    State(state): State<AppState>,
    MaybeUser(ctx): MaybeUser,
    AnyStaff(staff): AnyStaff,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
) -> Json<MeResponse> {
    if let Some(cookie) = ctx
        .as_ref()
        .and_then(|c| renewed_session_cookie(&state, &headers, &uri, c))
    {
        cookies.push(cookie);
    }
    let settings = state.settings();
    // A locked console keeps its role here, so the page can offer to open it;
    // it has none of the role's powers.
    let admin = is_admin(staff.as_ref().filter(|s| !s.is_locked()));
    let locale = resolve_request_locale(None, &headers, admin, &settings.default_locale);
    let theme = ctx
        .as_ref()
        .map(|c| c.user.theme_preference.clone())
        .or_else(|| theme_cookie(&headers))
        .unwrap_or_else(|| settings.default_theme.clone());
    let available_locales: Vec<LocaleOption> = locale_options(admin);
    Json(MeResponse {
        user: ctx
            .as_ref()
            .map(|c| profile(&state, &c.user, c.session.client)),
        staff_role: staff.map(|s| s.role),
        locale,
        theme,
        available_locales,
    })
}

#[utoipa::path(
    post,
    path = "/api/v1/session/logout",
    tag = "session",
    operation_id = "logout",
    params(LogoutQuery),
    request_body(content = LogoutRequest, description = "Optional body"),
    security((), ("sessionCookie" = []), ("bearerAuth" = [])),
    responses((status = 204, description = "This device (or every device) signed out; the session cookie is cleared"))
)]
pub async fn logout(
    State(state): State<AppState>,
    MaybeUser(ctx): MaybeUser,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    JsonBody(body): JsonBody,
) -> ApiResult<Response> {
    let from_query = query_pairs(uri.query())
        .get("all")
        .and_then(|v| parse_bool_param(v))
        .unwrap_or(false);
    let from_body = ["all", "revoke"]
        .iter()
        .any(|k| body.get(*k).and_then(Value::as_bool) == Some(true));
    for cleared in clear_credential(Credential::Session, secure(&state, &headers, &uri)) {
        cookies.push(cleared);
    }
    if let Some(c) = ctx {
        // Open SSE streams of the revoked session(s) end with it.
        if from_query || from_body {
            state.storage.revoke_all_sessions(c.user_id()).await?;
            state
                .revocations
                .publish(Revocation::User(c.user_id().to_owned()));
        } else {
            state.storage.revoke_session(&c.session.token_hash).await?;
            state
                .revocations
                .publish(Revocation::Session(c.session.token_hash.clone()));
        }
    }
    Ok(crate::security::logout_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/session/records",
    tag = "session",
    operation_id = "getMyRecords",
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "What is kept about the caller: their consent, their own origin records (clear columns and the keep-until date; the sealed items only as `sealed`), sealed copies of troubling letters they deleted, and provisions to authorities that are visible to them. Suspended users are served too", body = MyRecordsResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (my_records, writeLetter limits)", body = ErrorBody)
    )
)]
pub async fn records(
    State(state): State<AppState>,
    SessionUser(ctx): SessionUser,
    headers: HeaderMap,
) -> ApiResult<Json<MyRecordsResponse>> {
    let settings = state.settings();
    let locale = resolve_request_locale(None, &headers, false, &settings.default_locale);
    state.rate_limiter.enforce(
        &keys::my_records(ctx.user_id()),
        RateRule::WriteLetter,
        &settings,
    )?;
    // The caller's own rows only (selected by their user id), the storage
    // default number of them. Neither read looks at a preservation request,
    // and of the provisions only those come back whose notice date has come
    // and that no secrecy duty hides: a hidden one, like no provision at all,
    // leaves the list empty, so nothing here tells them apart.
    let (records, disclosures) = tokio::try_join!(
        state.storage.user_records(ctx.user_id(), 0),
        state.storage.user_disclosures(ctx.user_id(), state.now()),
    )?;
    Ok(Json(
        MyRecordsResponse::new(
            &ctx.user,
            &records,
            settings.origin_retention_months,
            settings.troubling_retention_months,
            &settings.retention_appeal_contact,
        )
        .with_provisions(&disclosures, &locale),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/session/mailbox",
    tag = "session",
    operation_id = "getMailbox",
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "How much the caller's mailbox holds, and how many of its letters leave a sealed copy when it is deleted. Suspended users are served too", body = MailboxResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (mailbox, writeLetter limits)", body = ErrorBody)
    )
)]
pub async fn mailbox(
    State(state): State<AppState>,
    SessionUser(ctx): SessionUser,
) -> ApiResult<Json<MailboxResponse>> {
    let settings = state.settings();
    state.rate_limiter.enforce(
        &keys::mailbox(ctx.user_id()),
        RateRule::WriteLetter,
        &settings,
    )?;
    let contents = state
        .storage
        .mailbox_contents(ctx.user_id(), settings.troubling_retention_months)
        .await?;
    Ok(Json(MailboxResponse::new(
        &ctx.user.anonymous_handle,
        &contents,
        &settings.retention_appeal_contact,
    )))
}

#[utoipa::path(
    post,
    path = "/api/v1/session/mailbox/delete",
    tag = "session",
    operation_id = "deleteMailbox",
    request_body = DeleteMailboxRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "The mailbox is gone for good (also when another request deleted it a moment ago): every letter, reply and passage comment of the caller, their transfer code and every device session; the session cookie is cleared. Origin records and sealed copies stay until their periods end. Suspended users may do it too"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`anonymousHandle`: `type`, or `mismatch` when the session belongs to another mailbox: nothing is deleted)", body = ErrorBody)
    )
)]
pub async fn delete_mailbox(
    State(state): State<AppState>,
    SessionUser(ctx): SessionUser,
    headers: HeaderMap,
    uri: Uri,
    cookies: PendingCookies,
    JsonBody(body): JsonBody,
) -> ApiResult<Response> {
    let mut f = Fields::new(&body);
    let handle = f.string("anonymousHandle");
    f.finish()?;
    if handle.as_deref() != Some(ctx.user.anonymous_handle.as_str()) {
        return Err(ApiError::field("anonymousHandle", "mismatch"));
    }
    // Sent twice, or on two devices at once: whoever comes second finds it
    // gone, which is what they asked for.
    let _ = erase_mailbox(&state, ctx.user_id(), MailboxDeletion::Owner).await?;
    for cleared in clear_credential(Credential::Session, secure(&state, &headers, &uri)) {
        cookies.push(cleared);
    }
    Ok(crate::security::logout_response())
}

/// Deletes the mailbox of `user_id` and tells everyone it concerns: the open
/// streams of the person end, peers' views drop their letters, and a letter
/// they were answering is free again. `false` when there is no such mailbox.
pub(crate) async fn erase_mailbox(
    state: &AppState,
    user_id: &str,
    by: MailboxDeletion<'_>,
) -> ApiResult<bool> {
    let done = match state
        .storage
        .delete_mailbox(
            user_id,
            by,
            state.now(),
            crate::origin::seal_copy_factory(state.seal.clone()),
        )
        .await
    {
        Ok(done) => done,
        Err(StorageError::NotFound) => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    state
        .revocations
        .publish(Revocation::User(user_id.to_owned()));
    for letter_id in &done.pool_letters {
        publish_lease(state, letter_id, "", MatchStatus::Expired, None);
    }
    for letter_id in &done.released_letters {
        publish_lease(state, letter_id, user_id, MatchStatus::Skipped, None);
    }
    Ok(true)
}

#[derive(OpenApi)]
#[openapi(
    paths(
        onboard,
        recover,
        rotate_code,
        preferences,
        renew_consent,
        me,
        logout,
        records,
        mailbox,
        delete_mailbox
    ),
    components(schemas(
        UserProfile,
        LocaleOption,
        DeleteMailboxRequest,
        MailboxResponse,
        MyOriginRecord,
        MyProvision,
        MyRecordsResponse,
        MySealedCopy,
        OnboardRequest,
        OnboardResponse,
        RecoverRequest,
        RecoverResponse,
        RotateCodeResponse,
        PreferencesRequest,
        PreferencesResponse,
        RenewConsentRequest,
        MeResponse,
        LogoutRequest
    ))
)]
pub struct SessionApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_candidates() {
        assert_eq!(
            code_candidates(" k7qx-m2pa ", "46HZ-"),
            vec!["46HZ-K7QX-M2PA"]
        );
        assert_eq!(
            code_candidates("k7qxm2pa", "46HZ-"),
            vec!["46HZ-K7QXM2PA", "46HZ-K7QX-M2PA"]
        );
        assert_eq!(
            code_candidates("46hz-K7QX-M2PA", "LH-"),
            vec!["LH-46HZ-K7QX-M2PA", "46HZ-K7QX-M2PA"],
            "legacy prefix stays valid after a prefix change"
        );
        assert!(code_candidates("   ", "46HZ-").is_empty());
    }
}
