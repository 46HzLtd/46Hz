//! Canonical 46Hz domain enums and persisted entities.
//!
//! Enum wire values are UPPER_SNAKE_CASE strings, byte-identical to the
//! original Prisma enums so existing clients and exported packets stay valid.

use chrono::{DateTime, Months, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

macro_rules! wire_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $($variant:ident => $wire:literal),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
        pub enum $name {
            $(
                #[serde(rename = $wire)]
                $variant,
            )+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $wire,)+
                }
            }

            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($wire => Some($name::$variant),)+
                    _ => None,
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = crate::error::DomainError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::parse(value).ok_or_else(|| crate::error::DomainError::InvalidEnum {
                    kind: stringify!($name),
                    value: value.to_owned(),
                })
            }
        }
    };
}

wire_enum! {
    /// Self-declared age band (no birthdate is ever collected).
    AgeRange { Under18 => "UNDER_18", Adult => "ADULT" }
}

wire_enum! {
    /// The age band a person picks at onboarding. Request only: `UNDER_14`
    /// creates no account and stores nothing (the client shows the support
    /// screen and the youth line instead), so it is never a stored
    /// [`AgeRange`] and never appears in a response.
    OnboardAgeRange { Under14 => "UNDER_14", Under18 => "UNDER_18", Adult => "ADULT" }
}

impl OnboardAgeRange {
    /// The band stored on the new user, or `None` for `UNDER_14`, which must
    /// be refused before anything is written.
    pub const fn stored(self) -> Option<AgeRange> {
        match self {
            OnboardAgeRange::Under14 => None,
            OnboardAgeRange::Under18 => Some(AgeRange::Under18),
            OnboardAgeRange::Adult => Some(AgeRange::Adult),
        }
    }
}

impl From<AgeRange> for OnboardAgeRange {
    fn from(value: AgeRange) -> Self {
        match value {
            AgeRange::Under18 => OnboardAgeRange::Under18,
            AgeRange::Adult => OnboardAgeRange::Adult,
        }
    }
}

/// The version of the wording a person agrees to when they consent to the
/// processing of sensitive information at onboarding (`onboarding.consent*`
/// in `shared/locales`). It names that text, so it changes in the same commit
/// as the text and is not a live setting: an operator cannot change what the
/// shipped screens say. It is stored with the consent
/// (`users.consent_version`).
pub const SENSITIVE_CONSENT_VERSION: &str = "2026-12-25";

/// The oldest consent this build still accepts, or `None` while every consent
/// ever given is still good. `Some` only in the commit that changes what the
/// consent covers: the text, the summary of what changed (`consent.changes`),
/// `onboarding.consentVersion`, [`SENSITIVE_CONSENT_VERSION`] and this then
/// say the same version. A person
/// whose stored consent is older is asked again
/// ([`needs_consent_renewal`]); until they agree they send nothing new, and
/// still read, delete, report and get help.
pub const REQUIRED_CONSENT_VERSION: Option<&str> = None;

/// Whether a person has to be asked again: their consent is missing, is not a
/// dated version (a draft's), or is older than `required`. A later one (given
/// in a newer app) is enough.
pub fn needs_consent_renewal(stored: Option<&str>, required: Option<&str>) -> bool {
    let Some(required) = required else {
        return false;
    };
    stored.is_none_or(|stored| !is_dated_version(stored) || stored < required)
}

