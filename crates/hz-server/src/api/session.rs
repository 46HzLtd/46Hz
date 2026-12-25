//! Session & preference DTOs (spec-api §5, §6.3–§6.8; contract §9 sessions).

use hz_core::{
    AgeRange, DisclosureItemKind, OnboardAgeRange, OriginTargetType, OriginTier, OsFamily,
    Redacted, ReplyType, SealState, StaffRole, User, redacted_presence,
};
use hz_storage::{
    MailboxContents, SessionClient, UserDisclosure, UserOriginRecord, UserRecords, UserSealedCopy,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::rfc3339;

/// The caller's own profile. Never contains credential digests or network origins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserProfile {
    pub id: String,
    pub anonymous_handle: String,
    pub language: String,
    pub theme_preference: String,
    pub age_range: AgeRange,
    pub preferred_reply_type: ReplyType,
    /// The internal safety score, for staff alone: no screen of the current
    /// clients shows it, and a browser never receives it. App sessions still
    /// get it, because the Android and Windows apps released until version 1.3
    /// cannot read a profile without it (they show it in their settings); leave
    /// it out once those versions are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_score: Option<i32>,
    pub suspended: bool,
    #[schema(format = DateTime, required = true)]
    pub suspended_at: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// `false` ⇒ offer `POST /session/rotate-code` (codes are shown only once).
    pub has_migration_code: bool,
    /// `true` for someone who said they are 14 to 17 (`ageRange` UNDER_18):
    /// counselors answer their letters and the peer pool is not theirs (hide
    /// the pool links). Absent from older servers, which means `false`
    /// (and older servers let everyone answer peers).
    #[serde(default)]
    pub counselor_only: bool,
    /// The version of the consent to the processing of sensitive information
    /// the caller has to agree to before they can write anything new
    /// (`POST /session/consent`; until then `403 CONSENT_REQUIRED`). Absent
    /// when their consent is good, and from older servers. A client whose own
    /// wording is older than this asks the person to update it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_renewal: Option<String>,
}

impl UserProfile {
    /// `client` is the client of the session that asks.
    pub fn from_user(user: &User, consent_renewal: Option<String>, client: SessionClient) -> Self {
        Self {
            id: user.id.clone(),
            anonymous_handle: user.anonymous_handle.clone(),
            language: user.language.clone(),
            theme_preference: user.theme_preference.clone(),
            age_range: user.age_range,
            preferred_reply_type: user.preferred_reply_type,
            trust_score: (client != SessionClient::Web).then_some(user.trust_score),
            suspended: user.suspended_at.is_some(),
            suspended_at: user.suspended_at.map(rfc3339),
            created_at: rfc3339(user.created_at),
            has_migration_code: user.migration_code_hash.is_some(),
            counselor_only: user.age_range == AgeRange::Under18,
            consent_renewal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LocaleOption {
    /// `ko_KR` | `en_US` | `zh_CN` | `debug` (admins only).
    pub value: String,
    pub label: String,
}

/// `POST /session/consent`: the person agreed to the wording the client shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenewConsentRequest {
    /// Must be `true`.
    pub sensitive_consent: bool,
    /// The version of the wording the client showed
    /// (`onboarding.consentVersion` in its own texts).
    pub consent_version: String,
}

/// `POST /session/onboard`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OnboardRequest {
    /// Defaults to the live `defaultLocale`; `debug` requires an ADMIN staff session.
    pub language: Option<String>,
    /// `UNDER_14` is refused with `403 UNDER_14` before anything else is
    /// checked: no account, session or record is created (clients show the
    /// support screen instead of sending it).
    pub age_range: OnboardAgeRange,
    pub preferred_reply_type: ReplyType,
    /// The separate consent to the processing of sensitive information. Must
    /// be `true`; absent or `false` is `422` (`sensitiveConsent`: `required`).
    pub sensitive_consent: bool,
    /// The version of the consent wording the client showed (the locale key
    /// `onboarding.consentVersion` of its own bundle): 1 to 32 ASCII letters,
    /// digits, `.`, `-` or `_`, else `422` (`consentVersion`: `invalid`). It
    /// is stored with the consent time.
    pub consent_version: String,
}

// ───────────────────────────── my records ─────────────────────────────

/// One origin record kept about the caller: written when they confirmed a
/// letter, submitted a reply or left a passage comment. Only the coarse clear
/// columns are here. What is sealed with the record (address, port,
/// User-Agent, exact device model and OS, arrival address) never leaves the
/// server in clear and is represented by `sealed` and `keepUntil` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MyOriginRecord {
    /// The record's id (what the person quotes when asking the contact to
    /// see the sealed items).
    pub id: String,
    pub target_type: OriginTargetType,
    /// The letter the record belongs to (the letter itself, or the letter the
    /// reply or comment was written on); `null` once the letter, reply or
    /// comment was deleted (the record is kept until `keepUntil`).
    #[schema(required = true)]
    pub letter_id: Option<String>,
    #[schema(format = DateTime)]
    pub collected_at: String,
    /// `web` | `maui` (the Android app, and the Windows app before it said
    /// `winui`) | `winui` | `other`.
    pub client: String,
    /// The family of the operating system the client reported; `null` when
    /// unknown.
    #[schema(required = true)]
    pub os_family: Option<OsFamily>,
    /// Retention tier (`ORDINARY` | `TROUBLING`).
    pub tier: OriginTier,
    /// Whether sealed items are kept with this record (`false`: nothing was
    /// sealed, so the record holds the fields above only).
    pub sealed: bool,
    /// When the record, with its sealed items, is deleted (live retention
    /// settings); `null` only when the date cannot be computed.
    #[schema(required = true, format = DateTime)]
    pub keep_until: Option<String>,
}

