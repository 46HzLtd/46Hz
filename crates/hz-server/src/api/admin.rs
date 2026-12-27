//! Staff console DTOs (spec-api §7.20–§7.30).
//!
//! Staff views are never masked, but they still carry no credential digests,
//! session data or network origins: an origin is sealed to the
//! representative's key, and staff see only its summary ([`OriginSummary`]:
//! when, which client, seal state).

use std::collections::BTreeMap;

use hz_core::settings::Bounds;
use hz_core::{
    AccessLogOutcome, ActorRole, LetterPool, LetterStatus, ModerationEvent, ModerationTargetType,
    OriginTargetType, OriginTier, OsFamily, Redacted, ReplyStatus, ReplyType, RiskLevel,
    StaffAccountStatus, StaffEventAction, StaffRole, SupportResource, redacted_presence,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::api::translations::ContentTranslationView;
use crate::api::{rfc3339, rfc3339_opt};

// ───────────────────────────── staff session ─────────────────────────────

/// What the current staff role may do (spec-domain §7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffCapabilities {
    /// Letters, replies, reports, moderation log, dashboard (ADMIN | MODERATOR).
    pub can_moderate_content: bool,
    /// User list, suspension (ADMIN).
    pub can_manage_users: bool,
    /// Crisis support directory (ADMIN).
    pub can_manage_resources: bool,
    /// System settings, AI connection test (ADMIN).
    pub can_manage_settings: bool,
    /// Requests from authorities (`/admin/requests`: preservation requests,
    /// provisions as sealed bundles, the disclosure register): true only for
    /// the representative's account, the one ADMIN the server console marked.
    /// The name is the one older clients know; the old incident packet
    /// (`/admin/compliance-packet`) stays refused for every caller.
    pub can_export_compliance_packet: bool,
    /// The counselor console (`/admin/counsel`: the letters of people aged
    /// 14 to 17 and staff replies; ADMIN | MODERATOR). Absent from older
    /// servers, which have no counselor pool.
    #[serde(default)]
    pub can_counsel: bool,
}

impl StaffCapabilities {
    /// What `role` may do, when the account is not the representative's.
    pub fn for_role(role: Option<StaffRole>) -> Self {
        Self::for_staff(role, false)
    }

    /// What an account of `role` may do; `representative` is whether it is
    /// the representative's account (which counts for an ADMIN only).
    pub fn for_staff(role: Option<StaffRole>, representative: bool) -> Self {
        let admin = role.is_some_and(StaffRole::is_admin);
        Self {
            can_moderate_content: role.is_some_and(StaffRole::can_moderate),
            can_manage_users: admin,
            can_manage_resources: admin,
            can_manage_settings: admin,
            can_export_compliance_packet: admin && representative,
            can_counsel: role.is_some_and(StaffRole::can_counsel),
        }
    }
}

/// `POST /admin/login`: the account's three-word passphrase (no login id),
/// the first of two steps.
/// A body of the retired passkey sign-in (`credential`) is answered
/// `422 CLIENT_UPDATE_REQUIRED`, one of the older passcode sign-in
/// (`passcode` alone) `401 INVALID_PASSCODE`, so outdated apps and pages can
/// say they are out of date.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminLoginRequest {
    /// Three words separated by spaces.
    pub passphrase: String,
}

impl std::fmt::Debug for AdminLoginRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminLoginRequest")
            .field("passphrase", &Redacted)
            .finish()
    }
}

/// `POST /admin/login` (202) and `POST /admin/account/authenticator` (both
/// `Cache-Control: no-store`): the first step was right, and this is what the
/// second one needs. Nobody is signed in yet.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffCodeStepResponse {
    /// Opaque: send it back with the six digits.
    pub ticket: String,
    /// When the ticket stops working and the first step is due again.
    #[schema(format = DateTime)]
    pub expires_at: String,
    /// The app to register before typing its code. Absent when the account
    /// has one: its code is asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrollment: Option<AuthenticatorEnrollment>,
}

// `Debug` hides the ticket (and the enrollment hides its secret).
impl std::fmt::Debug for StaffCodeStepResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffCodeStepResponse")
            .field("ticket", &Redacted)
            .field("expires_at", &self.expires_at)
            .field("enrollment", &self.enrollment)
            .finish()
    }
}

/// What an authenticator app (Google Authenticator and every other one) needs
/// to be registered: the QR code to scan, or the key to type. Shown this once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticatorEnrollment {
    /// The key in base32, for an app that cannot scan (time-based).
    pub secret: String,
    /// The `otpauth://` address in the QR code; opening it on a phone hands
    /// the key to the app there.
    pub otpauth_uri: String,
    /// The QR code: one string of `0` (light) and `1` (dark) per row, without
    /// the quiet zone. Empty when it could not be drawn.
    pub qr_rows: Vec<String>,
    /// The entry's names in the app: the service and the account's handle.
    pub issuer: String,
    pub account_name: String,
}

// `Debug` hides the secret in each of its three forms.
impl std::fmt::Debug for AuthenticatorEnrollment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthenticatorEnrollment")
            .field("secret", &Redacted)
            .field("issuer", &self.issuer)
            .field("account_name", &self.account_name)
            .finish_non_exhaustive()
    }
}

/// `POST /admin/login/code`: the six digits, after the three words
/// (`ticket`) or alone.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminLoginCodeRequest {
    /// The `ticket` of the first step. Without it the code signs in alone:
    /// the account is the one whose app shows it now (`staffCodeAlone`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    /// The six digits the app shows now; spaces are ignored.
    pub code: String,
}

impl std::fmt::Debug for AdminLoginCodeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminLoginCodeRequest")
            .field("ticket", &redacted_presence(&self.ticket))
            .field("code", &Redacted)
            .finish()
    }
}

/// What the sign-in page asks this connection for first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StaffCodeAlone {
    /// The six digits of an authenticator app sign in alone.
    Open,
    /// They would, but this connection has to give the three words first: too
    /// many wrong codes came from it, or from everywhere.
    WordsFirst,
    /// The operator asks everybody for both, or nobody has an app yet.
    Off,
}

/// `POST /admin/account/authenticator/confirm`: the second step.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffTicketCodeRequest {
    /// The `ticket` of the first step.
    pub ticket: String,
    /// The six digits the app shows now; spaces are ignored.
    pub code: String,
}

impl std::fmt::Debug for StaffTicketCodeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffTicketCodeRequest")
            .field("ticket", &Redacted)
            .field("code", &Redacted)
            .finish()
    }
}

/// `POST /admin/session/unlock` and `POST /admin/account/authenticator`: a
/// code of the app the signed-in account has.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffCodeRequest {
    /// The six digits the app shows now; spaces are ignored.
    pub code: String,
}

impl std::fmt::Debug for StaffCodeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffCodeRequest")
            .field("code", &Redacted)
            .finish()
    }
}

/// `POST /admin/session/{activity,lock,unlock}`: the idle lock of the
/// caller's console as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffLockState {
    pub locked: bool,
    /// In how many seconds it locks unless its holder does something before
    /// (a span, not a time of day: the clocks of the page and the server may
    /// differ); `null` while locked, and for a development account, which
    /// never locks.
    #[schema(required = true)]
    pub lock_in_seconds: Option<i64>,
}

impl StaffLockState {
    pub fn new(lock: crate::auth::StaffLock, now: chrono::DateTime<chrono::Utc>) -> Self {
        use crate::auth::StaffLock;
        Self {
            locked: lock == StaffLock::Locked,
            lock_in_seconds: match lock {
                StaffLock::OpenUntil(at) => Some((at - now).num_seconds().max(0)),
                StaffLock::Never | StaffLock::Locked => None,
            },
        }
    }
}

/// The signed-in staff account (no secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffSessionAccount {
    pub id: String,
    /// The account's handle (server console, staff list, records). It is
    /// never typed at sign-in.
    pub login_id: String,
    pub display_name: String,
    pub role: StaffRole,
}

impl StaffSessionAccount {
    pub fn from_session(session: &crate::auth::StaffSession) -> Self {
        Self {
            id: session.account_id.clone(),
            login_id: session.login_id.clone(),
            display_name: session.display_name.clone(),
            role: session.role,
        }
    }

    pub fn from_account(account: &hz_storage::StaffAccount) -> Self {
        Self {
            id: account.id.clone(),
            login_id: account.login_id.clone(),
            display_name: account.display_name.clone(),
            role: account.role,
        }
    }
}

/// `POST /admin/login/code` (`POST /admin/login` for a development account)
/// and calls that re-issue the caller's token (rotating their own three-word
/// passphrase, registering another authenticator app): also sets the
/// `46hz_admin` cookie (HttpOnly, SameSite=Strict).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminLoginResponse {
    pub role: StaffRole,
    #[schema(format = DateTime)]
    pub expires_at: String,
    /// For non-web clients (`X-Hz-Client: maui|winui|other`) only: send as
    /// `X-Hz-Staff-Token` (or `Authorization: Bearer`). Browsers get the
    /// HttpOnly `46hz_admin` cookie only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_token: Option<String>,
    pub capabilities: StaffCapabilities,
    /// The signed-in account (always sent by this server; absent from
    /// servers before personal accounts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<StaffSessionAccount>,
}

