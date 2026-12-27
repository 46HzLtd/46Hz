//! The `StorageEngine` contract: every persistence operation the 46Hz server
//! and scheduler need, expressed as coarse, transactional use cases.
//!
//! Invariants enforced *inside* the engine (so no caller can bypass them):
//! - every state change and its `moderation_events` audit row commit atomically;
//! - the reply lease / harmonic cap / duplicate-reply checks run under a
//!   per-letter write lock (`FOR NO KEY UPDATE` on Postgres, the serialized
//!   writer on the embedded engine);
//! - Schumann delayed delivery: approval stamps `available_at` / `delivered_at`
//!   with `now + delivery_delay`, and every peer/inbox read filters on them —
//!   including passage comments, whose responder authors become visible to
//!   others only once their reply is APPROVED and delivered;
//! - an `OFFERED` lease whose window elapsed is ignored everywhere and is
//!   marked `EXPIRED` only by `expire_stale_claims` or, when another
//!   responder takes the letter over, by `claim_letter_retiring_elapsed` —
//!   both return the rows they expired, so every expiry is reported once;
//! - refusals never confirm ids to users unrelated to the letter (`NotFound`);
//!   `Forbidden` is reserved for its author / responders.
//!
//! Presentation rules (masking, localization) are NOT applied here: read models
//! return complete data plus viewer flags and the API layer decides.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use hz_core::compliance::{
    BundleItemEntry, BundleManifest, BundleSealedItem, DisclosureBundle, IncidentSource,
    IncidentTargetType, RegisterHead, RegisterLink, RegisterPayload,
};
use hz_core::lease::ClaimGrant;
use hz_core::{
    AccessLogOutcome, AgeRange, ContentTranslation, DisclosureGround, DisclosureItemKind, HoldEnd,
    HoldTargetType, Letter, LetterComment, LetterPool, LetterRetentionInfo, LetterStatus,
    MaskState, Match, ModerationEvent, ModerationTargetType, OriginTargetType, OriginTier,
    OsFamily, RawSealState, RegisterEntryKind, Reply, ReplyStatus, ReplyType, RiskLevel, SealState,
    SealedCopyTargetType, StaffAccountStatus, StaffActor, StaffEventAction, StaffRole,
    SupportResource, TranslationTargetType, User,
};
use serde::Serialize;

use crate::error::StorageResult;

pub type DynStorage = Arc<dyn StorageEngine>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    /// Single-binary SQLite (WAL) appliance mode.
    Embedded,
    /// Cloud-scale PostgreSQL.
    Postgres,
}

impl EngineKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            EngineKind::Embedded => "embedded",
            EngineKind::Postgres => "postgres",
        }
    }
}

// ───────────────────────────── inputs ─────────────────────────────

/// `Debug` redacts both digests.
#[derive(Clone)]
pub struct NewUser {
    pub language: String,
    pub theme_preference: String,
    pub age_range: AgeRange,
    pub preferred_reply_type: ReplyType,
    /// Deterministic digest of the normalized migration code, computed by the
    /// caller (`hz_core::crypto::MigrationCodeHasher`, peppered HMAC-SHA256);
    /// never the code itself.
    /// Storage treats it as an opaque lookup key.
    pub migration_code_hash: String,
    /// SHA-256 of the opaque session token.
    pub session_token_hash: String,
    /// `Some(version)`: the person consented to the processing of sensitive
    /// information, to the wording of that version
    /// (`hz_core::SENSITIVE_CONSENT_VERSION`). The consent is stored with the
    /// user in the same transaction, dated the creation time
    /// (`users.sensitive_consent_at`, `users.consent_version`). A version
    /// that is not shaped like one (`hz_core::is_valid_consent_version`) is
    /// `Validation` (`consentVersion` / `invalid`) and nothing is written.
    /// `None` records no consent (seeds, tools and tests; the onboarding
    /// route always passes one and refuses a request without consent before
    /// it reaches storage).
    pub consent_version: Option<String>,
}

impl std::fmt::Debug for NewUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewUser")
            .field("language", &self.language)
            .field("theme_preference", &self.theme_preference)
            .field("age_range", &self.age_range)
            .field("preferred_reply_type", &self.preferred_reply_type)
            .field("migration_code_hash", &REDACTED)
            .field("session_token_hash", &REDACTED)
            .field("consent_version", &self.consent_version)
            .finish()
    }
}

/// Placeholder printed instead of digests and IPs by the hand-written `Debug`s.
const REDACTED: &str = "<redacted>";

/// The client a device session was issued to (`user_sessions.client`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionClient {
    /// Browser (cookie `46hz_session`).
    Web,
    /// Native MAUI app on Android (`Authorization: Bearer`). The Windows app
    /// sent `maui` too before it said `winui`.
    Maui,
    /// Native WinUI 3 app on Windows (`Authorization: Bearer`).
    Winui,
    /// Anything else (CLI, legacy single-session rows, tests).
    Other,
}

impl SessionClient {
    pub const ALL: &'static [SessionClient] = &[
        SessionClient::Web,
        SessionClient::Maui,
        SessionClient::Winui,
        SessionClient::Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            SessionClient::Web => "web",
            SessionClient::Maui => "maui",
            SessionClient::Winui => "winui",
            SessionClient::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == value)
    }
}

impl std::str::FromStr for SessionClient {
    type Err = crate::error::StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| crate::error::StorageError::validation("client", "enum"))
    }
}

/// One device session. Only the SHA-256 digest of the opaque token is stored
/// (and `Debug` redacts even that: the digest is the lookup key).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSession {
    pub token_hash: String,
    pub user_id: String,
    pub client: SessionClient,
    pub created_at: DateTime<Utc>,
    /// Refreshed by [`StorageEngine::resolve_session`] at most once per
    /// [`SESSION_TOUCH_INTERVAL_SECONDS`].
    pub last_seen_at: DateTime<Utc>,
}

impl std::fmt::Debug for UserSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserSession")
            .field("token_hash", &REDACTED)
            .field("user_id", &self.user_id)
            .field("client", &self.client)
            .field("created_at", &self.created_at)
            .field("last_seen_at", &self.last_seen_at)
            .finish()
    }
}

/// `user_sessions.last_seen_at` is rewritten at most this often per session.
pub const SESSION_TOUCH_INTERVAL_SECONDS: i64 = 60;

/// Counts of one user's own letters, replies, and passage comments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserActivityCounts {
    pub letters: i64,
    pub replies: i64,
    pub comments: i64,
}

/// A browser that takes alerts for a staff account
/// (`staff_push_subscriptions`).
#[derive(Clone, PartialEq, Eq)]
pub struct NewStaffPushSubscription {
    /// SHA-256 digest of the push address.
    pub id: String,
    pub account_id: String,
    /// The address and the browser's keys, sealed by the server.
    pub sealed: String,
    pub locale: String,
}

impl std::fmt::Debug for NewStaffPushSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewStaffPushSubscription")
            .field("account_id", &self.account_id)
            .finish_non_exhaustive()
    }
}

/// A browser to alert, with what decides whether its account may be told.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffPushRecipient {
    pub id: String,
    pub account_id: String,
    pub sealed: String,
    pub locale: String,
    pub role: StaffRole,
    pub dev_seeded: bool,
}

impl std::fmt::Debug for StaffPushRecipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffPushRecipient")
            .field("account_id", &self.account_id)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// The connection behind a sign-in with the code alone. Both are keyed digests
/// the server makes: storage never sees the browser's id or the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffCodeTry {
    pub device_id: String,
    pub address_id: String,
}

/// A try that was let through ([`StorageEngine::begin_staff_code_try`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffCodeTryBegun {
    /// Takes it back when its code was right.
    pub id: String,
    /// Who signed in on this browser lately, whoever did last first.
    pub accounts: Vec<String>,
}

/// How many wrong codes of a connection are too many (`staffCodeBan…`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaffCodeLimits {
    /// In a row on one browser.
    pub device: u32,
    /// From one address, on browsers nobody signed in on lately.
    pub address: u32,
    /// Of all of those together, whatever the address; and on the browsers of
    /// one account.
    pub total: u32,
    /// Wrong codes and sign-ins at or before this time no longer count.
    pub since: DateTime<Utc>,
}

/// Why a connection has to give the three words before it may sign in with
/// the code alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffCodeBan {
    /// Too many wrong codes in a row on this browser.
    Device,
    /// Too many from this address.
    Address,
    /// Too many from everywhere: nobody unknown gets another guess.
    Total,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffCodeBanKind {
    Address,
    Device,
    /// The browsers of a staff member, who signed in and mistyped too often:
    /// they count as unknown.
    Account,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffCodeBanEntry {
    pub kind: StaffCodeBanKind,
    /// The digest of the address or browser, or the account's id.
    pub id: String,
    pub wrong: i64,
    pub last_at: DateTime<Utc>,
}

/// What is banned now (`staff_wrong_codes`), newest first within each kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaffCodeBans {
    /// Wrong codes nobody is known to be behind, from everywhere.
    pub wrong: i64,
    pub entries: Vec<StaffCodeBanEntry>,
}

/// What the calls to the external AI provider used in one calendar month
/// (`ai_usage_months`): numbers only, never who caused a call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiUsageMonth {
    /// `YYYY-MM` (UTC, the month providers bill).
    pub month: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Millionths of a US dollar, at the prices of the settings when each
    /// call was made.
    pub cost_micro_usd: i64,
}

/// The idle state of one staff token (`staff_sessions`): when its holder was
/// last active and since when it is locked. The token itself is signed and
/// checked elsewhere; a token without a row counts as locked. `Debug` redacts
/// the digest.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffSessionState {
    /// SHA-256 hex digest of the signed token.
    pub token_digest: String,
    pub account_id: String,
    /// When the token itself ends (the row is purged then).
    pub expires_at: DateTime<Utc>,
    pub last_active_at: DateTime<Utc>,
    pub locked_at: Option<DateTime<Utc>>,
}

impl StaffSessionState {
    /// Whether the session is locked at `now`: locked by hand or by a page,
    /// or left alone for `idle` or longer.
    pub fn is_locked(&self, idle: chrono::Duration, now: DateTime<Utc>) -> bool {
        self.locked_at.is_some() || now - self.last_active_at >= idle
    }
}

impl std::fmt::Debug for StaffSessionState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffSessionState")
            .field("token_digest", &REDACTED)
            .field("account_id", &self.account_id)
            .field("expires_at", &self.expires_at)
            .field("last_active_at", &self.last_active_at)
            .field("locked_at", &self.locked_at)
            .finish()
    }
}

/// A logged-out staff token (`staff_token_revocations`): the SHA-256 hex
/// digest of the signed token, dead until its own expiry. `Debug` redacts the
/// digest.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffTokenRevocation {
    pub token_digest: String,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for StaffTokenRevocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffTokenRevocation")
            .field("token_digest", &REDACTED)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Debug, Clone, Default)]
pub struct PreferencesPatch {
    pub language: Option<String>,
    pub theme_preference: Option<String>,
    pub preferred_reply_type: Option<ReplyType>,
}

/// Receipt-time sealed original text (`46hz-raw-v1`), carried on a letter,
/// reply or passage comment row. `Debug` shows the sealed value's size only.
#[derive(Clone, PartialEq, Eq)]
pub struct RawSealData {
    pub state: RawSealState,
    /// ASCII-armored `46hz-seal-v4` envelope carrying `46hz-raw-v1`, when `state == SEALED`.
    pub sealed: Option<String>,
    /// Fingerprint of the server signing key that signed `sealed`.
    pub signer: Option<String>,
    /// Fingerprints of the keys `sealed` is encrypted to.
    pub recipients: Vec<String>,
}

impl Default for RawSealData {
    fn default() -> Self {
        Self {
            state: RawSealState::NoKey,
            sealed: None,
            signer: None,
            recipients: Vec::new(),
        }
    }
}

impl std::fmt::Debug for RawSealData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawSealData")
            .field("state", &self.state)
            .field("sealed", &self.sealed.as_ref().map(String::len))
            .field("signer", &self.signer)
            .field("recipients", &self.recipients.len())
            .finish()
    }
}

/// Counts of rows whose original text has not been sealed to `46hz-raw-v1` yet
/// (`raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsealedRawCounts {
    pub letters: i64,
    pub replies: i64,
    pub comments: i64,
}

impl UnsealedRawCounts {
    pub fn total(&self) -> i64 {
        self.letters + self.replies + self.comments
    }
}

/// One existing letter row read by `hz-server seal-existing`. `Debug` hides its text.
#[derive(Clone, PartialEq, Eq)]
pub struct UnsealedRawLetter {
    pub id: String,
    pub language: String,
    pub raw_text: String,
    pub processed_text: String,
}

impl std::fmt::Debug for UnsealedRawLetter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnsealedRawLetter")
            .field("id", &self.id)
            .field("language", &self.language)
            .field("raw_text", &REDACTED)
            .field("processed_text", &REDACTED)
            .finish()
    }
}

/// One existing reply row read by `hz-server seal-existing`. `Debug` hides its text.
#[derive(Clone, PartialEq, Eq)]
pub struct UnsealedRawReply {
    pub id: String,
    pub letter_language: String,
    pub raw_text: String,
    pub coached_text: String,
    /// True for a staff-authored counselor reply (kept unmasked as written).
    pub from_counselor: bool,
}

impl std::fmt::Debug for UnsealedRawReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnsealedRawReply")
            .field("id", &self.id)
            .field("letter_language", &self.letter_language)
            .field("raw_text", &REDACTED)
            .field("coached_text", &REDACTED)
            .field("from_counselor", &self.from_counselor)
            .finish()
    }
}

/// One existing passage comment row read by `hz-server seal-existing`. `Debug` hides its text.
#[derive(Clone, PartialEq, Eq)]
pub struct UnsealedRawComment {
    pub id: String,
    pub letter_language: String,
    pub selected_text: String,
    pub content: String,
}

impl std::fmt::Debug for UnsealedRawComment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnsealedRawComment")
            .field("id", &self.id)
            .field("letter_language", &self.letter_language)
            .field("selected_text", &REDACTED)
            .field("content", &REDACTED)
            .finish()
    }
}

/// Upgrade write for one letter row (`hz-server seal-existing`). `Debug` hides texts.
#[derive(Clone)]
pub struct ApplySealedRawLetter {
    pub id: String,
    pub raw_text: String,
    pub processed_text: String,
    pub raw_seal: RawSealData,
    pub mask_state: MaskState,
    pub pending_text: Option<String>,
}

impl std::fmt::Debug for ApplySealedRawLetter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplySealedRawLetter")
            .field("id", &self.id)
            .field("raw_text", &REDACTED)
            .field("processed_text", &REDACTED)
            .field("raw_seal", &self.raw_seal)
            .field("mask_state", &self.mask_state)
            .field("pending_text", &self.pending_text.as_ref().map(String::len))
            .finish()
    }
}

/// Upgrade write for one reply row (`hz-server seal-existing`). `Debug` hides texts.
#[derive(Clone)]
pub struct ApplySealedRawReply {
    pub id: String,
    pub raw_text: String,
    pub coached_text: String,
    pub raw_seal: RawSealData,
    pub mask_state: MaskState,
    pub pending_text: Option<String>,
}

impl std::fmt::Debug for ApplySealedRawReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplySealedRawReply")
            .field("id", &self.id)
            .field("raw_text", &REDACTED)
            .field("coached_text", &REDACTED)
            .field("raw_seal", &self.raw_seal)
            .field("mask_state", &self.mask_state)
            .field("pending_text", &self.pending_text.as_ref().map(String::len))
            .finish()
    }
}

/// Upgrade write for one comment row (`hz-server seal-existing`). `Debug` hides texts.
#[derive(Clone)]
pub struct ApplySealedRawComment {
    pub id: String,
    pub selected_text: String,
    pub content: String,
    pub raw_seal: RawSealData,
    pub mask_state: MaskState,
    pub pending_text: Option<String>,
}

impl std::fmt::Debug for ApplySealedRawComment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplySealedRawComment")
            .field("id", &self.id)
            .field("selected_text", &REDACTED)
            .field("content", &REDACTED)
            .field("raw_seal", &self.raw_seal)
            .field("mask_state", &self.mask_state)
            .field("pending_text", &self.pending_text.as_ref().map(String::len))
            .finish()
    }
}

/// Counts of rows waiting for the local PII masking model (`mask_state = 'PENDING'`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMaskingCounts {
    pub letters: i64,
    pub replies: i64,
    pub comments: i64,
}

impl PendingMaskingCounts {
    pub fn total(&self) -> i64 {
        self.letters + self.replies + self.comments
    }
}

/// What waits for the local PII masking model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PendingMaskingKind {
    Letter,
    Reply,
    Comment,
}

/// One place in the pending-masking queue: which row, never its text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PendingMaskingItem {
    pub kind: PendingMaskingKind,
    pub id: String,
    /// A sent letter or a reply that reads as a crisis.
    pub crisis: bool,
    /// Another value is another text: a draft changes when its writer sends it.
    pub updated_at: DateTime<Utc>,
}

/// One letter row waiting in the pending-masking queue (`mask_state = 'PENDING'`).
/// `Debug` hides the encrypted payload.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingMaskingLetter {
    pub id: String,
    pub author_id: String,
    pub status: LetterStatus,
    pub pool: LetterPool,
    pub risk_level: RiskLevel,
    pub language: String,
    pub pending_text: Option<String>,
}

impl std::fmt::Debug for PendingMaskingLetter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingMaskingLetter")
            .field("id", &self.id)
            .field("author_id", &self.author_id)
            .field("status", &self.status)
            .field("pool", &self.pool)
            .field("risk_level", &self.risk_level)
            .field("language", &self.language)
            .field("pending_text", &self.pending_text.as_ref().map(String::len))
            .finish()
    }
}

/// One reply row waiting in the pending-masking queue (`mask_state = 'PENDING'`).
/// `Debug` hides the encrypted payload.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingMaskingReply {
    pub id: String,
    pub letter_id: String,
    pub responder_id: String,
    pub status: ReplyStatus,
    pub risk_level: Option<RiskLevel>,
    pub letter_language: String,
    pub pending_text: Option<String>,
}

impl std::fmt::Debug for PendingMaskingReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingMaskingReply")
            .field("id", &self.id)
            .field("letter_id", &self.letter_id)
            .field("responder_id", &self.responder_id)
            .field("status", &self.status)
            .field("risk_level", &self.risk_level)
            .field("letter_language", &self.letter_language)
            .field("pending_text", &self.pending_text.as_ref().map(String::len))
            .finish()
    }
}

/// One passage comment row waiting in the pending-masking queue (`mask_state = 'PENDING'`).
/// `Debug` hides the encrypted payload.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingMaskingComment {
    pub id: String,
    pub letter_id: String,
    pub letter_language: String,
    pub pending_text: Option<String>,
}

impl std::fmt::Debug for PendingMaskingComment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingMaskingComment")
            .field("id", &self.id)
            .field("letter_id", &self.letter_id)
            .field("letter_language", &self.letter_language)
            .field("pending_text", &self.pending_text.as_ref().map(String::len))
            .finish()
    }
}

/// Completion write for one pending-masking letter. `Debug` hides texts.
#[derive(Clone)]
pub struct CompletePendingLetter {
    pub id: String,
    /// The encrypted text (`pending_text`) that was masked. A row that holds
    /// another one by now stays as it is: its writer changed the draft and sent
    /// it while the old text was being masked.
    pub masked_from: String,
    pub raw_text: String,
    pub processed_text: String,
    pub risk_level: RiskLevel,
}