impl MyOriginRecord {
    pub fn from_storage(
        record: &UserOriginRecord,
        origin_retention_months: u32,
        troubling_retention_months: u32,
    ) -> Self {
        Self {
            id: record.id.clone(),
            target_type: record.target_type,
            letter_id: record.letter_id.clone(),
            collected_at: rfc3339(record.collected_at),
            client: record.client.as_str().to_owned(),
            os_family: record.os_family,
            tier: record.tier,
            sealed: record.seal_state == SealState::Sealed,
            keep_until: record
                .retained_until(origin_retention_months, troubling_retention_months)
                .map(rfc3339),
        }
    }
}

/// The sealed copy kept of a troubling letter the caller deleted: that it
/// exists and until when. Never its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MySealedCopy {
    pub id: String,
    /// The deleted letter.
    pub letter_id: String,
    /// When the letter was deleted and the copy made.
    #[schema(format = DateTime)]
    pub deleted_at: String,
    /// When the copy is deleted (live `troublingRetentionMonths`).
    #[schema(required = true, format = DateTime)]
    pub keep_until: Option<String>,
}

impl MySealedCopy {
    pub fn from_storage(copy: &UserSealedCopy, troubling_retention_months: u32) -> Self {
        Self {
            id: copy.id.clone(),
            letter_id: copy.letter_id.clone(),
            deleted_at: rfc3339(copy.created_at),
            keep_until: copy.retained_until(troubling_retention_months).map(rfc3339),
        }
    }
}

/// One provision of the caller's records to an authority, listed only once
/// the representative marked it visible to the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MyProvision {
    #[schema(format = DateTime)]
    pub provided_at: String,
    /// The authority the records were provided to, or, for the person's own
    /// request (`SUBJECT_REQUEST`), themselves in words.
    pub authority: String,
    /// The kind of legal basis (a code clients label with
    /// `records.provisionBasis.<code>`): `WARRANT`, `COURT_APPROVED_REQUEST`,
    /// `COURT_ORDER`, `EMERGENCY` or `SUBJECT_REQUEST` (the caller asked for
    /// their own records).
    pub basis: String,
    /// The kinds of the caller's items that were provided, each once (codes
    /// clients label with `records.provisionItemKind.<code>`): `ORIGIN` (the
    /// sealed origin record), `TEXT` (the text of a letter, reply or
    /// comment), `SEALED_COPY` (the sealed copy of a deleted letter).
    pub items: Vec<String>,
}