// `Debug` hides the staff token.
impl std::fmt::Debug for AdminLoginResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminLoginResponse")
            .field("role", &self.role)
            .field("expires_at", &self.expires_at)
            .field("staff_token", &redacted_presence(&self.staff_token))
            .field("capabilities", &self.capabilities)
            .field("account", &self.account)
            .finish()
    }
}

/// `GET /admin/session` (never 401).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminSessionResponse {
    #[schema(required = true)]
    pub role: Option<StaffRole>,
    #[schema(required = true, format = DateTime)]
    pub expires_at: Option<String>,
    pub capabilities: StaffCapabilities,
    /// The signed-in account; `null` when signed out (absent from servers
    /// before personal accounts).
    #[serde(default)]
    pub account: Option<StaffSessionAccount>,
    /// The console was left alone too long, or its holder locked it: every
    /// other staff call answers `423 STAFF_LOCKED` until
    /// `POST /admin/session/unlock`.
    #[serde(default)]
    pub locked: bool,
    /// In how many seconds it locks unless its holder does something before;
    /// `null` when signed out, while locked, and for a development account.
    #[serde(default)]
    pub lock_in_seconds: Option<i64>,
    /// What this connection signs in with; `null` when signed in.
    #[serde(default)]
    pub code_alone: Option<StaffCodeAlone>,
}

/// `GET /admin/account`: the caller's own account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffOwnAccountResponse {
    pub account: StaffSessionAccount,
    pub status: StaffAccountStatus,
    #[schema(required = true, format = DateTime)]
    pub last_login_at: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// When the authenticator app was registered; `null` for a development
    /// account, which has none.
    #[schema(required = true, format = DateTime)]
    pub authenticator_since: Option<String>,
    /// When the caller's current staff session ends.
    #[schema(format = DateTime)]
    pub session_expires_at: String,
}

/// `GET /admin/account/push`: alerts outside the console.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPushResponse {
    /// `applicationServerKey` of `PushManager.subscribe` (base64url). A
    /// subscription made with another key gets nothing: subscribe again.
    pub public_key: String,
    /// How many browsers take alerts for the caller's account.
    pub browsers: i64,
}

/// `POST /admin/account/push`: what the browser's `PushSubscription` says.
/// `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPushRequest {
    /// The secret address at the browser's push service. Only the services
    /// browsers use are taken.
    pub endpoint: String,
    /// The browser's public key (base64url).
    pub p256dh: String,
    /// The secret it shares with this server (base64url).
    pub auth: String,
    /// The language of the alerts.
    pub locale: String,
}

impl std::fmt::Debug for StaffPushRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffPushRequest").finish_non_exhaustive()
    }
}

/// `POST /admin/account/push/remove`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPushRemoveRequest {
    /// The address of the browser that takes no more alerts; absent: every
    /// browser of the caller.
    #[serde(default)]
    pub endpoint: Option<String>,
}

impl std::fmt::Debug for StaffPushRemoveRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffPushRemoveRequest")
            .finish_non_exhaustive()
    }
}

/// `POST /admin/account/push/test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPushTestResponse {
    /// Push services that took the message.
    pub sent: i64,
    /// Why the others did not: `HTTP_<status>`, `NETWORK`, `TIMEOUT` or
    /// `GONE` (the browser no longer takes messages and was forgotten).
    pub failures: Vec<String>,
}

/// What a ban is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StaffCodeBanTarget {
    /// A network address.
    Address,
    /// A browser.
    Device,
    /// The browsers of one staff member, who mistyped too often: they are
    /// treated like unknown ones.
    Account,
}

impl StaffCodeBanTarget {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ADDRESS" => Some(Self::Address),
            "DEVICE" => Some(Self::Device),
            "ACCOUNT" => Some(Self::Account),
            _ => None,
        }
    }
}

/// A connection that has to give the three words first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffCodeBanItem {
    pub kind: StaffCodeBanTarget,
    /// What to lift it by. Says nothing about the address or browser.
    pub id: String,
    /// Wrong codes counted now.
    pub wrong: i64,
    #[schema(format = DateTime)]
    pub last_at: String,
    /// When it has ended by itself at the latest, if no other wrong code
    /// comes.
    #[schema(format = DateTime)]
    pub until: String,
    /// The caller's own address or browser.
    pub mine: bool,
    /// Whose browsers (`ACCOUNT`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<StaffSessionAccount>,
}

/// `GET /admin/code-bans`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffCodeBansResponse {
    /// Staff sign in with the code alone (`staffCodeAlone`).
    pub enabled: bool,
    /// Wrong codes nobody is known to be behind, from everywhere, in the last
    /// `days`.
    pub wrong: i64,
    /// So many of them close it for everybody unknown (`staffCodeBanTotal`).
    pub limit: u32,
    /// They have: only browsers staff signed in on lately get on with the code
    /// alone.
    pub closed: bool,
    pub days: u32,
    /// Staff accounts with an authenticator app: the more, the likelier a
    /// guess hits.
    pub accounts: i64,
    /// How likely a stranger who guesses all year long hits a code, with
    /// these limits (0 to 1).
    pub yearly_chance: f64,
    pub items: Vec<StaffCodeBanItem>,
}

/// `POST /admin/code-bans/lift`: one ban, or all of them (`{}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiftStaffCodeBanRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<StaffCodeBanTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// `POST /admin/account/passphrase`: confirms the caller's current three words
/// before issuing three new ones.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RotateStaffPassphraseRequest {
    /// The caller's current three-word passphrase.
    pub current_passphrase: String,
}

impl std::fmt::Debug for RotateStaffPassphraseRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RotateStaffPassphraseRequest")
            .field("current_passphrase", &Redacted)
            .finish()
    }
}

/// `POST /admin/account/passphrase` (`Cache-Control: no-store`): the caller's
/// new three-word passphrase, shown this once, and their fresh session (other
/// sessions of the account ended; this one keeps the expiry of the token it
/// replaces).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RotateStaffPassphraseResponse {
    /// Three lowercase words joined by single spaces. The server keeps only a
    /// digest: they cannot be shown again.
    pub passphrase: String,
    pub session: AdminLoginResponse,
}

impl std::fmt::Debug for RotateStaffPassphraseResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RotateStaffPassphraseResponse")
            .field("passphrase", &Redacted)
            .field("session", &self.session)
            .finish()
    }
}

/// One staff account as an admin sees it (no secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccountSummary {
    pub id: String,
    /// The account's handle (server console, staff list, records). It is
    /// never typed at sign-in.
    pub login_id: String,
    pub display_name: String,
    pub role: StaffRole,
    pub status: StaffAccountStatus,
    /// Newly issued or reset words have not signed in yet
    /// (`enrollmentExpiresAt` says until when they work if unused).
    pub enrollment_pending: bool,
    /// When unused initial or reset words stop working; `null` once used to
    /// sign in, rotated by the holder, for a development account, or when no
    /// words are stored.
    #[schema(required = true, format = DateTime)]
    pub enrollment_expires_at: Option<String>,
    /// The account has no working three-word passphrase (expired without first
    /// sign-in, emptied by a production start, or awaiting a reset). It cannot
    /// be enabled until a reset issues new words.
    pub needs_reset: bool,
    /// When the holder registered their authenticator app; `null` until their
    /// first sign-in, after a reset, and for a development account.
    #[schema(required = true, format = DateTime)]
    pub authenticator_since: Option<String>,
    #[schema(required = true, format = DateTime)]
    pub last_login_at: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
}

impl StaffAccountSummary {
    pub fn from_account(
        account: &hz_storage::StaffAccount,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Self {
        Self {
            id: account.id.clone(),
            login_id: account.login_id.clone(),
            display_name: account.display_name.clone(),
            role: account.role,
            status: account.status,
            enrollment_pending: account.enrollment_pending(),
            enrollment_expires_at: account
                .has_passphrase()
                .then_some(account.enrollment_expires_at)
                .flatten()
                .map(rfc3339),
            needs_reset: !account.has_credential(now),
            authenticator_since: rfc3339_opt(account.authenticator.as_ref().map(|a| a.enabled_at)),
            last_login_at: rfc3339_opt(account.last_login_at),
            created_at: rfc3339(account.created_at),
        }
    }
}

/// Input rules of the staff account forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccountLimits {
    /// Characters; lowercase `[a-z0-9._-]` starting with a letter or digit.
    pub login_id: Bounds,
    /// Characters after trimming; no control characters.
    pub display_name: Bounds,
}

impl Default for StaffAccountLimits {
    fn default() -> Self {
        use hz_core::staff::*;
        Self {
            login_id: Bounds::lengths(LOGIN_ID_MIN, LOGIN_ID_MAX),
            display_name: Bounds::lengths(DISPLAY_NAME_MIN, DISPLAY_NAME_MAX),
        }
    }
}

/// `GET /admin/staff`: every account, by login id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffListResponse {
    pub items: Vec<StaffAccountSummary>,
    pub limits: StaffAccountLimits,
}

