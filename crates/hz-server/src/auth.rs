//! Authentication (contract §4, §9; spec-api §2).
//!
//! **Users**: an opaque 256-bit token per device. Carriers: cookie
//! `__Host-46hz_session` (web over https; `46hz_session` over plain http, see
//! [`crate::cookies`]) or `Authorization: Bearer <token>` (MAUI); Bearer
//! wins, and a Bearer value containing `.` is a staff token instead. Only
//! the SHA-256 digest is looked up (`user_sessions`). An unknown token from
//! the cookie is cleared. No network origin is recorded here: only a letter
//! confirm or a reply submit seals one ([`crate::origin`]).
//!
//! **Staff**: personal accounts ([`crate::staff`]). `TokenSigner` tokens
//! `v3|accountId|ROLE|credentialVersion|exp|nonce` (12 h) from
//! `X-Hz-Staff-Token`, a Bearer containing `.`, or cookie `__Host-46hz_admin`
//! (`46hz_admin` over plain http). Every
//! request checks the account behind the token ([`staff_account_for`]): it
//! must still be ACTIVE with the same role and credential version, so a
//! disable, a reset, a role change or rotated sign-in words ends its sessions
//! at once, and in production it must not be a development account.
//! `POST /admin/logout` revokes the presented token in [`StaffTokens`].
//! ADMIN ⊇ MODERATOR.
//!
//! **Idle lock** ([`StaffLock`]): a console nobody touched for
//! `staffIdleLockMinutes` is locked until a code of the holder's
//! authenticator app opens it. The server keeps the time (`staff_sessions`),
//! and only a sign-in, an unlock and the page's activity ping move it: the
//! console's own refetches do not. A locked session is `423 STAFF_LOCKED` for
//! every staff extractor and nobody for [`MaybeStaff`]; [`AnyStaff`] alone
//! still sees it. Its event stream stays: a crisis must reach a moderator
//! who stepped away ([`crate::sse::StaffGuard`]).
//!
//! **Tokens in bodies**: `sessionToken` / `staffToken` are returned in JSON
//! only to non-web clients ([`tokens_in_body`]); browsers get the HttpOnly
//! cookies only.
//!
//! Extractors: [`MaybeUser`], [`AuthUser`] (401 / 403 `SUSPENDED`),
//! [`SessionUser`] (401, suspended allowed), [`MaybeStaff`], [`AnyStaff`]
//! (locked sessions too), [`Staff`] (401 / 423 `STAFF_LOCKED`),
//! [`Admin`] (401 / 403 `FORBIDDEN`), [`Representative`] (401 / 403 for every
//! account but the representative's). Resolution is cached per request.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Uri, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use hz_core::crypto::{TokenSigner, hash_session_token};
use hz_core::domain::needs_consent_renewal;
use hz_core::{ErrorCode, StaffActor, StaffRole, User};
use hz_storage::{SessionClient, StaffAccount, StorageEngine, StorageResult, UserSession};

use crate::cookies::{
    CookieNames, Credential, PendingCookies, SESSION_COOKIE, STAFF_COOKIE, clear_cookie,
    session_cookie, staff_cookie,
};
use crate::error::{ApiError, ApiResult};
use crate::locale::resolve_request_locale;
use crate::state::AppState;

pub const STAFF_TOKEN_HEADER: &str = "x-hz-staff-token";
/// Optional client hint for new sessions: `web` | `maui` | `winui` | `other`.
pub const CLIENT_HEADER: &str = "x-hz-client";
pub const STAFF_SESSION_HOURS: i64 = 12;

/// `Authorization: Bearer <value>` (scheme case-insensitive).
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
        .filter(|t| !t.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCarrier {
    Cookie,
    Bearer,
}

/// The user token, where it came from (Bearer wins over the cookie) and, for
/// a cookie, the name it came under ([`CookieNames::read`]).
pub fn user_token(
    headers: &HeaderMap,
    names: CookieNames,
) -> Option<(String, TokenCarrier, Option<&'static str>)> {
    if let Some(token) = bearer(headers).filter(|t| !t.contains('.')) {
        return Some((token.to_owned(), TokenCarrier::Bearer, None));
    }
    if bearer(headers).is_some() {
        // A staff token in Authorization: no user session from the cookie
        // either, so the Bearer always decides.
        return None;
    }
    names
        .read(headers, Credential::Session)
        .map(|(token, name)| (token, TokenCarrier::Cookie, Some(name)))
}

/// Client recorded for a new session: `X-Hz-Client`, else a browser UA → web.
pub fn session_client(headers: &HeaderMap) -> SessionClient {
    if let Some(client) = headers
        .get(CLIENT_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| SessionClient::parse(v.trim().to_ascii_lowercase().as_str()))
    {
        return client;
    }
    let browser = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ua| ua.contains("Mozilla/"));
    if browser {
        SessionClient::Web
    } else {
        SessionClient::Other
    }
}

/// Whether bearer tokens (`sessionToken`, `staffToken`) may appear in a JSON
/// response: only for non-web clients (`X-Hz-Client: maui|winui|other`, or no
/// browser user agent, see [`session_client`]). Browsers get the HttpOnly
/// cookies only, so page scripts never hold a credential.
pub fn tokens_in_body(headers: &HeaderMap) -> bool {
    session_client(headers) != SessionClient::Web
}

/// A resolved user session. `Debug` goes through the redacting `Debug`s of
/// [`User`] (digests) and [`UserSession`] (token digest) only.
#[derive(Clone, PartialEq)]
pub struct UserContext {
    pub user: User,
    pub session: UserSession,
    pub carrier: TokenCarrier,
}

impl std::fmt::Debug for UserContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserContext")
            .field("user", &self.user)
            .field("session", &self.session)
            .field("carrier", &self.carrier)
            .finish()
    }
}

impl UserContext {
    pub fn user_id(&self) -> &str {
        &self.user.id
    }

    pub fn is_suspended(&self) -> bool {
        self.user.suspended_at.is_some()
    }
}

#[derive(Clone)]
struct ResolvedUser(Option<Arc<UserContext>>);