impl std::fmt::Debug for CompletePendingLetter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletePendingLetter")
            .field("id", &self.id)
            .field("raw_text", &REDACTED)
            .field("processed_text", &REDACTED)
            .field("risk_level", &self.risk_level)
            .finish()
    }
}

/// Completion write for one pending-masking reply. `Debug` hides texts.
#[derive(Clone)]
pub struct CompletePendingReply {
    pub id: String,
    pub raw_text: String,
    pub coached_text: String,
    pub risk_level: RiskLevel,
}

impl std::fmt::Debug for CompletePendingReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletePendingReply")
            .field("id", &self.id)
            .field("raw_text", &REDACTED)
            .field("coached_text", &REDACTED)
            .field("risk_level", &self.risk_level)
            .finish()
    }
}

/// Write input for caching an AI translation (`content_translations`).
/// `Debug` hides `translated_text`.
#[derive(Clone, PartialEq, Eq)]
pub struct NewContentTranslation {
    pub target_type: TranslationTargetType,
    pub target_id: String,
    pub target_locale: String,
    pub source_locale: Option<String>,
    pub source_hash: String,
    pub translated_text: String,
    pub model: String,
}

impl std::fmt::Debug for NewContentTranslation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewContentTranslation")
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("target_locale", &self.target_locale)
            .field("source_locale", &self.source_locale)
            .field("source_hash", &self.source_hash)
            .field("translated_text", &REDACTED)
            .field("model", &self.model)
            .finish()
    }
}

/// Completion write for one pending-masking passage comment. `Debug` hides texts.
#[derive(Clone)]
pub struct CompletePendingComment {
    pub id: String,
    pub selected_text: String,
    pub content: String,
}

impl std::fmt::Debug for CompletePendingComment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletePendingComment")
            .field("id", &self.id)
            .field("selected_text", &REDACTED)
            .field("content", &REDACTED)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct NewDraft {
    /// Chosen by the caller when a `46hz-raw-v1` seal binds this letter id before insert;
    /// `None` lets storage generate a fresh id.
    pub letter_id: Option<String>,
    pub author_id: String,
    pub raw_text: String,
    pub processed_text: String,
    /// Tags are stored trimmed, without blanks and lowercased (Unicode).
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    pub language: String,
    pub max_replies: i32,
    /// Receipt-time `46hz-raw-v1` seal of the original text.
    pub raw_seal: RawSealData,
    /// Masking state (`FULL` normally, `PENDING` when waiting for the local PII model).
    pub mask_state: MaskState,
    /// Encrypted rule-masked payload while `mask_state == PENDING`.
    pub pending_text: Option<String>,
}

/// Final submission of a DRAFT. The caller has already re-screened edited text;
/// the engine applies `routing::letter_routing(risk_level)` and writes
/// `SUBMITTED` / `SAFETY_ROUTED`.
#[derive(Debug, Clone)]
pub struct ConfirmDraft {
    pub author_id: String,
    pub letter_id: String,
    /// Updated masked `raw_text` when confirming a `PENDING` draft whose masking
    /// completed at confirm time (`None` keeps the draft's `raw_text`).
    pub raw_text: Option<String>,
    pub processed_text: String,
    pub risk_level: RiskLevel,
    /// Written in the same transaction (target: this letter).
    pub origin: NewOriginRecord,
    /// `46hz-raw-v1` seal of the edited text when the author edited the draft at confirm time.
    pub edit_sealed: Option<String>,
    /// Updated masking state when the draft was edited (`None` keeps the draft's state).
    pub mask_state: Option<MaskState>,
    /// Updated encrypted pending text when `mask_state` is `Some(MaskState::Pending)`.
    pub pending_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SubmitReply {
    /// Chosen by the caller: the sealed origin names it before the insert.
    pub reply_id: String,
    pub letter_id: String,
    pub responder_id: String,
    pub raw_text: String,
    /// The delivered body, already masked by the PII masker.
    pub coached_text: String,
    /// The automatic screen's result. The engine stores it and applies
    /// `routing::reply_routing`: HIGH and BLOCKED escalate the origin to
    /// troubling and write `SAFETY_ROUTED`; BLOCKED is stored `REJECTED`.
    pub risk_level: RiskLevel,
    /// Written in the same transaction (target: this reply).
    pub origin: NewOriginRecord,
    /// Receipt-time `46hz-raw-v1` seal of the original reply (and coached text).
    pub raw_seal: RawSealData,
    pub mask_state: MaskState,
    pub pending_text: Option<String>,
}

/// The origin record written with a confirmed letter, a submitted reply or a
/// passage comment. The network origin itself, and the exact device model and
/// OS the client reported, are only inside `sealed` (crate `hz-seal`); the
/// clear fields are coarse. `Debug` shows the sealed value's size only.
#[derive(Clone, PartialEq, Eq)]
pub struct NewOriginRecord {
    pub id: String,
    pub user_id: String,
    /// Whole seconds: it must equal the time inside the sealed binding.
    pub collected_at: DateTime<Utc>,
    pub client: SessionClient,
    /// The OS family of what the client reported (self-reported; `None` when
    /// nothing was). The exact model and OS are only inside `sealed`.
    pub os_family: Option<OsFamily>,
    pub seal_state: SealState,
    /// ASCII-armored `46hz-seal-v4` envelope, when `seal_state` is `SEALED`.
    pub sealed: Option<String>,
    /// Fingerprint of the server signing key that signed `sealed`.
    pub seal_signer: Option<String>,
    /// Fingerprints of the keys `sealed` is encrypted to.
    pub seal_recipients: Vec<String>,
    /// SHA-256 (lowercase hex) of the text stored as the delivered body.
    pub content_sha256: String,
}

impl std::fmt::Debug for NewOriginRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewOriginRecord")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("collected_at", &self.collected_at)
            .field("client", &self.client)
            .field("os_family", &self.os_family)
            .field("seal_state", &self.seal_state)
            .field("sealed", &self.sealed.as_ref().map(String::len))
            .field("seal_signer", &self.seal_signer)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct SubmitFeedback {
    pub reply_id: String,
    pub from_user_id: String,
    pub felt_understood: bool,
    pub helpful: bool,
    pub too_judgmental: bool,
    pub too_much_advice: bool,
    pub report_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewComment {
    /// Chosen by the caller: the sealed origin names it before the insert.
    pub comment_id: String,
    pub letter_id: String,
    pub author_id: String,
    pub selected_text: String,
    pub content: String,
    /// Comments one person may leave on this letter (the live
    /// `commentMaxPerUser`); an author already holding this many there is refused
    /// ([`StorageError::CommentLimitReached`](crate::StorageError::CommentLimitReached)).
    pub max_per_user: u32,
    /// Written in the same transaction (target: this comment).
    pub origin: NewOriginRecord,
    /// Receipt-time `46hz-raw-v1` seal of the original comment and passage.
    pub raw_seal: RawSealData,
    pub mask_state: MaskState,
    pub pending_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ModerateLetter {
    pub letter_id: String,
    pub status: LetterStatus,
    pub risk_level: RiskLevel,
    pub reason: Option<String>,
    pub actor: StaffActor,
}

#[derive(Debug, Clone)]
pub struct RestoreBlockedLetter {
    pub letter_id: String,
    /// `NORMAL`, or `SENSITIVE` for a counselor-pool letter only.
    pub risk_level: RiskLevel,
    pub reason: Option<String>,
    pub actor: StaffActor,
}

/// Undoes the automatic screen's rejection of a reply
/// ([`StorageEngine::restore_blocked_reply`]).
#[derive(Debug, Clone)]
pub struct RestoreBlockedReply {
    pub reply_id: String,
    /// `NORMAL` or `SENSITIVE`.
    pub risk_level: RiskLevel,
    /// Why the screen was wrong. Required.
    pub reason: String,
    pub actor: StaffActor,
}

/// Staff set a person's trust score ([`StorageEngine::correct_trust_score`]).
#[derive(Debug, Clone)]
pub struct CorrectTrustScore {
    pub user_id: String,
    /// `TRUST_MIN..=TRUST_MAX`.
    pub trust_score: i32,
    /// Required.
    pub reason: String,
    pub actor: StaffActor,
}

/// A person's trust score before and after a correction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorrectedTrustScore {
    pub previous: i32,
    pub current: i32,
}

#[derive(Debug, Clone)]
pub struct OverrideLetterRisk {
    pub letter_id: String,
    pub risk_level: RiskLevel,
    pub reason: Option<String>,
    pub actor: StaffActor,
}

#[derive(Debug, Clone)]
pub struct ModerateReply {
    pub reply_id: String,
    pub status: ReplyStatus,
    /// A new risk for the reply, stored and recorded in the audit event
    /// (`STATUS/RISK`). Approving a reply whose risk is HIGH needs NORMAL or
    /// SENSITIVE here; no reply is approved at HIGH or BLOCKED
    /// (`ValidationFailed` `riskLevel: required`).
    pub risk_level: Option<RiskLevel>,
    pub reason: Option<String>,
    pub actor: StaffActor,
}

#[derive(Debug, Clone)]
pub struct SupportResourceInput {
    /// `None` creates a new resource.
    pub id: Option<String>,
    pub title: String,
    pub description: String,
    /// `KR` | `CN` only.
    pub region: String,
    pub language: String,
    pub url: Option<String>,
    pub phone: Option<String>,
    pub active: bool,
}

/// Audit row written together with a settings save.
#[derive(Debug, Clone)]
pub struct SettingsAudit {
    pub action: String,
    pub reason: String,
    pub previous_status: String,
    pub new_status: String,
    pub actor: StaffActor,
}

// ───────────────────────── personal staff accounts ─────────────────────────

/// A personal staff account (`staff_accounts`). Staff sign in with a
/// generated three-word passphrase; only its keyed PBKDF2 digest is stored.
/// `Debug` redacts the digest (only its presence is shown).
#[derive(Clone, PartialEq, Eq)]
pub struct StaffAccount {
    pub id: String,
    /// The account's handle (server console, staff list, records), never
    /// typed at sign-in. Normalized by `hz_core::staff::normalize_login_id`.
    pub login_id: String,
    pub display_name: String,
    pub role: StaffRole,
    pub status: StaffAccountStatus,
    /// `hz_core::staff::passphrase_digest` of the three words (hex), unique:
    /// sign-in looks the account up by it. `None` when no words are stored
    /// (for example a development account a production start emptied, or an
    /// account upgraded from passkeys before a reset).
    pub passphrase_digest: Option<String>,
    /// The PBKDF2 iteration count the digest was computed with.
    pub passphrase_iterations: Option<i64>,
    /// When newly issued or reset words expire if never used to sign in
    /// (`staffEnrollmentDays` after they were issued); `None` once used to
    /// sign in, rotated by the holder, for a development account, or when no
    /// words are stored.
    pub enrollment_expires_at: Option<DateTime<Utc>>,
    /// Bumped by every change that must end the account's live sessions
    /// (a passphrase rotation, a reset, a role or status change).
    pub credential_version: i64,
    /// Created automatically by a development server and still holding its
    /// public words (cleared by a reset or own rotation). A production start
    /// disables it and erases its words.
    pub dev_seeded: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
    /// The account that created it; `None` for the server console.
    pub created_by: Option<String>,
    /// The representative's account: the only one that may receive requests
    /// from authorities (and only while it is an ACTIVE ADMIN). Set and
    /// cleared from the server console
    /// ([`StorageEngine::set_staff_representative`]); at most one account
    /// carries it.
    pub is_representative: bool,
    /// The holder's authenticator app; `None` until they register one at
    /// their first sign-in, and again after a reset.
    pub authenticator: Option<StaffAuthenticator>,
}

/// The authenticator app of a staff account as stored. `Debug` redacts the
/// secret.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffAuthenticator {
    /// The secret shared with the app, sealed by the server (`enc:v1:...`);
    /// it never reaches storage in clear.
    pub secret: String,
    pub enabled_at: DateTime<Utc>,
    /// The thirty-second step of the last accepted code: only a later one is
    /// accepted.
    pub last_step: i64,
}

impl std::fmt::Debug for StaffAuthenticator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffAuthenticator")
            .field("secret", &REDACTED)
            .field("enabled_at", &self.enabled_at)
            .finish_non_exhaustive()
    }
}

impl StaffAccount {
    /// Whether this account may receive requests from authorities right now:
    /// marked as the representative's, ADMIN and ACTIVE.
    pub fn may_receive_requests(&self) -> bool {
        self.is_representative && self.role == StaffRole::Admin && self.is_active()
    }

    /// This account as the one a register entry names.
    pub fn register_actor(&self) -> RegisterActor {
        RegisterActor {
            account_id: self.id.clone(),
            login_id: self.login_id.clone(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.status == StaffAccountStatus::Active
    }

    /// Whether three-word passphrase digest is stored (it may have expired if
    /// never used).
    pub fn has_passphrase(&self) -> bool {
        self.passphrase_digest.is_some()
    }

    /// Whether the stored initial or reset words have expired without a first
    /// sign-in at `now`.
    pub fn words_expired(&self, now: DateTime<Utc>) -> bool {
        self.has_passphrase() && self.enrollment_expires_at.is_some_and(|until| until <= now)
    }

    /// Newly issued or reset words that have not signed in yet.
    pub fn enrollment_pending(&self) -> bool {
        self.has_passphrase() && self.enrollment_expires_at.is_some()
    }

    /// Whether the account holds valid words at `now`: stored words with
    /// either no expiry (already used to sign in, rotated by the holder, or a
    /// development account) or an expiry after `now`. Without this, an admin
    /// or the server console resets the account first.
    pub fn has_credential(&self, now: DateTime<Utc>) -> bool {
        self.has_passphrase() && !self.words_expired(now)
    }

    /// This account as the actor of an audited action.
    pub fn actor(&self) -> StaffActor {
        StaffActor::new(self.role, self.id.clone())
    }
}

impl std::fmt::Debug for StaffAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffAccount")
            .field("id", &self.id)
            .field("login_id", &self.login_id)
            .field("display_name", &self.display_name)
            .field("role", &self.role)
            .field("status", &self.status)
            .field(
                "passphrase_digest",
                &hz_core::redacted_presence(&self.passphrase_digest),
            )
            .field("passphrase_iterations", &self.passphrase_iterations)
            .field("enrollment_expires_at", &self.enrollment_expires_at)
            .field("credential_version", &self.credential_version)
            .field("dev_seeded", &self.dev_seeded)
            .field("is_representative", &self.is_representative)
            .field("authenticator", &self.authenticator.is_some())
            .finish_non_exhaustive()
    }
}

/// Three-word passphrase as stored: its digest
/// (`hz_core::staff::passphrase_digest`) and the iteration count it was
/// computed with. The words themselves never reach storage. `Debug`
/// redacts the digest.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffPassphrase {
    pub digest: String,
    pub iterations: u32,
}

impl std::fmt::Debug for StaffPassphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffPassphrase")
            .field("digest", &REDACTED)
            .field("iterations", &self.iterations)
            .finish()
    }
}

/// A new account: ACTIVE at once, holding its initial three words (expiring
/// at `enrollment_expires_at` unless used to sign in, or `None` for a
/// development account).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStaffAccount {
    /// Already normalized.
    pub login_id: String,
    pub display_name: String,
    pub role: StaffRole,
    pub passphrase: StaffPassphrase,
    /// `Some(now + staffEnrollmentDays)` for normal accounts; `None` for
    /// development accounts.
    pub enrollment_expires_at: Option<DateTime<Utc>>,
    pub dev_seeded: bool,
}

/// `PATCH /admin/staff/{id}`: `None` keeps a field. Enabling an account that
/// holds no working three-word passphrase is refused (`Validation`,
/// `status` / `needs_reset`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaffAccountUpdate {
    pub display_name: Option<String>,
    pub role: Option<StaffRole>,
    pub status: Option<StaffAccountStatus>,
}

/// How the second step of a staff sign-in was proven. `Debug` redacts the
/// secret.
#[derive(Clone, PartialEq, Eq)]
pub enum StaffCodeUse {
    /// No code was asked for: only a development account signs in without
    /// one, and it has no app.
    NotAsked,
    /// The code of `step` from the app the account has.
    Registered { step: i64 },
    /// The first code of a new app, whose sealed secret is stored with it.
    /// Refused when the account has an app by now.
    NewApp { secret: String, step: i64 },
}

impl std::fmt::Debug for StaffCodeUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAsked => "NotAsked",
            Self::Registered { .. } => "Registered",
            Self::NewApp { .. } => "NewApp",
        })
    }
}

/// A verified staff sign-in, re-checked inside its write: the account
/// version the sign-in read, plus an optional upgraded digest when the
/// configured PBKDF2 iteration count changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffLoginSuccess {
    /// `credential_version` of the account row the sign-in read: the
    /// success is refused when the row has moved on (a rotation, a reset, or
    /// a role or status change in between).
    pub credential_version: i64,
    /// Upgraded digest computed at the current PBKDF2 iteration count when
    /// the stored digest used an older count.
    pub upgraded_passphrase: Option<StaffPassphrase>,
    /// The authenticator code that completed the sign-in.
    pub code: StaffCodeUse,
}

/// One `staff_account_events` row: no secret and no client address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccountEvent {
    pub id: String,
    pub account_id: String,
    pub action: StaffEventAction,
    /// The account that acted; `None` for the server console or the system.
    pub actor_id: Option<String>,
    /// Non-secret detail: `MODERATOR->ADMIN` for a role change,
    /// `<old name>-><new name>` for a rename, the role for `CREATED`.
    pub detail: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// The order of a staff list of letters or replies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AdminListOrder {
    #[default]
    NewestFirst,
    OldestFirst,
    /// What waits for a person comes first: letters and replies the screen
    /// found HIGH (or BLOCKED) that no staff member has decided on, then the
    /// other PENDING ones, each with the longest wait on top; everything
    /// already decided follows, newest first.
    AttentionFirst,
}

/// A staff letter list narrowed to one kind of letter that needs a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LetterAttention {
    /// HIGH or BLOCKED, confirmed by its writer, and without any staff
    /// decision yet (saving a decision that changes nothing counts as one).
    Unreviewed,
    /// APPROVED in the peer pool at a risk peers never see: its writer waits
    /// for replies that cannot come.
    Withheld,
}

#[derive(Debug, Clone, Default)]
pub struct AdminLetterQuery {
    /// The pool listed: `None` is the peer pool (the moderation queues leave
    /// the counselor pool out unless asked for it).
    pub pool: Option<LetterPool>,
    pub status: Option<LetterStatus>,
    pub risk_level: Option<RiskLevel>,
    /// Lowercased emotion tag that must be present.
    pub emotion_tag: Option<String>,
    /// Inclusive lower / exclusive upper bound on `created_at` (the API
    /// computes local-day boundaries).
    pub created_from: Option<DateTime<Utc>>,
    pub created_to: Option<DateTime<Utc>>,
    /// Only the letters that need a person in this way (`None`: no filter).
    pub attention: Option<LetterAttention>,
    pub order: AdminListOrder,
    /// Zero-based page index.
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Default)]
pub struct AdminReplyQuery {
    pub status: Option<ReplyStatus>,
    /// Replies screened at this risk (replies from before screening have
    /// none and match no risk filter).
    pub risk_level: Option<RiskLevel>,
    pub created_from: Option<DateTime<Utc>>,
    pub created_to: Option<DateTime<Utc>>,
    pub order: AdminListOrder,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Default)]