/// `POST /admin/staff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateStaffRequest {
    /// The account's handle. Trimmed and lowercased by the server.
    pub login_id: String,
    pub display_name: String,
    pub role: StaffRole,
}

/// `PATCH /admin/staff/{id}`: absent fields are kept. A role or status
/// change ends the account's sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStaffRequest {
    pub display_name: Option<String>,
    pub role: Option<StaffRole>,
    /// `ACTIVE` or `DISABLED`. Enabling an account that has no working
    /// three-word passphrase (`needsReset`) is refused: reset it first.
    pub status: Option<StaffAccountStatus>,
}

/// `POST /admin/staff` (201) and `POST /admin/staff/{id}/reset`
/// (`Cache-Control: no-store`): the account and its three-word passphrase,
/// shown this once. The holder signs in with them before
/// `account.enrollmentExpiresAt`; once used to sign in, they stay valid
/// until rotated or reset.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPassphraseResponse {
    pub account: StaffAccountSummary,
    /// Three lowercase words joined by single spaces. The server keeps only
    /// a digest: they cannot be shown again.
    pub passphrase: String,
}

// `Debug` hides the words.
impl std::fmt::Debug for StaffPassphraseResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffPassphraseResponse")
            .field("account", &self.account)
            .field("passphrase", &Redacted)
            .finish()
    }
}

/// One staff account event (no secret, no client address).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccountEventDto {
    pub id: String,
    pub account_id: String,
    pub action: StaffEventAction,
    /// The account that acted; `null` for the server console or the system.
    #[schema(required = true)]
    pub actor_id: Option<String>,
    /// That account's current display name.
    #[schema(required = true)]
    pub actor_name: Option<String>,
    /// `MODERATOR->ADMIN` for a role change, `<old name>-><new name>` for
    /// `RENAMED` (split at the first `->`), the new role for `CREATED`.
    #[schema(required = true)]
    pub detail: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
}

/// `GET /admin/staff/{id}/events`: newest first, at most 100.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffEventListResponse {
    pub items: Vec<StaffAccountEventDto>,
}
// ───────────────────────────── calendar ─────────────────────────────

/// Per-day moderation counts (`routed` only for letters).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DayStats {
    /// Every status (letters: including DRAFT).
    pub total: i64,
    pub pending: i64,
    pub approved: i64,
    pub rejected: i64,
    /// `ROUTED_TO_SUPPORT` letters (absent for replies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed: Option<i64>,
}

/// A month of local days in `timeZone` (`statsByDate` keys are `YYYY-MM-DD`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CalendarMonth {
    pub year: i32,
    /// 1..12.
    pub month: u32,
    /// `YYYY-MM`.
    pub key: String,
    /// IANA zone the days are bucketed in.
    pub time_zone: String,
    pub days_in_month: u32,
    /// Weekday of the 1st, `0` = Sunday … `6` = Saturday.
    pub first_weekday: u32,
    /// `YYYY-MM`.
    pub previous_month: String,
    /// `YYYY-MM`.
    pub next_month: String,
    pub stats_by_date: BTreeMap<String, DayStats>,
    /// More rows than the calendar reads in one request (counts are partial).
    pub truncated: bool,
}

// ───────────────────────────── dashboard ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardLetters {
    /// Created since local midnight (every status, DRAFT included).
    pub letters_today: i64,
    pub pending_letters: i64,
    /// `riskLevel = HIGH` (BLOCKED is not counted, v0.2.2 parity).
    pub high_risk: i64,
    /// Peer-pool letters the screen found HIGH or BLOCKED that no staff member
    /// has decided on yet (`GET /admin/letters?filter=unreviewed`). Absent
    /// from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreviewed: Option<i64>,
    /// APPROVED peer-pool letters at a risk peers never see
    /// (`GET /admin/letters?filter=withheld`): their writers wait for replies
    /// that cannot come. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardReplies {
    pub reply_count: i64,
    pub replies_today: i64,
    pub pending_replies: i64,
    pub rejected_reply_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardFeedback {
    pub feedback_count: i64,
    /// Feedback rows with a report reason.
    pub reports: i64,
    pub understood_count: i64,
}

/// Whole percentages; `null` when the denominator is zero (clients show N/A).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardRates {
    #[schema(required = true)]
    pub understood_percent: Option<i64>,
    #[schema(required = true)]
    pub rejected_percent: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmotionRadarItem {
    /// `lonely` | `anxious` | `overwhelmed` | `sad`.
    pub key: String,
    pub count: i64,
    /// `round(count / max(sampleSize, 1) * 100)`.
    pub percent: i64,
}

/// Retired Emotion Climate Radar compatibility placeholder (always empty: `sampleSize = 0`, `items = []`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmotionRadar {
    pub sample_size: i64,
    /// Always empty; retained for wire compatibility with earlier clients.
    pub items: Vec<EmotionRadarItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardResponse {
    pub role: StaffRole,
    pub time_zone: String,
    /// Local midnight of today in `timeZone`, as UTC.
    #[schema(format = DateTime)]
    pub today_start: String,
    pub letters: DashboardLetters,
    pub replies: DashboardReplies,
    pub feedback: DashboardFeedback,
    pub rates: DashboardRates,
    /// `pendingLetters + pendingReplies`.
    pub pending_moderation: i64,
    /// People (a counselor's reply row is not one).
    pub total_users: i64,
    /// Letters of people aged 14 to 17 in the counselor queue that no
    /// counselor answered yet (they are not in `letters.pending`). Absent
    /// from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counselor_queue: Option<i64>,
    /// ACTIVE staff accounts able to answer the counselor queue (ADMIN and
    /// MODERATOR): 0 means nobody answers the counselor queue. Absent from
    /// older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_counselors: Option<i64>,
    /// Letters, replies and passage comments temporarily waiting for Stage 1
    /// local PII masking (`mask_state = 'PENDING'`). Zero when healthy. Absent
    /// from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_masking_count: Option<i64>,
    /// Those of `pendingMaskingCount` that are sent letters and replies read as
    /// a crisis: nobody can open one before it is masked. Absent from older
    /// servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_masking_crisis: Option<i64>,
    /// The month's AI budget is used up: the AI is off until this moment, and
    /// staff read and judge everything themselves. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub ai_paused_until: Option<String>,
    pub emotion_radar: EmotionRadar,
    /// Letters per local day of `month` (default: the current month).
    pub calendar: CalendarMonth,
    #[schema(format = DateTime)]
    pub generated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct DashboardQuery {
    /// IANA time zone for "today" and the calendar (default `HZ_TIMEZONE`, else `Asia/Seoul`).
    pub tz: Option<String>,
    /// Calendar month `YYYY-MM` (malformed values are ignored).
    pub month: Option<String>,
}

/// Query parameters for `GET /api/v1/admin/operations-report`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct OperationsReportQuery {
    /// Inclusive start local date `YYYY-MM-DD` (defaults to the first day of the end date's month).
    pub from: Option<String>,
    /// Inclusive end local date `YYYY-MM-DD` (defaults to today in `tz`; at most 366 days inclusive).
    pub to: Option<String>,
    /// IANA time zone for local date boundaries (default `HZ_TIMEZONE`, else `Asia/Seoul`).
    pub tz: Option<String>,
}

/// Anonymous 1..=5 reply satisfaction KPI summary over `[fromDate, toDate]` (UTC day buckets).
/// Suppressed (`responseCount = null`, `averageScore = null`, `scoreCounts = null`) when `1..suppressionFloor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OperationsSatisfactionSummary {
    /// Total anonymous ratings in the window; `0` when none, `null` when suppressed (`1..suppressionFloor`).
    #[schema(required = true)]
    pub response_count: Option<i64>,
    /// Mean rating (`1.00..=5.00`, rounded to 2 decimal places), or `null` when `0` or suppressed.
    #[schema(required = true)]
    pub average_score: Option<f64>,
    /// Counts for scores `[1, 2, 3, 4, 5]`; `[0, 0, 0, 0, 0]` when `0`, `null` when suppressed.
    #[schema(required = true)]
    pub score_counts: Option<Vec<i64>>,
    pub suppressed: bool,
    pub suppression_floor: i64,
}

/// Elapsed time from confirmed letter creation to earliest delivered approved reply.
/// Suppressed (`sampleCount = null`, `averageMinutes = null`, `medianMinutes = null`) when `1..suppressionFloor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OperationsLatencySummary {
    /// Confirmed letters in the window with at least one delivered reply; `0` when none, `null` when suppressed.
    #[schema(required = true)]
    pub sample_count: Option<i64>,
    /// Mean time to first delivered reply in rounded minutes; `null` when `0` or suppressed.
    #[schema(required = true)]
    pub average_minutes: Option<i64>,
    /// Median time to first delivered reply in rounded minutes; `null` when `0` or suppressed.
    #[schema(required = true)]
    pub median_minutes: Option<i64>,
    pub suppressed: bool,
    pub suppression_floor: i64,
}