/// Resolves (once per request) the user session of this request.
///
/// Cookie names ([`crate::cookies`]): an unknown token is cleared under the
/// name it came under. During the migration window a plain-named cookie on
/// an https request is cleared, and when it carried the valid session that
/// session is re-issued under `__Host-46hz_session`.
pub async fn resolve_user(parts: &mut Parts, state: &AppState) -> ApiResult<Option<UserContext>> {
    if let Some(cached) = parts.extensions.get::<ResolvedUser>() {
        return Ok(cached.0.as_deref().cloned());
    }
    let max_age = state.cookie_max_age_seconds();
    let names = CookieNames::new(
        state.secure_cookies(&parts.headers, &parts.uri),
        state.now(),
        max_age,
    );
    let legacy = names.legacy_present(&parts.headers, Credential::Session);
    let mut queued = Vec::new();
    let resolved = match user_token(&parts.headers, names) {
        None => None,
        Some((token, carrier, cookie)) => {
            let hash = hash_session_token(&token);
            // A device unused for longer than the cookie lifetime must
            // recover with its migration code (bearer tokens included).
            let max_idle = Duration::seconds(max_age);
            match state
                .storage
                .resolve_active_session(&hash, state.now(), max_idle)
                .await?
            {
                Some((user, session)) => {
                    if cookie == Some(SESSION_COOKIE) && names.secure {
                        queued.push(session_cookie(&token, max_age, true));
                    }
                    Some(UserContext {
                        user,
                        session,
                        carrier,
                    })
                }
                None => {
                    // A plain-named cookie in the window is cleared below anyway.
                    if let Some(name) = cookie.filter(|n| !(legacy && *n == SESSION_COOKIE)) {
                        queued.push(clear_cookie(name, true, names.secure));
                    }
                    None
                }
            }
        }
    };
    if legacy {
        queued.push(clear_cookie(SESSION_COOKIE, true, true));
    }
    if !queued.is_empty() {
        let pending = PendingCookies::of(parts);
        for cookie in queued {
            pending.push(cookie);
        }
    }
    parts
        .extensions
        .insert(ResolvedUser(resolved.clone().map(Arc::new)));
    Ok(resolved)
}

/// The session cookie of `ctx` again, with its whole lifetime.
///
/// A browser counts the lifetime from the day it got the cookie, the server
/// from the session's last use. Without a new cookie a letterbox opened every
/// day would still close `cookieMaxAgeDays` after sign-up. `GET /session/me`
/// sends it: the web client asks for that once per page load, and the answer
/// is never cached.
///
/// `None` for a bearer client, which keeps its token itself, and for a
/// plain-named cookie over https, which [`resolve_user`] has just moved.
pub fn renewed_session_cookie(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    ctx: &UserContext,
) -> Option<HeaderValue> {
    if ctx.carrier != TokenCarrier::Cookie {
        return None;
    }
    let max_age = state.cookie_max_age_seconds();
    let names = CookieNames::new(state.secure_cookies(headers, uri), state.now(), max_age);
    let (token, name) = names.read(headers, Credential::Session)?;
    (name == names.name(Credential::Session)).then(|| session_cookie(&token, max_age, names.secure))
}

/// Optional user (never rejects except on storage failure).
#[derive(Debug, Clone)]
pub struct MaybeUser(pub Option<UserContext>);

/// Required active user: `401 UNAUTHENTICATED`, `403 SUSPENDED`.
#[derive(Debug, Clone)]
pub struct AuthUser(pub UserContext);

/// [`AuthUser`] whose consent to the processing of sensitive information is
/// the one this server asks for: else `403 CONSENT_REQUIRED`. Every route that
/// takes in something new a person writes, or a place to write it in, uses
/// this; reading, deleting, reporting and settings use [`AuthUser`].
#[derive(Debug, Clone)]
pub struct ConsentedUser(pub UserContext);

/// The consent version `user` still has to agree to, if any.
pub fn consent_renewal(state: &AppState, user: &User) -> Option<String> {
    let required = state.config.required_consent_version.as_deref();
    // A version without a time would claim a consent nobody can date.
    let stored = user
        .sensitive_consent_at
        .and(user.consent_version.as_deref());
    needs_consent_renewal(stored, required)
        .then(|| required.map(str::to_owned))
        .flatten()
}

/// Required session, suspended users allowed: `401 UNAUTHENTICATED`.
#[derive(Debug, Clone)]
pub struct SessionUser(pub UserContext);

impl<S> FromRequestParts<S> for MaybeUser
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        Ok(Self(resolve_user(parts, &state).await?))
    }
}

impl<S> FromRequestParts<S> for SessionUser
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        resolve_user(parts, &state)
            .await?
            .map(Self)
            .ok_or_else(ApiError::unauthenticated)
    }
}

impl<S> FromRequestParts<S> for AuthUser
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let SessionUser(ctx) = SessionUser::from_request_parts(parts, state).await?;
        if ctx.is_suspended() {
            return Err(ApiError::new(ErrorCode::Suspended));
        }
        Ok(Self(ctx))
    }
}

impl<S> FromRequestParts<S> for ConsentedUser
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthUser(ctx) = AuthUser::from_request_parts(parts, state).await?;
        let state = AppState::from_ref(state);
        if consent_renewal(&state, &ctx.user).is_some() {
            let locale = resolve_request_locale(
                None,
                &parts.headers,
                false,
                &state.settings().default_locale,
            );
            return Err(ApiError::localized(ErrorCode::ConsentRequired, &locale));
        }
        Ok(Self(ctx))
    }
}

// ───────────────────────────── staff ─────────────────────────────

/// SHA-256 of a staff token (revocation set and SSE slot key).
pub type TokenDigest = [u8; 32];