impl MyProvision {
    pub fn from_storage(disclosure: &UserDisclosure, locale: &str) -> Self {
        Self {
            provided_at: rfc3339(disclosure.provided_at),
            authority: if disclosure.ground.is_subject_request() {
                hz_core::i18n::translate(locale, "records.provisionSelf", &[])
            } else {
                disclosure.agency.clone()
            },
            basis: disclosure.ground.as_str().to_owned(),
            // In the fixed order of the kinds, whatever order the items left in.
            items: DisclosureItemKind::ALL
                .iter()
                .filter(|kind| disclosure.items.iter().any(|item| item.kind == **kind))
                .map(|kind| kind.as_str().to_owned())
                .collect(),
        }
    }
}

/// `GET /session/records`: what is kept about the caller, and nothing about
/// anyone else. The answer never depends on a preservation request or on a
/// provision that is not (yet) visible to the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MyRecordsResponse {
    /// When the caller consented to the processing of sensitive information;
    /// `null` for an account created before the consent was asked.
    #[schema(required = true, format = DateTime)]
    pub sensitive_consent_at: Option<String>,
    /// The version of the wording they consented to; `null` exactly when
    /// `sensitiveConsentAt` is.
    #[schema(required = true)]
    pub consent_version: Option<String>,
    /// Live `originRetentionMonths` (what `keepUntil` of an `ORDINARY` record
    /// was computed with).
    pub origin_retention_months: u32,
    /// Live `troublingRetentionMonths` (what `keepUntil` of a `TROUBLING`
    /// record and of a sealed copy was computed with).
    pub troubling_retention_months: u32,
    /// The caller's origin records, newest first.
    pub origins: Vec<MyOriginRecord>,
    /// More origin records exist than `origins` lists.
    pub origins_truncated: bool,
    /// Sealed copies of troubling letters the caller deleted, newest first.
    pub sealed_copies: Vec<MySealedCopy>,
    /// Provisions to authorities that are visible to the person. The list is
    /// empty when there is none and also when one exists that may not be
    /// shown, so clients say the same sentence either way.
    pub provisions: Vec<MyProvision>,
    /// Live `retentionAppealContact`: where to ask to see the sealed items;
    /// `null` when the operator set none (clients point to the privacy
    /// policy).
    #[schema(required = true)]
    pub contact: Option<String>,
}

impl MyRecordsResponse {
    pub fn new(
        user: &User,
        records: &UserRecords,
        origin_retention_months: u32,
        troubling_retention_months: u32,
        contact: &str,
    ) -> Self {
        let contact = contact.trim();
        Self {
            sensitive_consent_at: user.sensitive_consent_at.map(rfc3339),
            // A version without a time would claim a consent nobody can date.
            consent_version: user.sensitive_consent_at.and(user.consent_version.clone()),
            origin_retention_months,
            troubling_retention_months,
            origins: records
                .origins
                .iter()
                .map(|record| {
                    MyOriginRecord::from_storage(
                        record,
                        origin_retention_months,
                        troubling_retention_months,
                    )
                })
                .collect(),
            origins_truncated: records.origins_truncated,
            sealed_copies: records
                .sealed_copies
                .iter()
                .map(|copy| MySealedCopy::from_storage(copy, troubling_retention_months))
                .collect(),
            provisions: Vec::new(),
            contact: (!contact.is_empty()).then(|| contact.to_owned()),
        }
    }