/// Content-free summary of moderation actions and staff access audit logs in `[fromDate, toDate]`.
/// Never exposes letter text, target IDs, staff IDs, or network addresses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OperationsAuditSummary {
    pub moderation_total: i64,
    pub moderation_staff_actions: i64,
    pub moderation_system_actions: i64,
    pub moderation_letter_actions: i64,
    pub moderation_reply_actions: i64,
    pub access_log_total: i64,
    pub access_log_allowed: i64,
    pub access_log_denied: i64,
    pub access_log_reviews: i64,
}

/// Content-free operational summary over `[fromDate, toDate]` (inclusive local dates in `timeZone`).
/// Never carries letter text, emotion/topic tags, handles, or per-user records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OperationsReportResponse {
    pub brand_name: String,
    pub time_zone: String,
    pub from_date: String,
    pub to_date: String,
    #[schema(format = DateTime)]
    pub generated_at: String,
    /// Confirmed letters created in the window (`status != DRAFT`).
    pub submitted_letters: i64,
    pub peer_pool_letters: i64,
    pub counselor_pool_letters: i64,
    pub approved_letters: i64,
    pub routed_to_support_letters: i64,
    pub rejected_letters: i64,
    pub pending_letters: i64,
    /// Confirmed letters created in the window with at least one delivered approved reply.
    pub answered_letters: i64,
    pub submitted_replies: i64,
    pub approved_peer_replies: i64,
    pub counselor_replies: i64,
    pub delivered_replies: i64,
    pub rejected_replies: i64,
    pub moderation_actions: i64,
    pub created_mailboxes: i64,
    /// Distinct active person mailboxes in the window; `null` when suppressed (`1..participantSuppressionFloor`).
    #[schema(required = true)]
    pub active_participants: Option<i64>,
    pub participants_suppressed: bool,
    pub participant_suppression_floor: i64,
    /// Decoupled anonymous reply satisfaction KPI summary (absent from servers prior to schema 22).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub satisfaction: Option<OperationsSatisfactionSummary>,
    /// Elapsed time to earliest delivered reply (absent from older servers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_reply_latency: Option<OperationsLatencySummary>,
    /// Content-free moderation and staff access audit summary (absent from older servers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_summary: Option<OperationsAuditSummary>,
}

// ───────────────────────────── letters & replies ─────────────────────────────

/// Letter counts per status over every sent letter of the listed pool (no other
/// filter). `DRAFT` is always 0: a letter its writer never sent is not for staff.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LetterStatusCounts {
    #[serde(rename = "ALL")]
    pub all: i64,
    #[serde(rename = "DRAFT")]
    pub draft: i64,
    #[serde(rename = "PENDING")]
    pub pending: i64,
    #[serde(rename = "APPROVED")]
    pub approved: i64,
    #[serde(rename = "REJECTED")]
    pub rejected: i64,
    #[serde(rename = "ROUTED_TO_SUPPORT")]
    pub routed_to_support: i64,
}

impl LetterStatusCounts {
    pub fn from_map(map: &BTreeMap<String, i64>) -> Self {
        let get = |k: &str| map.get(k).copied().unwrap_or(0);
        Self {
            all: get("ALL"),
            draft: get(LetterStatus::Draft.as_str()),
            pending: get(LetterStatus::Pending.as_str()),
            approved: get(LetterStatus::Approved.as_str()),
            rejected: get(LetterStatus::Rejected.as_str()),
            routed_to_support: get(LetterStatus::RoutedToSupport.as_str()),
        }
    }
}

/// Reply counts per status over ALL replies (unfiltered).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReplyStatusCounts {
    #[serde(rename = "ALL")]
    pub all: i64,
    #[serde(rename = "PENDING")]
    pub pending: i64,
    #[serde(rename = "APPROVED")]
    pub approved: i64,
    #[serde(rename = "REJECTED")]
    pub rejected: i64,
}

impl ReplyStatusCounts {
    pub fn from_map(map: &BTreeMap<String, i64>) -> Self {
        let get = |k: &str| map.get(k).copied().unwrap_or(0);
        Self {
            all: get("ALL"),
            pending: get(ReplyStatus::Pending.as_str()),
            approved: get(ReplyStatus::Approved.as_str()),
            rejected: get(ReplyStatus::Rejected.as_str()),
        }
    }
}

/// The effective filters (malformed `date` / `month` / `page` are ignored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppliedLetterFilters {
    #[schema(required = true)]
    pub status: Option<LetterStatus>,
    #[schema(required = true)]
    pub risk: Option<RiskLevel>,
    pub today: bool,
    #[schema(required = true)]
    pub tag: Option<String>,
    /// `YYYY-MM-DD` (local day in `timeZone`).
    #[schema(required = true)]
    pub date: Option<String>,
    /// `unreviewed` | `withheld`; absent without that filter and from older
    /// servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<String>,
    /// `attention` | `asc` | `desc`.
    pub sort: String,
    /// Calendar month `YYYY-MM`.
    pub month: String,
    pub time_zone: String,
    /// The pool listed (`PEER` unless `pool=COUNSELOR` was asked for).
    /// Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<LetterPool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppliedReplyFilters {
    #[schema(required = true)]
    pub status: Option<ReplyStatus>,
    /// The `risk` filter (replies screened at this risk). Absent from older
    /// servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<RiskLevel>,
    pub today: bool,
    #[schema(required = true)]
    pub date: Option<String>,
    /// `attention` | `asc` | `desc`.
    pub sort: String,
    pub month: String,
    pub time_zone: String,
}

/// One row of `GET /admin/letters` (never masked).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminLetterItem {
    pub id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    pub language: String,
    pub max_replies: i32,
    /// Replies in every status.
    pub reply_count: i64,
    /// Replies holding a harmonic slot (`status != REJECTED`).
    pub active_reply_count: i64,
    pub author_handle: String,
    pub author_trust_score: i32,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub available_at: String,
    /// Who answers it: `PEER` or `COUNSELOR` (a letter of someone aged 14 to
    /// 17). Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<LetterPool>,
    /// The screen found it HIGH or BLOCKED and no staff member has decided on
    /// it yet. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_review: Option<bool>,
}