/// `YYYY-MM-DD`: versions of this shape compare as text.
fn is_dated_version(value: &str) -> bool {
    value.len() == 10
        && value.bytes().enumerate().all(|(at, b)| match at {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// Longest consent version storage accepts.
pub const CONSENT_VERSION_MAX_LEN: usize = 32;

/// Whether `value` is shaped like a consent version: 1 to
/// [`CONSENT_VERSION_MAX_LEN`] ASCII letters, digits, `.`, `-` or `_`. This is
/// the shape only; which versions a server accepts is its own decision.
pub fn is_valid_consent_version(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= CONSENT_VERSION_MAX_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

wire_enum! {
    /// The kind of reply a writer hopes to receive.
    ReplyType {
        Comfort => "COMFORT",
        Advice => "ADVICE",
        SimilarExperiences => "SIMILAR_EXPERIENCES",
        JustBeingHeard => "JUST_BEING_HEARD",
    }
}

wire_enum! {
    /// Safety classification produced by the AI middleware or the offline safety net.
    RiskLevel {
        Normal => "NORMAL",
        Sensitive => "SENSITIVE",
        High => "HIGH",
        Blocked => "BLOCKED",
    }
}

wire_enum! {
    LetterStatus {
        Draft => "DRAFT",
        Pending => "PENDING",
        Approved => "APPROVED",
        Rejected => "REJECTED",
        RoutedToSupport => "ROUTED_TO_SUPPORT",
    }
}

wire_enum! {
    ReplyStatus { Pending => "PENDING", Approved => "APPROVED", Rejected => "REJECTED" }
}

wire_enum! {
    /// 15-minute exclusive reply lease lifecycle.
    MatchStatus {
        Offered => "OFFERED",
        Responded => "RESPONDED",
        Skipped => "SKIPPED",
        Expired => "EXPIRED",
    }
}

wire_enum! {
    ModerationTargetType {
        Letter => "LETTER",
        Reply => "REPLY",
        User => "USER",
        SupportResource => "SUPPORT_RESOURCE",
        SystemSettings => "SYSTEM_SETTINGS",
    }
}

wire_enum! {
    /// Who performed a moderation event.
    ActorRole {
        Admin => "ADMIN",
        Moderator => "MODERATOR",
        System => "SYSTEM",
        Counselor => "COUNSELOR",
    }
}

wire_enum! {
    /// Privileged console role. `Admin` has every `Moderator` capability plus
    /// system administration (staff accounts, settings, resources, users,
    /// access log). Both `Admin` and `Moderator` moderate peer content and
    /// answer the counselor pool (letters of people aged 14 to 17 on
    /// `/admin/counsel`) ([`StaffRole::can_moderate`], [`StaffRole::can_counsel`]).
    StaffRole { Admin => "ADMIN", Moderator => "MODERATOR" }
}

wire_enum! {
    /// Who may answer a letter (`letters.pool`), decided from its author's
    /// stored age band when it is written: `PEER` letters go to the peer
    /// reply pool; the letters of people aged 14 to 17 (`AgeRange::Under18`)
    /// are `COUNSELOR` letters, answered only by counselors from the staff
    /// console, never by peers.
    LetterPool { Peer => "PEER", Counselor => "COUNSELOR" }
}

impl LetterPool {
    /// The pool of a letter written by someone of this age band.
    pub const fn for_author(age_range: AgeRange) -> Self {
        match age_range {
            AgeRange::Under18 => LetterPool::Counselor,
            AgeRange::Adult => LetterPool::Peer,
        }
    }
}

wire_enum! {
    /// What a `users` row is (`users.kind`): a `PERSON` who onboarded, or the
    /// row behind a counselor's replies (`COUNSELOR`, created with the
    /// counselor's first reply and linked from its staff account). A
    /// counselor row has no session, no migration code and no age band of
    /// its own; it is left out of user counts and lists, the mailbox expiry
    /// and trust scores.
    UserKind { Person => "PERSON", Counselor => "COUNSELOR" }
}

wire_enum! {
    /// Lifecycle of a personal staff account (`staff_accounts.status`):
    /// `ACTIVE` from its creation (its sign-in words exist from then on) or
    /// `DISABLED`. Accounts are never deleted, so every audit row keeps naming
    /// a real account.
    StaffAccountStatus { Active => "ACTIVE", Disabled => "DISABLED" }
}

wire_enum! {
    /// What happened to a staff account (`staff_account_events.action`).
    /// `PASSPHRASE_CHANGED`: the signed-in holder rotated their own three
    /// sign-in words.
    /// `RESET`: an admin or the server console issued new sign-in words and
    /// ended the account's sessions.
    /// `REPRESENTATIVE_SET` / `REPRESENTATIVE_CLEARED`: the server console
    /// marked the account as the representative's (the only account that may
    /// receive requests from authorities), or took the mark away.
    /// `TOTP_ENABLED`: the holder registered an authenticator app, at their
    /// first sign-in or in place of the one before. `TOTP_DISABLED`: a reset
    /// took the registered app away (the next sign-in registers one again).
    /// Kept only so older rows still read, never written again:
    /// `LOCKED` (the retired per-account lockout), and `ENROLLED` /
    /// `PASSKEY_ADDED` / `PASSKEY_REMOVED` / `PASSKEY_RENAMED` (the retired
    /// WebAuthn passkeys).
    StaffEventAction {
        Created => "CREATED",
        PassphraseChanged => "PASSPHRASE_CHANGED",
        TotpEnabled => "TOTP_ENABLED",
        TotpDisabled => "TOTP_DISABLED",
        RoleChanged => "ROLE_CHANGED",
        Renamed => "RENAMED",
        Disabled => "DISABLED",
        Enabled => "ENABLED",
        Reset => "RESET",
        Locked => "LOCKED",
        DevAccountDisabled => "DEV_ACCOUNT_DISABLED",
        RepresentativeSet => "REPRESENTATIVE_SET",
        RepresentativeCleared => "REPRESENTATIVE_CLEARED",
        Enrolled => "ENROLLED",
        PasskeyAdded => "PASSKEY_ADDED",
        PasskeyRemoved => "PASSKEY_REMOVED",
        PasskeyRenamed => "PASSKEY_RENAMED",
    }
}

impl StaffEventAction {
    /// Values only older rows carry: nothing writes them any more.
    pub const HISTORICAL: &'static [StaffEventAction] = &[
        StaffEventAction::Locked,
        StaffEventAction::Enrolled,
        StaffEventAction::PasskeyAdded,
        StaffEventAction::PasskeyRemoved,
        StaffEventAction::PasskeyRenamed,
    ];

    /// Whether only older rows carry this value.
    pub fn is_historical(self) -> bool {
        Self::HISTORICAL.contains(&self)
    }
}

wire_enum! {
    /// What an origin record was collected for: a confirmed letter, a
    /// submitted reply or a passage comment.
    OriginTargetType { Letter => "LETTER", Reply => "REPLY", Comment => "COMMENT" }
}

wire_enum! {
    /// The operating system family of the device behind an origin record:
    /// the only thing staff see of what a device reported about itself (the
    /// exact model and OS are sealed). Self-reported, so it may be untrue;
    /// absent when nothing was reported. `other` is a named OS outside the
    /// list.
    OsFamily {
        Android => "android",
        Ios => "ios",
        Windows => "windows",
        Macos => "macos",
        Linux => "linux",
        Chromeos => "chromeos",
        Other => "other",
    }
}

impl OsFamily {
    /// The family of an operating system name such as `Android 14`,
    /// `Windows 11`, `macOS 14.5`, `iOS`, `Chrome OS` or `Linux`: decided by
    /// how the name starts, ignoring case. `None` for an empty name.
    /// Migration 0007 derives the family of older rows by the same rule.
    pub fn from_os_name(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        let starts = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
        Some(if starts(&["android"]) {
            OsFamily::Android
        } else if starts(&["ios", "ipados", "iphone"]) {
            OsFamily::Ios
        } else if starts(&["windows"]) {
            OsFamily::Windows
        } else if starts(&["macos", "mac os"]) {
            OsFamily::Macos
        } else if starts(&["chrome os", "chromeos", "chromium os"]) {
            OsFamily::Chromeos
        } else if starts(&["linux"]) {
            OsFamily::Linux
        } else {
            OsFamily::Other
        })
    }
}

wire_enum! {
    /// Whether an origin record carries a sealed network origin, and if not,
    /// why: `SEALED` (signed and sealed to the representative's key(s)),
    /// `NO_KEY` (no seal keys configured; development only, production refuses
    /// to start without them), `NO_ADDRESS` (the client address could not be
    /// determined) or `FAILED` (sealing failed; the submission was still
    /// accepted).
    SealState {
        Sealed => "SEALED",
        NoKey => "NO_KEY",
        NoAddress => "NO_ADDRESS",
        Failed => "FAILED",
    }
}

wire_enum! {
    /// Whether a letter, reply or comment carries its sealed original raw text
    /// (`46hz-raw-v1`): `SEALED`, `NO_KEY` (no seal keys configured; development
    /// only), or `FAILED` (sealing failed; the submission was still accepted).
    RawSealState {
        Sealed => "SEALED",
        NoKey => "NO_KEY",
        Failed => "FAILED",
    }
}

wire_enum! {
    /// Masking status of a stored letter, reply or comment: `FULL` (masked and
    /// readable in the visible columns) or `PENDING` (rule-masked copy encrypted
    /// in `pending_text` while waiting for the local PII model).
    MaskState {
        Full => "FULL",
        Pending => "PENDING",
    }
}

#[allow(clippy::derivable_impls)] // `wire_enum!` does not accept a `#[default]` variant attribute.
impl Default for MaskState {
    fn default() -> Self {
        Self::Full
    }
}

wire_enum! {
    /// Retention tier of an origin record: ordinary records expire after
    /// `originRetentionMonths`; troubling ones are kept for
    /// `troublingRetentionMonths` from `troubling_since` (and a deleted troubling
    /// letter's sealed copy follows the same window).
    OriginTier { Ordinary => "ORDINARY", Troubling => "TROUBLING" }
}

/// Alias emphasizing retention semantics alongside [`OriginTier`].
pub type RetentionTier = OriginTier;

impl OriginTier {
    /// Computes the retention expiration instant in calendar months for this tier.
    ///
    /// Ordinary origin records expire `origin_retention_months` after collection;
    /// troubling origin records (and sealed backup copies of deleted troubling
    /// letters) expire `troubling_retention_months` after `troubling_since`
    /// (falling back to `collected_at` if `troubling_since` is absent).
    pub fn retention_until(
        self,
        collected_at: DateTime<Utc>,
        troubling_since: Option<DateTime<Utc>>,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Option<DateTime<Utc>> {
        match self {
            OriginTier::Ordinary => {
                collected_at.checked_add_months(Months::new(origin_retention_months))
            }
            OriginTier::Troubling => troubling_since
                .unwrap_or(collected_at)
                .checked_add_months(Months::new(troubling_retention_months)),
        }
    }
}

wire_enum! {
    /// Target kind stored in `sealed_items` (`LETTER` when an author deletes a
    /// troubling letter or a letter whose replies/comments were troubling).
    SealedCopyTargetType { Letter => "LETTER" }
}

/// Letter-level deletion retention metadata derived strictly from tier and
/// `troubling_since` (never exposes preservation holds or disclosure cases).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LetterRetentionInfo {
    pub retained_on_delete: bool,
    pub troubling_since: Option<DateTime<Utc>>,
    pub troubling_reason: Option<String>,
    pub retained_until: Option<DateTime<Utc>>,
}

wire_enum! {
    /// Outcome recorded in `staff_access_log` for each staff console or MCP access.
    AccessLogOutcome {
        Allowed => "ALLOWED",
        Denied => "DENIED",
        NotFound => "NOT_FOUND",
        Rejected => "REJECTED",
        Error => "ERROR",
    }
}

wire_enum! {
    /// The paper a request from an authority rests on (P9). Only these open
    /// anything: a search-and-seizure warrant, a court-approved request for
    /// communication records (also one made urgently and approved after), a
    /// court order, and a written emergency request when a life is in
    /// imminent danger (Personal Information Protection Act, Art. 18(2)3).
    /// `PRESERVATION` opens nothing: it only keeps the named records from
    /// being deleted. `SUBJECT_REQUEST` is no paper of an authority: the
    /// person asked for their own records (Art. 35 of the same act), and what
    /// leaves goes to them.
    DisclosureGround {
        Warrant => "WARRANT",
        CourtApprovedRequest => "COURT_APPROVED_REQUEST",
        CourtOrder => "COURT_ORDER",
        Emergency => "EMERGENCY",
        Preservation => "PRESERVATION",
        SubjectRequest => "SUBJECT_REQUEST",
    }
}

impl DisclosureGround {
    /// Whether the records go to the person they are about, not to an
    /// authority.
    pub const fn is_subject_request(self) -> bool {
        matches!(self, DisclosureGround::SubjectRequest)
    }

    /// Whether anything may leave the server on this ground. A preservation
    /// request never exports. Every ground that exports may carry every item
    /// kind: an emergency provision too may carry the text of a letter, reply
    /// or comment (live or as a sealed copy) when the representative judges
    /// that the rescue needs it. The server never refuses what could save a
    /// life; the representative decides, offline, what leaves.
    pub const fn allows_export(self) -> bool {
        !matches!(self, DisclosureGround::Preservation)
    }
}

wire_enum! {
    /// What one item of an exported bundle is: the sealed origin record of a
    /// letter, reply or comment (`ORIGIN`), its text sealed at export time
    /// (`TEXT`), or the sealed copy kept of a deleted letter (`SEALED_COPY`).
    DisclosureItemKind {
        Origin => "ORIGIN",
        Text => "TEXT",
        SealedCopy => "SEALED_COPY",
    }
}

wire_enum! {
    /// What a preservation request names: one letter, reply or comment,
    /// every record of one person (`USER`), or one sealed copy of a deleted
    /// letter (`SEALED_COPY`, a `sealed_items` row). A target covers exactly
    /// itself; only `USER` covers everything that person wrote. Storage adds
    /// a `SEALED_COPY` item by itself when a letter or comment is deleted
    /// while a request covers it.
    HoldTargetType {
        Letter => "LETTER",
        Reply => "REPLY",
        Comment => "COMMENT",
        User => "USER",
        SealedCopy => "SEALED_COPY",
    }
}

impl From<OriginTargetType> for HoldTargetType {
    fn from(value: OriginTargetType) -> Self {
        match value {
            OriginTargetType::Letter => HoldTargetType::Letter,
            OriginTargetType::Reply => HoldTargetType::Reply,
            OriginTargetType::Comment => HoldTargetType::Comment,
        }
    }
}

wire_enum! {
    /// What a cached translation belongs to (`content_translations.target_type`).
    TranslationTargetType {
        Letter => "LETTER",
        Reply => "REPLY",
    }
}

wire_enum! {
    /// How a preservation request ended: released by the representative, or
    /// its period ran out.
    HoldEnd { Released => "RELEASED", Expired => "EXPIRED" }
}

wire_enum! {
    /// What one entry of the disclosure register records. The register is
    /// append-only and hash-chained; nothing in it is ever changed. Every
    /// kind is written by the operation it records, in that operation's
    /// transaction (schema 17 retired the hand-written `MANIFEST` and
    /// `DISC_SHREDDED`).
    RegisterEntryKind {
        Preservation => "PRESERVATION",
        PreservationExtended => "PRESERVATION_EXTENDED",
        PreservationReleased => "PRESERVATION_RELEASED",
        PreservationExpired => "PRESERVATION_EXPIRED",
        Provision => "PROVISION",
        Receipt => "RECEIPT",
        NoticeUpdated => "NOTICE_UPDATED",
    }
}

impl RiskLevel {
    /// Severity ordering used when re-screening edited text: a re-check may only
    /// escalate a letter, never downgrade it.
    pub const fn severity(self) -> u8 {
        match self {
            RiskLevel::Normal => 0,
            RiskLevel::Sensitive => 1,
            RiskLevel::High => 2,
            RiskLevel::Blocked => 3,
        }
    }

    pub fn max(self, other: RiskLevel) -> RiskLevel {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }

    /// The level an automatic reading may give a letter: HIGH at the most. Only
    /// a person rejects a letter. Word lists and models take despair, a quoted
    /// threat or a joke for a threat, so their BLOCKED is held like HIGH: kept
    /// from peers, staff alerted, its writer shown where to get help.
    pub const fn for_letter(self) -> RiskLevel {
        match self {
            RiskLevel::Blocked => RiskLevel::High,
            level => level,
        }
    }

    /// Combines two automatic readings of one letter (before and after masking,
    /// before and after an edit, the word lists, the model): the higher one, as
    /// far as [`RiskLevel::for_letter`] allows. Replies and comments use
    /// [`RiskLevel::max`].
    pub fn combine_for_letter(self, other: RiskLevel) -> RiskLevel {
        self.max(other).for_letter()
    }
}

impl StaffRole {
    pub const fn actor(self) -> ActorRole {
        match self {
            StaffRole::Admin => ActorRole::Admin,
            StaffRole::Moderator => ActorRole::Moderator,
        }
    }

    pub const fn is_admin(self) -> bool {
        matches!(self, StaffRole::Admin)
    }

    /// May read and moderate content, reports and the moderation log
    /// (ADMIN or MODERATOR).
    pub const fn can_moderate(self) -> bool {
        matches!(self, StaffRole::Admin | StaffRole::Moderator)
    }

    /// May read and answer the counselor pool (ADMIN or MODERATOR).
    pub const fn can_counsel(self) -> bool {
        matches!(self, StaffRole::Admin | StaffRole::Moderator)
    }
}

/// The staff account behind an audited action: its role at the time and its
/// id (`moderation_events.actor_id`). There is deliberately no `Default` and
/// no conversion from a bare [`StaffRole`]: every staff action names the
/// account that did it, and only system actions are written without one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StaffActor {
    pub role: StaffRole,
    pub account_id: String,
}

impl StaffActor {
    pub fn new(role: StaffRole, account_id: impl Into<String>) -> Self {
        Self {
            role,
            account_id: account_id.into(),
        }
    }

    /// The audit role (`moderation_events.actor_role`).
    pub const fn actor_role(&self) -> ActorRole {
        self.role.actor()
    }
}

/// Supported UI locales. `debug` is an admin-only pseudo locale that renders raw keys.
pub const SUPPORTED_LOCALES: &[&str] = &["ko_KR", "en_US", "zh_CN"];
pub const DEBUG_LOCALE: &str = "debug";
pub const SUPPORTED_THEMES: &[&str] = &["system", "light", "dark"];

pub fn is_supported_locale(value: &str) -> bool {
    SUPPORTED_LOCALES.contains(&value)
}

pub fn is_supported_theme(value: &str) -> bool {
    SUPPORTED_THEMES.contains(&value)
}

/// Stands in for a secret or private value in a hand-written `Debug`
/// (`<redacted>`); the value itself is never read.
pub struct Redacted;

impl std::fmt::Debug for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// How a hand-written `Debug` shows user-written text: its length only.
pub struct RedactedText(usize);

impl RedactedText {
    pub fn of(text: &str) -> Self {
        Self(text.chars().count())
    }
}

impl std::fmt::Debug for RedactedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} chars redacted>", self.0)
    }
}