    /// Adds the provisions the person may see
    /// (`hz_storage::StorageEngine::user_disclosures`: only those whose
    /// notice date has come and that no secrecy duty hides).
    pub fn with_provisions(mut self, disclosures: &[UserDisclosure], locale: &str) -> Self {
        self.provisions = disclosures
            .iter()
            .map(|disclosure| MyProvision::from_storage(disclosure, locale))
            .collect();
        self
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OnboardResponse {
    pub user: UserProfile,
    /// Plaintext `46HZ-XXXX-XXXX`, returned exactly once.
    pub migration_code: String,
    /// Device session token for `Authorization: Bearer`, present only for
    /// non-web clients (`X-Hz-Client: maui|winui|other`); browsers get the
    /// HttpOnly `46hz_session` cookie only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
    /// Expiry of the session cookie.
    #[schema(format = DateTime)]
    pub session_expires_at: String,
}

// `Debug` hides the migration code and the session token.
impl std::fmt::Debug for OnboardResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnboardResponse")
            .field("user", &self.user)
            .field("migration_code", &Redacted)
            .field("session_token", &redacted_presence(&self.session_token))
            .field("session_expires_at", &self.session_expires_at)
            .finish()
    }
}

/// `POST /session/recover`.
#[derive(Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecoverRequest {
    pub migration_code: String,
}

// `Debug` hides the migration code.
impl std::fmt::Debug for RecoverRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoverRequest")
            .field("migration_code", &Redacted)
            .finish()
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecoverResponse {
    pub user: UserProfile,
    /// Device session token for `Authorization: Bearer`, present only for
    /// non-web clients (`X-Hz-Client: maui|winui|other`); browsers get the
    /// HttpOnly `46hz_session` cookie only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
    #[schema(format = DateTime)]
    pub session_expires_at: String,
}

// `Debug` hides the session token.
impl std::fmt::Debug for RecoverResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoverResponse")
            .field("user", &self.user)
            .field("session_token", &redacted_presence(&self.session_token))
            .field("session_expires_at", &self.session_expires_at)
            .finish()
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RotateCodeResponse {
    /// The new plaintext code, returned exactly once.
    pub migration_code: String,
    #[schema(format = DateTime)]
    pub rotated_at: String,
}

// `Debug` hides the migration code.
impl std::fmt::Debug for RotateCodeResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RotateCodeResponse")
            .field("migration_code", &Redacted)
            .field("rotated_at", &self.rotated_at)
            .finish()
    }
}

/// `PATCH /session/preferences` (all optional; at least one required).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesRequest {
    /// `ko_KR` | `en_US` | `zh_CN` | `debug` (ADMIN only, cookie only). Alias: `language`.
    pub locale: Option<String>,
    /// `system` | `light` | `dark`. Alias: `themePreference`.
    pub theme: Option<String>,
    /// Requires an active user session.
    pub preferred_reply_type: Option<ReplyType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesResponse {
    pub locale: String,
    pub theme: String,
    #[schema(required = true)]
    pub user: Option<UserProfile>,
}

/// `GET /session/me` (never 401).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    #[schema(required = true)]
    pub user: Option<UserProfile>,
    #[schema(required = true)]
    pub staff_role: Option<StaffRole>,
    pub locale: String,
    pub theme: String,
    pub available_locales: Vec<LocaleOption>,
}

/// `GET /session/mailbox`: what deleting the caller's mailbox would take, and
/// what of it stays. It never says that a preservation request covers
/// something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxResponse {
    /// Which mailbox this is: its display handle, so that nobody deletes
    /// another one than they mean.
    pub anonymous_handle: String,
    /// The caller's letters, unsent drafts included.
    pub letters: i64,
    /// Replies the caller wrote to other people's letters: they disappear for
    /// the people who received them too.
    pub replies: i64,
    /// Passage comments the caller wrote.
    pub comments: i64,
    /// Letters held for a safety review: a sealed copy of each stays after the
    /// deletion (what `retainedOnDelete` says on the letter's own page).
    pub retained_letters: i64,
    /// When the last of those copies is deleted; `null` when none stays.
    #[schema(required = true, format = DateTime)]
    pub retained_until: Option<String>,
    /// Live `retentionAppealContact`: where to object to a kept copy; `null`
    /// when the operator set none (clients point to the privacy policy).
    #[schema(required = true)]
    pub contact: Option<String>,
}