impl AdminLetterItem {
    pub fn from_row(row: &hz_storage::AdminLetterRow) -> Self {
        let l = &row.letter;
        Self {
            id: l.id.clone(),
            processed_text: l.processed_text.clone(),
            emotion_tags: l.emotion_tags.clone(),
            situation_tags: l.situation_tags.clone(),
            desired_reply_type: l.desired_reply_type,
            risk_level: l.risk_level,
            status: l.status,
            language: l.language.clone(),
            max_replies: l.max_replies,
            reply_count: row.total_reply_count,
            active_reply_count: l.active_reply_count,
            author_handle: row.author_handle.clone(),
            author_trust_score: row.author_trust_score,
            created_at: rfc3339(l.created_at),
            available_at: rfc3339(l.available_at),
            pool: Some(l.pool),
            needs_review: Some(row.needs_review),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminLetterListResponse {
    pub status_counts: LetterStatusCounts,
    /// Every letter of the listed pool (`statusCounts.ALL`).
    pub total_count: i64,
    /// Letters matching the filters.
    pub filtered_count: i64,
    /// 1-based.
    pub page: u32,
    pub page_size: u32,
    pub total_pages: i64,
    pub applied_filters: AppliedLetterFilters,
    pub items: Vec<AdminLetterItem>,
    pub calendar: CalendarMonth,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct AdminLetterQueryParams {
    /// `PEER` (default) or `COUNSELOR`: the moderation queues leave the
    /// counselor pool (letters of people aged 14 to 17) out unless asked.
    pub pool: Option<String>,
    /// LetterStatus or `ALL`.
    pub status: Option<String>,
    /// RiskLevel or `ALL`.
    pub risk: Option<String>,
    /// `today`: created since local midnight. `unreviewed`: found HIGH or
    /// BLOCKED by the screen and not decided on by any staff member yet.
    /// `withheld`: APPROVED in the peer pool at a risk peers never see.
    pub filter: Option<String>,
    /// Emotion tag (matched lower-cased).
    pub tag: Option<String>,
    /// `attention` (the `unreviewed` letters, then the other PENDING ones,
    /// each oldest first; the rest newest first) or `asc` (oldest first);
    /// anything else is newest first.
    pub sort: Option<String>,
    /// Local day `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Calendar month `YYYY-MM`.
    pub month: Option<String>,
    /// 1-based page.
    pub page: Option<u32>,
    /// 1..100 (default 50).
    pub page_size: Option<u32>,
    /// IANA time zone (default `HZ_TIMEZONE`, else `Asia/Seoul`).
    pub tz: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct AdminReplyQueryParams {
    /// ReplyStatus or `ALL`.
    pub status: Option<String>,
    /// RiskLevel or `ALL`: replies the automatic screen gave this risk (or a
    /// moderator set). Replies from before screening have none and match no
    /// risk.
    pub risk: Option<String>,
    /// `today`: created since local midnight.
    pub filter: Option<String>,
    /// `attention` (PENDING replies the screen found HIGH, then the other
    /// PENDING ones, each oldest first; the rest newest first) or `asc`
    /// (oldest first); anything else is newest first.
    pub sort: Option<String>,
    /// Local day `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Calendar month `YYYY-MM`.
    pub month: Option<String>,
    /// 1-based page.
    pub page: Option<u32>,
    /// 1..100 (default 50).
    pub page_size: Option<u32>,
    /// IANA time zone.
    pub tz: Option<String>,
}

/// `GET /admin/letters/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminLetterDetail {
    pub id: String,
    pub author_handle: String,
    pub author_trust_score: i32,
    #[serde(serialize_with = "super::text_lines")]
    pub raw_text: String,
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    pub language: String,
    pub max_replies: i32,
    pub reply_count: i64,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
    #[schema(format = DateTime)]
    pub available_at: String,
    #[schema(required = true, format = DateTime)]
    pub dispatched_at: Option<String>,
    /// Statuses a moderator may move this letter to (the current status is
    /// always allowed for risk-only edits and is not listed).
    pub allowed_status_transitions: Vec<LetterStatus>,
    /// Cached Korean translation of `processedText` when available in DB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub korean_translation: Option<ContentTranslationView>,
    /// Who answers it (`PEER` or `COUNSELOR`): a `PEER` letter is approved
    /// only with `riskLevel` NORMAL. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<LetterPool>,
    /// The screen found it HIGH or BLOCKED and no staff member has decided on
    /// it yet (saving the current status and risk counts as a decision).
    /// Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_review: Option<bool>,
}

/// One row of `GET /admin/replies`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminReplyItem {
    pub id: String,
    pub status: ReplyStatus,
    /// The automatic screen's result (or the lower risk a moderator approved
    /// a HIGH reply with); absent for replies from before screening and from
    /// older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<RiskLevel>,
    #[serde(serialize_with = "super::text_lines")]
    pub coached_text: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(required = true, format = DateTime)]
    pub delivered_at: Option<String>,
    pub letter_id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub letter_processed_text: String,
    pub responder_handle: String,
    pub responder_trust_score: i32,
}

impl AdminReplyItem {
    pub fn from_row(row: &hz_storage::AdminReplyRow) -> Self {
        Self {
            id: row.reply.id.clone(),
            status: row.reply.status,
            risk_level: row.reply.risk_level,
            coached_text: row.reply.coached_text.clone(),
            created_at: rfc3339(row.reply.created_at),
            delivered_at: rfc3339_opt(row.reply.delivered_at),
            letter_id: row.reply.letter_id.clone(),
            letter_processed_text: row.letter_processed_text.clone(),
            responder_handle: row.responder_handle.clone(),
            responder_trust_score: row.responder_trust_score,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminReplyListResponse {
    pub status_counts: ReplyStatusCounts,
    pub total_count: i64,
    pub filtered_count: i64,
    pub page: u32,
    pub page_size: u32,
    pub total_pages: i64,
    pub applied_filters: AppliedReplyFilters,
    pub items: Vec<AdminReplyItem>,
    /// Replies per local day of `month`.
    pub calendar: CalendarMonth,
}

/// `GET /admin/replies/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminReplyDetail {
    pub id: String,
    pub status: ReplyStatus,
    /// The automatic screen's result (or the lower risk a moderator approved
    /// a HIGH reply with); absent for replies from before screening and from
    /// older servers. A HIGH reply is approved only with `riskLevel` NORMAL or
    /// SENSITIVE in the moderation request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<RiskLevel>,
    #[serde(serialize_with = "super::text_lines")]
    pub raw_text: String,
    #[serde(serialize_with = "super::text_lines")]
    pub coached_text: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
    #[schema(required = true, format = DateTime)]
    pub delivered_at: Option<String>,
    #[schema(required = true, format = DateTime)]
    pub dispatched_at: Option<String>,
    pub letter_id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub letter_processed_text: String,
    pub responder_handle: String,
    pub responder_trust_score: i32,
    /// `true` when a counselor wrote it from the staff console: there is no
    /// trust score to correct. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_counselor: Option<bool>,
    pub allowed_status_transitions: Vec<ReplyStatus>,
    /// Cached Korean translation of `coachedText` when available in DB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub korean_translation: Option<ContentTranslationView>,
    /// Cached Korean translation of the parent letter's `processedText` when available in DB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_korean_translation: Option<ContentTranslationView>,
}

// ───────────────────────────── moderation ─────────────────────────────

/// One audit row (`moderation_events`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModerationEventDto {
    pub id: String,
    pub target_type: ModerationTargetType,
    pub target_id: String,
    pub actor_role: ActorRole,
    /// The staff account that acted; `null` for system actions and for rows
    /// written before personal accounts (show `actorRole` then). Absent from
    /// older servers.
    #[serde(default)]
    pub actor_id: Option<String>,
    /// That account's current display name (`null` with `actorId`).
    #[serde(default)]
    pub actor_name: Option<String>,
    /// Stable action code (clients localize by it).
    pub action: String,
    /// Audit data as recorded (staff-facing; English for system reasons).
    #[schema(required = true)]
    pub reason: Option<String>,
    #[schema(required = true)]
    pub previous_status: Option<String>,
    #[schema(required = true)]
    pub new_status: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
}

impl ModerationEventDto {
    pub fn from_event(e: &ModerationEvent) -> Self {
        Self {
            id: e.id.clone(),
            target_type: e.target_type,
            target_id: e.target_id.clone(),
            actor_role: e.actor_role,
            actor_id: e.actor_id.clone(),
            actor_name: e.actor_name.clone(),
            action: e.action.clone(),
            reason: e.reason.clone(),
            previous_status: e.previous_status.clone(),
            new_status: e.new_status.clone(),
            created_at: rfc3339(e.created_at),
        }
    }
}

/// `POST /admin/moderate`. Letters: `action` `MODERATE` (default; `status`
/// required, `riskLevel` defaults to the current risk), `RISK_OVERRIDE`
/// (`riskLevel` required), or `RESTORE_FALSE_POSITIVE` (`REJECTED` + `BLOCKED`
/// letters only: `riskLevel` NORMAL, or SENSITIVE for a counselor-pool letter,
/// and non-empty `reason` required). Replies: `action` `MODERATE` (default;
/// `status` required) or `RESTORE_FALSE_POSITIVE` (only a reply the automatic
/// screen blocked, `REJECTED` + `BLOCKED`: `riskLevel` NORMAL or SENSITIVE and
/// a non-empty `reason` required).
/// `newStatus` is accepted as an alias of `status`. Optional `spam: true` with
/// a `REJECTED` decision applies the spam trust penalty and keeps ordinary
/// origin retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModerateRequest {
    /// `LETTER` | `REPLY`.
    pub target_type: String,
    pub target_id: String,
    /// `MODERATE` | `RISK_OVERRIDE` | `RESTORE_FALSE_POSITIVE`.
    pub action: Option<String>,
    /// LetterStatus (letters) or ReplyStatus (replies).
    pub status: Option<String>,
    /// Letters: required with `MODERATE`, `RISK_OVERRIDE`, and `RESTORE_FALSE_POSITIVE`
    /// (`NORMAL` or `SENSITIVE` only for `RESTORE_FALSE_POSITIVE`). A peer-pool
    /// letter is approved (or restored) only with NORMAL, else
    /// `422 VALIDATION_FAILED riskLevel: required`: the people who reply never
    /// see one at another risk. Replies: optional,
    /// NORMAL or SENSITIVE only (anything else `422 VALIDATION_FAILED riskLevel:
    /// invalid`); stored with an APPROVED or PENDING decision, ignored with a
    /// REJECTED one (the reply keeps its risk). Approving a reply the screen
    /// found HIGH needs it (`422 VALIDATION_FAILED riskLevel: required`), and
    /// so does `RESTORE_FALSE_POSITIVE`.
    pub risk_level: Option<RiskLevel>,
    /// Trimmed, at most `validation.staffReasonMax` (`GET /config/public`)
    /// UTF-16 units; required (min 2) for `RESTORE_FALSE_POSITIVE`, blank means none otherwise.
    pub reason: Option<String>,
    /// Optional spam rejection marker (used with `status: REJECTED` on `MODERATE`).
    #[serde(default)]
    pub spam: Option<bool>,
}

/// `POST /admin/letters/{id}/risk`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RiskOverrideRequest {
    pub risk_level: RiskLevel,
    /// Defaults to the audit reason `Risk override`.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModerateResponse {
    pub target_type: ModerationTargetType,
    pub target_id: String,
    /// The resulting LetterStatus / ReplyStatus.
    pub status: String,
    /// Letters: the risk. Replies: the reply's risk, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<RiskLevel>,
    /// Letters: when peers can see it (approval + live `deliveryDelaySeconds`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub available_at: Option<String>,
    /// Replies: when the author's inbox receives it (`null` unless APPROVED).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub delivered_at: Option<String>,
    /// The audit row written by this moderation.
    #[schema(required = true)]
    pub event: Option<ModerationEventDto>,
}

/// `POST /admin/trust-score`. The person is named by what they wrote, so staff
/// can correct a score from the letter or reply in front of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CorrectTrustScoreRequest {
    /// `LETTER` (its writer) | `REPLY` (its writer) | `USER`.
    pub target_type: String,
    pub target_id: String,
    /// 0 to 100. The current score again records that it was reviewed and kept.
    #[schema(minimum = 0, maximum = 100)]
    pub trust_score: i32,
    /// Trimmed, 2 to `validation.staffReasonMax` (`GET /config/public`) UTF-16
    /// units; kept in the audit log.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CorrectTrustScoreResponse {
    /// The score the correction replaced, read when it was written.
    pub previous_trust_score: i32,
    pub trust_score: i32,
}