pub fn token_digest(token: &str) -> TokenDigest {
    let digest = ring::digest::digest(&ring::digest::SHA256, token.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

/// Lowercase hex of a token digest (`staff_token_revocations.token_digest`).
pub fn digest_hex(digest: &TokenDigest) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Inverse of [`digest_hex`]; `None` for anything but 64 hex characters.
pub fn parse_digest_hex(hex: &str) -> Option<TokenDigest> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// What a valid staff token says: the account, its role and credential
/// version when the token was issued, the expiry and the token's digest.
/// It is checked against the live account on every request
/// ([`staff_account_for`]). `Debug` omits the digest.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffClaims {
    pub account_id: String,
    pub role: StaffRole,
    pub credential_version: i64,
    pub expires_at: DateTime<Utc>,
    pub token_digest: TokenDigest,
}

impl std::fmt::Debug for StaffClaims {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffClaims")
            .field("account_id", &self.account_id)
            .field("role", &self.role)
            .field("credential_version", &self.credential_version)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Whether a staff session is locked, and when it locks by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffLock {
    /// A development account: it has no authenticator to open a lock with.
    Never,
    /// Open; locks at this time unless its holder does something before.
    OpenUntil(DateTime<Utc>),
    /// Left alone too long, or locked by its holder.
    Locked,
}

/// A signed-in staff account: a valid token whose account is still ACTIVE
/// with the same role and credential version. `Debug` omits the digest.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffSession {
    pub account_id: String,
    pub login_id: String,
    pub display_name: String,
    pub role: StaffRole,
    pub credential_version: i64,
    /// The account is the representative's (an ACTIVE ADMIN the server
    /// console marked): the only one that may receive requests from
    /// authorities. Read from the live account on every request, so the mark
    /// set or taken away at the console counts at once.
    pub representative: bool,
    pub expires_at: DateTime<Utc>,
    pub lock: StaffLock,
    pub token_digest: TokenDigest,
}

impl StaffSession {
    /// The session of `claims` for their (already checked) `account`.
    pub fn new(claims: &StaffClaims, account: &StaffAccount, lock: StaffLock) -> Self {
        Self {
            account_id: account.id.clone(),
            login_id: account.login_id.clone(),
            display_name: account.display_name.clone(),
            role: account.role,
            credential_version: account.credential_version,
            representative: account.may_receive_requests(),
            expires_at: claims.expires_at,
            lock,
            token_digest: claims.token_digest,
        }
    }

    pub fn is_locked(&self) -> bool {
        self.lock == StaffLock::Locked
    }

    pub fn is_admin(&self) -> bool {
        self.role.is_admin()
    }

    /// Whether this account may receive requests from authorities.
    pub fn is_representative(&self) -> bool {
        self.representative && self.is_admin()
    }

    /// This account as the one a disclosure register entry names. Storage
    /// checks again, inside each write, that it is the representative's.
    pub fn register_actor(&self) -> hz_storage::RegisterActor {
        hz_storage::RegisterActor {
            account_id: self.account_id.clone(),
            login_id: self.login_id.clone(),
        }
    }

    /// This account as the actor of an audited action.
    pub fn actor(&self) -> StaffActor {
        StaffActor::new(self.role, self.account_id.clone())
    }

    /// The token claims this session was resolved from (event streams keep
    /// them to re-check the account).
    pub fn claims(&self) -> StaffClaims {
        StaffClaims {
            account_id: self.account_id.clone(),
            role: self.role,
            credential_version: self.credential_version,
            expires_at: self.expires_at,
            token_digest: self.token_digest,
        }
    }
}

impl std::fmt::Debug for StaffSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffSession")
            .field("account_id", &self.account_id)
            .field("role", &self.role)
            .field("credential_version", &self.credential_version)
            .field("expires_at", &self.expires_at)
            .field("lock", &self.lock)
            .finish_non_exhaustive()
    }
}

/// First field of a staff token payload. `v2` tokens were issued for the
/// three words alone: they no longer parse, so an upgrade asks everybody for
/// a code once.
pub const TOKEN_VERSION: &str = "v3";

/// 96 random bits, hex (unique per issued staff token).
fn token_nonce() -> String {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 12];
    if SystemRandom::new().fill(&mut bytes).is_err() {
        // The system RNG never fails in practice; fall back to the clock.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        bytes.copy_from_slice(&nanos.to_le_bytes()[..12]);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Issues and verifies staff tokens: the signer and the logout revocation set.
///
/// A token is `TokenSigner` over `v3|accountId|ROLE|credentialVersion|exp|nonce`
/// (12 h, exactly one `.`; no login id or name in the readable payload).
/// Verification here is synchronous (signature, expiry, revocation); the
/// account behind it is checked per request ([`staff_account_for`]), which
/// also catches a disabled, reset or changed account of another instance.
///
/// The revocation set is held in memory (digest → token expiry, pruned as
/// entries expire) and every logout is also written to storage
/// (`staff_token_revocations`, purged by the scheduler once the token has
/// expired); [`StaffTokens::restore`] reloads the unexpired rows at boot, so
/// a restart or redeploy does not bring a logged-out token back. With
/// several server instances a logout is enforced at once by the instance
/// that served it and by the others when they next start.
pub struct StaffTokens {
    signer: TokenSigner,
    revoked: Mutex<HashMap<TokenDigest, DateTime<Utc>>>,
}

impl std::fmt::Debug for StaffTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffTokens")
            .field("revoked", &self.revoked_count())
            .finish_non_exhaustive()
    }
}

impl StaffTokens {
    pub fn new(signer: TokenSigner) -> Self {
        Self {
            signer,
            revoked: Mutex::new(HashMap::new()),
        }
    }

    fn revoked(&self) -> std::sync::MutexGuard<'_, HashMap<TokenDigest, DateTime<Utc>>> {
        self.revoked.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A token for the account valid for 12 hours. The random nonce keeps
    /// two logins in the same second apart (one logout must not end the
    /// other).
    pub fn issue(
        &self,
        account_id: &str,
        role: StaffRole,
        credential_version: i64,
        now: DateTime<Utc>,
    ) -> (String, DateTime<Utc>) {
        self.issue_until(
            account_id,
            role,
            credential_version,
            now + Duration::hours(STAFF_SESSION_HOURS),
        )
    }

    /// A token for the account that ends at `expires_at` (whole seconds):
    /// what a re-issue after the holder's own credential change uses, with
    /// the expiry of the token it replaces, so a session never lasts longer
    /// than 12 hours from its sign-in.
    pub fn issue_until(
        &self,
        account_id: &str,
        role: StaffRole,
        credential_version: i64,
        expires_at: DateTime<Utc>,
    ) -> (String, DateTime<Utc>) {
        let payload = format!(
            "{TOKEN_VERSION}|{account_id}|{}|{credential_version}|{}|{}",
            role.as_str(),
            expires_at.timestamp(),
            token_nonce()
        );
        (self.signer.sign(&payload), expires_at)
    }