/// `POST /session/mailbox/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteMailboxRequest {
    /// The handle `GET /session/mailbox` answered with, as the person saw it.
    /// It must be the handle of the mailbox the session belongs to: in a
    /// browser another tab may have opened another mailbox since.
    pub anonymous_handle: String,
}

impl MailboxResponse {
    pub fn new(anonymous_handle: &str, contents: &MailboxContents, contact: &str) -> Self {
        let contact = contact.trim();
        Self {
            anonymous_handle: anonymous_handle.to_owned(),
            letters: contents.letters,
            replies: contents.replies,
            comments: contents.comments,
            retained_letters: contents.retained_letters,
            retained_until: contents.retained_until.map(rfc3339),
            contact: (!contact.is_empty()).then(|| contact.to_owned()),
        }
    }
}

/// `POST /session/logout` body (optional).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogoutRequest {
    /// Revoke every device session of the user ("log out everywhere").
    pub all: Option<bool>,
    /// v0.2.2-era alias of `all`.
    pub revoke: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogoutQuery {
    /// `true` revokes every device session.
    pub all: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> UserProfile {
        UserProfile {
            id: "user-1".into(),
            anonymous_handle: "Letter ABCDE".into(),
            language: "ko_KR".into(),
            theme_preference: "system".into(),
            age_range: AgeRange::Adult,
            preferred_reply_type: ReplyType::Comfort,
            trust_score: Some(50),
            suspended: false,
            suspended_at: None,
            created_at: "2026-11-03T00:00:00.000Z".into(),
            has_migration_code: true,
            counselor_only: false,
            consent_renewal: None,
        }
    }

    #[test]
    fn credential_dtos_never_debug_print_their_secrets() {
        let onboard = OnboardResponse {
            user: profile(),
            migration_code: "46HZ-CODE-MARK".into(),
            session_token: Some("session-token-marker".into()),
            session_expires_at: "2027-05-02T00:00:00.000Z".into(),
        };
        let recover = RecoverResponse {
            user: profile(),
            session_token: Some("session-token-marker".into()),
            session_expires_at: "2027-05-02T00:00:00.000Z".into(),
        };
        let request = RecoverRequest {
            migration_code: "46HZ-CODE-MARK".into(),
        };
        let rotated = RotateCodeResponse {
            migration_code: "46HZ-CODE-MARK".into(),
            rotated_at: "2026-11-03T00:00:00.000Z".into(),
        };
        let printed =
            format!("{onboard:?} {recover:?} {request:?} {rotated:?} {onboard:#?} {recover:#?}");
        for secret in ["CODE-MARK", "session-token-marker"] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("user-1") && printed.contains("<redacted>"));
        // The wire shape is untouched.
        let json = serde_json::to_value(&onboard).unwrap();
        assert_eq!(json["migrationCode"], "46HZ-CODE-MARK");
        assert_eq!(json["sessionToken"], "session-token-marker");
        assert_eq!(
            serde_json::to_value(&rotated).unwrap()["migrationCode"],
            "46HZ-CODE-MARK"
        );
        let web = OnboardResponse {
            session_token: None,
            ..onboard
        };
        assert!(format!("{web:?}").contains("<none>"));
        assert!(
            serde_json::to_value(&web)
                .unwrap()
                .get("sessionToken")
                .is_none()
        );
    }

    fn at(day: u32) -> chrono::DateTime<chrono::Utc> {
        use chrono::TimeZone;
        chrono::Utc
            .with_ymd_and_hms(2026, 3, day, 9, 0, 0)
            .single()
            .unwrap()
    }

    fn user(consent: Option<(chrono::DateTime<chrono::Utc>, &str)>) -> User {
        User {
            id: "user-1".into(),
            anonymous_handle: "Letter ABCDE".into(),
            migration_code_hash: Some("feedc0de".repeat(8)),
            session_token_hash: None,
            language: "ko_KR".into(),
            theme_preference: "system".into(),
            age_range: AgeRange::Adult,
            preferred_reply_type: ReplyType::Comfort,
            trust_score: 50,
            suspended_at: None,
            created_at: at(1),
            sensitive_consent_at: consent.map(|(when, _)| when),
            consent_version: consent.map(|(_, version)| version.to_owned()),
        }
    }

    fn origin(id: &str, tier: OriginTier, seal_state: SealState) -> UserOriginRecord {
        UserOriginRecord {
            id: id.into(),
            target_type: OriginTargetType::Letter,
            target_id: format!("letter-of-{id}"),
            letter_id: Some(format!("letter-of-{id}")),
            collected_at: at(2),
            client: hz_storage::SessionClient::Winui,
            os_family: Some(OsFamily::Windows),
            seal_state,
            tier,
            troubling_since: (tier == OriginTier::Troubling).then(|| at(5)),
        }
    }

    #[test]
    fn my_records_show_the_clear_columns_and_the_keep_until_dates() {
        let records = UserRecords {
            origins: vec![
                origin("origin-1", OriginTier::Ordinary, SealState::Sealed),
                UserOriginRecord {
                    letter_id: None,
                    os_family: None,
                    ..origin("origin-2", OriginTier::Troubling, SealState::NoKey)
                },
            ],
            origins_truncated: true,
            sealed_copies: vec![UserSealedCopy {
                id: "copy-1".into(),
                letter_id: "letter-gone".into(),
                troubling_since: at(5),
                created_at: at(7),
            }],
        };
        let consented = user(Some((at(1), "2026-11-draft")));
        let response = MyRecordsResponse::new(&consented, &records, 3, 12, "  privacy@46hz.kr ");
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["sensitiveConsentAt"], "2026-03-01T09:00:00.000Z");
        assert_eq!(json["consentVersion"], "2026-11-draft");
        assert_eq!(json["originRetentionMonths"], 3);
        assert_eq!(json["troublingRetentionMonths"], 12);
        assert_eq!(json["originsTruncated"], true);
        assert_eq!(json["contact"], "privacy@46hz.kr");
        assert_eq!(json["provisions"], serde_json::json!([]));

        let first = &json["origins"][0];
        assert_eq!(
            first,
            &serde_json::json!({
                "id": "origin-1",
                "targetType": "LETTER",
                "letterId": "letter-of-origin-1",
                "collectedAt": "2026-03-02T09:00:00.000Z",
                "client": "winui",
                "osFamily": "windows",
                "tier": "ORDINARY",
                "sealed": true,
                // Collected + originRetentionMonths.
                "keepUntil": "2026-06-02T09:00:00.000Z"
            })
        );
        let second = &json["origins"][1];
        assert_eq!(second["tier"], "TROUBLING");
        assert_eq!(second["sealed"], false, "NO_KEY keeps nothing sealed");
        // Troubling since + troublingRetentionMonths.
        assert_eq!(second["keepUntil"], "2027-03-05T09:00:00.000Z");
        for absent in ["letterId", "osFamily"] {
            assert!(second[absent].is_null(), "{absent}: {second}");
            assert!(second.get(absent).is_some(), "{absent} is sent as null");
        }

        assert_eq!(
            json["sealedCopies"],
            serde_json::json!([{
                "id": "copy-1",
                "letterId": "letter-gone",
                "deletedAt": "2026-03-07T09:00:00.000Z",
                "keepUntil": "2027-03-05T09:00:00.000Z"
            }])
        );

        // Nothing sealed, no digest, no reason, no user id, no seal state, and
        // no network (ASN is not recorded since schema 15).
        let text = json.to_string();
        for hidden in [
            "\"asn",
            "sealState",
            "sealSigner",
            "sealRecipients",
            "contentSha256",
            "troublingReason",
            "troublingSince",
            "targetId",
            "userId",
            "user-1",
            "feedc0de",
        ] {
            assert!(!text.contains(hidden), "{hidden} leaked: {text}");
        }
    }

    #[test]
    fn my_records_list_visible_provisions_by_authority_basis_and_item_kinds() {
        use hz_core::DisclosureGround;
        use hz_storage::UserDisclosureItem;

        let empty = UserRecords {
            origins: Vec::new(),
            origins_truncated: false,
            sealed_copies: Vec::new(),
        };
        let item = |kind, target_type, id: &str| UserDisclosureItem {
            kind,
            target_type,
            target_id: id.to_owned(),
        };
        let mut disclosures = vec![UserDisclosure {
            case_id: "case-1".into(),
            provided_at: at(9),
            ground: DisclosureGround::CourtApprovedRequest,
            agency: "서울중앙지방검찰청".into(),
            items: vec![
                item(
                    DisclosureItemKind::Text,
                    OriginTargetType::Letter,
                    "letter-1",
                ),
                item(
                    DisclosureItemKind::Origin,
                    OriginTargetType::Letter,
                    "letter-1",
                ),
                item(
                    DisclosureItemKind::Origin,
                    OriginTargetType::Reply,
                    "reply-1",
                ),
            ],
        }];
        let response = MyRecordsResponse::new(&user(None), &empty, 3, 12, "")
            .with_provisions(&disclosures, "ko_KR");
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(
            json["provisions"],
            serde_json::json!([{
                "providedAt": "2026-03-09T09:00:00.000Z",
                "authority": "서울중앙지방검찰청",
                "basis": "COURT_APPROVED_REQUEST",
                // Each kind once, in the fixed order of the kinds.
                "items": ["ORIGIN", "TEXT"]
            }])
        );
        // No id of the provision, of a record or of a letter, and no document
        // number: only what the person needs to know.
        let text = json["provisions"].to_string();
        for hidden in ["case-1", "letter-1", "reply-1", "caseId", "targetId"] {
            assert!(!text.contains(hidden), "{hidden} leaked: {text}");
        }
        // Their own request names them in words, in their language.
        disclosures[0].ground = DisclosureGround::SubjectRequest;
        disclosures[0].agency = hz_core::compliance::SUBJECT_REQUEST_AGENCY.into();
        for (locale, name) in [("ko_KR", "본인"), ("en_US", "You")] {
            let own = MyProvision::from_storage(&disclosures[0], locale);
            assert_eq!(own.authority, name);
            assert_eq!(own.basis, "SUBJECT_REQUEST");
        }
        // Without a visible provision the list is empty, as it always was.
        let none =
            MyRecordsResponse::new(&user(None), &empty, 3, 12, "").with_provisions(&[], "ko_KR");
        assert!(none.provisions.is_empty());
    }

    #[test]
    fn my_records_without_a_consent_or_a_contact_say_null() {
        let empty = UserRecords {
            origins: Vec::new(),
            origins_truncated: false,
            sealed_copies: Vec::new(),
        };
        let json =
            serde_json::to_value(MyRecordsResponse::new(&user(None), &empty, 3, 12, "  ")).unwrap();
        for key in ["sensitiveConsentAt", "consentVersion", "contact"] {
            assert!(
                json.get(key).is_some_and(serde_json::Value::is_null),
                "{key}"
            );
        }
        assert_eq!(json["origins"], serde_json::json!([]));
        assert_eq!(json["sealedCopies"], serde_json::json!([]));

        // A version without a time is not reported as a consent.
        let mut odd = user(None);
        odd.consent_version = Some("2026-11-draft".into());
        let json = serde_json::to_value(MyRecordsResponse::new(&odd, &empty, 3, 12, "")).unwrap();
        assert!(json["consentVersion"].is_null());
    }
}