/// How a hand-written `Debug` shows a collection of private entries: the
/// count only.
pub struct RedactedCount(pub usize);

impl std::fmt::Debug for RedactedCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} redacted>", self.0)
    }
}

/// `Debug` is written by hand: credential digests never reach logs or panic
/// messages (only their presence is shown). No network origin is kept on the
/// user: origins are sealed per letter, reply and comment (`origin_records`).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub anonymous_handle: String,
    /// SHA-256 hex digest of the normalized `46HZ-XXXX-XXXX` migration code.
    pub migration_code_hash: Option<String>,
    /// SHA-256 hex digest of the opaque session token (cookie or bearer).
    pub session_token_hash: Option<String>,
    pub language: String,
    pub theme_preference: String,
    pub age_range: AgeRange,
    pub preferred_reply_type: ReplyType,
    pub trust_score: i32,
    pub suspended_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// When the person consented to the processing of sensitive information
    /// (at onboarding). `None` for an account created before schema 10 or
    /// without a consent (seeds, tools).
    #[serde(default)]
    pub sensitive_consent_at: Option<DateTime<Utc>>,
    /// The version of the consent wording they agreed to
    /// ([`SENSITIVE_CONSENT_VERSION`] at that time); present exactly when
    /// `sensitive_consent_at` is.
    #[serde(default)]
    pub consent_version: Option<String>,
}