pub struct ModerationLogQuery {
    pub target_type: Option<ModerationTargetType>,
    pub target_id: Option<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportResourceOrder {
    /// Active only; `region ASC, language ASC, title ASC`.
    Public,
    /// All rows; `active DESC, region ASC, title ASC`.
    Admin,
}

// ─────────────────────────── read models ───────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LetterPreview {
    pub id: String,
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    pub max_replies: i32,
    pub language: String,
    pub pool: LetterPool,
    pub mask_state: MaskState,
    pub available_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    /// Author inbox: APPROVED replies already delivered (`delivered_at <= now`).
    pub delivered_reply_count: i64,
    /// Capacity in use: replies with `status != REJECTED`.
    pub active_reply_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentReply {
    pub id: String,
    pub letter_id: String,
    pub status: ReplyStatus,
    pub coached_text: String,
    pub mask_state: MaskState,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub letter_desired_reply_type: ReplyType,
}

/// A delivered reply to one of the viewer's own letters (inbox / MAUI keepsake vault).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceivedReply {
    pub id: String,
    pub letter_id: String,
    pub coached_text: String,
    pub created_at: DateTime<Utc>,
    pub delivered_at: DateTime<Utc>,
    /// The viewer already left feedback on it.
    pub feedback_given: bool,
    /// Written by a counselor (the letter is in the counselor pool).
    pub from_counselor: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailReply {
    pub id: String,
    pub coached_text: String,
    pub status: ReplyStatus,
    pub mask_state: MaskState,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
    /// Written by the viewer.
    pub is_mine: bool,
    /// The viewer (letter author) already left feedback on it.
    pub feedback_given: bool,
    /// The viewer (letter author) already submitted an anonymous satisfaction score.
    pub satisfaction_given: bool,
    /// Written by a counselor (the letter is in the counselor pool).
    pub from_counselor: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailComment {
    pub id: String,
    pub selected_text: String,
    pub content: String,
    pub mask_state: MaskState,
    pub created_at: DateTime<Utc>,
    pub is_mine: bool,
    /// Comment author or letter author.
    pub can_delete: bool,
}

/// `/letters/{id}` for its author or for a responder who replied (any status).
#[derive(Debug, Clone, PartialEq)]
pub struct LetterDetail {
    pub letter: Letter,
    pub viewer_is_author: bool,
    /// Author: APPROVED and delivered. Responder: those plus the viewer's own
    /// reply in any status. Newest first.
    pub replies: Vec<DetailReply>,
    /// Oldest first: the viewer's own comments, the letter author's, and those
    /// of responders whose reply is APPROVED and delivered (`<= now`).
    pub comments: Vec<DetailComment>,
    pub active_reply_count: i64,
    pub delivered_reply_count: i64,
}

/// Peer pool card: never carries `raw_text` or `author_id`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolLetter {
    pub id: String,
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub language: String,
    pub max_replies: i32,
    pub active_reply_count: i64,
    pub available_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    /// The requesting responder currently holds an active lease on it.
    pub held_by_me: bool,
}

/// What a responder may see while composing (`/reply/{id}`, coaching).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyContext {
    pub letter_id: String,
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub language: String,
    pub max_replies: i32,
    pub active_reply_count: i64,
    /// The responder's own active lease, if any.
    pub my_lease: Option<ClaimGrant>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExpandOutcome {
    pub letter: Letter,
    /// False when the letter was already at (or above) the expanded harmonic.
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackOutcome {
    pub feedback_id: String,
    pub responder_trust_score: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminLetterRow {
    pub letter: LetterPreview,
    pub raw_text: String,
    pub author_handle: String,
    pub author_trust_score: i32,
    /// All replies regardless of status.
    pub total_reply_count: i64,
    /// [`LetterAttention::Unreviewed`].
    pub needs_review: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminLetterPage {
    pub rows: Vec<AdminLetterRow>,
    pub total_filtered: i64,
    /// Count per letter status over ALL letters (unfiltered), plus `ALL`.
    pub status_counts: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminReplyRow {
    pub reply: ReplyRow,
    pub letter_processed_text: String,
    pub responder_handle: String,
    pub responder_trust_score: i32,
}

/// Serializable mirror of [`Reply`] for admin views.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRow {
    pub id: String,
    pub letter_id: String,
    pub raw_text: String,
    pub coached_text: String,
    pub status: ReplyStatus,
    /// `None` for a reply submitted before replies were screened.
    pub risk_level: Option<RiskLevel>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminReplyPage {
    pub rows: Vec<AdminReplyRow>,
    pub total_filtered: i64,
    pub status_counts: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdminLetterDetail {
    pub letter: Letter,
    pub author_handle: String,
    pub author_trust_score: i32,
    pub total_reply_count: i64,
    /// [`LetterAttention::Unreviewed`].
    pub needs_review: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdminReplyDetail {
    pub reply: Reply,
    pub letter_processed_text: String,
    pub responder_handle: String,
    pub responder_trust_score: i32,
    /// Staff wrote it (a counselor's reply): there is no trust score to correct.
    pub from_counselor: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserRow {
    pub id: String,
    pub anonymous_handle: String,
    pub trust_score: i32,
    pub suspended_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub letter_count: i64,
    pub reply_count: i64,
    /// The user's most recent origin record (no address: that is sealed).
    pub latest_origin: Option<OriginSummary>,
}

/// What staff may see of an origin record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginSummary {
    pub collected_at: DateTime<Utc>,
    pub client: SessionClient,
    /// The OS family of what the client reported or its User-Agent showed
    /// (self-reported, may be absent or untrue).
    pub os_family: Option<OsFamily>,
    pub seal_state: SealState,
    pub tier: OriginTier,
    pub troubling_since: Option<DateTime<Utc>>,
    pub troubling_reason: Option<String>,
}

/// A stored origin record, complete. `Debug` shows the sealed value's size
/// only.
#[derive(Clone, PartialEq, Eq)]
pub struct OriginRecord {
    pub id: String,
    pub target_type: OriginTargetType,
    pub target_id: String,
    pub user_id: String,
    pub collected_at: DateTime<Utc>,
    pub client: SessionClient,
    pub os_family: Option<OsFamily>,
    pub seal_state: SealState,
    pub sealed: Option<String>,
    pub seal_signer: Option<String>,
    pub seal_recipients: Vec<String>,
    pub content_sha256: String,
    pub tier: OriginTier,
    pub troubling_since: Option<DateTime<Utc>>,
    pub troubling_reason: Option<String>,
}

impl std::fmt::Debug for OriginRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OriginRecord")
            .field("id", &self.id)
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("collected_at", &self.collected_at)
            .field("seal_state", &self.seal_state)
            .field("sealed", &self.sealed.as_ref().map(String::len))
            .field("tier", &self.tier)
            .finish_non_exhaustive()
    }
}

/// How many origin records are in one seal state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginStateCount {
    pub seal_state: SealState,
    /// Collected in the 24 hours before the asked time.
    pub last_24_hours: i64,
    /// Collected in the 30 days before the asked time.
    pub last_30_days: i64,
    /// Every record still stored (ordinary ones are purged after
    /// `originRetentionMonths`).
    pub all_time: i64,
}

/// Counts of the stored origin records, for the operator
/// (`hz-server origin stats`): no record content and no ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginStats {
    /// One entry per [`SealState`], in the order of [`SealState::ALL`], zeros
    /// included.
    pub states: Vec<OriginStateCount>,
    /// When the newest `FAILED` record was collected, if there is one.
    pub newest_failed_at: Option<DateTime<Utc>>,
}

impl OriginStats {
    /// Fills in the seal states `rows` does not name with zeros.
    pub fn from_rows(
        rows: impl IntoIterator<Item = OriginStateCount>,
        newest_failed_at: Option<DateTime<Utc>>,
    ) -> Self {
        let rows: Vec<OriginStateCount> = rows.into_iter().collect();
        let states = SealState::ALL
            .iter()
            .map(|state| {
                rows.iter()
                    .find(|row| row.seal_state == *state)
                    .copied()
                    .unwrap_or(OriginStateCount {
                        seal_state: *state,
                        last_24_hours: 0,
                        last_30_days: 0,
                        all_time: 0,
                    })
            })
            .collect();
        Self {
            states,
            newest_failed_at,
        }
    }

    /// The counts of `state` (zeros when it is not listed).
    pub fn count(&self, state: SealState) -> OriginStateCount {
        self.states
            .iter()
            .find(|row| row.seal_state == state)
            .copied()
            .unwrap_or(OriginStateCount {
                seal_state: state,
                last_24_hours: 0,
                last_30_days: 0,
                all_time: 0,
            })
    }
}

/// Outcome of `StorageEngine::delete_letter_with_seal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteLetterOutcome {
    Ordinary,
    TroublingSealed { item_id: String },
    TroublingNotSealed,
}

/// Attached reply report carried into a `46hz-copy-v3` sealed backup copy.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedCopyReportReason {
    pub reply_id: String,
    pub reason: String,
    pub reported_at: DateTime<Utc>,
}

impl std::fmt::Debug for SealedCopyReportReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedCopyReportReason")
            .field("reply_id", &self.reply_id)
            .field("reason", &"[REDACTED]")
            .field("reported_at", &self.reported_at)
            .finish()
    }
}

/// Plaintext payload handed to `SealCopyFn` by a deletion ONLY for a letter
/// that is `TROUBLING` (or has a reply or comment that is), and for each
/// letter, reply and passage comment an active preservation request covers.
/// In the second case alone, `troubling_reason` is
/// `hz_core::moderation::troubling_reason::PRESERVATION_HOLD` for a letter and
/// `…_REPLY` or `…_COMMENT` for a reply or comment, whose copy has its own id
/// and an empty `raw_text`. Storage never retains this input.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedCopyInput {
    pub item_id: String,
    pub target_type: SealedCopyTargetType,
    pub letter_id: String,
    pub user_id: String,
    pub troubling_since: DateTime<Utc>,
    pub troubling_reason: String,
    pub raw_text: String,
    pub processed_text: Option<String>,
    pub report_reasons: Vec<SealedCopyReportReason>,
    /// The reply this is the copy of (empty otherwise).
    pub replies: Vec<SealedCopyReply>,
    /// The passage comment this is the copy of (empty otherwise).
    pub comments: Vec<SealedCopyComment>,
    /// Receipt-time `46hz-raw-v1` seal of the letter's original text, carried
    /// verbatim into both `sealed_items.raw_sealed` and the `46hz-copy-v4` payload.
    pub raw_sealed: Option<String>,
    /// Receipt-time `46hz-raw-v1` seal of the letter's confirm-time edited text, if any.
    pub edit_sealed: Option<String>,
}

/// A reply kept in a sealed copy because a preservation request covers it.
/// `Debug` hides its text.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedCopyReply {
    pub reply_id: String,
    pub raw_text: String,
    pub coached_text: String,
    /// Whole seconds.
    pub created_at: DateTime<Utc>,
    /// Receipt-time `46hz-raw-v1` seal of the original reply, if present.
    pub raw_sealed: Option<String>,
}

impl std::fmt::Debug for SealedCopyReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedCopyReply")
            .field("reply_id", &self.reply_id)
            .field("raw_text", &"[REDACTED]")
            .field("coached_text", &"[REDACTED]")
            .field("created_at", &self.created_at)
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .finish()
    }
}

/// A passage comment kept in a sealed copy because a preservation request
/// covers it. `Debug` hides its text.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedCopyComment {
    pub comment_id: String,
    pub selected_text: String,
    pub content: String,
    /// Whole seconds.
    pub created_at: DateTime<Utc>,
    /// Receipt-time `46hz-raw-v1` seal of the original comment, if present.
    pub raw_sealed: Option<String>,
}

impl std::fmt::Debug for SealedCopyComment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedCopyComment")
            .field("comment_id", &self.comment_id)
            .field("selected_text", &"[REDACTED]")
            .field("content", &"[REDACTED]")
            .field("created_at", &self.created_at)
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .finish()
    }
}

impl std::fmt::Debug for SealedCopyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedCopyInput")
            .field("item_id", &self.item_id)
            .field("target_type", &self.target_type)
            .field("letter_id", &self.letter_id)
            .field("user_id", &self.user_id)
            .field("troubling_since", &self.troubling_since)
            .field("troubling_reason", &self.troubling_reason)
            .field("raw_text", &"[REDACTED]")
            .field(
                "processed_text",
                &self.processed_text.as_ref().map(|_| "[REDACTED]"),
            )
            .field("report_reasons_count", &self.report_reasons.len())
            .field("replies_count", &self.replies.len())
            .field("comments_count", &self.comments.len())
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .field("edit_sealed", &self.edit_sealed.as_ref().map(String::len))
            .finish()
    }
}

/// Pure post-quantum v4 sealed copy ready for insertion into `sealed_items`.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedCopyPayload {
    pub sealed: String,
    pub seal_signer: Option<String>,
    pub seal_recipients: Vec<String>,
    pub content_sha256: String,
    /// Receipt-time `46hz-raw-v1` seal moved from `letters.raw_sealed`, if present.
    pub raw_sealed: Option<String>,
}

impl std::fmt::Debug for SealedCopyPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedCopyPayload")
            .field("sealed", &"[REDACTED]")
            .field("seal_signer", &self.seal_signer)
            .field("seal_recipients", &self.seal_recipients)
            .field("content_sha256", &self.content_sha256)
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .finish()
    }
}

/// Caller-provided sealing callback, invoked once for each copy a deletion has
/// to keep. Returning `Ok(None)` (keys absent) or `Err(_)` causes a warning log
/// and deletion without writing that `sealed_items` row.
pub type SealCopyFn =
    Box<dyn Fn(SealedCopyInput) -> Result<Option<SealedCopyPayload>, String> + Send + Sync>;

/// Makes a fresh [`SealCopyFn`] for each letter a daemon deletes (`None`
/// when the server has no seal keys). The server builds it from its origin
/// seal; the storage and scheduler crates never see a key.
pub type SealCopyFactory = std::sync::Arc<dyn Fn() -> Option<SealCopyFn> + Send + Sync>;

/// One letter [`StorageEngine::delete_expired_mailbox_letters`] deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredMailboxLetter {
    pub letter_id: String,
    /// It was in a peer's pool (`APPROVED` and `pool = PEER`), so peers'
    /// views drop it. Never set for a counselor-pool letter: the letter of
    /// someone aged 14 to 17 is never announced on a peer's stream.
    pub was_in_peer_pool: bool,
    /// The letter was troubling and its sealed copy was stored. (A copy kept
    /// only for a preservation request is not reported, as everywhere else.)
    pub troubling_copy_kept: bool,
}

/// What one run of [`StorageEngine::delete_expired_mailbox_letters`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExpiredMailboxDeletion {
    pub deleted: Vec<ExpiredMailboxLetter>,
    /// Letters that needed a sealed copy that could not be made (no seal keys,
    /// or sealing failed): left in place for a later run.
    pub kept_for_seal: u64,
}

/// What deleting a mailbox would take, and what of it stays as a sealed copy
/// ([`StorageEngine::mailbox_contents`]). Never says that a preservation
/// request covers something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MailboxContents {
    /// Letters of the person, unsent drafts included.
    pub letters: i64,
    /// Replies they wrote to other people's letters.
    pub replies: i64,
    /// Passage comments they wrote.
    pub comments: i64,
    /// Letters whose sealed copy stays after the deletion: the ones
    /// [`StorageEngine::letter_retention_info`] calls retained.
    pub retained_letters: i64,
    /// When the last of those copies is deleted.
    pub retained_until: Option<DateTime<Utc>>,
}

/// Who deletes a mailbox ([`StorageEngine::delete_mailbox`]).
#[derive(Debug, Clone, Copy)]
pub enum MailboxDeletion<'a> {
    /// The person themselves.
    Owner,
    /// An admin, on the person's request; `reason` goes into the audit log.
    Staff {
        actor: &'a StaffActor,
        reason: &'a str,
    },
    /// The purge daemon ([`StorageEngine::delete_unused_mailboxes`]).
    Unused,
}

/// What [`StorageEngine::delete_mailbox`] did, for the event bus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeletedMailbox {
    /// Deleted letters that were in a peer's pool (`APPROVED`, `pool = PEER`).
    pub pool_letters: Vec<String>,
    /// Other people's letters the person held a lease on: free again.
    pub released_letters: Vec<String>,
}

/// Staff-safe metadata view of a `sealed_items` row (no ciphertext payload).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealedItemSummary {
    pub id: String,
    pub target_type: SealedCopyTargetType,
    pub letter_id: String,
    pub user_id: String,
    pub troubling_since: DateTime<Utc>,
    pub troubling_reason: String,
    pub seal_signer: Option<String>,
    pub seal_recipients: Vec<String>,
    pub content_sha256: String,
    pub created_at: DateTime<Utc>,
}

/// Full `sealed_items` row (with `sealed` and `raw_sealed` redacted in `Debug`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealedItemRecord {
    pub id: String,
    pub target_type: SealedCopyTargetType,
    pub letter_id: String,
    pub user_id: String,
    pub troubling_since: DateTime<Utc>,
    pub troubling_reason: String,
    pub sealed: String,
    pub seal_signer: Option<String>,
    pub seal_recipients: Vec<String>,
    pub content_sha256: String,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_sealed: Option<String>,
}

impl SealedItemRecord {
    pub fn summary(&self) -> SealedItemSummary {
        SealedItemSummary {
            id: self.id.clone(),
            target_type: self.target_type,
            letter_id: self.letter_id.clone(),
            user_id: self.user_id.clone(),
            troubling_since: self.troubling_since,
            troubling_reason: self.troubling_reason.clone(),
            seal_signer: self.seal_signer.clone(),
            seal_recipients: self.seal_recipients.clone(),
            content_sha256: self.content_sha256.clone(),
            created_at: self.created_at,
        }
    }
}

impl std::fmt::Debug for SealedItemRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedItemRecord")
            .field("id", &self.id)
            .field("target_type", &self.target_type)
            .field("letter_id", &self.letter_id)
            .field("user_id", &self.user_id)
            .field("troubling_since", &self.troubling_since)
            .field("troubling_reason", &self.troubling_reason)
            .field("sealed", &"[REDACTED]")
            .field("seal_signer", &self.seal_signer)
            .field("seal_recipients", &self.seal_recipients)
            .field("content_sha256", &self.content_sha256)
            .field("created_at", &self.created_at)
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .finish()
    }
}

/// What a person may see of one of their own origin records ("my records"):
/// the clear, coarse columns only. The sealed value, its signer and
/// recipients, the content digest and the reason a record became troubling
/// are not part of this type, so no caller can hand them to a user by
/// accident; what is sealed (address, port, User-Agent, exact device model and
/// OS, arrival address) is shown as "sealed, kept until ..." from
/// `seal_state` and [`Self::retained_until`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserOriginRecord {
    pub id: String,
    /// A confirmed letter, a submitted reply or a passage comment.
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// The letter this record belongs to (the letter itself, or the letter
    /// the reply or comment was written on) while the letter, reply or
    /// comment still exists; `None` once it was deleted (the record outlives
    /// it until its own retention ends).
    pub letter_id: Option<String>,
    pub collected_at: DateTime<Utc>,
    pub client: SessionClient,
    /// Self-reported, may be absent.
    pub os_family: Option<OsFamily>,
    pub seal_state: SealState,
    pub tier: OriginTier,
    pub troubling_since: Option<DateTime<Utc>>,
}