    /// [`Self::issue`] for an account as stored.
    pub fn issue_for(&self, account: &StaffAccount, now: DateTime<Utc>) -> (String, DateTime<Utc>) {
        self.issue(&account.id, account.role, account.credential_version, now)
    }

    /// Valid signature, a v3 payload, `exp > now` and not revoked.
    pub fn verify(&self, token: &str, now: DateTime<Utc>) -> Option<StaffClaims> {
        let payload = self.signer.verify(token)?;
        let mut parts = payload.split('|');
        if parts.next()? != TOKEN_VERSION {
            return None;
        }
        let account_id = parts.next().filter(|id| !id.is_empty())?;
        let role = StaffRole::parse(parts.next()?)?;
        let credential_version: i64 = parts.next()?.parse().ok()?;
        let exp: i64 = parts.next()?.parse().ok()?;
        let _nonce = parts.next().filter(|n| !n.is_empty())?;
        if parts.next().is_some() {
            return None;
        }
        let expires_at = Utc.timestamp_opt(exp, 0).single()?;
        if expires_at <= now {
            return None;
        }
        let token_digest = token_digest(token);
        if self.is_revoked(&token_digest) {
            return None;
        }
        Some(StaffClaims {
            account_id: account_id.to_owned(),
            role,
            credential_version,
            expires_at,
            token_digest,
        })
    }

    /// Revokes a verified token until it expires; expired entries are
    /// dropped on the way.
    pub fn revoke(&self, digest: TokenDigest, expires_at: DateTime<Utc>, now: DateTime<Utc>) {
        let mut revoked = self.revoked();
        revoked.retain(|_, expires_at| *expires_at > now);
        revoked.insert(digest, expires_at);
    }

    /// Loads revocations persisted by an earlier run (digest, token expiry);
    /// entries already expired as of `now` are skipped.
    pub fn restore(
        &self,
        revocations: impl IntoIterator<Item = (TokenDigest, DateTime<Utc>)>,
        now: DateTime<Utc>,
    ) {
        let mut revoked = self.revoked();
        for (digest, expires_at) in revocations {
            if expires_at > now {
                revoked.insert(digest, expires_at);
            }
        }
    }

    pub fn is_revoked(&self, digest: &TokenDigest) -> bool {
        self.revoked().contains_key(digest)
    }

    /// Revoked tokens that have not expired yet (as of the last revocation).
    pub fn revoked_count(&self) -> usize {
        self.revoked().len()
    }
}

/// The staff token: `X-Hz-Staff-Token`, a Bearer containing `.`, or the
/// cookie, and for the cookie the name it came under ([`CookieNames::read`]).
pub fn staff_token(
    headers: &HeaderMap,
    names: CookieNames,
) -> Option<(String, Option<&'static str>)> {
    if let Some(token) = headers
        .get(STAFF_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        return Some((token.to_owned(), None));
    }
    if let Some(token) = bearer(headers).filter(|t| t.contains('.')) {
        return Some((token.to_owned(), None));
    }
    names
        .read(headers, Credential::Staff)
        .map(|(token, name)| (token, Some(name)))
}

/// The live account behind `claims`, when it is still ACTIVE with the same
/// role and credential version. A disable, a reset, a role change or rotated
/// sign-in words bumps the version and so ends every token issued before it.
/// With `production`, a development account is never accepted
/// ([`crate::staff::may_sign_in`]): its words are public, whoever created the
/// row. Shared by the extractors, the staff event streams and MCP.
pub async fn staff_account_for(
    storage: &dyn StorageEngine,
    claims: &StaffClaims,
    production: bool,
) -> StorageResult<Option<StaffAccount>> {
    Ok(storage
        .get_staff_account(&claims.account_id)
        .await?
        .filter(|account| {
            crate::staff::may_sign_in(account, production)
                && account.role == claims.role
                && account.credential_version == claims.credential_version
        }))
}

/// Whether the session behind `digest` is locked at `now`, when it may be
/// left alone for `idle`. A token without a row counts as locked: nothing
/// says its holder is there.
pub async fn staff_lock_for(
    storage: &dyn StorageEngine,
    account: &StaffAccount,
    digest: &TokenDigest,
    idle: Duration,
    now: DateTime<Utc>,
) -> StorageResult<StaffLock> {
    if !crate::staff::needs_code(account) {
        return Ok(StaffLock::Never);
    }
    Ok(
        match storage.get_staff_session(&digest_hex(digest)).await? {
            Some(session) if session.account_id == account.id && !session.is_locked(idle, now) => {
                StaffLock::OpenUntil(session.last_active_at + idle)
            }
            _ => StaffLock::Locked,
        },
    )
}

/// A staff token checked end to end: signature, expiry, revocation, the
/// live account ([`staff_account_for`]) and the idle lock
/// ([`staff_lock_for`]). A locked session is returned as such: the caller
/// decides what it may still do ([`StaffSession::is_locked`]).
pub async fn verify_staff_token(
    state: &AppState,
    token: &str,
) -> StorageResult<Option<StaffSession>> {
    let Some(claims) = state.staff_tokens.verify(token, state.now()) else {
        return Ok(None);
    };
    let (storage, production) = (state.storage.as_ref(), state.config.env.is_production());
    let Some(account) = staff_account_for(storage, &claims, production).await? else {
        return Ok(None);
    };
    let lock = staff_lock_for(
        storage,
        &account,
        &claims.token_digest,
        crate::staff::idle_lock(&state.settings),
        state.now(),
    )
    .await?;
    Ok(Some(StaffSession::new(&claims, &account, lock)))
}

#[derive(Clone)]
struct ResolvedStaff(Option<Arc<StaffSession>>);