// ───────────────────────────── users, reports, log ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserItem {
    pub id: String,
    pub anonymous_handle: String,
    pub trust_score: i32,
    pub suspended: bool,
    #[schema(required = true, format = DateTime)]
    pub suspended_at: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// Letters in every status.
    pub letter_count: i64,
    /// Replies in every status.
    pub reply_count: i64,
    /// The user's newest origin record (letter, reply or comment), when one is kept.
    #[schema(required = true)]
    pub latest_origin: Option<OriginSummary>,
}

impl AdminUserItem {
    pub fn from_row(
        row: &hz_storage::AdminUserRow,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Self {
        Self {
            id: row.id.clone(),
            anonymous_handle: row.anonymous_handle.clone(),
            trust_score: row.trust_score,
            suspended: row.suspended_at.is_some(),
            suspended_at: rfc3339_opt(row.suspended_at),
            created_at: rfc3339(row.created_at),
            letter_count: row.letter_count,
            reply_count: row.reply_count,
            latest_origin: row.latest_origin.as_ref().map(|o| {
                OriginSummary::from_storage_with_retention(
                    o,
                    origin_retention_months,
                    troubling_retention_months,
                )
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AdminUserListResponse {
    pub items: Vec<AdminUserItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuspensionRequest {
    /// Trimmed, at most `validation.staffReasonMax` (`GET /config/public`)
    /// UTF-16 units (default `Admin suspension` / `Admin unsuspension`).
    pub reason: Option<String>,
}

/// `POST /admin/users/{id}/delete`: deletes a person's whole mailbox on their
/// request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteUserMailboxRequest {
    /// The display handle of the mailbox, typed again by the admin: it must
    /// match, so a wrong row is never deleted.
    pub anonymous_handle: String,
    /// Why, for the audit log (never personal details). Trimmed, 1 to
    /// `validation.staffReasonMax` (`GET /config/public`) UTF-16 units.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuspensionResponse {
    pub id: String,
    pub suspended: bool,
    #[schema(required = true, format = DateTime)]
    pub suspended_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UserListQuery {
    /// 1..200 (default 80).
    pub limit: Option<u32>,
    /// Only people whose display handle contains this text (case-insensitive,
    /// at most 64 characters; blank means everyone), or the one with this user
    /// id, as the audit log names people.
    pub handle: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LimitQuery {
    /// Maximum rows (see each route for the default and range).
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReportItem {
    /// Feedback id.
    pub id: String,
    pub reply_id: String,
    pub report_reason: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub reporter_handle: String,
    pub responder_handle: String,
    pub responder_trust_score: i32,
    pub reply_status: ReplyStatus,
}

impl ReportItem {
    pub fn from_row(row: &hz_storage::ReportRow) -> Self {
        Self {
            id: row.feedback_id.clone(),
            reply_id: row.reply_id.clone(),
            report_reason: row.report_reason.clone(),
            created_at: rfc3339(row.created_at),
            reporter_handle: row.reporter_handle.clone(),
            responder_handle: row.responder_handle.clone(),
            responder_trust_score: row.responder_trust_score,
            reply_status: row.reply_status,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReportListResponse {
    pub items: Vec<ReportItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ModerationLogQueryParams {
    /// 1..500 (default 100).
    pub limit: Option<u32>,
    /// ModerationTargetType.
    pub target_type: Option<String>,
    pub target_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModerationLogResponse {
    /// Newest first.
    pub items: Vec<ModerationEventDto>,
}

// ───────────────────────────── support resources ─────────────────────────────

/// A directory row as staff see it (inactive rows included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SupportResourceAdmin {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `KR` | `CN`.
    pub region: String,
    pub language: String,
    #[schema(required = true)]
    pub url: Option<String>,
    #[schema(required = true)]
    pub phone: Option<String>,
    pub active: bool,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
}

impl SupportResourceAdmin {
    pub fn from_resource(r: &SupportResource) -> Self {
        Self {
            id: r.id.clone(),
            title: r.title.clone(),
            description: r.description.clone(),
            region: r.region.clone(),
            language: r.language.clone(),
            url: r.url.clone().filter(|u| !u.trim().is_empty()),
            phone: r.phone.clone().filter(|p| !p.trim().is_empty()),
            active: r.active,
            created_at: rfc3339(r.created_at),
            updated_at: rfc3339(r.updated_at),
        }
    }
}

/// Create / replace a directory row. `region` is `KR` or `CN`
/// (case-insensitive); `url` must be absolute http(s); blank `url` / `phone`
/// mean none. `active` defaults to `true` on create and is required on update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SupportResourceRequest {
    /// Length: `limits.title` of `GET /admin/support-resources`.
    pub title: String,
    /// Length: `limits.description`.
    pub description: String,
    pub region: String,
    /// Length: `limits.language` (e.g. `ko`, `en`, `zh`).
    pub language: String,
    /// Length: `limits.url`.
    pub url: Option<String>,
    /// Length: `limits.phone`.
    pub phone: Option<String>,
    pub active: Option<bool>,
}

/// Length rules of a directory row (UTF-16 code units after trimming; a
/// blank optional `url` / `phone` means none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SupportResourceLimits {
    pub title: Bounds,
    pub description: Bounds,
    pub language: Bounds,
    pub url: Bounds,
    pub phone: Bounds,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SupportResourceListResponse {
    /// Active first, then region, then title.
    pub items: Vec<SupportResourceAdmin>,
    /// The rules `POST` / `PUT` validate, for the directory forms.
    pub limits: SupportResourceLimits,
}

// ───────────────────────────── settings ─────────────────────────────

/// Choices the settings form offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsOptions {
    pub ai_providers: Vec<String>,
    pub thinking_levels: Vec<String>,
    pub gemini_models: Vec<String>,
    pub locales: Vec<String>,
    pub themes: Vec<String>,
    /// The time zone `readingStart` and `readingEnd` are in (`HZ_TIMEZONE`, else
    /// `Asia/Seoul`).
    pub time_zone: String,
}

/// What the calls to the external AI used in one month (UTC, as providers
/// bill). Numbers only: nothing says who caused a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiMonthUsage {
    /// `YYYY-MM`.
    pub month: String,
    pub calls: i64,
    pub input_tokens: i64,
    /// With what the model thought, which providers bill as output.
    pub output_tokens: i64,
    /// US dollars, at the prices of the settings when each call was made.
    pub cost_usd: f64,
}

impl From<&hz_storage::AiUsageMonth> for AiMonthUsage {
    fn from(month: &hz_storage::AiUsageMonth) -> Self {
        Self {
            month: month.month.clone(),
            calls: month.calls,
            input_tokens: month.input_tokens,
            output_tokens: month.output_tokens,
            cost_usd: crate::ai_budget::usd(month.cost_micro_usd),
        }
    }
}

/// `GET /admin/ai/usage`: what the external AI cost, against the limit
/// (`aiMonthlyBudgetUsd`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageResponse {
    pub this_month: AiMonthUsage,
    /// The live `aiMonthlyBudgetUsd`; `0` sets no limit.
    pub budget_usd: f64,
    /// The budget is used up: the AI is off until `resetsAt`.
    pub spent: bool,
    /// The first moment of the next month (UTC).
    #[schema(format = DateTime)]
    pub resets_at: String,
    /// The months before, newest first, at most eleven.
    pub earlier: Vec<AiMonthUsage>,
}

/// `GET /admin/settings` (`aiApiKey` is `********` when set, else `""`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminSettingsResponse {
    pub settings: hz_core::EditableSystemSettings,
    pub can_edit: bool,
    pub ai_api_key_configured: bool,
    /// `HZ_SETTINGS_ENCRYPTION_KEY` is set: an entered AI key survives restarts.
    pub encrypts_at_rest: bool,
    /// Factory values (redacted), for "reset this field" actions.
    pub factory_defaults: hz_core::EditableSystemSettings,
    pub options: SettingsOptions,
    /// What the server's environment decides about the AI.
    pub ai_environment: hz_core::ai::AiEnvironment,
    /// Inclusive bounds of every bounded setting, exactly what `PUT` validates:
    /// the trimmed length (Unicode scalar values) of a text setting, the value
    /// of a number. Booleans and choice settings (`options`) have none.
    pub bounds: BTreeMap<String, Bounds>,
}

/// `PUT /admin/settings` / `POST /admin/settings/reset`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSavedResponse {
    /// The new live settings, redacted.
    pub settings: hz_core::EditableSystemSettings,
    pub ai_api_key_configured: bool,
    pub encrypts_at_rest: bool,
}

/// Unsaved form values to probe (all optional). `apiKey` `********` means
/// "the stored key"; a blank key or model means "use settings / environment".
/// `maxTokens` and `timeoutMs` count when the settings would take them, else
/// the live values do; `systemPrompt` is accepted for v0.2.2 form
/// compatibility and not used.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiTestConnectionRequest {
    /// `openai` or `bedrock`, anything else is `gemini`; left out, the provider
    /// in use (`AI_PROVIDER` or the live setting).
    pub provider: Option<String>,
    pub api_key: Option<String>,
    /// Blank is an address field left empty: the provider's own address. Left
    /// out, the live address (of the live provider).
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub thinking_level: Option<String>,
    pub store_interactions: Option<bool>,
    pub max_tokens: Option<f64>,
    pub timeout_ms: Option<f64>,
    pub system_prompt: Option<String>,
}

/// Optional unsaved overrides for `POST /admin/ai/models`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiModelsListRequest {
    /// `openai` or `bedrock`, anything else is `gemini`; left out, the provider
    /// in use (`AI_PROVIDER` or the live setting).
    pub provider: Option<String>,
    pub api_key: Option<String>,
    /// Blank is an address field left empty: the provider's own address. Left
    /// out, the live address (of the live provider).
    pub base_url: Option<String>,
}

// `Debug` hides the typed key and base URL.
impl std::fmt::Debug for AiModelsListRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiModelsListRequest")
            .field("provider", &self.provider)
            .field("api_key", &redacted_presence(&self.api_key))
            .field("base_url", &redacted_presence(&self.base_url))
            .finish()
    }
}

// `Debug` hides the typed key and the base URL (it may carry credentials).
impl std::fmt::Debug for AiTestConnectionRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiTestConnectionRequest")
            .field("provider", &self.provider)
            .field("api_key", &redacted_presence(&self.api_key))
            .field("base_url", &redacted_presence(&self.base_url))
            .field("model", &self.model)
            .field("thinking_level", &self.thinking_level)
            .field("store_interactions", &self.store_interactions)
            .field("max_tokens", &self.max_tokens)
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}

// ───────────────────────────── compliance ─────────────────────────────

/// What staff may see of an origin record: when it was collected, from which
/// client kind and OS family, and whether the origin was sealed. The network
/// origin itself, and the exact device model and OS the client reported, are
/// sealed to the representative's key and never leave the server in clear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OriginSummary {
    #[schema(format = DateTime)]
    pub collected_at: String,
    /// `web` | `maui` (the Android app, and the Windows app before it said
    /// `winui`) | `winui` | `other`.
    pub client: String,
    /// The family of the operating system the client reported, or of the
    /// one its User-Agent showed; `null` when unknown. Self-reported, so it
    /// may be untrue.
    #[schema(required = true)]
    pub os_family: Option<OsFamily>,
    /// `SEALED` | `NO_KEY` (no seal keys: development) | `NO_ADDRESS` (no
    /// client address known) | `FAILED` (the seal could not be made).
    pub seal_state: String,
    /// Retention tier (`ORDINARY` | `TROUBLING`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<OriginTier>,
    /// When the record escalated to `TROUBLING` (absent for `ORDINARY`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub troubling_since: Option<String>,
    /// Computed scheduled purge timestamp from live retention settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub keep_until: Option<String>,
    /// Non-PII escalation reason code (e.g. `LETTER_REJECTED`, `REPLY_REPORTED`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub troubling_reason: Option<String>,
}

impl OriginSummary {
    pub fn from_storage(origin: &hz_storage::OriginSummary) -> Self {
        Self::from_storage_inner(origin, None)
    }