impl UserOriginRecord {
    /// Whether the letter, reply or comment the record was written for still
    /// exists.
    pub fn target_exists(&self) -> bool {
        self.letter_id.is_some()
    }

    /// When the scheduler deletes this record, from its tier and the live
    /// retention settings (the rule of `hz_core::OriginTier::retention_until`,
    /// the same one the purge uses). Nothing else decides it here: no
    /// preservation request is read or reflected.
    pub fn retained_until(
        &self,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Option<DateTime<Utc>> {
        self.tier.retention_until(
            self.collected_at,
            self.troubling_since,
            origin_retention_months,
            troubling_retention_months,
        )
    }
}

/// What a person may see of the sealed copy kept of a troubling letter they
/// deleted (`sealed_items`): that it exists and since when. Never the sealed
/// value, its digest or the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSealedCopy {
    pub id: String,
    /// The deleted letter.
    pub letter_id: String,
    pub troubling_since: DateTime<Utc>,
    /// When the letter was deleted and the copy made.
    pub created_at: DateTime<Utc>,
}

impl UserSealedCopy {
    /// When the scheduler deletes the copy: `troublingRetentionMonths` after
    /// `troubling_since`, like a troubling origin record.
    pub fn retained_until(&self, troubling_retention_months: u32) -> Option<DateTime<Utc>> {
        OriginTier::Troubling.retention_until(
            self.troubling_since,
            Some(self.troubling_since),
            0,
            troubling_retention_months,
        )
    }
}

/// [`StorageEngine::user_records`]: everything "my records" lists besides the
/// consent date (which is on the [`User`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRecords {
    /// The person's own origin records, newest first.
    pub origins: Vec<UserOriginRecord>,
    /// More origin records exist than `origins` holds (the limit cut the
    /// list).
    pub origins_truncated: bool,
    /// Sealed copies of troubling letters the person deleted, newest first.
    pub sealed_copies: Vec<UserSealedCopy>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportRow {
    pub feedback_id: String,
    pub reply_id: String,
    pub report_reason: String,
    pub created_at: DateTime<Utc>,
    pub reporter_handle: String,
    pub responder_handle: String,
    pub responder_trust_score: i32,
    pub reply_status: ReplyStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardMetrics {
    pub letters_today: i64,
    /// PENDING letters of the peer pool (the counselor pool is
    /// `counselor_queue`).
    pub pending_letters: i64,
    /// `risk_level = HIGH` (BLOCKED intentionally not counted, v0.2.2 parity).
    pub high_risk: i64,
    /// Peer-pool letters of [`LetterAttention::Unreviewed`].
    pub unreviewed_letters: i64,
    /// Peer-pool letters of [`LetterAttention::Withheld`].
    pub withheld_letters: i64,
    pub feedback_count: i64,
    pub reports: i64,
    pub understood_count: i64,
    pub reply_count: i64,
    pub replies_today: i64,
    pub pending_replies: i64,
    pub rejected_replies: i64,
    /// People (a counselor's row is not one).
    pub total_users: i64,
    /// Retired collective Emotion Climate Radar input (always empty; kept for API wire compatibility).
    pub recent_emotion_tags: Vec<Vec<String>>,
    /// Counselor-pool letters waiting in the counselor queue that no
    /// counselor has answered yet.
    pub counselor_queue: i64,
    /// ACTIVE staff accounts able to answer the counselor pool (ADMIN and
    /// MODERATOR; 0 means nobody answers the counselor pool).
    pub active_counselors: i64,
    /// Total letters, replies and comments waiting in the local PII masking
    /// queue (`mask_state = 'PENDING'`).
    pub pending_masking_count: i64,
    /// Those of them that are sent letters and replies read as a crisis: nobody
    /// can open one before it is masked.
    pub pending_masking_crisis: i64,
}

/// Content-free operational counts over `[from, to)` for institutional
/// accounting and quarterly/annual reports (never carries letter text, tags or
/// per-person records).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationsReportCounts {
    /// Confirmed letters created in `[from, to)` (`status != 'DRAFT'`).
    pub submitted_letters: i64,
    pub peer_pool_letters: i64,
    pub counselor_pool_letters: i64,
    pub approved_letters: i64,
    pub routed_to_support_letters: i64,
    pub rejected_letters: i64,
    pub pending_letters: i64,
    /// Confirmed letters created in `[from, to)` with at least one delivered
    /// approved reply as of `now`.
    pub answered_letters: i64,
    pub submitted_replies: i64,
    pub approved_peer_replies: i64,
    pub counselor_replies: i64,
    pub delivered_replies: i64,
    pub rejected_replies: i64,
    pub moderation_actions: i64,
    pub created_mailboxes: i64,
    /// Raw distinct `PERSON` authors and responders active in `[from, to)`
    /// (the caller applies small-group suppression before exposing it).
    pub active_participants_raw: i64,
    /// Anonymous satisfaction score totals `[1, 2, 3, 4, 5]` over `[from_bucket_date, to_bucket_date]`.
    pub satisfaction_score_counts: [i64; 5],
    /// Non-negative durations in ms from confirmed letter creation to earliest delivered approved reply.
    pub first_reply_latencies_ms: Vec<i64>,
    /// Content-free moderation and staff access audit log summary counts over `[from, to)`.
    pub moderation_staff_actions: i64,
    pub moderation_system_actions: i64,
    pub moderation_letter_actions: i64,
    pub moderation_reply_actions: i64,
    pub access_log_total: i64,
    pub access_log_allowed: i64,
    pub access_log_denied: i64,
    pub access_log_reviews: i64,
}

/// Which letters of the counselor queue to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CounselState {
    /// No counselor has answered yet.
    #[default]
    Unanswered,
    /// At least one counselor answered.
    Answered,
    All,
}

impl CounselState {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "unanswered" => Some(CounselState::Unanswered),
            "answered" => Some(CounselState::Answered),
            "all" => Some(CounselState::All),
            _ => None,
        }
    }
}

/// The counselor queue: counselor-pool letters that are PENDING, APPROVED or
/// ROUTED_TO_SUPPORT (never a DRAFT or a REJECTED one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CounselQuery {
    pub state: CounselState,
    /// The reading counselor's staff account (`answered_by_me`).
    pub account_id: String,
    pub limit: u32,
}

/// One letter of the counselor queue. Its masked (processed) text only:
/// never the raw text, the author or anything else about them.
#[derive(Debug, Clone, PartialEq)]
pub struct CounselLetterRow {
    pub id: String,
    pub processed_text: String,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    pub language: String,
    pub desired_reply_type: ReplyType,
    pub created_at: DateTime<Utc>,
    /// Replies counselors wrote to it (any status).
    pub counselor_reply_count: i64,
    /// The reading counselor already answered it.
    pub answered_by_me: bool,
}

/// A counselor's reply as the counselor console shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct CounselReplyRow {
    pub id: String,
    pub text: String,
    pub status: ReplyStatus,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub mine: bool,
}

/// One letter of the counselor queue with the counselors' replies, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct CounselLetterDetail {
    pub letter: CounselLetterRow,
    pub replies: Vec<CounselReplyRow>,
    /// The letter's author, for the staff access log only (the data subject
    /// of the access). Never shown to a counselor or put in a response.
    pub author_id: String,
}

/// A stored counselor reply ([`StorageEngine::submit_counselor_reply`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SubmittedCounselorReply {
    pub reply: Reply,
    /// The author of the answered letter, for the staff access log only (the
    /// data subject of the reply). Never shown to a counselor or put in a
    /// response.
    pub letter_author_id: String,
}

/// A counselor's reply to a counselor-pool letter. Stored APPROVED (no
/// screening, no masking: staff-authored and audited) with
/// `delivered_at = now + delivery delay`, written by the counselor's `users`
/// row: `counselor_user_id` is the row already linked to the account
/// ([`StorageEngine::counselor_user_id`]) or, for its first reply, a new id
/// the engine creates the row with and links in the same transaction (a
/// different row linked meanwhile is `Conflict`).
#[derive(Debug, Clone)]
pub struct SubmitCounselorReply {
    /// Chosen by the caller: the sealed origin names it before the insert.
    pub reply_id: String,
    pub letter_id: String,
    pub counselor_user_id: String,
    pub text: String,
    pub actor: StaffActor,
    /// Written in the same transaction (target: this reply, user: the
    /// counselor's row).
    pub origin: NewOriginRecord,
    /// Optional receipt-time `46hz-raw-v1` seal of the counselor's reply.
    pub raw_seal: RawSealData,
}

/// `Debug` is written by hand: the flagged text never reaches logs or panic
/// messages.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComplianceCandidate {
    pub target_type: IncidentTargetType,
    pub id: String,
    pub raw_text: String,
    /// Letter risk level, or reply status for replies (rejected replies and
    /// replies the screen found HIGH or BLOCKED).
    pub classification: String,
    pub created_at: DateTime<Utc>,
    pub author_handle: String,
    /// The origin record of this letter or reply, if one was kept.
    pub origin: Option<OriginSummary>,
}

impl std::fmt::Debug for ComplianceCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComplianceCandidate")
            .field("target_type", &self.target_type)
            .field("id", &self.id)
            .field("raw_text", &REDACTED)
            .field("classification", &self.classification)
            .field("created_at", &self.created_at)
            .field("author_handle", &self.author_handle)
            .field("origin", &self.origin)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LetterDispatch {
    pub letter_id: String,
    pub author_id: String,
    pub available_at: DateTime<Utc>,
    /// Read in the transaction that stamped `dispatched_at`, so peer
    /// visibility (`NORMAL`) is decided atomically with the hand-out.
    pub risk_level: RiskLevel,
    /// Only `PEER` letters are announced to peers.
    pub pool: LetterPool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyDispatch {
    pub reply_id: String,
    pub letter_id: String,
    pub letter_author_id: String,
    pub delivered_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpiredClaim {
    pub match_id: String,
    pub letter_id: String,
    pub responder_id: String,
}

/// [`StorageEngine::claim_letter_retiring_elapsed`]: the caller's lease plus
/// the elapsed foreign leases on the letter it turned `EXPIRED`.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimOutcome {
    pub grant: ClaimGrant,
    pub retired: Vec<ExpiredClaim>,
}

/// Result shape of `verify_data_contract` (also an MCP tool).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataContractReport {
    pub ok: bool,
    pub engine: EngineKind,
    pub schema_version: String,
    /// SHA-256 over the concatenated embedded migrations of this engine.
    pub profile_hash: String,
    pub models: Vec<String>,
    pub enums: BTreeMap<String, Vec<String>>,
    pub errors: Vec<String>,
}

/// Input to [`StorageEngine::record_staff_access`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStaffAccessLog {
    pub staff_id: String,
    pub login_id: String,
    pub accessed_at: DateTime<Utc>,
    pub client_ip: String,
    pub task: String,
    pub target_kind: Option<String>,
    pub target_id: Option<String>,
    pub target_user_id: Option<String>,
    pub outcome: AccessLogOutcome,
}

/// One append-only row in `staff_access_log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccessLogEntry {
    pub id: String,
    pub staff_id: String,
    pub login_id: String,
    pub accessed_at: DateTime<Utc>,
    pub client_ip: String,
    pub task: String,
    pub target_kind: Option<String>,
    pub target_id: Option<String>,
    pub target_user_id: Option<String>,
    pub outcome: AccessLogOutcome,
}

/// Filter and page parameters for [`StorageEngine::list_staff_access_logs`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaffAccessLogQuery {
    pub staff_id: Option<String>,
    pub login_id: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccessLogPage {
    pub rows: Vec<StaffAccessLogEntry>,
    pub total_count: i64,
}

/// Input to [`StorageEngine::create_staff_access_log_review`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStaffAccessLogReview {
    pub staff_id: String,
    pub login_id: String,
    pub reviewed_at: DateTime<Utc>,
    pub note: Option<String>,
}

/// One append-only review mark in `staff_access_log_reviews`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccessLogReview {
    pub id: String,
    pub staff_id: String,
    pub login_id: String,
    pub reviewed_at: DateTime<Utc>,
    pub note: Option<String>,
}

// ───────────────────── requests from authorities (P9) ─────────────────────

/// Who a register entry names: a staff account and its login id at that
/// time. Every request operation checks, inside its write transaction, that
/// this account is the representative's (ACTIVE, ADMIN, `is_representative`)
/// and answers `Forbidden` otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterActor {
    pub account_id: String,
    pub login_id: String,
}

/// One thing a preservation request names.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldItem {
    pub target_type: HoldTargetType,
    pub target_id: String,
}

impl HoldItem {
    pub fn new(target_type: HoldTargetType, target_id: impl Into<String>) -> Self {
        Self {
            target_type,
            target_id: target_id.into(),
        }
    }
}

/// A preservation request as received. It opens nothing: while it is active
/// the purges skip what it names, and a letter, reply or comment deleted
/// meanwhile leaves a sealed copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPreservationHold {
    /// The requesting agency, as the paper names it.
    pub agency: String,
    pub document_number: String,
    /// SHA-256 (lowercase hex) of the scan of the request, which the
    /// representative files offline. The scan itself is never stored.
    pub request_sha256: Option<String>,
    pub note: Option<String>,
    /// When the request was received: the period counts from here.
    pub received_at: DateTime<Utc>,
    /// The live `preservationHoldDays`.
    pub hold_days: u32,
    /// What the paper names. Each must exist (`Validation`,
    /// `targets[<n>]` / `not_found`).
    pub targets: Vec<HoldItem>,
    pub actor: RegisterActor,
}

/// A stored preservation request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreservationHold {
    pub id: String,
    pub agency: String,
    pub document_number: String,
    pub request_sha256: Option<String>,
    pub note: Option<String>,
    pub received_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// When its one extension was granted.
    pub extended_at: Option<DateTime<Utc>>,
    /// When it ended; `None` while it is active.
    pub released_at: Option<DateTime<Utc>>,
    pub end: Option<HoldEnd>,
    pub staff_id: String,
    pub staff_login: String,
    pub created_at: DateTime<Utc>,
    /// What it names, including the sealed copies storage added when
    /// something it covers was deleted.
    pub items: Vec<HoldItem>,
}

impl PreservationHold {
    /// Whether the purges still skip what it names. A request stays active
    /// past `expires_at` until the scheduler ends it
    /// ([`StorageEngine::expire_preservation_holds`]).
    pub fn is_active(&self) -> bool {
        self.released_at.is_none()
    }
}

/// One letter, reply or comment a paper names, and what of it is to be
/// provided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisclosureTarget {
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// The sealed origin record(s) of the target.
    pub origin: bool,
    /// The text: sealed for the bundle when the target still exists; for a
    /// deleted letter, the sealed copies kept of it. Every ground that exports
    /// may carry it, an emergency request too.
    pub text: bool,
}

/// From when the person may see a provision in "my records".
///
/// The person learns of an emergency provision at once, because the law asks
/// for it: without a date, a secrecy duty and a reason it shows from now on.
/// It may be hidden (by any of them) only with a `reason`, which the register
/// keeps. A provision on any other ground stays hidden until a date is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisclosureNotice {
    pub from: Option<DateTime<Utc>>,
    /// A secrecy duty hides the provision whatever `from` says.
    pub secrecy: bool,
    /// Why telling the person is put off.
    pub reason: Option<String>,
}

/// A provision as the representative enters it from the paper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDisclosure {
    pub ground: DisclosureGround,
    pub agency: String,
    pub document_number: String,
    pub request_sha256: Option<String>,
    /// The period the paper names: an origin record collected, or a text
    /// written, outside it is refused (`outside_period`).
    pub period_from: Option<DateTime<Utc>>,
    pub period_to: Option<DateTime<Utc>>,
    pub note: Option<String>,
    pub targets: Vec<DisclosureTarget>,
    pub notice: DisclosureNotice,
    pub actor: RegisterActor,
}

/// A person's own sealed records, asked for by that person
/// ([`StorageEngine::export_own_records`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnRecordsRequest {
    /// The record numbers "my records" showed the person: ids of origin
    /// records and of sealed copies of deleted letters. All of one person.
    pub record_ids: Vec<String>,
    /// Also the text each record was made for, as far as it still exists.
    pub include_text: bool,
    /// The representative's own number for the request.
    pub document_number: String,
    /// SHA-256 of the saved request (the mail or letter), which stays offline.
    pub request_sha256: String,
    pub note: Option<String>,
    pub actor: RegisterActor,
}

/// A sealed value the database already holds, handed to the bundle builder
/// exactly as stored. `Debug` shows the sealed value's size only.
#[derive(Clone, PartialEq, Eq)]
pub struct BundleStoredItem {
    pub item_id: String,
    pub ordinal: u32,
    /// `ORIGIN` or `SEALED_COPY`.
    pub kind: DisclosureItemKind,
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// Whose record it is (kept in `disclosure_items`, never in the bundle).
    pub user_id: String,
    /// The origin record id, or the `sealed_items` id.
    pub record_id: String,
    /// `ORIGIN`: collected at. `SEALED_COPY`: troubling since.
    pub bound_at: DateTime<Utc>,
    pub content_sha256: String,
    /// `SEALED_COPY`: the reason code sealed with the copy.
    pub reason: Option<String>,
    pub sealed: String,
    /// `SEALED_COPY`: receipt-time `46hz-raw-v1` seal moved from `sealed_items.raw_sealed`.
    pub raw_sealed: Option<String>,
    /// Always `None` for stored items (kept symmetrical with `BundleTextInput`).
    pub edit_sealed: Option<String>,
}

impl std::fmt::Debug for BundleStoredItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleStoredItem")
            .field("item_id", &self.item_id)
            .field("kind", &self.kind)
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("record_id", &self.record_id)
            .field("sealed", &self.sealed.len())
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .field("edit_sealed", &self.edit_sealed.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

/// The text of a named letter, reply or comment that still exists: the
/// bundle builder seals it (`hz_seal::SealedText`) and never keeps it.
/// `Debug` hides the text.
#[derive(Clone, PartialEq, Eq)]
pub struct BundleTextInput {
    pub item_id: String,
    pub ordinal: u32,
    pub target_type: OriginTargetType,
    pub target_id: String,
    pub user_id: String,
    /// A letter's or reply's masked original text, or a comment's content. Its
    /// SHA-256 is the item's `contentSha256`.
    pub text: String,
    /// A letter's processed text or a reply's coached text.
    pub processed_text: Option<String>,
    /// The passage a comment was written on.
    pub selected_text: Option<String>,
    /// Receipt-time `46hz-raw-v1` seal carried verbatim into `46hz-bundle-v2`.
    pub raw_sealed: Option<String>,
    /// Confirm-time `46hz-raw-v1` seal of an edited letter, carried verbatim.
    pub edit_sealed: Option<String>,
}

impl std::fmt::Debug for BundleTextInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleTextInput")
            .field("item_id", &self.item_id)
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("text", &"[REDACTED]")
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .field("edit_sealed", &self.edit_sealed.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

/// A text the bundle builder sealed, for [`BundleDraft::into_bundle`].
/// `Debug` shows the sealed value's size only.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedTextValue {
    pub item_id: String,
    /// ASCII-armored pure post-quantum v4 sealed envelope (`46hz-text-v3`).
    pub sealed: String,
}

impl std::fmt::Debug for SealedTextValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedTextValue")
            .field("item_id", &self.item_id)
            .field("sealed", &self.sealed.len())
            .finish()
    }
}