/// Resolves (once per request) the staff session of this request, locked or
/// not. Storage
/// errors are not cached. During the migration window a plain-named staff
/// cookie on an https request is cleared, and when it carried the valid
/// session that token is re-issued under `__Host-46hz_admin` for the rest of
/// its lifetime ([`crate::cookies`]).
pub async fn resolve_staff(
    parts: &mut Parts,
    state: &AppState,
) -> StorageResult<Option<StaffSession>> {
    if let Some(cached) = parts.extensions.get::<ResolvedStaff>() {
        return Ok(cached.0.as_deref().cloned());
    }
    let names = state.cookie_names(&parts.headers, &parts.uri);
    let resolved = match staff_token(&parts.headers, names) {
        None => None,
        Some((token, cookie)) => {
            let session = verify_staff_token(state, &token).await?;
            if let Some(session) = session.as_ref()
                && cookie == Some(STAFF_COOKIE)
                && names.secure
            {
                let remaining = (session.expires_at - state.now()).num_seconds();
                PendingCookies::of(parts).push(staff_cookie(&token, remaining, true));
            }
            session
        }
    };
    if names.legacy_present(&parts.headers, Credential::Staff) {
        PendingCookies::of(parts).push(clear_cookie(STAFF_COOKIE, true, true));
    }
    parts
        .extensions
        .insert(ResolvedStaff(resolved.clone().map(Arc::new)));
    Ok(resolved)
}

/// Optional staff session (never rejects); a locked one counts as none. A
/// storage failure while checking the account counts as signed out, so a
/// user route never fails because a staff token came along.
#[derive(Debug, Clone)]
pub struct MaybeStaff(pub Option<StaffSession>);

/// Optional staff session, locked ones included (never rejects). Only for
/// what a locked console may still do: say who it belongs to, hear that
/// something came in, be opened, be signed out or be replaced by another
/// sign-in.
#[derive(Debug, Clone)]
pub struct AnyStaff(pub Option<StaffSession>);

/// Required staff of any role (ADMIN or MODERATOR): `401
/// UNAUTHENTICATED` for a missing or dead token (expired, logged out, account
/// disabled, reset or changed), so native clients drop it; `423
/// STAFF_LOCKED` while the console is locked. Only the
/// holder's own account routes take it; everything else names the role it
/// needs ([`Moderator`], [`Counselor`], [`Admin`]).
#[derive(Debug, Clone)]
pub struct Staff(pub StaffSession);

/// Required moderation staff (ADMIN or MODERATOR): `401 UNAUTHENTICATED`, any
/// role without `can_moderate()` → `403 FORBIDDEN`. Content, moderation,
/// reports, the moderation log, compliance, users and the dashboard.
#[derive(Debug, Clone)]
pub struct Moderator(pub StaffSession);

/// Required counselor-console staff (ADMIN or MODERATOR): `401
/// UNAUTHENTICATED`, any role without `can_counsel()` → `403 FORBIDDEN`. The
/// counselor console (`/admin/counsel/*`).
#[derive(Debug, Clone)]
pub struct Counselor(pub StaffSession);

/// Required ADMIN: `401 UNAUTHENTICATED`, MODERATOR → `403 FORBIDDEN`.
#[derive(Debug, Clone)]
pub struct Admin(pub StaffSession);

/// Required representative (the one ADMIN account the server console marked,
/// `hz-server staff representative <loginId>`): `401 UNAUTHENTICATED`; a
/// MODERATOR and every other ADMIN → `403 FORBIDDEN`. The guard of everything
/// about requests from authorities.
#[derive(Debug, Clone)]
pub struct Representative(pub StaffSession);

impl<S> FromRequestParts<S> for MaybeStaff
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AnyStaff(staff) = AnyStaff::from_request_parts(parts, state).await?;
        Ok(Self(staff.filter(|staff| !staff.is_locked())))
    }
}

impl<S> FromRequestParts<S> for AnyStaff
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        Ok(Self(match resolve_staff(parts, &state).await {
            Ok(staff) => staff,
            Err(error) => {
                tracing::warn!(%error, "staff account check failed; treating the request as signed out");
                None
            }
        }))
    }
}

impl<S> FromRequestParts<S> for Staff
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        match resolve_staff(parts, &state).await? {
            Some(staff) if staff.is_locked() => Err(ErrorCode::StaffLocked.into()),
            Some(staff) => Ok(Self(staff)),
            None => Err(ApiError::unauthenticated()),
        }
    }
}

impl<S> FromRequestParts<S> for Moderator
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Staff(session) = Staff::from_request_parts(parts, state).await?;
        if session.role.can_moderate() {
            Ok(Self(session))
        } else {
            Err(ApiError::forbidden())
        }
    }
}

impl<S> FromRequestParts<S> for Counselor
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Staff(session) = Staff::from_request_parts(parts, state).await?;
        if session.role.can_counsel() {
            Ok(Self(session))
        } else {
            Err(ApiError::forbidden())
        }
    }
}

impl<S> FromRequestParts<S> for Admin
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Staff(session) = Staff::from_request_parts(parts, state).await?;
        if session.is_admin() {
            Ok(Self(session))
        } else {
            Err(ApiError::forbidden())
        }
    }
}