    pub fn from_storage_with_retention(
        origin: &hz_storage::OriginSummary,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Self {
        let keep_until = origin
            .tier
            .retention_until(
                origin.collected_at,
                origin.troubling_since,
                origin_retention_months,
                troubling_retention_months,
            )
            .map(rfc3339);
        Self::from_storage_inner(origin, keep_until)
    }

    pub fn from_record(
        record: &hz_storage::OriginRecord,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Self {
        let keep_until = record
            .tier
            .retention_until(
                record.collected_at,
                record.troubling_since,
                origin_retention_months,
                troubling_retention_months,
            )
            .map(rfc3339);
        Self {
            collected_at: rfc3339(record.collected_at),
            client: record.client.as_str().to_owned(),
            os_family: record.os_family,
            seal_state: record.seal_state.as_str().to_owned(),
            tier: Some(record.tier),
            troubling_since: rfc3339_opt(record.troubling_since),
            keep_until,
            troubling_reason: record.troubling_reason.clone(),
        }
    }

    fn from_storage_inner(origin: &hz_storage::OriginSummary, keep_until: Option<String>) -> Self {
        Self {
            collected_at: rfc3339(origin.collected_at),
            client: origin.client.as_str().to_owned(),
            os_family: origin.os_family,
            seal_state: origin.seal_state.as_str().to_owned(),
            tier: Some(origin.tier),
            troubling_since: rfc3339_opt(origin.troubling_since),
            keep_until,
            troubling_reason: origin.troubling_reason.clone(),
        }
    }
}

/// One `TROUBLING` origin record listed in `GET /admin/compliance` (summary
/// only: never the sealed payload or network address).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TroublingOriginItem {
    pub id: String,
    pub target_type: OriginTargetType,
    pub target_id: String,
    pub origin: OriginSummary,
}

impl TroublingOriginItem {
    pub fn from_record(
        record: &hz_storage::OriginRecord,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Self {
        Self {
            id: record.id.clone(),
            target_type: record.target_type,
            target_id: record.target_id.clone(),
            origin: OriginSummary::from_record(
                record,
                origin_retention_months,
                troubling_retention_months,
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlaggedLetter {
    pub id: String,
    pub raw_text: String,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub author_handle: String,
    /// The letter's origin record, when one is kept.
    #[schema(required = true)]
    pub origin: Option<OriginSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlaggedReply {
    pub id: String,
    pub raw_text: String,
    pub status: ReplyStatus,
    /// The automatic screen's result; absent for replies from before
    /// screening and from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<RiskLevel>,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub letter_id: String,
    pub responder_handle: String,
    /// The reply's origin record, when one is kept.
    #[schema(required = true)]
    pub origin: Option<OriginSummary>,
}

/// `GET /admin/compliance`: the safety review records the console lists (read-only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComplianceOverviewResponse {
    /// Always `true`: the old evidence packet export (`POST /admin/compliance-packet`)
    /// is disabled; requests from authorities are answered with sealed bundles from
    /// the representative's requests screen.
    pub disabled: bool,
    /// HIGH / BLOCKED risk or ROUTED_TO_SUPPORT, newest first.
    pub flagged_letters: Vec<FlaggedLetter>,
    /// REJECTED replies and replies the screen found HIGH or BLOCKED, newest
    /// first.
    pub flagged_replies: Vec<FlaggedReply>,
    /// Live `originRetentionMonths`: ordinary origin records older than this
    /// many months are deleted.
    pub origin_retention_months: u32,
    /// Live `troublingRetentionMonths` (12..=36): troubling origin records and
    /// sealed copies of deleted troubling letters are retained for this many
    /// months from escalation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub troubling_retention_months: Option<u32>,
    /// Escalated (`TROUBLING`) origin records, newest escalation first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub troubling_records: Option<Vec<TroublingOriginItem>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompliancePacketRequest {
    pub target_id: String,
    /// `LETTER` (default) | `REPLY`.
    pub target_type: Option<String>,
    /// Accepted for older consoles and ignored: the export is disabled, and
    /// network origins are sealed, never exported in clear.
    pub include_unmasked_for_warrant: Option<bool>,
}

// ───────────────────────────── staff access log (P6) ─────────────────────────────

/// Query parameters for `GET /api/v1/admin/access-log`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct AccessLogQueryParams {
    /// Filter by acting staff account id (or `mcp-token` / `mcp-loopback`).
    pub staff_id: Option<String>,
    /// Filter by staff login id (case-insensitive).
    pub login_id: Option<String>,
    /// Inclusive start timestamp (RFC 3339).
    #[param(format = DateTime)]
    pub from: Option<String>,
    /// Inclusive end timestamp (RFC 3339).
    #[param(format = DateTime)]
    pub to: Option<String>,
    /// Page number (1-based, default 1).
    pub page: Option<u32>,
    /// Rows per page (`1..=100`, default 50).
    pub page_size: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccessLogItem {
    pub id: String,
    pub staff_id: String,
    pub login_id: String,
    #[schema(format = DateTime)]
    pub accessed_at: String,
    pub client_ip: String,
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_user_id: Option<String>,
    pub outcome: AccessLogOutcome,
}

impl AccessLogItem {
    pub fn from_entry(entry: &hz_storage::StaffAccessLogEntry) -> Self {
        Self {
            id: entry.id.clone(),
            staff_id: entry.staff_id.clone(),
            login_id: entry.login_id.clone(),
            accessed_at: rfc3339(entry.accessed_at),
            client_ip: entry.client_ip.clone(),
            task: entry.task.clone(),
            target_kind: entry.target_kind.clone(),
            target_id: entry.target_id.clone(),
            target_user_id: entry.target_user_id.clone(),
            outcome: entry.outcome,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccessLogReviewItem {
    pub id: String,
    pub staff_id: String,
    pub login_id: String,
    #[schema(format = DateTime)]
    pub reviewed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl AccessLogReviewItem {
    pub fn from_review(review: &hz_storage::StaffAccessLogReview) -> Self {
        Self {
            id: review.id.clone(),
            staff_id: review.staff_id.clone(),
            login_id: review.login_id.clone(),
            reviewed_at: rfc3339(review.reviewed_at),
            note: review.note.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccessLogListResponse {
    pub items: Vec<AccessLogItem>,
    pub page: u32,
    pub page_size: u32,
    pub total_count: i64,
    pub total_pages: i64,
    /// Current `staffAccessLogRetentionMonths` (24..=60).
    pub retention_months: u32,
    /// Recent append-only dated review marks, newest first.
    pub reviews: Vec<AccessLogReviewItem>,
}

/// Optional body for `POST /api/v1/admin/access-log/reviews`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateAccessLogReviewRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    #[test]
    fn capability_matrix() {
        let none = StaffCapabilities::for_role(None);
        assert!(!none.can_moderate_content && !none.can_manage_users);
        let moderator = StaffCapabilities::for_role(Some(StaffRole::Moderator));
        assert!(moderator.can_moderate_content);
        assert!(moderator.can_counsel);
        assert!(!moderator.can_manage_users);
        assert!(!moderator.can_manage_resources);
        assert!(!moderator.can_manage_settings);
        assert!(!moderator.can_export_compliance_packet);
        let admin = StaffCapabilities::for_role(Some(StaffRole::Admin));
        assert!(admin.can_moderate_content && admin.can_counsel && admin.can_manage_users);
        assert!(admin.can_manage_resources && admin.can_manage_settings);
        assert!(
            !admin.can_export_compliance_packet,
            "an admin that is not the representative receives no requests"
        );
        // Only the representative's account, and only as an ADMIN.
        let representative = StaffCapabilities::for_staff(Some(StaffRole::Admin), true);
        assert!(representative.can_export_compliance_packet);
        assert_eq!(
            StaffCapabilities {
                can_export_compliance_packet: false,
                ..representative
            },
            admin
        );
        assert!(
            !StaffCapabilities::for_staff(Some(StaffRole::Moderator), true)
                .can_export_compliance_packet
        );
        assert!(!StaffCapabilities::for_staff(None, true).can_export_compliance_packet);
    }

    #[test]
    fn status_counts_use_wire_keys() {
        let map = BTreeMap::from([
            ("ALL".to_owned(), 3),
            ("PENDING".to_owned(), 2),
            ("ROUTED_TO_SUPPORT".to_owned(), 1),
        ]);
        let json = serde_json::to_value(LetterStatusCounts::from_map(&map)).unwrap();
        assert_eq!(json["ALL"], 3);
        assert_eq!(json["ROUTED_TO_SUPPORT"], 1);
        assert_eq!(json["DRAFT"], 0);
        let replies = serde_json::to_value(ReplyStatusCounts::from_map(&map)).unwrap();
        assert_eq!(replies["PENDING"], 2);
        assert!(replies.get("DRAFT").is_none());
    }

    #[test]
    fn credential_dtos_never_debug_print_their_secrets() {
        let request: AdminLoginRequest = serde_json::from_value(serde_json::json!({
            "passphrase": "login words marker",
        }))
        .unwrap();
        let rotate_req: RotateStaffPassphraseRequest = serde_json::from_value(serde_json::json!({
            "currentPassphrase": "current words marker",
        }))
        .unwrap();
        let account = StaffSessionAccount {
            id: "acct-1".into(),
            login_id: "mira".into(),
            display_name: "Mira".into(),
            role: StaffRole::Admin,
        };
        let response = AdminLoginResponse {
            role: StaffRole::Admin,
            expires_at: "2026-11-03T12:00:00.000Z".into(),
            staff_token: Some("ADMIN.staff-token-marker".into()),
            capabilities: StaffCapabilities::for_role(Some(StaffRole::Admin)),
            account: Some(account.clone()),
        };
        let rotated = RotateStaffPassphraseResponse {
            passphrase: "rotated words marker".into(),
            session: response.clone(),
        };
        let issued = StaffPassphraseResponse {
            account: StaffAccountSummary {
                id: "acct-2".into(),
                login_id: "sol".into(),
                display_name: "Sol".into(),
                role: StaffRole::Moderator,
                status: StaffAccountStatus::Active,
                enrollment_pending: true,
                enrollment_expires_at: Some("2026-11-10T12:00:00.000Z".into()),
                authenticator_since: None,
                needs_reset: false,
                last_login_at: None,
                created_at: "2026-11-03T12:00:00.000Z".into(),
            },
            passphrase: "issued words marker".into(),
        };
        let probe = AiTestConnectionRequest {
            provider: Some("openai".into()),
            api_key: Some("AQ.api-key-marker".into()),
            base_url: Some("https://user:pass-marker@llm.example/v1".into()),
            ..AiTestConnectionRequest::default()
        };
        let printed = format!(
            "{request:?} {rotate_req:?} {response:?} {rotated:?} {issued:?} {probe:?} {request:#?} {rotate_req:#?} {rotated:#?} {issued:#?} {probe:#?}"
        );
        for secret in [
            "login words marker",
            "current words marker",
            "rotated words marker",
            "staff-token-marker",
            "issued words marker",
            "api-key-marker",
            "pass-marker",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("openai") && printed.contains("<redacted>"));
        assert!(printed.contains("mira") && printed.contains("acct-2"));
        // The wire shape is untouched.
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["staffToken"], "ADMIN.staff-token-marker");
        assert_eq!(json["account"]["loginId"], "mira");
        assert!(json["account"].get("totpEnabled").is_none());
        assert_eq!(
            serde_json::to_value(&request).unwrap()["passphrase"],
            "login words marker"
        );
        assert_eq!(
            serde_json::to_value(&rotate_req).unwrap()["currentPassphrase"],
            "current words marker"
        );
        let rotated_json = serde_json::to_value(&rotated).unwrap();
        assert_eq!(rotated_json["passphrase"], "rotated words marker");
        assert_eq!(
            rotated_json["session"]["staffToken"],
            "ADMIN.staff-token-marker"
        );
        let issued_json = serde_json::to_value(&issued).unwrap();
        assert_eq!(issued_json["passphrase"], "issued words marker");
        assert_eq!(issued_json["account"]["needsReset"], false);
        assert_eq!(issued_json["account"]["enrollmentPending"], true);
        assert_eq!(
            issued_json["account"]["enrollmentExpiresAt"],
            "2026-11-10T12:00:00.000Z"
        );
        assert_eq!(issued_json["account"]["status"], "ACTIVE");
        for retired in ["totpEnabled", "locked", "passkeys"] {
            assert!(issued_json["account"].get(retired).is_none(), "{retired}");
        }
    }

    #[test]
    fn origin_summaries_use_the_wire_values() {
        let at = Utc::now();
        let summary = OriginSummary::from_storage_with_retention(
            &hz_storage::OriginSummary {
                collected_at: at,
                client: hz_storage::SessionClient::Winui,
                os_family: Some(hz_core::OsFamily::Windows),
                seal_state: hz_core::SealState::NoAddress,
                tier: OriginTier::Ordinary,
                troubling_since: None,
                troubling_reason: None,
            },
            3,
            12,
        );
        let json = serde_json::to_value(&summary).unwrap();
        assert_eq!(json["client"], "winui");
        assert_eq!(json["osFamily"], "windows");
        // No network (ASN) is shown to staff (schema 15).
        assert!(json.get("asn").is_none() && json.get("asnName").is_none());
        assert_eq!(json["tier"], "ORDINARY");
        assert!(json.get("troublingSince").is_none());
        assert!(json.get("troublingReason").is_none());
        assert_eq!(
            json["keepUntil"],
            rfc3339(
                OriginTier::Ordinary
                    .retention_until(at, None, 3, 12)
                    .unwrap()
            )
        );
        assert!(json.get("deviceModel").is_none() && json.get("os").is_none());
        let unknown = OriginSummary::from_storage_with_retention(
            &hz_storage::OriginSummary {
                collected_at: at,
                client: hz_storage::SessionClient::Web,
                os_family: None,
                seal_state: hz_core::SealState::Sealed,
                tier: OriginTier::Troubling,
                troubling_since: Some(at),
                troubling_reason: Some("LETTER_REJECTED".into()),
            },
            3,
            18,
        );
        let unknown = serde_json::to_value(&unknown).unwrap();
        assert!(
            unknown["osFamily"].is_null() && unknown.get("osFamily").is_some(),
            "unknown is sent as null: {unknown}"
        );
        assert_eq!(unknown["tier"], "TROUBLING");
        assert_eq!(unknown["troublingSince"], rfc3339(at));
        assert_eq!(unknown["troublingReason"], "LETTER_REJECTED");
        assert_eq!(
            unknown["keepUntil"],
            rfc3339(
                OriginTier::Troubling
                    .retention_until(at, Some(at), 3, 18)
                    .unwrap()
            )
        );
        assert_eq!(json["sealState"], "NO_ADDRESS");
        assert_eq!(json["collectedAt"], rfc3339(at));
    }
}