/// Everything a bundle is built from, read inside the export's write
/// transaction: the request, the sealed values as stored and the texts to
/// seal now. Only what the paper names is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleDraft {
    pub case_id: String,
    /// Whole seconds: the bundle's `createdAt`, and the `sealedAt` every
    /// text item must be sealed with.
    pub created_at: DateTime<Utc>,
    pub ground: DisclosureGround,
    pub agency: String,
    pub document_number: String,
    pub request_sha256: Option<String>,
    pub period_from: Option<DateTime<Utc>>,
    pub period_to: Option<DateTime<Utc>>,
    pub staff_login: String,
    pub stored: Vec<BundleStoredItem>,
    pub texts: Vec<BundleTextInput>,
}

impl BundleDraft {
    /// Builds the bundle file from this draft: the manifest (signed by
    /// `sign`, which returns `None` when the server has no signing key), the
    /// stored sealed values unchanged and one sealed value per text
    /// (`sealed_texts`, in any order). `signer` is the fingerprint of the
    /// signing key, `recipients` the fingerprints of the keys the texts were
    /// sealed to. The error text is safe to log (it never holds a text).
    pub fn into_bundle(
        self,
        sealed_texts: Vec<SealedTextValue>,
        signer: Option<&str>,
        recipients: &[String],
        sign: impl FnOnce(&[u8]) -> Result<Option<String>, String>,
    ) -> Result<Vec<u8>, String> {
        struct PendingEntry {
            ordinal: u32,
            entry: BundleItemEntry,
            sealed: String,
            raw_sealed: Option<String>,
            edit_sealed: Option<String>,
        }
        let created_at = hz_core::compliance::iso_secs(self.created_at);
        let mut entries: Vec<PendingEntry> = Vec::new();
        for item in self.stored {
            let entry = BundleItemEntry {
                item_id: item.item_id.clone(),
                kind: item.kind,
                target_type: item.target_type,
                target_id: item.target_id,
                record_id: item.record_id,
                bound_at: hz_core::compliance::iso_secs(item.bound_at),
                content_sha256: item.content_sha256,
                reason: item.reason,
                sealed_sha256: hz_core::crypto::sha256_hex(item.sealed.as_bytes()),
                raw_sealed_sha256: item
                    .raw_sealed
                    .as_deref()
                    .map(|s| hz_core::crypto::sha256_hex(s.as_bytes())),
                edit_sealed_sha256: item
                    .edit_sealed
                    .as_deref()
                    .map(|s| hz_core::crypto::sha256_hex(s.as_bytes())),
            };
            entries.push(PendingEntry {
                ordinal: item.ordinal,
                entry,
                sealed: item.sealed,
                raw_sealed: item.raw_sealed,
                edit_sealed: item.edit_sealed,
            });
        }
        let mut sealed_texts = sealed_texts;
        for text in self.texts {
            let Some(at) = sealed_texts.iter().position(|s| s.item_id == text.item_id) else {
                return Err(format!("text item {} was not sealed", text.item_id));
            };
            let sealed = sealed_texts.swap_remove(at).sealed;
            let entry = BundleItemEntry {
                item_id: text.item_id.clone(),
                kind: DisclosureItemKind::Text,
                target_type: text.target_type,
                target_id: text.target_id,
                record_id: text.item_id,
                bound_at: created_at.clone(),
                content_sha256: hz_core::crypto::sha256_hex(text.text.as_bytes()),
                reason: None,
                sealed_sha256: hz_core::crypto::sha256_hex(sealed.as_bytes()),
                raw_sealed_sha256: text
                    .raw_sealed
                    .as_deref()
                    .map(|s| hz_core::crypto::sha256_hex(s.as_bytes())),
                edit_sealed_sha256: text
                    .edit_sealed
                    .as_deref()
                    .map(|s| hz_core::crypto::sha256_hex(s.as_bytes())),
            };
            entries.push(PendingEntry {
                ordinal: text.ordinal,
                entry,
                sealed,
                raw_sealed: text.raw_sealed,
                edit_sealed: text.edit_sealed,
            });
        }
        if let Some(extra) = sealed_texts.first() {
            return Err(format!(
                "a sealed text was given for {}, which the draft does not name",
                extra.item_id
            ));
        }
        entries.sort_by_key(|item| item.ordinal);
        let mut items = Vec::with_capacity(entries.len());
        let mut sealed = Vec::with_capacity(entries.len());
        for item in entries {
            sealed.push(BundleSealedItem {
                item_id: item.entry.item_id.clone(),
                sealed: item.sealed,
                raw_sealed: item.raw_sealed,
                edit_sealed: item.edit_sealed,
            });
            items.push(item.entry);
        }
        let manifest = BundleManifest {
            format: hz_core::compliance::BUNDLE_FORMAT.to_owned(),
            case_id: self.case_id,
            ground: self.ground,
            agency: self.agency,
            document_number: self.document_number,
            request_sha256: self.request_sha256,
            period_from: self.period_from.map(hz_core::compliance::iso_secs),
            period_to: self.period_to.map(hz_core::compliance::iso_secs),
            created_at,
            staff_login: self.staff_login,
            signer: signer.map(str::to_owned),
            recipients: recipients.to_vec(),
            items,
        };
        DisclosureBundle::build(&manifest, sealed, sign)
            .and_then(|bundle| bundle.to_bytes())
            .map_err(|e| e.to_string())
    }
}

/// Builds the bundle file for [`StorageEngine::export_disclosure`], inside
/// its write transaction: seals each text of the draft, then calls
/// [`BundleDraft::into_bundle`]. An `Err` (no seal keys, sealing failed)
/// exports nothing and records nothing; its text is logged, so it must never
/// hold a text or a secret.
pub type BuildBundleFn = Box<dyn FnOnce(BundleDraft) -> Result<Vec<u8>, String> + Send>;

/// One provision: a bundle that left the server on a paper. The bundle and
/// the scan of the paper are not stored, only their SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureCase {
    pub id: String,
    pub ground: DisclosureGround,
    pub agency: String,
    pub document_number: String,
    pub request_sha256: Option<String>,
    pub period_from: Option<DateTime<Utc>>,
    pub period_to: Option<DateTime<Utc>>,
    pub note: Option<String>,
    pub bundle_sha256: String,
    pub bundle_bytes: i64,
    /// Fingerprint of the server signing key that signed the manifest.
    pub signer: Option<String>,
    /// Fingerprints of the keys the text items were sealed to.
    pub recipients: Vec<String>,
    pub item_count: i64,
    pub staff_id: String,
    pub staff_login: String,
    /// When the bundle was made (whole seconds).
    pub created_at: DateTime<Utc>,
    pub notice_from: Option<DateTime<Utc>>,
    pub secrecy: bool,
    /// SHA-256 of the scanned completion receipt, once it was filed.
    pub receipt_sha256: Option<String>,
    pub receipt_at: Option<DateTime<Utc>>,
}

impl DisclosureCase {
    /// Whether the person sees this provision in "my records" at `now`.
    pub fn visible_to_person(&self, now: DateTime<Utc>) -> bool {
        !self.secrecy && self.notice_from.is_some_and(|from| from <= now)
    }
}

/// One item of a provision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureItem {
    pub id: String,
    pub case_id: String,
    pub ordinal: i64,
    pub kind: DisclosureItemKind,
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// Whose record it is.
    pub user_id: String,
    /// The origin record id, the `sealed_items` id, or (text) the item id.
    pub record_id: String,
    /// SHA-256 of the sealed value the bundle carried.
    pub sealed_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureCaseDetail {
    pub case: DisclosureCase,
    pub items: Vec<DisclosureItem>,
    /// The reason the present notice state was given with, if any (read from
    /// the register).
    pub notice_reason: Option<String>,
}

/// One entry of the disclosure register, as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterEntry {
    pub seq: i64,
    pub id: String,
    pub kind: RegisterEntryKind,
    pub case_id: Option<String>,
    pub hold_id: Option<String>,
    pub created_at: DateTime<Utc>,
    /// `None` for an entry the system wrote (a request that ran out).
    pub staff_id: Option<String>,
    pub staff_login: Option<String>,
    /// [`RegisterPayload`] as the JSON text that was hashed.
    pub payload: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

impl RegisterEntry {
    /// The fields the entry's hash covers.
    pub fn link(&self) -> RegisterLink<'_> {
        RegisterLink {
            seq: self.seq,
            id: &self.id,
            kind: self.kind,
            case_id: self.case_id.as_deref(),
            hold_id: self.hold_id.as_deref(),
            created_at_ms: self.created_at.timestamp_millis(),
            staff_id: self.staff_id.as_deref(),
            staff_login: self.staff_login.as_deref(),
            payload: &self.payload,
            prev_hash: &self.prev_hash,
        }
    }

    /// The payload, read back (`None` when the stored text is not one).
    pub fn parsed_payload(&self) -> Option<RegisterPayload> {
        RegisterPayload::from_json(&self.payload)
    }
}

/// What [`StorageEngine::export_disclosure`] returns: the bundle file to hand
/// to the representative, and what was recorded with it. `Debug` shows the
/// bundle's size only.
#[derive(Clone, PartialEq, Eq)]
pub struct DisclosureExport {
    pub case: DisclosureCase,
    pub items: Vec<DisclosureItem>,
    pub entry: RegisterEntry,
    pub bundle: Vec<u8>,
}

impl std::fmt::Debug for DisclosureExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DisclosureExport")
            .field("case", &self.case.id)
            .field("items", &self.items.len())
            .field("entry", &self.entry.seq)
            .field("bundle", &self.bundle.len())
            .finish()
    }
}

/// Result of [`StorageEngine::verify_disclosure_register`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterVerification {
    /// Entries that continue the chain, counted from the first.
    pub verified: i64,
    /// The last entry that continues the chain.
    pub head: RegisterHead,
    /// Position of the first entry that does not, if any.
    pub fault_seq: Option<i64>,
    /// What is wrong with it (no content of the entry).
    pub fault: Option<String>,
}

impl RegisterVerification {
    pub fn ok(&self) -> bool {
        self.fault.is_none()
    }
}

/// Counts for the half-yearly report, over `[from, to)`. No id and no
/// content of any request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureReport {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// Register entries written in the period, per [`RegisterEntryKind`]
    /// (every kind listed, zeros included).
    pub entries_by_kind: BTreeMap<String, i64>,
    /// Provisions made in the period, per [`DisclosureGround`] (zeros
    /// included).
    pub provisions_by_ground: BTreeMap<String, i64>,
    /// Items provided in the period, per [`DisclosureItemKind`] (zeros
    /// included).
    pub items_by_kind: BTreeMap<String, i64>,
    /// How many different people the provided items belong to.
    pub people: i64,
    /// Preservation requests received in the period.
    pub preservation_requests: i64,
}

/// One item of a provision as the person it belongs to may see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserDisclosureItem {
    pub kind: DisclosureItemKind,
    pub target_type: OriginTargetType,
    pub target_id: String,
}

/// A provision the person may see in "my records": made on a paper, to which
/// agency, on what ground, and which of their records it carried. Only
/// provisions whose notice date has come and that no secrecy duty hides are
/// ever returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserDisclosure {
    pub case_id: String,
    pub provided_at: DateTime<Utc>,
    pub ground: DisclosureGround,
    pub agency: String,
    /// The person's own items only (a provision may carry other people's).
    pub items: Vec<UserDisclosureItem>,
}

pub fn delivery_delay(seconds: u32) -> Duration {
    Duration::seconds(i64::from(seconds))
}

// ───────────────────────────── the trait ─────────────────────────────