impl<S> FromRequestParts<S> for Representative
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Staff(session) = Staff::from_request_parts(parts, state).await?;
        if session.is_representative() {
            Ok(Self(session))
        } else {
            Err(ApiError::forbidden())
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn bearer_beats_cookie_and_dotted_bearers_are_staff_tokens() {
        let http = CookieNames::new(false, now(), 86_400);
        let https = CookieNames::new(true, now(), 86_400);
        let h = headers(&[
            ("authorization", "Bearer abc"),
            ("cookie", "__Host-46hz_session=xyz"),
        ]);
        assert_eq!(
            user_token(&h, https),
            Some(("abc".into(), TokenCarrier::Bearer, None))
        );
        let h = headers(&[("cookie", "46hz_session=xyz")]);
        assert_eq!(
            user_token(&h, http),
            Some(("xyz".into(), TokenCarrier::Cookie, Some(SESSION_COOKIE)))
        );
        let h = headers(&[("cookie", "46hz_session=old; __Host-46hz_session=xyz")]);
        assert_eq!(
            user_token(&h, https),
            Some((
                "xyz".into(),
                TokenCarrier::Cookie,
                Some(crate::cookies::HOST_SESSION_COOKIE)
            ))
        );
        let h = headers(&[
            ("authorization", "bearer a.b"),
            ("cookie", "46hz_session=xyz"),
        ]);
        assert_eq!(user_token(&h, http), None);
        assert_eq!(staff_token(&h, http), Some(("a.b".into(), None)));
        let h = headers(&[("authorization", "Basic abc")]);
        assert_eq!(user_token(&h, http), None);
        let h = headers(&[("x-hz-staff-token", "h.t"), ("cookie", "46hz_admin=c.t")]);
        assert_eq!(staff_token(&h, http), Some(("h.t".into(), None)));
        let h = headers(&[("cookie", "46hz_admin=c.t")]);
        assert_eq!(
            staff_token(&h, http),
            Some(("c.t".into(), Some(STAFF_COOKIE)))
        );
        let h = headers(&[("cookie", "__Host-46hz_admin=c.t")]);
        assert_eq!(
            staff_token(&h, https),
            Some(("c.t".into(), Some(crate::cookies::HOST_STAFF_COOKIE)))
        );
    }

    const SECRET: &[u8] = b"test-secret-test-secret-test-secret!";

    fn tokens() -> StaffTokens {
        StaffTokens::new(TokenSigner::new(SECRET))
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 3, 0, 0, 0).unwrap()
    }

    #[test]
    fn staff_tokens_carry_the_account_and_resist_forgery() {
        let staff = tokens();
        let now = now();
        let (token, expires) = staff.issue("acct-1", StaffRole::Moderator, 3, now);
        assert_eq!(expires, now + Duration::hours(12));
        assert_eq!(token.matches('.').count(), 1, "exactly one dot");
        let claims = staff.verify(&token, now).unwrap();
        assert_eq!(claims.account_id, "acct-1");
        assert_eq!(claims.role, StaffRole::Moderator);
        assert_eq!(claims.credential_version, 3);
        assert_eq!(claims.expires_at, expires);
        assert_eq!(claims.token_digest, token_digest(&token));
        assert!(staff.verify(&token, expires).is_none(), "expired");
        // A re-issue keeps the expiry of the token it replaces.
        let later = now + Duration::hours(5);
        let (reissued, kept) = staff.issue_until("acct-1", StaffRole::Moderator, 4, expires);
        assert_eq!(kept, expires);
        assert_ne!(reissued, token);
        let renewed = staff.verify(&reissued, later).unwrap();
        assert_eq!(renewed.expires_at, expires);
        assert_eq!(renewed.credential_version, 4);
        assert!(staff.verify(&reissued, expires).is_none(), "no extension");
        assert!(
            StaffTokens::new(TokenSigner::new(b"other"))
                .verify(&token, now)
                .is_none()
        );
        // The readable payload names the account id only (no login id, name).
        use base64::Engine as _;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(token.split('.').next().unwrap())
            .unwrap();
        let payload = String::from_utf8(payload).unwrap();
        assert!(payload.starts_with("v3|acct-1|MODERATOR|3|"), "{payload}");
        // Two logins in the same second get distinct tokens.
        let (again, _) = staff.issue("acct-1", StaffRole::Moderator, 3, now);
        assert_ne!(again, token);
        let printed = format!("{claims:?}");
        assert!(printed.contains("acct-1") && !printed.contains("digest"));
    }

    #[test]
    fn passcode_era_and_malformed_tokens_are_refused() {
        let staff = tokens();
        let now = now();
        let signer = TokenSigner::new(SECRET);
        let signed = |payload: &str| staff.verify(&signer.sign(payload), now);
        assert!(signed("v3|acct-1|ADMIN|1|9999999999|n").is_some());
        for refused in [
            // v1 (passcode-fingerprinted) and older shapes.
            "ADMIN|9999999999|0123456789abcdef|n",
            "ADMIN|9999999999",
            "MODERATOR|9999999999|fingerprint|nonce",
            // The three words alone, before authenticator apps.
            "v2|acct-1|ADMIN|1|9999999999|n",
            // Malformed v3.
            "v3|acct-1|ADMIN|1|9999999999",
            "v3|acct-1|ADMIN|1|9999999999|",
            "v3|acct-1|ADMIN|1|9999999999|n|extra",
            "v3||ADMIN|1|9999999999|n",
            "v3|acct-1|ROOT|1|9999999999|n",
            "v3|acct-1|ADMIN|one|9999999999|n",
            "v3|acct-1|ADMIN|1|soon|n",
            "v4|acct-1|ADMIN|1|9999999999|n",
        ] {
            assert!(signed(refused).is_none(), "{refused}");
        }
        assert!(staff.verify("1", now).is_none(), "legacy 46hz_admin=1");
        assert!(staff.verify("not-a-token", now).is_none());
    }

    #[test]
    fn revoked_staff_tokens_stay_dead_until_they_expire() {
        let staff = tokens();
        assert_eq!(staff.revoked_count(), 0);
        let debug_empty = format!("{staff:?}");
        assert!(
            debug_empty.contains("StaffTokens")
                && debug_empty.contains("revoked: 0")
                && !debug_empty.contains("test-secret"),
            "{debug_empty}"
        );
        let (first, _) = staff.issue("acct-1", StaffRole::Admin, 1, now());
        let later = now() + Duration::seconds(1);
        let (second, _) = staff.issue("acct-1", StaffRole::Admin, 1, later);
        assert_ne!(first, second);
        let claims = staff.verify(&first, now()).unwrap();
        staff.revoke(claims.token_digest, claims.expires_at, now());
        assert!(staff.verify(&first, now()).is_none(), "revoked");
        assert!(staff.verify(&second, later).is_some(), "other tokens live");
        assert_eq!(staff.revoked_count(), 1);
        // Revoking a second token while the first is still unexpired (`expires_at > now`)
        // keeps both entries.
        let second_claims = staff.verify(&second, later).unwrap();
        staff.revoke(second_claims.token_digest, second_claims.expires_at, later);
        assert_eq!(staff.revoked_count(), 2, "unexpired entry stays");
        // At the exact expiry of the first token (`expires_at == now`), it is pruned.
        let exact_first_expiry = claims.expires_at;
        let (boundary, _) = staff.issue("acct-1", StaffRole::Admin, 1, exact_first_expiry);
        let boundary_claims = staff.verify(&boundary, exact_first_expiry).unwrap();
        staff.revoke(
            boundary_claims.token_digest,
            boundary_claims.expires_at,
            exact_first_expiry,
        );
        assert_eq!(
            staff.revoked_count(),
            2,
            "entry expiring at `now` was dropped while the 1s-later one stayed"
        );
        // Once the earlier tokens have expired their entries are pruned.
        let after = now() + Duration::hours(25);
        let (third, _) = staff.issue("acct-1", StaffRole::Admin, 1, after);
        let third_claims = staff.verify(&third, after).unwrap();
        staff.revoke(third_claims.token_digest, third_claims.expires_at, after);
        assert_eq!(staff.revoked_count(), 1, "the expired entries were dropped");
    }

    #[test]
    fn restored_revocations_keep_logged_out_tokens_dead() {
        let (token, expires) = tokens().issue("acct-1", StaffRole::Moderator, 1, now());
        let digest = token_digest(&token);
        let hex = digest_hex(&digest);
        assert_eq!(hex.len(), 64);
        assert_eq!(parse_digest_hex(&hex), Some(digest));
        assert_eq!(parse_digest_hex(&hex[..63]), None);
        assert_eq!(parse_digest_hex(&"zz".repeat(32)), None);
        assert_eq!(parse_digest_hex(&"é".repeat(32)), None, "64 bytes, not hex");
        assert_eq!(parse_digest_hex(&"+1".repeat(32)), None, "no sign prefixes");
        assert_eq!(parse_digest_hex(&hex.to_uppercase()), Some(digest));

        // A restarted process (new instance, same secret).
        let restarted = tokens();
        assert!(restarted.verify(&token, now()).is_some(), "before the load");
        restarted.restore(
            [
                (digest, expires),
                ([6u8; 32], now()),
                ([7u8; 32], now() - Duration::hours(1)),
            ],
            now(),
        );
        assert!(restarted.verify(&token, now()).is_none(), "revoked again");
        assert_eq!(restarted.revoked_count(), 1, "expired entries are skipped");
    }

    #[test]
    fn staff_sessions_debug_never_prints_the_digest() {
        let at = now();
        let session = StaffSession {
            account_id: "acct-1".into(),
            login_id: "mira".into(),
            display_name: "Mira".into(),
            role: StaffRole::Admin,
            credential_version: 2,
            representative: false,
            expires_at: at,
            lock: StaffLock::Never,
            token_digest: [0xab; 32],
        };
        let printed = format!(
            "{session:?} {:?} {:?}",
            MaybeStaff(Some(session.clone())),
            Admin(session.clone())
        );
        assert!(
            !printed.contains("171") && !printed.contains("abab"),
            "{printed}"
        );
        assert!(printed.contains("acct-1") && printed.contains("Admin"));
        assert_eq!(session.actor(), StaffActor::new(StaffRole::Admin, "acct-1"));
        assert!(session.is_admin());
        assert!(
            !session.is_representative(),
            "an admin is not the representative"
        );
        let mut marked = session.clone();
        marked.representative = true;
        assert!(marked.is_representative());
        assert_eq!(
            marked.register_actor(),
            hz_storage::RegisterActor {
                account_id: "acct-1".into(),
                login_id: "mira".into(),
            }
        );
        let mut moderator = marked;
        moderator.role = StaffRole::Moderator;
        assert!(!moderator.is_admin());
        assert!(
            !moderator.is_representative(),
            "the mark alone is not enough: the account must be an ADMIN"
        );
    }
    #[test]
    fn tokens_go_into_bodies_for_non_web_clients_only() {
        let browser = "Mozilla/5.0 (Windows NT 10.0)";
        assert!(!tokens_in_body(&headers(&[("user-agent", browser)])));
        assert!(!tokens_in_body(&headers(&[("x-hz-client", "web")])));
        assert!(tokens_in_body(&headers(&[
            ("user-agent", browser),
            ("x-hz-client", "maui")
        ])));
        assert!(tokens_in_body(&headers(&[("x-hz-client", "other")])));
        assert!(tokens_in_body(&HeaderMap::new()), "CLI clients are `other`");
    }

    #[test]
    fn user_context_debug_redacts_secrets() {
        let at = now();
        let ctx = UserContext {
            user: User {
                id: "user-1".into(),
                anonymous_handle: "Letter ABCDE".into(),
                migration_code_hash: Some("feedc0de".repeat(8)),
                session_token_hash: Some("5e55".repeat(16)),
                language: "ko_KR".into(),
                theme_preference: "system".into(),
                age_range: hz_core::AgeRange::Adult,
                preferred_reply_type: hz_core::ReplyType::Comfort,
                trust_score: 50,
                suspended_at: None,
                created_at: at,
                sensitive_consent_at: Some(at),
                consent_version: Some(hz_core::SENSITIVE_CONSENT_VERSION.into()),
            },
            session: UserSession {
                token_hash: "abcdef0123".repeat(6),
                user_id: "user-1".into(),
                client: SessionClient::Maui,
                created_at: at,
                last_seen_at: at,
            },
            carrier: TokenCarrier::Bearer,
        };
        let printed = format!(
            "{ctx:?} {:?} {:?}",
            MaybeUser(Some(ctx.clone())),
            AuthUser(ctx.clone())
        );
        for secret in ["feedc0de", "5e555e55", "abcdef0123"] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("user-1") && printed.contains("Bearer"));
        assert!(!ctx.is_suspended());
        let mut suspended = ctx;
        suspended.user.suspended_at = Some(at);
        assert!(suspended.is_suspended());
    }

    #[test]
    fn session_client_hint() {
        assert_eq!(
            session_client(&headers(&[("x-hz-client", "MAUI")])),
            SessionClient::Maui
        );
        assert_eq!(
            session_client(&headers(&[("x-hz-client", "winui")])),
            SessionClient::Winui
        );
        assert!(tokens_in_body(&headers(&[("x-hz-client", "winui")])));
        assert_eq!(
            session_client(&headers(&[("user-agent", "Mozilla/5.0 (Windows NT 10.0)")])),
            SessionClient::Web
        );
        assert_eq!(session_client(&HeaderMap::new()), SessionClient::Other);
    }

    #[tokio::test]
    async fn resolve_user_clears_stale_session_cookies_only() {
        let app = crate::testing::TestApp::builder().build().await;
        // Unknown cookie over plain HTTP: cleared without `Secure`.
        let plain = app
            .get("/api/v1/session/me")
            .cookie("46hz_session=dead")
            .send()
            .await;
        plain.assert_status(200);
        let cleared = plain.set_cookie(SESSION_COOKIE).expect("clear cookie");
        assert!(cleared.starts_with("46hz_session=;"), "{cleared}");
        assert!(cleared.contains("Max-Age=0"), "{cleared}");
        assert!(!cleared.contains("; Secure"), "{cleared}");

        // Unknown cookie over HTTPS (`X-Forwarded-Proto: https`): cleared with `Secure`.
        let https = app
            .get("/api/v1/session/me")
            .cookie("46hz_session=dead")
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        https.assert_status(200);
        let https_cleared = https.set_cookie(SESSION_COOKIE).expect("clear cookie");
        assert!(https_cleared.contains("; Secure"), "{https_cleared}");

        // Unknown bearer token: never clears the cookie.
        let bearer = app
            .get("/api/v1/session/me")
            .bearer("dead-bearer-token")
            .send()
            .await;
        bearer.assert_status(200);
        assert_eq!(bearer.set_cookie(SESSION_COOKIE), None);
        app.close().await;

        // `cookie_secure = true` in config: cleared with `Secure` even over plain HTTP.
        let secure_app = crate::testing::TestApp::builder()
            .config(|c| c.cookie_secure = true)
            .build()
            .await;
        let forced = secure_app
            .get("/api/v1/session/me")
            .cookie("46hz_session=dead")
            .send()
            .await;
        forced.assert_status(200);
        let forced_cleared = forced.set_cookie(SESSION_COOKIE).expect("clear cookie");
        assert!(forced_cleared.contains("; Secure"), "{forced_cleared}");
        // An unknown `__Host-` cookie is cleared under its own name.
        let host = secure_app
            .get("/api/v1/session/me")
            .cookie("__Host-46hz_session=dead")
            .send()
            .await;
        let host_cleared = host
            .set_cookie(crate::cookies::HOST_SESSION_COOKIE)
            .expect("clear cookie");
        assert!(
            host_cleared.contains("Max-Age=0") && host_cleared.ends_with("; Secure"),
            "{host_cleared}"
        );
        assert_eq!(host.set_cookie(SESSION_COOKIE), None);
        secure_app.close().await;
    }

    /// The `__Host-` migration: a pre-upgrade plain cookie on an https request
    /// keeps its holder signed in, is re-issued under the `__Host-` name and
    /// cleared; over http the plain names stay the only ones; after the
    /// window the plain names are ignored over https.
    #[tokio::test]
    async fn https_moves_plain_credential_cookies_to_host_names() {
        use crate::cookies::{HOST_SESSION_COOKIE, HOST_STAFF_COOKIE};
        let app = crate::testing::TestApp::builder().build().await;
        let user = app.onboard().await;
        let max_age = format!("Max-Age={}", app.state.cookie_max_age_seconds());

        let moved = app
            .get("/api/v1/session/me")
            .cookie(&format!("{SESSION_COOKIE}={}", user.token))
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        moved.assert_status(200);
        assert_eq!(
            moved.json()["user"]["id"],
            user.id.as_str(),
            "still signed in"
        );
        let host = moved.set_cookie(HOST_SESSION_COOKIE).expect("re-issued");
        assert_eq!(
            host,
            format!(
                "{HOST_SESSION_COOKIE}={}; Path=/; {max_age}; SameSite=Lax; HttpOnly; Secure",
                user.token
            )
        );
        let old = moved.set_cookie(SESSION_COOKIE).expect("plain cleared");
        assert!(
            old.contains("Max-Age=0") && old.ends_with("; Secure"),
            "{old}"
        );
        assert_eq!(moved.set_cookies().len(), 2, "{:?}", moved.set_cookies());

        // Both names (the browser kept the old one): the `__Host-` one wins
        // (and is renewed, as at every page load) and the plain one is cleared.
        let both = app
            .get("/api/v1/session/me")
            .cookie(&format!("{SESSION_COOKIE}=stale-or-tossed"))
            .cookie(&format!("{HOST_SESSION_COOKIE}={}", user.token))
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        assert_eq!(both.json()["user"]["id"], user.id.as_str());
        assert_eq!(both.set_cookie(HOST_SESSION_COOKIE), Some(host.clone()));
        assert_eq!(both.cookie_value(SESSION_COOKIE).as_deref(), Some(""));

        // Moved already: only the renewal.
        let settled = app
            .get("/api/v1/session/me")
            .cookie(&format!("{HOST_SESSION_COOKIE}={}", user.token))
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        assert_eq!(settled.json()["user"]["id"], user.id.as_str());
        assert_eq!(settled.set_cookies(), [host]);

        // Plain http (development): the plain name is the only one.
        let http = app
            .get("/api/v1/session/me")
            .cookie(&format!("{SESSION_COOKIE}={}", user.token))
            .send()
            .await;
        assert_eq!(http.json()["user"]["id"], user.id.as_str());
        assert_eq!(
            http.set_cookies(),
            [format!(
                "{SESSION_COOKIE}={}; Path=/; {max_age}; SameSite=Lax; HttpOnly",
                user.token
            )]
        );

        // The staff cookie moves the same way, for the token's remaining lifetime.
        let token = app.admin_token();
        let staff = app
            .get("/api/v1/admin/session")
            .cookie(&format!("{STAFF_COOKIE}={token}"))
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        assert_eq!(staff.json()["role"], "ADMIN");
        let moved_staff = staff.set_cookie(HOST_STAFF_COOKIE).expect("re-issued");
        assert!(
            moved_staff.starts_with(&format!("{HOST_STAFF_COOKIE}={token}; Path=/; Max-Age="))
                && moved_staff.ends_with("; SameSite=Strict; HttpOnly; Secure"),
            "{moved_staff}"
        );
        assert_eq!(staff.cookie_value(STAFF_COOKIE).as_deref(), Some(""));

        // After the window the plain names are ignored over https: neither
        // read (signed out) nor cleared.
        let (y, m, d) = crate::cookies::HOST_PREFIX_UPGRADE_BY;
        let upgrade_by = Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap();
        app.advance(upgrade_by - app.now() + Duration::days(400));
        let late = app
            .get("/api/v1/session/me")
            .cookie(&format!("{SESSION_COOKIE}={}", user.token))
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        assert!(late.json()["user"].is_null());
        assert!(late.set_cookies().is_empty(), "{:?}", late.set_cookies());
        app.close().await;
    }
}