/// `"<redacted>"` for a present secret-derived value, `"<none>"` otherwise.
pub fn redacted_presence<T>(value: &Option<T>) -> &'static str {
    if value.is_some() {
        "<redacted>"
    } else {
        "<none>"
    }
}

impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("User")
            .field("id", &self.id)
            .field("anonymous_handle", &self.anonymous_handle)
            .field(
                "migration_code_hash",
                &redacted_presence(&self.migration_code_hash),
            )
            .field(
                "session_token_hash",
                &redacted_presence(&self.session_token_hash),
            )
            .field("language", &self.language)
            .field("theme_preference", &self.theme_preference)
            .field("age_range", &self.age_range)
            .field("preferred_reply_type", &self.preferred_reply_type)
            .field("trust_score", &self.trust_score)
            .field("suspended_at", &self.suspended_at)
            .field("created_at", &self.created_at)
            .field("sensitive_consent_at", &self.sensitive_consent_at)
            .field("consent_version", &self.consent_version)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Letter {
    pub id: String,
    pub author_id: String,
    pub raw_text: String,
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    pub language: String,
    pub status: LetterStatus,
    pub max_replies: i32,
    /// Who may answer it (set from the author's age band when it is written).
    pub pool: LetterPool,
    /// Local PII masking status (`FULL` or `PENDING`).
    #[serde(default)]
    pub mask_state: MaskState,
    /// Schumann Resonance delayed-delivery timestamp: peers only see the letter
    /// once `available_at <= now`.
    pub available_at: DateTime<Utc>,
    /// Set by the dispatch daemon once the arrival notification was emitted.
    pub dispatched_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub id: String,
    pub letter_id: String,
    pub responder_id: String,
    pub raw_text: String,
    pub coached_text: String,
    pub status: ReplyStatus,
    /// The risk the automatic screen gave the reply when it was submitted
    /// (`hz_core::routing::reply_routing`), or the lower risk a moderator
    /// approved a HIGH reply with. `None` for a reply submitted before replies
    /// were screened (schema 15).
    #[serde(default)]
    pub risk_level: Option<RiskLevel>,
    /// Local PII masking status (`FULL` or `PENDING`).
    #[serde(default)]
    pub mask_state: MaskState,
    /// Schumann Resonance delayed-delivery timestamp for inbox arrival. `None`
    /// until a moderator approves the reply.
    pub delivered_at: Option<DateTime<Utc>>,
    /// Set by the dispatch daemon once the arrival notification was emitted.
    pub dispatched_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub id: String,
    pub letter_id: String,
    pub responder_id: String,
    pub status: MatchStatus,
    pub match_reason: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Feedback {
    pub id: String,
    pub reply_id: String,
    pub from_user_id: String,
    pub felt_understood: bool,
    pub helpful: bool,
    pub too_judgmental: bool,
    pub too_much_advice: bool,
    pub report_reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModerationEvent {
    pub id: String,
    pub target_type: ModerationTargetType,
    pub target_id: String,
    pub actor_role: ActorRole,
    /// The staff account that acted; `None` for system actions and for rows
    /// written before personal accounts (schema 6).
    pub actor_id: Option<String>,
    /// The acting account's current display name, joined at read time by
    /// the moderation log (`None` elsewhere and without an account).
    pub actor_name: Option<String>,
    pub action: String,
    pub reason: Option<String>,
    pub previous_status: Option<String>,
    pub new_status: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportResource {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `KR` or `CN` only (strict geographic crisis boundary).
    pub region: String,
    pub language: String,
    pub url: Option<String>,
    pub phone: Option<String>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LetterComment {
    pub id: String,
    pub letter_id: String,
    pub author_id: String,
    pub selected_text: String,
    pub content: String,
    /// Local PII masking status (`FULL` or `PENDING`).
    #[serde(default)]
    pub mask_state: MaskState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Cached AI translation of a masked letter or reply (`content_translations`).
/// `Debug` hides `translated_text` so letter/reply translations never leak to logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentTranslation {
    pub id: String,
    pub target_type: TranslationTargetType,
    pub target_id: String,
    pub target_locale: String,
    pub source_locale: Option<String>,
    /// Lowercase SHA-256 hex digest of the masked source text that was translated.
    pub source_hash: String,
    pub translated_text: String,
    pub model: String,
    pub created_at: DateTime<Utc>,
}

impl std::fmt::Debug for ContentTranslation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentTranslation")
            .field("id", &self.id)
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("target_locale", &self.target_locale)
            .field("source_locale", &self.source_locale)
            .field("source_hash", &self.source_hash)
            .field("translated_text", &RedactedText::of(&self.translated_text))
            .field("model", &self.model)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Generates a new collision-resistant primary key (CUID2).
pub fn new_id() -> String {
    cuid2::create_id()
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn an_older_missing_or_undated_consent_is_asked_again() {
        let required = Some("2027-01-15");
        for stored in [None, Some("2026-12-03"), Some("2026-11-draft"), Some("")] {
            assert!(needs_consent_renewal(stored, required), "{stored:?}");
            assert!(!needs_consent_renewal(stored, None), "{stored:?}");
        }
        for stored in ["2027-01-15", "2027-01-16", "2028-01-01"] {
            assert!(!needs_consent_renewal(Some(stored), required), "{stored}");
        }
        if let Some(required) = REQUIRED_CONSENT_VERSION {
            assert!(is_dated_version(required));
        }
        assert!(is_dated_version(SENSITIVE_CONSENT_VERSION));
    }

    #[test]
    fn staff_events_keep_their_retired_values_readable() {
        for wire in [
            "ENROLLED",
            "PASSKEY_ADDED",
            "PASSKEY_REMOVED",
            "PASSKEY_RENAMED",
            // Older rows: still parsed, never written again.
            "LOCKED",
            // Written again since authenticator apps came back.
            "PASSPHRASE_CHANGED",
            "TOTP_ENABLED",
            "TOTP_DISABLED",
        ] {
            let action = StaffEventAction::parse(wire).expect(wire);
            assert_eq!(action.as_str(), wire);
        }
        assert_eq!(StaffEventAction::ALL.len(), 17);
        let historical: Vec<_> = StaffEventAction::ALL
            .iter()
            .filter(|a| a.is_historical())
            .map(|a| a.as_str())
            .collect();
        assert_eq!(
            historical,
            [
                "LOCKED",
                "ENROLLED",
                "PASSKEY_ADDED",
                "PASSKEY_REMOVED",
                "PASSKEY_RENAMED"
            ]
        );
        assert!(!StaffEventAction::PassphraseChanged.is_historical());
        assert!(!StaffEventAction::Reset.is_historical());
        assert!(!StaffEventAction::TotpEnabled.is_historical());
        assert!(!StaffEventAction::TotpDisabled.is_historical());
    }

    #[test]
    fn user_debug_redacts_digests() {
        let at = Utc.with_ymd_and_hms(2026, 11, 3, 0, 0, 0).unwrap();
        let user = User {
            id: "user-1".into(),
            anonymous_handle: "Letter ABCDE".into(),
            migration_code_hash: Some("c0de0digest0c0de0digest".into()),
            session_token_hash: Some("5e55100digest5e55100".into()),
            language: "ko_KR".into(),
            theme_preference: "system".into(),
            age_range: AgeRange::Adult,
            preferred_reply_type: ReplyType::Comfort,
            trust_score: 50,
            suspended_at: None,
            created_at: at,
            sensitive_consent_at: Some(at),
            consent_version: Some(SENSITIVE_CONSENT_VERSION.into()),
        };
        let printed = format!("{user:?} {user:#?}");
        for secret in ["c0de0digest", "5e55100digest"] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("user-1"));
        assert!(printed.contains("<redacted>"));
        assert!(printed.contains(SENSITIVE_CONSENT_VERSION));
        let anonymous = User {
            migration_code_hash: None,
            ..user
        };
        assert!(format!("{anonymous:?}").contains("migration_code_hash: \"<none>\""));
    }

    #[test]
    fn a_user_stored_before_the_consent_columns_still_deserializes() {
        let json = serde_json::json!({
            "id": "user-1",
            "anonymousHandle": "Letter ABCDE",
            "migrationCodeHash": null,
            "sessionTokenHash": null,
            "language": "ko_KR",
            "themePreference": "system",
            "ageRange": "ADULT",
            "preferredReplyType": "COMFORT",
            "trustScore": 50,
            "suspendedAt": null,
            "createdAt": "2026-11-03T00:00:00Z"
        });
        let user: User = serde_json::from_value(json).unwrap();
        assert_eq!(user.sensitive_consent_at, None);
        assert_eq!(user.consent_version, None);
        let wire = serde_json::to_value(&user).unwrap();
        assert!(wire["sensitiveConsentAt"].is_null());
        assert!(wire["consentVersion"].is_null());
    }

    #[test]
    fn the_onboarding_age_band_never_stores_under_14() {
        let wire: Vec<&str> = OnboardAgeRange::ALL.iter().map(|a| a.as_str()).collect();
        assert_eq!(wire, ["UNDER_14", "UNDER_18", "ADULT"]);
        assert_eq!(OnboardAgeRange::Under14.stored(), None);
        assert_eq!(OnboardAgeRange::Under18.stored(), Some(AgeRange::Under18));
        assert_eq!(OnboardAgeRange::Adult.stored(), Some(AgeRange::Adult));
        // The stored band and the response stay as they were: two values.
        assert_eq!(AgeRange::ALL, [AgeRange::Under18, AgeRange::Adult]);
        assert_eq!(AgeRange::parse("UNDER_14"), None);
        for stored in AgeRange::ALL {
            assert_eq!(OnboardAgeRange::from(*stored).stored(), Some(*stored));
            assert_eq!(
                OnboardAgeRange::parse(stored.as_str()),
                Some(OnboardAgeRange::from(*stored)),
                "every stored band is a valid request value"
            );
        }
        assert_eq!(
            serde_json::from_str::<OnboardAgeRange>("\"UNDER_14\"").unwrap(),
            OnboardAgeRange::Under14
        );
        assert_eq!(OnboardAgeRange::parse("under_14"), None);
    }

    #[test]
    fn consent_versions_have_a_bounded_plain_shape() {
        assert!(is_valid_consent_version(SENSITIVE_CONSENT_VERSION));
        assert!(is_valid_consent_version("1"));
        assert!(is_valid_consent_version("2026-12_v1.0"));
        assert!(is_valid_consent_version(
            &"a".repeat(CONSENT_VERSION_MAX_LEN)
        ));
        for bad in [
            "",
            " ",
            "2026 11",
            " 2026-11",
            "2026-11\n",
            "버전1",
            "v1;drop",
            "<b>",
        ] {
            assert!(!is_valid_consent_version(bad), "{bad:?}");
        }
        assert!(!is_valid_consent_version(
            &"a".repeat(CONSENT_VERSION_MAX_LEN + 1)
        ));
    }

    #[test]
    fn origin_enums_use_their_wire_values() {
        assert_eq!(OriginTargetType::Letter.as_str(), "LETTER");
        assert_eq!(SealState::parse("NO_KEY"), Some(SealState::NoKey));
        assert_eq!(SealState::ALL.len(), 4);
        assert_eq!(OriginTier::Troubling.as_str(), "TROUBLING");
        assert_eq!(SealedCopyTargetType::Letter.as_str(), "LETTER");
        assert_eq!(
            SealedCopyTargetType::parse("LETTER"),
            Some(SealedCopyTargetType::Letter)
        );
        let base = Utc.with_ymd_and_hms(2026, 11, 15, 0, 0, 0).unwrap();
        let later = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        assert_eq!(
            OriginTier::Ordinary.retention_until(base, None, 3, 12),
            Some(Utc.with_ymd_and_hms(2027, 2, 15, 0, 0, 0).unwrap())
        );
        assert_eq!(
            OriginTier::Troubling.retention_until(base, Some(later), 3, 12),
            Some(Utc.with_ymd_and_hms(2027, 12, 1, 0, 0, 0).unwrap())
        );
        assert_eq!(
            serde_json::to_string(&SealState::NoAddress).unwrap(),
            "\"NO_ADDRESS\""
        );
        assert_eq!(OriginTargetType::Comment.as_str(), "COMMENT");
        assert_eq!(
            OriginTargetType::ALL,
            [
                OriginTargetType::Letter,
                OriginTargetType::Reply,
                OriginTargetType::Comment
            ]
        );
        assert_eq!(AccessLogOutcome::Allowed.as_str(), "ALLOWED");
        assert_eq!(
            AccessLogOutcome::parse("NOT_FOUND"),
            Some(AccessLogOutcome::NotFound)
        );
        assert_eq!(
            AccessLogOutcome::ALL,
            [
                AccessLogOutcome::Allowed,
                AccessLogOutcome::Denied,
                AccessLogOutcome::NotFound,
                AccessLogOutcome::Rejected,
                AccessLogOutcome::Error,
            ]
        );
    }

    #[test]
    fn os_families_come_from_how_an_os_name_starts() {
        let wire: Vec<&str> = OsFamily::ALL.iter().map(|f| f.as_str()).collect();
        assert_eq!(
            wire,
            [
                "android", "ios", "windows", "macos", "linux", "chromeos", "other"
            ]
        );
        assert_eq!(
            serde_json::to_string(&OsFamily::Chromeos).unwrap(),
            "\"chromeos\""
        );
        for (name, family) in [
            ("Android 14", OsFamily::Android),
            ("android", OsFamily::Android),
            ("iOS", OsFamily::Ios),
            ("iOS 18.1", OsFamily::Ios),
            ("iPadOS 18", OsFamily::Ios),
            ("iPhone OS 17", OsFamily::Ios),
            ("Windows", OsFamily::Windows),
            ("Windows 11", OsFamily::Windows),
            ("Windows Phone", OsFamily::Windows),
            ("macOS 14.5", OsFamily::Macos),
            ("Mac OS X 10.15", OsFamily::Macos),
            ("Linux", OsFamily::Linux),
            ("  linux 6.8 ", OsFamily::Linux),
            ("Chrome OS", OsFamily::Chromeos),
            ("ChromeOS 130", OsFamily::Chromeos),
            ("Chromium OS", OsFamily::Chromeos),
            ("HarmonyOS 4", OsFamily::Other),
            ("Other 1", OsFamily::Other),
            ("FreeBSD", OsFamily::Other),
        ] {
            assert_eq!(OsFamily::from_os_name(name), Some(family), "{name}");
        }
        assert_eq!(OsFamily::from_os_name(""), None);
        assert_eq!(OsFamily::from_os_name("   "), None);
        // Every OS family the User-Agent classifier names has a family here.
        for (ua, family) in [
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
                OsFamily::Windows,
            ),
            ("Mozilla/5.0 (Linux; Android 14; K)", OsFamily::Android),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)", OsFamily::Ios),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15)",
                OsFamily::Macos,
            ),
            (
                "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0)",
                OsFamily::Chromeos,
            ),
            ("Mozilla/5.0 (X11; Linux x86_64)", OsFamily::Linux),
        ] {
            let os = crate::ip::parse_user_agent(ua).os;
            assert_eq!(OsFamily::from_os_name(os), Some(family), "{ua}");
        }
    }

    #[test]
    fn enums_round_trip_wire_values() {
        for level in RiskLevel::ALL {
            assert_eq!(RiskLevel::parse(level.as_str()), Some(*level));
            let json = serde_json::to_string(level).unwrap();
            assert_eq!(json, format!("\"{}\"", level.as_str()));
        }
        assert_eq!(LetterStatus::RoutedToSupport.as_str(), "ROUTED_TO_SUPPORT");
        assert_eq!(
            ReplyType::parse("JUST_BEING_HEARD"),
            Some(ReplyType::JustBeingHeard)
        );
        assert_eq!(MatchStatus::parse("offered"), None);
        assert_eq!(
            ModerationTargetType::SystemSettings.as_str(),
            "SYSTEM_SETTINGS"
        );
    }

    #[test]
    fn moderators_moderate_and_counsel() {
        assert_eq!(StaffRole::ALL, [StaffRole::Admin, StaffRole::Moderator]);
        assert_eq!(StaffRole::parse("COUNSELOR"), None);
        assert_eq!(ActorRole::Counselor.as_str(), "COUNSELOR");
        for (role, moderate, counsel) in [
            (StaffRole::Admin, true, true),
            (StaffRole::Moderator, true, true),
        ] {
            assert_eq!(role.can_moderate(), moderate, "{role}");
            assert_eq!(role.can_counsel(), counsel, "{role}");
        }
        assert!(!StaffRole::Moderator.is_admin());
        assert_eq!(
            LetterPool::for_author(AgeRange::Under18),
            LetterPool::Counselor
        );
        assert_eq!(LetterPool::for_author(AgeRange::Adult), LetterPool::Peer);
        let pools: Vec<&str> = LetterPool::ALL.iter().map(|p| p.as_str()).collect();
        assert_eq!(pools, ["PEER", "COUNSELOR"]);
        let kinds: Vec<&str> = UserKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(kinds, ["PERSON", "COUNSELOR"]);
    }

    #[test]
    fn risk_escalation_never_downgrades() {
        assert_eq!(RiskLevel::High.max(RiskLevel::Normal), RiskLevel::High);
        assert_eq!(
            RiskLevel::Normal.max(RiskLevel::Sensitive),
            RiskLevel::Sensitive
        );
        assert_eq!(RiskLevel::Blocked.max(RiskLevel::High), RiskLevel::Blocked);
        // No automatic reading rejects a letter; everything else is the higher level.
        for a in RiskLevel::ALL.iter().copied() {
            for b in RiskLevel::ALL.iter().copied() {
                let combined = a.combine_for_letter(b);
                assert_ne!(combined, RiskLevel::Blocked, "{a:?} and {b:?}");
                if a.max(b) != RiskLevel::Blocked {
                    assert_eq!(combined, a.max(b));
                }
            }
        }
        assert_eq!(RiskLevel::Blocked.for_letter(), RiskLevel::High);
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(new_id(), new_id());
    }
}