#[async_trait]
pub trait StorageEngine: Send + Sync + 'static {
    // ── meta
    fn kind(&self) -> EngineKind;
    async fn ping(&self) -> StorageResult<()>;
    /// Highest applied migration version.
    async fn schema_version(&self) -> StorageResult<i64>;
    async fn verify_data_contract(&self) -> StorageResult<DataContractReport>;

    // ── system settings (singleton row, camelCase JSON of EditableSystemSettings)
    async fn load_settings_json(&self) -> StorageResult<Option<serde_json::Value>>;
    /// Persists settings and writes a `SYSTEM_SETTINGS` audit event atomically.
    async fn save_settings_json(
        &self,
        json: &serde_json::Value,
        audit: SettingsAudit,
        now: DateTime<Utc>,
    ) -> StorageResult<()>;

    // ── users & sessions (Pillar A)
    /// Generates a unique `Letter XXXXX` handle (retrying on collision), trust 50.
    /// A non-empty `session_token_hash` also becomes the user's first device
    /// session (client `other`) in the same transaction.
    async fn create_user(&self, new: NewUser, now: DateTime<Utc>) -> StorageResult<User>;
    async fn get_user(&self, user_id: &str) -> StorageResult<Option<User>>;
    /// Looks the digest up in `user_sessions` (see [`StorageEngine::resolve_session`],
    /// evaluated at the wall clock).
    async fn find_user_by_session_hash(&self, token_hash: &str) -> StorageResult<Option<User>>;
    async fn find_user_by_migration_hash(&self, code_hash: &str) -> StorageResult<Option<User>>;
    /// Legacy single-session setter: revokes every session of the user and,
    /// with `Some`, leaves exactly that one (client `other`). `NotFound` for
    /// unknown users, `Conflict` when the digest belongs to another user.
    async fn set_session_token_hash(
        &self,
        user_id: &str,
        token_hash: Option<&str>,
    ) -> StorageResult<()>;
    /// Onboarding: [`StorageEngine::create_user`] whose first device session
    /// is recorded with `client`, in one transaction.
    async fn create_user_with_session(
        &self,
        new: NewUser,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<User>;
    /// Adds a device session (recovery on another device); the user's other
    /// sessions stay valid. `NotFound` for unknown users, `Conflict` when the
    /// digest is already in use, `Validation` for a blank digest.
    async fn create_session(
        &self,
        user_id: &str,
        token_hash: &str,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<UserSession>;
    /// Resolves a session digest to its user and session. `last_seen_at` is
    /// rewritten only when it is at least [`SESSION_TOUCH_INTERVAL_SECONDS`]
    /// older than `now` (plain reads otherwise, no write lock).
    async fn resolve_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<(User, UserSession)>>;
    /// [`Self::resolve_session`] with an idle limit: a session whose
    /// `last_seen_at` is more than `max_idle` before `now` resolves to `None`
    /// and is never touched back to life. It is not deleted here (`now` may
    /// come from a wall clock that jumped): daemon 3 purges it
    /// ([`Self::purge_idle_sessions`]).
    async fn resolve_active_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        max_idle: Duration,
    ) -> StorageResult<Option<(User, UserSession)>>;
    /// Daemon 3: revokes every session whose `last_seen_at` is before
    /// `idle_before`. Returns how many were removed.
    async fn purge_idle_sessions(&self, idle_before: DateTime<Utc>) -> StorageResult<u64>;
    /// Logout of one device. Returns whether the session existed.
    async fn revoke_session(&self, token_hash: &str) -> StorageResult<bool>;
    /// "Log out everywhere". Returns how many sessions were revoked (0 for
    /// unknown users).
    async fn revoke_all_sessions(&self, user_id: &str) -> StorageResult<u64>;
    /// The user's sessions, newest first.
    async fn list_sessions(&self, user_id: &str) -> StorageResult<Vec<UserSession>>;
    /// Counts of the user's letters, replies, and passage comments.
    async fn user_activity_counts(&self, user_id: &str) -> StorageResult<UserActivityCounts>;
    /// Persists a staff logout: the token (its SHA-256 hex digest) stays
    /// revoked until `expires_at`, across restarts. Idempotent; `Validation`
    /// for a blank digest.
    async fn revoke_staff_token(
        &self,
        token_digest: &str,
        expires_at: DateTime<Utc>,
    ) -> StorageResult<()>;
    /// The sealed key pair the server names itself with to the push services.
    async fn staff_push_key(&self) -> StorageResult<Option<String>>;
    /// Stores the key pair unless one stands, and returns the one that stands.
    /// `replaces`: that one goes first (it cannot be opened any more), with
    /// every subscription, which all belong to it.
    async fn put_staff_push_key(
        &self,
        sealed: &str,
        replaces: Option<&str>,
        now: DateTime<Utc>,
    ) -> StorageResult<String>;
    /// Stores the subscription of a browser (again) and returns how many the
    /// account has. Beyond `keep` the ones added longest ago go.
    async fn put_staff_push_subscription(
        &self,
        new: NewStaffPushSubscription,
        keep: u32,
        now: DateTime<Utc>,
    ) -> StorageResult<i64>;
    async fn count_staff_push_subscriptions(&self, account_id: &str) -> StorageResult<i64>;
    /// The browsers of every ACTIVE account.
    async fn list_staff_push_recipients(&self) -> StorageResult<Vec<StaffPushRecipient>>;
    async fn delete_staff_push_subscription(&self, id: &str) -> StorageResult<()>;
    async fn delete_staff_push_subscriptions_of(&self, account_id: &str) -> StorageResult<()>;
    async fn mark_staff_push_sent(&self, id: &str, now: DateTime<Utc>) -> StorageResult<()>;
    /// What keeps a connection from signing in with the code alone now, if
    /// anything.
    async fn staff_code_ban(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
    ) -> StorageResult<Option<StaffCodeBan>>;
    /// Counts a wrong code for the connection before its code is looked at,
    /// one try after the other, unless it is banned.
    async fn begin_staff_code_try(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<Result<StaffCodeTryBegun, StaffCodeBan>>;
    /// The code was right, or it was nobody's guess. (A try that could not be
    /// judged stays counted.)
    async fn take_back_staff_code_try(&self, id: &str) -> StorageResult<()>;
    /// `account_id` signed in on the browser, whichever way: it is known from
    /// now on, its count starts again, and what was mistyped on it since the
    /// last sign-in is theirs, as far as `limits.total` allows. From now on it is known as `next_device_id`. The old id goes a
    /// few minutes later, in case the answer that brings the new one is lost:
    /// after that a copy of what the browser kept is a stranger's.
    async fn staff_signed_in_on(
        &self,
        device_id: &str,
        next_device_id: &str,
        account_id: &str,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<()>;
    /// Who signed in on the browser last after `since`, of those who still may.
    async fn staff_browser_account(
        &self,
        device_id: &str,
        since: DateTime<Utc>,
    ) -> StorageResult<Option<String>>;
    async fn list_staff_code_bans(&self, limits: StaffCodeLimits) -> StorageResult<StaffCodeBans>;
    /// Lifts one ban. The wrong codes of an address or a browser are no longer
    /// held against either, and still count in total, so nobody gets more
    /// guesses by it. Those of an account are forgotten: its holder may mistype
    /// as often again. Returns how many wrong codes it was about.
    async fn lift_staff_code_ban(&self, kind: StaffCodeBanKind, id: &str) -> StorageResult<u64>;
    /// Daemon 3: deletes the wrong codes and known browsers of `before`
    /// and earlier. Returns how many were removed.
    async fn purge_staff_wrong_codes(&self, before: DateTime<Utc>) -> StorageResult<u64>;
    /// Adds `used` to the row of its month and returns the month's new
    /// totals, those of other server instances included.
    async fn add_ai_usage(
        &self,
        used: AiUsageMonth,
        now: DateTime<Utc>,
    ) -> StorageResult<AiUsageMonth>;
    /// The newest `months` rows, newest first.
    async fn list_ai_usage(&self, months: u32) -> StorageResult<Vec<AiUsageMonth>>;
    /// The revocations that have not expired as of `now` (loaded at boot).
    async fn list_staff_token_revocations(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffTokenRevocation>>;
    /// Daemon 3: deletes the revocations of tokens that expired at or before
    /// `now` (the token is dead anyway). Returns how many were removed.
    async fn purge_staff_token_revocations(&self, now: DateTime<Utc>) -> StorageResult<u64>;
    /// Opens the idle record of a newly issued staff token: active now, not
    /// locked. `Validation` for a blank digest, `NotFound` for an unknown
    /// account.
    async fn start_staff_session(
        &self,
        token_digest: &str,
        account_id: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<()>;
    async fn get_staff_session(
        &self,
        token_digest: &str,
    ) -> StorageResult<Option<StaffSessionState>>;
    /// The holder did something: moves `last_active_at` to `now`, unless the
    /// session is locked or its last activity was at or before `idle_since`
    /// (it is locked then, and only a code opens it). Returns whether it
    /// moved.
    async fn touch_staff_session(
        &self,
        token_digest: &str,
        idle_since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;
    /// Locks a session (kept as it is when locked already). Returns whether
    /// a row was found.
    async fn lock_staff_session(
        &self,
        token_digest: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;
    /// Opens a locked session with the code of `step`: the account must still
    /// be ACTIVE at `credential_version` with an app whose last accepted step
    /// is earlier. Both rows change together. Returns `false`, changing
    /// nothing, otherwise.
    async fn unlock_staff_session(
        &self,
        token_digest: &str,
        account_id: &str,
        credential_version: i64,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;
    /// Replaces the code hash and writes `MIGRATION_CODE_REGENERATED` (target `USER`).
    async fn rotate_migration_code(
        &self,
        user_id: &str,
        new_code_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()>;
    async fn update_preferences(
        &self,
        user_id: &str,
        patch: PreferencesPatch,
    ) -> StorageResult<User>;
    /// Stores the consent the person just gave to a newer wording
    /// (`sensitive_consent_at`, `consent_version`) and writes
    /// `CONSENT_RENEWED` with the version before and after, so the earlier
    /// consent is not lost without a trace. The version they already agreed
    /// to changes nothing.
    async fn renew_consent(
        &self,
        user_id: &str,
        version: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<User>;
    /// Sets `suspended_at` + `SUSPENDED` event. `NotFound` for unknown users.
    async fn suspend_user(
        &self,
        user_id: &str,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User>;
    async fn unsuspend_user(
        &self,
        user_id: &str,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User>;
    /// Newest first.
    async fn list_users(&self, limit: u32) -> StorageResult<Vec<AdminUserRow>>;
    /// [`Self::list_users`] with only the people whose display handle contains
    /// `handle` (case-insensitive; blank finds nobody), or the one whose id it
    /// is (the audit log names people by id).
    async fn find_users_by_handle(
        &self,
        handle: &str,
        limit: u32,
    ) -> StorageResult<Vec<AdminUserRow>>;
    /// What [`Self::delete_mailbox`] would delete and what would stay as a
    /// sealed copy. `NotFound` for an unknown user or a counselor's row.
    async fn mailbox_contents(
        &self,
        user_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<MailboxContents>;
    /// Deletes a mailbox for good, in one transaction: every letter of the
    /// person (each the way its author deletes it, so a troubling or held one
    /// keeps its sealed copy; unsent drafts without a trace), the replies and
    /// passage comments they wrote on other people's letters (a sealed copy
    /// stays only of what an active preservation request covers), their leases,
    /// feedback and sessions, and the `users` row with its handle, transfer-code
    /// digest, trust score and consent. Origin records, sealed copies and the
    /// staff access log go when their own periods end; the moderation log and
    /// the disclosure register, which hold no text of theirs, stay.
    ///
    /// Audited `MAILBOX_DELETED` on the user and `DELETED_WITH_MAILBOX` on each
    /// sent letter and each reply. `NotFound` for an unknown user or a
    /// counselor's row. A copy that cannot be sealed is logged and skipped, as
    /// for [`Self::delete_letter_with_seal`].
    async fn delete_mailbox(
        &self,
        user_id: &str,
        by: MailboxDeletion<'_>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
    ) -> StorageResult<DeletedMailbox>;
    /// Daemon 3: deletes the `ORDINARY` origin records collected before
    /// `collected_before`, in short batches (each its own write transaction).
    /// `TROUBLING` records are never touched here. A record an active
    /// preservation request covers stays, marked `hold_only`: from then on it
    /// is as good as deleted for everything but the requests screen, and goes
    /// at the next purge after the request ended. Returns how many went.
    async fn purge_origin_records(&self, collected_before: DateTime<Utc>) -> StorageResult<u64>;
    /// The newest time this database recorded activity at: the latest letter,
    /// device-session use, moderation event or staff access. `None` for an
    /// empty database. Daemon 3 reads it once at start, before any request is
    /// served, to tell a wall clock that jumped while the server was down
    /// from a real gap (reads only; it scans, so it is not for a hot path).
    async fn newest_activity_at(&self) -> StorageResult<Option<DateTime<Utc>>>;
    /// The time daemon 3 last deleted and expired by (`scheduler_clock`), or
    /// `None` before its first pass on this database.
    async fn load_kept_time(&self) -> StorageResult<Option<DateTime<Utc>>>;
    /// Records the time daemon 3 deleted and expired by, so the next start
    /// does not believe a wall clock that jumped while the server was down.
    async fn save_kept_time(&self, kept_at: DateTime<Utc>) -> StorageResult<()>;
    /// The origin records of one letter, reply or comment, oldest first.
    async fn list_origin_records(
        &self,
        target_type: OriginTargetType,
        target_id: &str,
    ) -> StorageResult<Vec<OriginRecord>>;
    /// How many origin records are stored per seal state: collected in the
    /// 24 hours and the 30 days before `now`, and in all; and when the newest
    /// `FAILED` one was collected. Reads only, and returns no record content.
    async fn origin_stats(&self, now: DateTime<Utc>) -> StorageResult<OriginStats>;

    // ── letters (author)
    async fn create_draft(&self, draft: NewDraft, now: DateTime<Utc>) -> StorageResult<Letter>;
    async fn get_letter(&self, letter_id: &str) -> StorageResult<Option<Letter>>;
    /// The author's DRAFT, else `None`.
    async fn get_draft(&self, author_id: &str, letter_id: &str) -> StorageResult<Option<Letter>>;
    /// DRAFT → routed status + audit. `DraftNotFound` unless it is the author's DRAFT.
    async fn confirm_draft(&self, input: ConfirmDraft, now: DateTime<Utc>)
    -> StorageResult<Letter>;
    /// Deletes the `DRAFT` letters created before `created_before`, with their
    /// sealed originals and cached translations, in short batches. A draft was
    /// never sent: it has no origin record, no preservation request can name it
    /// and nobody but its writer could open it. Returns how many went.
    async fn purge_unsent_drafts(&self, created_before: DateTime<Utc>) -> StorageResult<u64>;

    /// Deletes the author's DRAFT (no event). Returns whether a row was removed.
    async fn cancel_draft(&self, author_id: &str, letter_id: &str) -> StorageResult<bool>;
    /// Hard delete (cascade) + `DELETED_BY_AUTHOR`. `NotFound` unless author.
    /// Audit rows survive, but `REPORTED` events of the deleted replies lose
    /// their free-text reason.
    async fn delete_letter(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()>;
    async fn expand_resonance(
        &self,
        author_id: &str,
        letter_id: &str,
        expanded_max_replies: i32,
        now: DateTime<Utc>,
    ) -> StorageResult<ExpandOutcome>;
    async fn update_desired_reply_type(
        &self,
        author_id: &str,
        letter_id: &str,
        reply_type: ReplyType,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter>;
    /// The author's confirmed letters (every status except DRAFT), newest first.
    async fn list_author_letters(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<LetterPreview>>;
    /// The responder's own replies, newest first.
    async fn list_sent_replies(
        &self,
        responder_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<SentReply>>;
    /// APPROVED replies to the author's letters with `delivered_at <= now`,
    /// ordered `delivered_at DESC` (added for the API inbox `receivedReplies`).
    async fn list_received_replies(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReceivedReply>>;
    /// `None` unless the viewer is the author or has replied (any status) to a
    /// peer-pool letter: a counselor-pool letter is its author's alone (a
    /// peer reply written before migration 0016 opens nothing).
    async fn letter_detail(
        &self,
        letter_id: &str,
        viewer_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<LetterDetail>>;

    // ── peer pool & 15-minute claim lease (Pillar B)
    /// Read-only (no lease writes): eligible letters oldest first (`APPROVED`,
    /// `NORMAL`, `available_at <= now`, not mine, not replied by me, not under
    /// another responder's *active* lease, below `max_replies`).
    async fn find_available_reply_letters(
        &self,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        limit: u32,
    ) -> StorageResult<Vec<PoolLetter>>;
    /// Atomic acquire-or-refresh (blueprint §3.3.1). Refusals are `StorageError::Claim`.
    /// Another responder's elapsed lease is ignored (left for `expire_stale_claims`).
    async fn claim_letter_for_reply(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ClaimGrant>;
    /// [`Self::claim_letter_for_reply`] that also hands over cleanly: other
    /// responders' `OFFERED` leases on the letter whose window elapsed are
    /// turned `EXPIRED` in the same transaction and returned, so the caller
    /// reports each of those expiries *before* announcing the new lease and
    /// no stale row can report (or, after a longer `leaseDurationMinutes`,
    /// regain) a lease on a letter that has a new holder.
    ///
    /// The default retires nothing (the expiry daemon reports elapsed
    /// leases later); `SqlStorage` overrides it.
    async fn claim_letter_retiring_elapsed(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ClaimOutcome> {
        let grant = self
            .claim_letter_for_reply(letter_id, responder_id, now, lease_minutes)
            .await?;
        Ok(ClaimOutcome {
            grant,
            retired: Vec::new(),
        })
    }
    /// [`Self::claim_letter_retiring_elapsed`] that also caps how many leases
    /// one responder holds at once: when the responder already holds
    /// `max_active` *active* `OFFERED` leases on **other** letters the claim
    /// is refused with [`StorageError::TooManyActiveClaims`] (re-claiming a
    /// letter the responder already holds is never counted, nor is a lease
    /// on a letter moderation took out of the pool: only `APPROVED` +
    /// `NORMAL` letters count). The count runs
    /// in the claim's own write transaction after every eligibility rule,
    /// serialized per responder (the embedded writer lock; on Postgres the
    /// responder's `users` row is locked after the letter row), so
    /// concurrent claims cannot overshoot the cap.
    ///
    /// Required (no default): an engine that cannot count and claim
    /// atomically must not silently skip the cap.
    async fn claim_letter_capped(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        max_active: u32,
    ) -> StorageResult<ClaimOutcome>;
    /// OFFERED → SKIPPED for the caller's own lease. Returns whether one was released.
    async fn release_letter_claim(
        &self,
        letter_id: &str,
        responder_id: &str,
    ) -> StorageResult<bool>;
    /// [`Self::release_letter_claim`] limited to a lease that is still
    /// active (`created_at > now - lease`). An elapsed lease is left to the
    /// expiry daemon (or was already retired by a new holder's claim), so a
    /// late release never reports a lease end for a letter someone else now
    /// holds. Returns whether an active lease was released.
    ///
    /// The default releases any `OFFERED` row; `SqlStorage` overrides it.
    async fn release_active_letter_claim(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<bool> {
        let _ = (now, lease_minutes);
        self.release_letter_claim(letter_id, responder_id).await
    }
    /// Eligibility snapshot for coaching / composing (no lock, no writes).
    async fn reply_context(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ReplyContext>;
    /// Inserts a PENDING reply, marks the match RESPONDED and audits `SUBMITTED`.
    /// Requires the responder to hold an ACTIVE lease (`LeaseRequired`) and
    /// re-checks every eligibility rule under the letter lock.
    async fn submit_reply(
        &self,
        input: SubmitReply,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Reply>;
    async fn get_reply(&self, reply_id: &str) -> StorageResult<Option<Reply>>;
    async fn get_match(&self, letter_id: &str, responder_id: &str) -> StorageResult<Option<Match>>;
    /// Daemon 2: OFFERED leases whose window elapsed (`now - created_at >= lease`) → EXPIRED.
    /// The only writer of that transition, so each expired lease is returned exactly once.
    async fn expire_stale_claims(
        &self,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Vec<ExpiredClaim>>;

    // ── the counselor pool (letters of people aged 14 to 17)
    /// The `users` row linked to a staff account for its replies, if its
    /// first counselor reply created one. `None` for an unknown account.
    async fn counselor_user_id(&self, account_id: &str) -> StorageResult<Option<String>>;
    /// The counselor queue: `Unanswered` HIGH letters first, then oldest
    /// first (the ones waiting longest come next); `Answered` and `All` newest
    /// first (a capped list drops the oldest).
    async fn list_counsel_letters(
        &self,
        query: CounselQuery,
    ) -> StorageResult<Vec<CounselLetterRow>>;
    /// One letter of the counselor queue with the counselors' replies; `None`
    /// for an unknown letter, a peer letter, a DRAFT or a REJECTED one.
    async fn counsel_letter_detail(
        &self,
        letter_id: &str,
        account_id: &str,
    ) -> StorageResult<Option<CounselLetterDetail>>;
    /// Stores a counselor's reply (see [`SubmitCounselorReply`]) with its
    /// origin record and a `COUNSELOR_REPLIED` audit row; a PENDING letter
    /// becomes APPROVED (risk unchanged, audited). `NotFound` unless the
    /// letter is in the counselor queue; one reply per counselor per letter
    /// (`Claim(AlreadyReplied)`, a REJECTED reply included: a counselor whose
    /// reply a moderator rejected does not answer that letter again).
    async fn submit_counselor_reply(
        &self,
        input: SubmitCounselorReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<SubmittedCounselorReply>;

    // ── feedback & passage comments
    /// Letter author only, APPROVED + delivered replies only; adjusts the
    /// responder's trust score in the same transaction; `REPORTED` event when a
    /// report reason is given. A second submission is `FeedbackExists`.
    /// Unknown reply or caller unrelated to the letter: `NotFound`; the
    /// letter's responders and undeliverable replies: `Forbidden`.
    async fn submit_feedback(
        &self,
        input: SubmitFeedback,
        now: DateTime<Utc>,
    ) -> StorageResult<FeedbackOutcome>;
    /// Letter author only, APPROVED + fully masked + delivered replies only.
    /// Stores a duplicate-vote receipt (`reply_id` only, no score/timestamp/user)
    /// and increments the decoupled UTC-day anonymous satisfaction bucket (`1..=5`).
    async fn submit_satisfaction(
        &self,
        reply_id: &str,
        from_user_id: &str,
        score: u8,
        now: DateTime<Utc>,
    ) -> StorageResult<()>;
    /// Letter author or any responder who replied (any status); strangers get
    /// `NotFound`, and so does anyone but the author of a counselor-pool
    /// letter (a peer reply written before migration 0016 opens nothing).
    /// Someone aged 14 to 17 commenting on a peer letter they answered before
    /// that upgrade is refused with `Claim(MinorResponder)` (checked after the
    /// relation, so strangers learn nothing). A responder's comments are shown to others only once their
    /// reply is APPROVED and delivered (see [`LetterDetail::comments`]). An
    /// author already holding `max_per_user` comments on the letter (visible to
    /// others or not) is refused with `CommentLimitReached`; the letter row is
    /// locked first, so concurrent comments cannot pass the cap together.
    async fn add_comment(
        &self,
        input: NewComment,
        now: DateTime<Utc>,
    ) -> StorageResult<LetterComment>;
    /// Comment author or letter author. Other responders of the letter get
    /// `Forbidden`; unknown ids and unrelated users get `NotFound`. Keeps no
    /// copy of a comment a preservation request covers: the server calls
    /// [`Self::delete_comment_with_seal`].
    async fn delete_comment(&self, comment_id: &str, user_id: &str) -> StorageResult<()>;

    // ── staff moderation
    /// Validates `can_transition_letter` (same status allowed for risk-only
    /// edits), audits `ADMIN_/MODERATOR_MODERATED` with `STATUS/RISK` labels and,
    /// on becoming APPROVED, sets `available_at = now + delivery_delay` and
    /// clears `dispatched_at`. A risk-only edit that brings an APPROVED letter
    /// back to `NORMAL` re-enters the pool the same way (spec-api §7.25):
    /// `available_at = now + delivery_delay`, `dispatched_at` cleared.
    ///
    /// A peer-pool letter becomes APPROVED only at `NORMAL`
    /// (`hz_core::routing::letter_approval_needs_normal_risk`), else
    /// `Validation` (`riskLevel: required`) and nothing changes. A risk-only
    /// edit of an APPROVED letter still takes it back out of the pool.
    async fn moderate_letter(
        &self,
        input: ModerateLetter,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter>;
    /// [`Self::moderate_letter`] with an optional `spam` marker on rejection
    /// (applies the stronger spam trust penalty and keeps ordinary origin
    /// retention instead of escalating to troubling).
    async fn moderate_letter_with_spam(
        &self,
        input: ModerateLetter,
        spam: bool,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        let _ = spam;
        self.moderate_letter(input, now, delivery_delay_seconds)
            .await
    }
    /// Explicit moderator false-positive recovery of a `REJECTED` + `BLOCKED`
    /// letter back to `APPROVED`, restarting the Schumann buffer and restoring
    /// the author's trust score. The risk is `NORMAL`; a counselor-pool letter
    /// may keep `SENSITIVE`, a peer-pool one may not (nobody would see it).
    async fn restore_blocked_letter(
        &self,
        input: RestoreBlockedLetter,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        let _ = (input, now, delivery_delay_seconds);
        Err(crate::StorageError::Forbidden)
    }
    /// Like a risk-only `moderate_letter`: an APPROVED letter whose risk goes
    /// back to `NORMAL` gets `dispatched_at` cleared (`available_at` is kept;
    /// the server uses [`Self::override_letter_risk_with_delay`]).
    async fn override_letter_risk(
        &self,
        input: OverrideLetterRisk,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter>;
    /// [`Self::override_letter_risk`] with the Schumann buffer (spec-api
    /// §7.25): an APPROVED letter whose risk goes back to `NORMAL` re-enters
    /// the peer pool only after `available_at = now + delivery_delay`, with
    /// `dispatched_at` cleared.
    ///
    /// The default keeps `available_at`; `SqlStorage` overrides it.
    async fn override_letter_risk_with_delay(
        &self,
        input: OverrideLetterRisk,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        let _ = delivery_delay_seconds;
        self.override_letter_risk(input, now).await
    }
    /// Validates `can_transition_reply`; on becoming APPROVED sets
    /// `delivered_at = now + delivery_delay`.
    async fn moderate_reply(
        &self,
        input: ModerateReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply>;
    /// [`Self::moderate_reply`] with an optional `spam` marker on rejection
    /// (applies the stronger spam trust penalty and avoids troubling escalation).
    async fn moderate_reply_with_spam(
        &self,
        input: ModerateReply,
        spam: bool,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        let _ = spam;
        self.moderate_reply(input, now, delivery_delay_seconds)
            .await
    }
    /// A moderator undoes the automatic rejection of a `BLOCKED` reply
    /// (`hz_core::moderation::can_restore_blocked_reply`): it is approved at
    /// the named risk and delivered after the usual delay, and its writer gets
    /// back the trust the block took (nothing when the masking queue rejected
    /// it, which takes none). The used lease, the sealed origin with its longer
    /// period and the earlier audit row stay.
    async fn restore_blocked_reply(
        &self,
        input: RestoreBlockedReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        let _ = (input, now, delivery_delay_seconds);
        Err(crate::StorageError::Forbidden)
    }
    /// Sets a person's trust score and writes `TRUST_SCORE_CORRECTED` with the
    /// scores before and after, also when they are the same (reviewed and
    /// kept). `NotFound` for an unknown user; `Validation` for a score outside
    /// `TRUST_MIN..=TRUST_MAX` and for a counselor, who holds none.
    async fn correct_trust_score(
        &self,
        input: CorrectTrustScore,
        now: DateTime<Utc>,
    ) -> StorageResult<CorrectedTrustScore> {
        let _ = (input, now);
        Err(crate::StorageError::Forbidden)
    }
    async fn admin_list_letters(&self, query: AdminLetterQuery) -> StorageResult<AdminLetterPage>;
    async fn admin_list_replies(&self, query: AdminReplyQuery) -> StorageResult<AdminReplyPage>;
    async fn admin_letter_detail(
        &self,
        letter_id: &str,
    ) -> StorageResult<Option<AdminLetterDetail>>;
    async fn admin_reply_detail(&self, reply_id: &str) -> StorageResult<Option<AdminReplyDetail>>;
    /// `created_at` of the sent letters in `[from, to)` for the admin calendar.
    async fn letter_created_times(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<Vec<DateTime<Utc>>>;
    async fn dashboard_metrics(
        &self,
        today_start: DateTime<Utc>,
    ) -> StorageResult<DashboardMetrics>;
    /// Content-free operational counts, anonymous satisfaction buckets (`[from_bucket_date, to_bucket_date]`),
    /// first-reply latencies, and audit log summaries over `[from, to)` evaluated as of `now`.
    async fn operations_report(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        from_bucket_date: &str,
        to_bucket_date: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<OperationsReportCounts>;
    /// Newest first.
    async fn list_reports(&self, limit: u32) -> StorageResult<Vec<ReportRow>>;
    /// Newest first.
    async fn list_moderation_events(
        &self,
        query: ModerationLogQuery,
    ) -> StorageResult<Vec<ModerationEvent>>;
    /// HIGH/BLOCKED/ROUTED letters and REJECTED replies, newest first, `limit` each.
    async fn compliance_candidates(&self, limit: u32) -> StorageResult<Vec<ComplianceCandidate>>;
    /// Everything needed for a `46HZ-LE-PACKET-V1` (moderation trail ascending).
    async fn incident_source(
        &self,
        target_type: IncidentTargetType,
        target_id: &str,
    ) -> StorageResult<Option<IncidentSource>>;

    // ── crisis support resources
    async fn list_support_resources(
        &self,
        order: SupportResourceOrder,
    ) -> StorageResult<Vec<SupportResource>>;
    /// Upsert + `RESOURCE_SAVED` in one transaction. Region must be `KR`/`CN`.
    async fn save_support_resource(
        &self,
        input: SupportResourceInput,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<SupportResource>;
    /// Delete + `RESOURCE_DELETED`. Returns whether a row was removed.
    async fn delete_support_resource(
        &self,
        resource_id: &str,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;

    // ── personal staff accounts (never deleted; every change writes a
    //    `staff_account_events` row in the same transaction). Staff sign in
    //    with a three-word passphrase (only its keyed digest is stored).
    /// Inserts an ACTIVE account with its initial three words (digest, valid
    /// until `new.enrollment_expires_at` if set) and `CREATED`. `actor` `None`
    /// is the server console. A taken login id is
    /// [`StorageError::LoginIdTaken`](crate::StorageError::LoginIdTaken), a
    /// digest another account holds is
    /// [`StorageError::PassphraseTaken`](crate::StorageError::PassphraseTaken)
    /// (the caller generates other words).
    async fn create_staff_account(
        &self,
        new: NewStaffAccount,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount>;
    async fn get_staff_account(&self, account_id: &str) -> StorageResult<Option<StaffAccount>>;
    /// By normalized login id (the server console's handle).
    async fn find_staff_account_by_login(
        &self,
        login_id: &str,
    ) -> StorageResult<Option<StaffAccount>>;
    /// The account that holds these three words (their digest): the sign-in
    /// lookup. The caller checks that it is ACTIVE and its words have not
    /// expired ([`StaffAccount::has_credential`]).
    async fn find_staff_account_by_passphrase(
        &self,
        digest: &str,
    ) -> StorageResult<Option<StaffAccount>>;
    /// The distinct iteration counts of the stored passphrase digests,
    /// ascending (a sign-in that matches nothing at the configured count
    /// tries the others).
    async fn list_staff_passphrase_iterations(&self) -> StorageResult<Vec<i64>>;
    /// Every account, by login id.
    async fn list_staff_accounts(&self) -> StorageResult<Vec<StaffAccount>>;
    /// The account's events, newest first (`limit` 0 → 100, at most 500).
    async fn list_staff_account_events(
        &self,
        account_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccountEvent>>;
    /// Renames, changes the role and/or enables or disables (a role or
    /// status change bumps `credential_version`). Inside the write
    /// transaction: an actor changing their own role or status is
    /// `SelfChangeRefused`, a change that would leave no ACTIVE ADMIN is
    /// `LastAdmin` (the ACTIVE ADMIN rows are locked first, so two admins
    /// demoting each other at once cannot both succeed), and enabling an
    /// account that holds no working three-word passphrase at `now` is
    /// `Validation` (`status` / `needs_reset`: a reset issues words).
    async fn update_staff_account(
        &self,
        account_id: &str,
        update: StaffAccountUpdate,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount>;
    /// An admin or the server console resets the account: new three words
    /// (valid until `enrollment_expires_at` unless used to sign in) are
    /// stored, `credential_version` is bumped (its sessions end) and `RESET`
    /// is written; its authenticator app is taken away (`TOTP_DISABLED`), so
    /// the next sign-in registers one; the account stops being a development
    /// account (`dev_seeded` false). The status is kept, so a DISABLED account stays DISABLED until
    /// it is enabled. An actor resetting themselves is `SelfChangeRefused` and
    /// an actor resetting the last ACTIVE ADMIN is `LastAdmin`; the server
    /// console (`actor` `None`) may reset the last ACTIVE ADMIN (it is the
    /// recovery path for lost words). A digest another account holds is
    /// `PassphraseTaken`.
    async fn reset_staff_account(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        enrollment_expires_at: DateTime<Utc>,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount>;
    /// A signed-in holder replaces their own three-word passphrase after
    /// proving their current words (`current_digest`, checked inside the write
    /// transaction). Only while the account is ACTIVE
    /// ([`StorageError::InvalidCredentials`](crate::StorageError::InvalidCredentials)
    /// when missing, disabled, or `current_digest` does not match), with
    /// unexpired words
    /// ([`StorageError::EnrollmentExpired`](crate::StorageError::EnrollmentExpired)),
    /// and still at `expected_version` (`Conflict`). Stores `next` with no
    /// expiry (`enrollment_expires_at = None`, `dev_seeded = false`), bumps
    /// `credential_version` (ending every other session of the account) and
    /// writes `PASSPHRASE_CHANGED`. A digest another account holds (or equal
    /// to `current_digest`) is
    /// [`StorageError::PassphraseTaken`](crate::StorageError::PassphraseTaken).
    async fn rotate_own_staff_passphrase(
        &self,
        account_id: &str,
        expected_version: i64,
        current_digest: &str,
        next: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount>;
    /// Uses up the code of `step` of the account's authenticator app (ACTIVE,
    /// still at `credential_version`, a later step than the last accepted
    /// one). Returns whether it was accepted.
    async fn use_staff_code(
        &self,
        account_id: &str,
        credential_version: i64,
        step: i64,
    ) -> StorageResult<bool>;
    /// The signed-in holder registers another authenticator app in place of
    /// the one they have: `secret` is the new one's, sealed, and `step` the
    /// step of its first code. Bumps `credential_version` (every other
    /// session of the account ends) and writes `TOTP_ENABLED`. `Conflict`
    /// when the account moved on from `expected_version`, `NotFound` when it
    /// is missing or not ACTIVE.
    async fn replace_staff_authenticator(
        &self,
        account_id: &str,
        expected_version: i64,
        secret: &str,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount>;
    /// A verified sign-in of an ACTIVE account: records
    /// `last_login_at`, clears `enrollment_expires_at` so initial or reset
    /// words stay active permanently, and upgrades `passphrase_digest` /
    /// `passphrase_iterations` when `success.upgraded_passphrase` is set.
    /// The code of the second step is used up in the same write
    /// (`success.code`); a new app is stored with its first code and writes
    /// `TOTP_ENABLED`.
    /// Returns `false`, changing nothing, when the account is no longer
    /// ACTIVE, its words are missing or expired, its `credential_version`
    /// moved on since the sign-in read it, or the code does not fit the app
    /// it has now (used already, or an app registered or reset meanwhile).
    async fn record_staff_login_success(
        &self,
        account_id: &str,
        success: StaffLoginSuccess,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;
    /// Development start: stores the digest of a development account's
    /// public words again with `enrollment_expires_at = None` (the staff
    /// key of a development process without `HZ_SESSION_SECRET` changes at
    /// every start). Only a row that is still `dev_seeded` is touched, and
    /// never onto a digest another account holds; no event, no version
    /// change. Returns whether a row changed.
    async fn refresh_dev_staff_passphrase(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;
    /// Production start: disables every ACTIVE development account
    /// (`DEV_ACCOUNT_DISABLED`) and returns them. The public words of every
    /// development account are erased and its `credential_version` bumped,
    /// also when it was disabled earlier, so enabling one later is refused
    /// until it is reset. An account that was reset is no longer a
    /// development account and is left alone.
    async fn disable_dev_staff_accounts(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffAccount>>;

    // ── Schumann delayed-delivery dispatch (Daemon 1)
    /// Atomically marks up to `limit` APPROVED letters with `available_at <= now`
    /// and `dispatched_at IS NULL` as dispatched and returns them. Any risk
    /// level (returned in [`LetterDispatch::risk_level`], read in the same
    /// transaction): the caller announces only peer-visible (`NORMAL`) ones, and
    /// moderation re-arms a letter whose risk later returns to `NORMAL`.
    async fn take_due_letter_dispatches(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<LetterDispatch>>;
    /// Same for APPROVED replies with `delivered_at <= now`.
    async fn take_due_reply_dispatches(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReplyDispatch>>;

    // ── staff access log (P6; append-only + retention purge)
    /// Appends one `staff_access_log` row. Never exposes update or single-row
    /// delete; only [`StorageEngine::purge_staff_access_logs`] deletes expired
    /// entries after `staffAccessLogRetentionMonths`.
    async fn record_staff_access(
        &self,
        new: NewStaffAccessLog,
    ) -> StorageResult<StaffAccessLogEntry>;
    async fn list_staff_access_logs(
        &self,
        query: StaffAccessLogQuery,
    ) -> StorageResult<StaffAccessLogPage>;
    async fn create_staff_access_log_review(
        &self,
        new: NewStaffAccessLogReview,
    ) -> StorageResult<StaffAccessLogReview>;
    async fn list_staff_access_log_reviews(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccessLogReview>>;
    /// Deletes `staff_access_log` rows with `accessed_at < accessed_before` in
    /// short batches (review marks are never deleted here).
    async fn purge_staff_access_logs(&self, accessed_before: DateTime<Utc>) -> StorageResult<u64>;

    /// Deletes `TROUBLING` origin records with `troubling_since < troubling_before`
    /// in short batches; what an active preservation request covers is marked
    /// `hold_only` instead, as in [`Self::purge_origin_records`]. Returns how
    /// many went.
    async fn purge_troubling_origin_records(
        &self,
        troubling_before: DateTime<Utc>,
    ) -> StorageResult<u64>;

    /// Deletes `sealed_items` backup copies with `troubling_since < troubling_before`
    /// in short batches; what an active preservation request covers is marked
    /// `hold_only` instead. Such a copy, like one made for a request, is never
    /// deleted by age: it goes when its last request ends. Returns how many
    /// went.
    async fn purge_sealed_items(&self, troubling_before: DateTime<Utc>) -> StorageResult<u64>;

    /// Hard delete (cascade) + `DELETED_BY_AUTHOR`, first invoking `seal_copy`
    /// if the letter or any of its replies/comments has a `TROUBLING` origin record,
    /// and for whatever here an active preservation request covers.
    /// If sealing is skipped or fails, logs a warning and still deletes without
    /// storing plaintext.
    async fn delete_letter_with_seal(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<DeleteLetterOutcome>;

    /// Daemon 3: stamps `sessions_expired_at = now` on every mailbox (user)
    /// that has no device session left and no stamp yet: its sessions expired
    /// after `cookieMaxAgeDays` or were all signed out. A new session (a fresh
    /// mailbox or one reopened with its migration code) clears the stamp.
    /// Returns how many mailboxes were stamped.
    async fn mark_sessionless_mailboxes(&self, now: DateTime<Utc>) -> StorageResult<u64>;

    /// Daemon 3: deletes, the way their author would ([`Self::delete_letter_with_seal`],
    /// audited `DELETED_MAILBOX_EXPIRED`), the letters of mailboxes stamped at or
    /// before `expired_before` that still have no session, at most `limit`
    /// letters per call, each in its own write transaction. A letter that needs
    /// a sealed copy (it is troubling, or an active preservation request covers
    /// it) is deleted only if the copy is made and stored; otherwise the
    /// transaction rolls back and the letter stays for a later run.
    async fn delete_expired_mailbox_letters(
        &self,
        expired_before: DateTime<Utc>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
        limit: u32,
    ) -> StorageResult<ExpiredMailboxDeletion>;

    /// Daemon 3: deletes the mailboxes stamped at or before `unused_before`
    /// that still have no session and in which nothing is left: no letter, no
    /// reply and no passage comment the person wrote. So it takes nothing from
    /// anybody else, and no copy has to be sealed. A person an active
    /// preservation request names stays until it ends, and one whose records
    /// were provided stays until they could have read so in "my records" for
    /// as long: nothing else can tell them. At most `limit` per call, each in
    /// its own write transaction (`MAILBOX_DELETED`). Returns how many went.
    async fn delete_unused_mailboxes(
        &self,
        unused_before: DateTime<Utc>,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<u64>;

    /// Daemon 3: deletes `moderation_events` with `created_at < created_before`
    /// in short batches, except the history that is still needed:
    ///
    /// - of a letter that is `HIGH`, `BLOCKED` or `REJECTED` and of a reply
    ///   that is `REJECTED`, as long as they exist (the review queue and the
    ///   restore read it), and of a person who is suspended;
    /// - of what still has a troubling origin record or a sealed copy;
    /// - of what an active preservation request covers.
    ///
    /// Returns how many went.
    async fn purge_moderation_events(&self, created_before: DateTime<Utc>) -> StorageResult<u64>;

    /// Tier-derived retention info for an author's view of `letter_id` (true if
    /// the letter or any of its replies/comments is `TROUBLING`; never exposes
    /// preservation holds).
    async fn letter_retention_info(
        &self,
        letter_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<LetterRetentionInfo>;

    /// Lists `TROUBLING` origin records, newest troubling first.
    async fn list_troubling_origin_records(&self, limit: u32) -> StorageResult<Vec<OriginRecord>>;

    /// Lists `sealed_items` backup records, newest created first. Copies kept
    /// only for a preservation request are left out (here and below).
    async fn list_sealed_items(&self, limit: u32) -> StorageResult<Vec<SealedItemRecord>>;

    /// Lists `sealed_items` backup records belonging to `letter_id`, oldest first.
    async fn list_sealed_items_for_letter(
        &self,
        letter_id: &str,
    ) -> StorageResult<Vec<SealedItemRecord>>;

    // ── my records (P11)
    /// What `user_id` may see of the records kept about them: their own
    /// origin records (one per confirmed letter, submitted reply and passage
    /// comment, also of ones deleted since), newest first, at most `limit`
    /// (0 → 200, at most 1000; `origins_truncated` says when more exist), and
    /// the sealed copies of troubling letters they deleted (at most 1000,
    /// newest first). Rows are selected by `user_id` only, so nothing of
    /// another user is returned; an unknown user gets empty lists.
    ///
    /// Reads only `origin_records`, `sealed_items` and the letter, reply and
    /// comment tables. It must never read or reflect a preservation request
    /// or a provision to an authority: the answer is the same with and
    /// without one. A record or sealed copy that only a preservation request
    /// keeps (`hold_only`) is never listed. The provisions a person may see
    /// are a separate read, [`Self::user_disclosures`].
    async fn user_records(&self, user_id: &str, limit: u32) -> StorageResult<UserRecords>;
    /// The provisions `user_id` may see in "my records" at `now`: those that
    /// carried one of their records, whose notice date has come
    /// (`notice_from <= now`) and that no secrecy duty hides. Newest first;
    /// each lists the person's own items only. A provision that is hidden,
    /// and a preservation request in any state, leave no trace here: the
    /// answer is the same as if they did not exist.
    async fn user_disclosures(
        &self,
        user_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<UserDisclosure>>;

    // ── requests from authorities (P9). Every write here checks inside its
    //    transaction that the acting account is the representative's
    //    (`Forbidden` otherwise) and appends its register entry in the same
    //    transaction. Nothing here opens a sealed value.
    /// Server console only: marks `account_id` as the representative's
    /// account (`REPRESENTATIVE_SET`), taking the mark from any other
    /// account in the same transaction (`REPRESENTATIVE_CLEARED`), or clears
    /// it. Only an ADMIN can be marked (`Validation`, `role` / `not_admin`).
    /// Setting what is already set changes nothing. A later demotion to
    /// MODERATOR clears the mark ([`Self::update_staff_account`]).
    async fn set_staff_representative(
        &self,
        account_id: &str,
        representative: bool,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount>;
    /// Records a preservation request (`PRESERVATION` entry). From now until
    /// it ends, the purges skip the origin records and sealed copies it
    /// names, and deleting a letter or comment it covers keeps a sealed copy
    /// silently. `expires_at` is `received_at` + `hold_days`.
    async fn create_preservation_hold(
        &self,
        new: NewPreservationHold,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold>;
    /// The one extension of an active request (`PRESERVATION_EXTENDED`):
    /// `expires_at` moves `extension_days` later. A second extension, or one
    /// of a request that ended, is `Conflict`.
    async fn extend_preservation_hold(
        &self,
        hold_id: &str,
        extension_days: u32,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold>;
    /// Ends an active request now (`PRESERVATION_RELEASED`). The sealed
    /// copies kept only because of it go, unless another active request
    /// names them. A request that already ended is `Conflict`.
    async fn release_preservation_hold(
        &self,
        hold_id: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold>;
    /// Daemon 3: ends every active request whose `expires_at` is at or
    /// before `now` (`PRESERVATION_EXPIRED`, no staff account), like a
    /// release. Returns the requests it ended.
    async fn expire_preservation_holds(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<PreservationHold>>;
    async fn get_preservation_hold(&self, hold_id: &str)
    -> StorageResult<Option<PreservationHold>>;
    /// Newest first (`limit` 0 → 100, at most 500), active and ended.
    async fn list_preservation_holds(&self, limit: u32) -> StorageResult<Vec<PreservationHold>>;
    /// Makes a provision: reads exactly what `new.targets` name, hands it to
    /// `build` (which seals the texts and builds the signed bundle), checks
    /// the bundle carries those items and nothing else (stored sealed values
    /// byte for byte), and writes the case, its items and the `PROVISION`
    /// register entry in the same transaction. Returns the bundle file.
    ///
    /// Refused with `Validation`, exporting and recording nothing:
    /// `ground` / `no_export` (a preservation request exports nothing);
    /// `targets[<n>]` / `origin_unavailable` (no sealed origin record),
    /// `text_unavailable` (neither the text nor a sealed copy exists; a
    /// deleted letter answers with the copies made of it, whose period cannot
    /// be checked; a reply or comment deleted on its own with its own copy),
    /// `outside_period`, `duplicate`, `nothing_selected`;
    /// `bundle` / `build_failed` or `invalid`.
    async fn export_disclosure(
        &self,
        new: NewDisclosure,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport>;
    /// Makes a provision of a person's own sealed records to that person
    /// (`SUBJECT_REQUEST`), in the same format, transaction and register as
    /// [`Self::export_disclosure`]. The records are named by the numbers "my
    /// records" shows, and the person sees the provision there at once.
    ///
    /// Refused with `Validation`, exporting and recording nothing: `records` /
    /// `required` or `too_many`; `records[<n>]` / `not_found` (nobody's
    /// number, and also the number of a copy that is kept only because of a
    /// preservation request), `other_person` (it is somebody else's than the
    /// first), `invalid_id`, `origin_unavailable` (nothing was sealed);
    /// `bundle` / `build_failed` or `invalid`. A text that no longer exists is
    /// left out.
    async fn export_own_records(
        &self,
        request: OwnRecordsRequest,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport>;
    /// Files the completion receipt of a provision (`RECEIPT`, the second
    /// entry of the case): the SHA-256 of its scan. A second receipt is
    /// `Conflict`.
    async fn record_disclosure_receipt(
        &self,
        case_id: &str,
        receipt_sha256: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase>;
    /// Changes from when the person may see a provision (`NOTICE_UPDATED`),
    /// by the rule of [`DisclosureNotice`].
    async fn update_disclosure_notice(
        &self,
        case_id: &str,
        notice: DisclosureNotice,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase>;
    async fn get_disclosure_case(
        &self,
        case_id: &str,
    ) -> StorageResult<Option<DisclosureCaseDetail>>;
    /// Newest first (`limit` 0 → 100, at most 500).
    async fn list_disclosure_cases(&self, limit: u32) -> StorageResult<Vec<DisclosureCase>>;
    /// Entries with `seq > after_seq`, ascending (`limit` 0 → 200, at most
    /// 1000).
    async fn list_register_entries(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> StorageResult<Vec<RegisterEntry>>;
    /// Walks the whole register and checks every entry continues the chain
    /// (position, the hash before it, its own hash). Reads only.
    async fn verify_disclosure_register(&self) -> StorageResult<RegisterVerification>;
    /// Counts for the half-yearly report over `[from, to)`.
    async fn disclosure_report(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<DisclosureReport>;
    /// Deletes one reply by the person who wrote it, whatever its status, with
    /// the passage comments they left on the same letter: without the reply
    /// nobody, not even they, could open those again. Its translations, the
    /// feedback on it and the free text of reports about it go too; its place
    /// under the letter is free again. The person's lease on the letter stays
    /// `RESPONDED`, which is how [`Self::claim_letter_for_reply`] knows that
    /// their one answer is used (`IneligibleLetter`), and the origin records go
    /// when their period ends. Audited `DELETED_BY_AUTHOR`.
    ///
    /// `NotFound` for an unknown reply, for one somebody else wrote (the
    /// letter's author included) and for a counselor's. A preservation request
    /// that covers the reply or a comment keeps a sealed copy of it silently,
    /// as for [`Self::delete_comment_with_seal`].
    async fn delete_reply_with_seal(
        &self,
        reply_id: &str,
        writer_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()>;
    /// [`Self::delete_comment`] that keeps a sealed copy silently when an
    /// active preservation request covers the comment (the comment itself,
    /// or everything its author wrote): `seal_copy` is called with the
    /// comment in [`SealedCopyInput::comments`] and an empty `raw_text`, and
    /// the copy is stored `hold_only`. Without a callback, or when sealing
    /// fails, the comment is deleted without a copy (warning logged). The
    /// result is the same in every case.
    async fn delete_comment_with_seal(
        &self,
        comment_id: &str,
        user_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()>;

    // ── raw text sealing upgrade (`hz-server seal-existing`)
    /// Counts letters, replies and passage comments whose original text has not
    /// been sealed to `46hz-raw-v1` yet (`raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL`).
    async fn count_unsealed_raw(&self) -> StorageResult<UnsealedRawCounts>;
    /// Lists up to `limit` unsealed letters, oldest first, for `hz-server seal-existing`.
    async fn list_unsealed_raw_letters(&self, limit: u32) -> StorageResult<Vec<UnsealedRawLetter>>;
    /// Lists up to `limit` unsealed replies, oldest first, for `hz-server seal-existing`.
    async fn list_unsealed_raw_replies(&self, limit: u32) -> StorageResult<Vec<UnsealedRawReply>>;
    /// Lists up to `limit` unsealed passage comments, oldest first, for `hz-server seal-existing`.
    async fn list_unsealed_raw_comments(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<UnsealedRawComment>>;
    /// Atomically replaces one unsealed letter's visible text with its masked
    /// version and stores its `46hz-raw-v1` seal. Returns `false` if already sealed.
    async fn apply_sealed_raw_letter(&self, update: ApplySealedRawLetter) -> StorageResult<bool>;
    /// Atomically replaces one unsealed reply's visible text with its masked
    /// version and stores its `46hz-raw-v1` seal. Returns `false` if already sealed.
    async fn apply_sealed_raw_reply(&self, update: ApplySealedRawReply) -> StorageResult<bool>;
    /// Atomically replaces one unsealed comment's visible text with its masked
    /// version and stores its `46hz-raw-v1` seal. Returns `false` if already sealed.
    async fn apply_sealed_raw_comment(&self, update: ApplySealedRawComment) -> StorageResult<bool>;
    /// Compacts the three text tables so overwritten plaintext tuples do not
    /// linger in free database pages (`VACUUM` on SQLite, `VACUUM FULL` on
    /// `letters`, `replies`, `letter_comments` on PostgreSQL; runs outside any
    /// transaction).
    async fn vacuum_raw_tables(&self) -> StorageResult<()>;

    // ── pending local PII masking queue (`mask_state = 'PENDING'`)
    /// Returns the encrypted `pending_text` column for an author's own `DRAFT`
    /// letter, if present (`None` when not found or not pending).
    async fn get_draft_pending_text(
        &self,
        author_id: &str,
        letter_id: &str,
    ) -> StorageResult<Option<String>>;
    /// Counts letters, replies and passage comments currently waiting for the
    /// local PII masking model (`mask_state = 'PENDING'`).
    async fn count_pending_masking(&self) -> StorageResult<PendingMaskingCounts>;
    /// The pending-masking queue, all kinds in one order: sent letters and
    /// replies that read as a crisis first, drafts (nobody but their writer
    /// waits for them) last, the oldest first within each. At most `limit`.
    async fn pending_masking_queue(&self, limit: u32) -> StorageResult<Vec<PendingMaskingItem>>;
    /// One pending-masking letter; `None` when it no longer waits.
    async fn pending_masking_letter(&self, id: &str)
    -> StorageResult<Option<PendingMaskingLetter>>;
    /// One pending-masking reply; `None` when it no longer waits.
    async fn pending_masking_reply(&self, id: &str) -> StorageResult<Option<PendingMaskingReply>>;
    /// One pending-masking passage comment; `None` when it no longer waits.
    async fn pending_masking_comment(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingComment>>;
    /// Atomically promotes a `PENDING` letter to `FULL`, writing its masked
    /// visible text, clearing `pending_text`, and escalating risk/status if
    /// needed. Returns `None` if the row is no longer `PENDING`.
    async fn complete_pending_letter_masking(
        &self,
        update: CompletePendingLetter,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Letter>>;
    /// Atomically promotes a `PENDING` reply to `FULL`, writing its masked
    /// visible text, clearing `pending_text`, and escalating risk/status if
    /// needed. Returns `None` if the row is no longer `PENDING`.
    async fn complete_pending_reply_masking(
        &self,
        update: CompletePendingReply,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Reply>>;
    /// Atomically promotes a `PENDING` comment to `FULL`, writing its masked
    /// visible text and clearing `pending_text`. Returns `false` if no longer `PENDING`.
    async fn complete_pending_comment_masking(
        &self,
        update: CompletePendingComment,
        now: DateTime<Utc>,
    ) -> StorageResult<bool>;

    // ────────────────────────── cached translations ──────────────────────────

    /// Reads one cached translation for `(target_type, target_id, target_locale)`.
    async fn get_translation(
        &self,
        target_type: TranslationTargetType,
        target_id: &str,
        target_locale: &str,
    ) -> StorageResult<Option<ContentTranslation>>;

    /// Batch-reads cached translations for `target_ids` (optionally filtered to one `target_locale`).
    async fn list_translations(
        &self,
        target_type: TranslationTargetType,
        target_ids: &[String],
        target_locale: Option<&str>,
    ) -> StorageResult<Vec<ContentTranslation>>;

    /// Inserts or replaces the cached translation for `(target_type, target_id, target_locale)`.
    /// `NotFound` when the letter or reply was deleted while the AI was asked:
    /// nothing is stored then.
    async fn upsert_translation(
        &self,
        input: NewContentTranslation,
        now: DateTime<Utc>,
    ) -> StorageResult<ContentTranslation>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_digests_and_sealed_values() {
        let now = Utc::now();
        let session = UserSession {
            token_hash: "5e55".repeat(16),
            user_id: "user-1".into(),
            client: SessionClient::Maui,
            created_at: now,
            last_seen_at: now,
        };
        let new_user = NewUser {
            language: "ko_KR".into(),
            theme_preference: "system".into(),
            age_range: AgeRange::Adult,
            preferred_reply_type: ReplyType::Comfort,
            migration_code_hash: "c0de".repeat(16),
            session_token_hash: "70ce".repeat(16),
            consent_version: Some(hz_core::SENSITIVE_CONSENT_VERSION.into()),
        };
        let origin = NewOriginRecord {
            id: "origin-1".into(),
            user_id: "user-1".into(),
            collected_at: now,
            client: SessionClient::Web,
            os_family: Some(OsFamily::Android),
            seal_state: SealState::Sealed,
            sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----sealed-marker".into()),
            seal_signer: Some("FFFF".into()),
            seal_recipients: vec!["AAAA".into()],
            content_sha256: "ab".repeat(32),
        };
        let copy_report = SealedCopyReportReason {
            reply_id: "reply-1".into(),
            reason: "secret-report-reason".into(),
            reported_at: now,
        };
        let copy_input = SealedCopyInput {
            item_id: "item-1".into(),
            target_type: SealedCopyTargetType::Letter,
            letter_id: "letter-1".into(),
            user_id: "user-1".into(),
            troubling_since: now,
            troubling_reason: "LETTER_REJECTED".into(),
            raw_text: "secret-raw-body".into(),
            processed_text: Some("secret-processed-body".into()),
            report_reasons: vec![copy_report.clone()],
            replies: vec![SealedCopyReply {
                reply_id: "reply-1".into(),
                raw_text: "secret-held-reply".into(),
                coached_text: "secret-held-coached".into(),
                created_at: now,
                raw_sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-raw-reply".into()),
            }],
            comments: vec![SealedCopyComment {
                comment_id: "comment-1".into(),
                selected_text: "secret-held-selection".into(),
                content: "secret-held-comment".into(),
                created_at: now,
                raw_sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-raw-comment".into()),
            }],
            raw_sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-raw-letter".into()),
            edit_sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-edit-letter".into()),
        };
        let copy_payload = SealedCopyPayload {
            sealed: "-----BEGIN 46HZ SEALED RECORD V4-----secret-sealed-copy".into(),
            seal_signer: Some("FFFF".into()),
            seal_recipients: vec!["AAAA".into()],
            content_sha256: "cd".repeat(32),
            raw_sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-payload-raw".into()),
        };
        let sealed_item = SealedItemRecord {
            id: "item-1".into(),
            target_type: SealedCopyTargetType::Letter,
            letter_id: "letter-1".into(),
            user_id: "user-1".into(),
            troubling_since: now,
            troubling_reason: "LETTER_REJECTED".into(),
            sealed: "-----BEGIN 46HZ SEALED RECORD V4-----secret-sealed-record".into(),
            seal_signer: Some("FFFF".into()),
            seal_recipients: vec!["AAAA".into()],
            content_sha256: "cd".repeat(32),
            created_at: now,
            raw_sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-item-raw".into()),
        };
        let raw_seal = RawSealData {
            state: RawSealState::Sealed,
            sealed: Some("-----BEGIN 46HZ SEALED RECORD V4-----secret-raw-data".into()),
            signer: Some("FFFF".into()),
            recipients: vec!["AAAA".into()],
        };
        let unsealed_letter = UnsealedRawLetter {
            id: "letter-2".into(),
            language: "ko_KR".into(),
            raw_text: "secret-unsealed-raw".into(),
            processed_text: "secret-unsealed-proc".into(),
        };
        let printed = format!(
            "{session:?} {new_user:?} {origin:?} {copy_report:?} {copy_input:?} {copy_payload:?} {sealed_item:?} {raw_seal:?} {unsealed_letter:?} {session:#?}"
        );
        for secret in [
            "5e555e55",
            "c0dec0de",
            "70ce70ce",
            "sealed-marker",
            "secret-report-reason",
            "secret-raw-body",
            "secret-processed-body",
            "secret-sealed-copy",
            "secret-sealed-record",
            "secret-held-reply",
            "secret-held-coached",
            "secret-held-selection",
            "secret-held-comment",
            "secret-raw-reply",
            "secret-raw-comment",
            "secret-raw-letter",
            "secret-edit-letter",
            "secret-payload-raw",
            "secret-item-raw",
            "secret-raw-data",
            "secret-unsealed-raw",
            "secret-unsealed-proc",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("user-1") && printed.contains("Maui"));
        assert!(printed.contains("origin-1") && printed.contains("Sealed"));
        assert!(printed.contains("item-1") && printed.contains("LETTER_REJECTED"));
    }

    #[test]
    fn compliance_candidate_debug_hides_the_text() {
        let now = Utc::now();
        let candidate = ComplianceCandidate {
            target_type: IncidentTargetType::Letter,
            id: "letter-1".into(),
            raw_text: "flagged-letter-body-marker".into(),
            classification: "HIGH".into(),
            created_at: now,
            author_handle: "Letter ABCDE".into(),
            origin: Some(OriginSummary {
                collected_at: now,
                client: SessionClient::Maui,
                os_family: Some(OsFamily::Android),
                seal_state: SealState::NoKey,
                tier: OriginTier::Ordinary,
                troubling_since: None,
                troubling_reason: None,
            }),
        };
        let printed = format!("{candidate:?} {candidate:#?}");
        assert!(
            !printed.contains("flagged-letter-body-marker"),
            "the text leaked: {printed}"
        );
        assert!(printed.contains("letter-1") && printed.contains("HIGH"));
        // The wire shape keeps every field.
        let json = serde_json::to_value(&candidate).unwrap();
        assert_eq!(json["rawText"], "flagged-letter-body-marker");
        assert_eq!(json["origin"]["sealState"], "NO_KEY");
        assert_eq!(json["origin"]["osFamily"], "android");
        assert!(json["origin"].get("deviceModel").is_none());
        assert!(json["origin"].get("os").is_none());
    }

    #[test]
    fn user_records_carry_no_sealed_field_and_know_their_keep_until() {
        use chrono::TimeZone;

        let collected = Utc.with_ymd_and_hms(2026, 11, 15, 0, 0, 0).unwrap();
        let since = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        let ordinary = UserOriginRecord {
            id: "origin-1".into(),
            target_type: OriginTargetType::Letter,
            target_id: "letter-1".into(),
            letter_id: Some("letter-1".into()),
            collected_at: collected,
            client: SessionClient::Winui,
            os_family: Some(OsFamily::Windows),
            seal_state: SealState::Sealed,
            tier: OriginTier::Ordinary,
            troubling_since: None,
        };
        assert!(ordinary.target_exists());
        assert_eq!(
            ordinary.retained_until(3, 12),
            Some(Utc.with_ymd_and_hms(2027, 2, 15, 0, 0, 0).unwrap())
        );
        let troubling = UserOriginRecord {
            id: "origin-2".into(),
            target_type: OriginTargetType::Reply,
            target_id: "reply-1".into(),
            letter_id: None,
            tier: OriginTier::Troubling,
            troubling_since: Some(since),
            ..ordinary.clone()
        };
        assert!(!troubling.target_exists());
        assert_eq!(
            troubling.retained_until(3, 12),
            Some(Utc.with_ymd_and_hms(2027, 12, 1, 0, 0, 0).unwrap())
        );
        let copy = UserSealedCopy {
            id: "item-1".into(),
            letter_id: "letter-9".into(),
            troubling_since: since,
            created_at: since + Duration::days(3),
        };
        assert_eq!(
            copy.retained_until(24),
            Some(Utc.with_ymd_and_hms(2028, 12, 1, 0, 0, 0).unwrap())
        );

        let records = UserRecords {
            origins: vec![ordinary, troubling],
            origins_truncated: false,
            sealed_copies: vec![copy],
        };
        let json = serde_json::to_value(&records).unwrap();
        let mut keys: Vec<&str> = json["origins"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "client",
                "collectedAt",
                "id",
                "letterId",
                "osFamily",
                "sealState",
                "targetId",
                "targetType",
                "tier",
                "troublingSince",
            ]
        );
        let mut copy_keys: Vec<&str> = json["sealedCopies"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        copy_keys.sort_unstable();
        assert_eq!(copy_keys, ["createdAt", "id", "letterId", "troublingSince"]);
        assert_eq!(json["origins"][0]["sealState"], "SEALED");
        assert_eq!(json["origins"][0]["client"], "winui");
        assert_eq!(json["origins"][1]["tier"], "TROUBLING");
        assert_eq!(json["originsTruncated"], false);
    }

    #[test]
    fn origin_stats_fill_every_seal_state() {
        let now = Utc::now();
        let stats = OriginStats::from_rows(
            [OriginStateCount {
                seal_state: SealState::Failed,
                last_24_hours: 1,
                last_30_days: 2,
                all_time: 3,
            }],
            Some(now),
        );
        assert_eq!(stats.states.len(), SealState::ALL.len());
        let order: Vec<SealState> = stats.states.iter().map(|s| s.seal_state).collect();
        assert_eq!(order, SealState::ALL);
        assert_eq!(stats.count(SealState::Failed).all_time, 3);
        assert_eq!(stats.count(SealState::Sealed).all_time, 0);
        assert_eq!(stats.newest_failed_at, Some(now));
        let empty = OriginStats::from_rows([], None);
        assert!(empty.states.iter().all(|s| s.all_time == 0));
        assert_eq!(empty.newest_failed_at, None);
    }
}
