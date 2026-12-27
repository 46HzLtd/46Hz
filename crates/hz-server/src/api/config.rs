//! `GET /api/v1/config/public` (spec-api §6.2): live, non-secret settings.

use hz_core::EditableSystemSettings;
use hz_core::domain::{SUPPORTED_LOCALES, SUPPORTED_THEMES};
use hz_core::lease::RESONANCE_NODE_LABELS;
use hz_core::settings::{PRIVACY_AI_REGION_DOMESTIC, PRIVACY_AI_REGION_OVERSEAS};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::limits;
use super::session::LocaleOption;
use crate::routes::admin::calendar::default_time_zone;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublicConfig {
    pub brand: ConfigBrand,
    pub i18n: ConfigI18n,
    pub theme: ConfigTheme,
    pub resonance: ConfigResonance,
    pub claiming: ConfigClaiming,
    pub delivery: ConfigDelivery,
    pub session: ConfigSession,
    pub privacy: ConfigPrivacy,
    pub support: ConfigSupport,
    pub ai: ConfigAi,
    pub validation: ConfigValidation,
    /// `true`: this server has the counselor pool, so the letters of people
    /// aged 14 to 17 are answered by counselors and they answer no peer
    /// letter (onboarding says so when the UNDER_18 band is chosen; it runs
    /// before `/session/me`). Absent from older servers, which have no such
    /// pool: say nothing about counselors there.
    #[serde(default)]
    pub counselor_pool: bool,
}

/// The commit this server was built from (seven lowercase hex digits, embedded by `build.rs`), or `None` when the
/// build stated none (no git checkout and no `HZ_BUILD_COMMIT`, or an unusable or empty `HZ_BUILD_COMMIT`).
pub const BUILD_COMMIT: Option<&str> = option_env!("HZ_BUILD_COMMIT_SHORT");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigBrand {
    pub name: String,
    pub title: String,
    pub tagline: String,
    pub version: String,
    /// The commit this server was built from (seven lowercase hex digits). The home page states it as the running
    /// version. Absent when the build stated no commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// How the name is read in Korean (live `brandReading`), shown beside the name on the Korean home page. Absent
    /// when none is set, and from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// Where the source code of this build is published: the repository the build names (the workspace's Cargo
    /// `repository`), at the built commit when it is a GitHub repository and the commit is known. The clients link
    /// it, so that whoever uses a service can get the source of the version it runs. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
}

/// The address [`ConfigBrand::source_url`] states. A fork changes `repository` in the workspace's `Cargo.toml`, and
/// its service then links its own source.
pub fn source_url() -> Option<String> {
    source_url_of(env!("CARGO_PKG_REPOSITORY"), BUILD_COMMIT)
}

fn source_url_of(repository: &str, commit: Option<&str>) -> Option<String> {
    let repository = repository.trim().trim_end_matches('/');
    if !repository.starts_with("https://") {
        return None;
    }
    Some(match commit {
        Some(commit) if repository.starts_with("https://github.com/") => {
            format!("{repository}/tree/{commit}")
        }
        _ => repository.to_owned(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigI18n {
    pub default_locale: String,
    pub supported_locales: Vec<String>,
    /// Never includes `debug` (see `GET /session/me`).
    pub locale_options: Vec<LocaleOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigTheme {
    pub default_theme: String,
    pub supported_themes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigResonance {
    pub default_max_replies: i32,
    pub expanded_max_replies: i32,
    pub harmonic_labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigClaiming {
    pub lease_duration_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigDelivery {
    pub delivery_delay_seconds: u32,
    /// When staff read letters and replies (live `readingDays`,
    /// `readingStart`, `readingEnd`): the screens of a writer say so. Absent
    /// while no day is named, and from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_hours: Option<ConfigReadingHours>,
}

/// Public holidays are not known here: never promise a moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigReadingHours {
    /// ISO 8601 weekday numbers in order: `1` is Monday, `7` Sunday.
    pub days: Vec<u8>,
    /// `HH:MM` in `timeZone`.
    pub start: String,
    /// `HH:MM`, later the same day.
    pub end: String,
    /// IANA name (`HZ_TIMEZONE`, else `Asia/Seoul`).
    pub time_zone: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSession {
    pub migration_code_prefix: String,
    pub cookie_max_age_days: u32,
}

/// What the server keeps about a visitor, as the public privacy copy states it,
/// and the company facts of the privacy policy (`/privacy`). A fact is absent
/// while its setting is blank: the policy then says it is not published yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPrivacy {
    /// Live `originRetentionMonths`: the sealed origin of a letter, reply or comment
    /// is ordinarily deleted after this many months.
    pub origin_retention_months: u32,
    /// Live `troublingRetentionMonths` (12..=36): troubling origin records and
    /// sealed copies of deleted troubling letters are retained for this many
    /// months from escalation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub troubling_retention_months: Option<u32>,
    /// Live `retentionAppealContact`: optional administrator-configured contact
    /// shown to authors deleting a troubling letter (absent when blank).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_appeal_contact: Option<String>,
    /// Live `staffAccessLogRetentionMonths` (24..=60): how long the staff
    /// access log (who viewed which record, from which staff address) is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_access_log_retention_months: Option<u32>,
    /// Live `staffCodeAlone`: staff who registered an authenticator app sign in
    /// with its code alone. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_code_alone: Option<bool>,
    /// Live `staffCodeBanDays` (7..=365): how long a wrong code at the staff
    /// sign-in and the browsers staff signed in on are remembered, as keyed
    /// digests. Absent from older servers, which keep neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_code_ban_days: Option<u32>,
    /// Live `draftRetentionDays` (1..=30): how long a letter written up to the
    /// review screen and never sent is kept. Only its writer can open it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_retention_days: Option<u32>,
    /// Live `expiredMailboxLetterDays` (30..=730): how long a letterbox may stay
    /// without any device session before its letters are deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired_mailbox_letter_days: Option<u32>,
    /// Live `mailboxRetentionMonths` (6..=36): how long a letterbox may stay
    /// without any device session before it is deleted itself, once nothing
    /// its owner wrote is left. Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox_retention_months: Option<u32>,
    /// Live `moderationLogRetentionMonths` (12..=60): how long the staff's
    /// review history is kept (longer while a decision is still in force).
    /// Absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moderation_log_retention_months: Option<u32>,
    /// Live `backupRetentionDays` (7..=90): how long a database backup copy is
    /// kept (`Backup-Hz46.ps1` reads it here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_retention_days: Option<u32>,
    /// Live `preservationHoldDays`: how long a preservation request from an
    /// authority stops the deletion of the records it names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preservation_hold_days: Option<u32>,
    /// Live `preservationExtensionDays`: the one extension of such a request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preservation_extension_days: Option<u32>,
    /// Live `privacyOperatorName`: the personal information controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_name: Option<String>,
    /// Live `privacyOfficerName`: the personal information protection officer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub officer_name: Option<String>,
    /// Live `privacyContact`: where privacy questions and requests go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact: Option<String>,
    /// Live `privacyAiProcessorName`: the AI provider letter text is
    /// entrusted to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_processor_name: Option<String>,
    /// Live `privacyAiProcessingRegion`: where that provider processes the
    /// text (absent while not published).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_processing_region: Option<AiProcessingRegion>,
    /// Live `privacyAiProcessingCountry`: the country of processing abroad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_processing_country: Option<String>,
    /// Live `privacyPolicyEffectiveDate` (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_effective_date: Option<String>,
}

/// Where the AI provider processes letter text (`privacyAiProcessingRegion`).
/// Clients read a value they do not know as not published.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiProcessingRegion {
    /// In the Republic of Korea.
    Domestic,
    /// Abroad: the policy shows the overseas-transfer section.
    Overseas,
}

impl AiProcessingRegion {
    /// The region a `privacyAiProcessingRegion` setting names (`None` when
    /// blank or unknown).
    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim() {
            PRIVACY_AI_REGION_DOMESTIC => Some(Self::Domestic),
            PRIVACY_AI_REGION_OVERSEAS => Some(Self::Overseas),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSupport {
    pub enable_china_support_info: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfigAi {
    pub enabled: bool,
    pub writing_sparks: bool,
    pub reply_coach: bool,
    pub resonance_match: bool,
    /// True when AI translation is active (both `enableAi` and `enableAiTranslation`).
    /// Absent from older servers (`false`).
    #[serde(default)]
    pub translation: bool,
}

/// Text length rules the server enforces, in UTF-16 code units after trimming.
/// Each property's `default` is the enforced value: the generated clients use
/// these defaults until `GET /config/public` answers.
// `#[schema(default)]` documents `ConfigValidation::default()` (the
// `limits` constants) as the property defaults, and `openapi::ClientDefaults`
// marks the schema so the generator emits them as the client fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(default)]
pub struct ConfigValidation {
    pub letter_min: usize,
    pub letter_max: usize,
    pub review_min: usize,
    pub review_max: usize,
    pub reply_min: usize,
    pub reply_max: usize,
    pub comment_max: usize,
    pub selected_text_max: usize,
    pub report_reason_max: usize,
    /// The staff `reason` of a moderation, risk override or suspension.
    pub staff_reason_max: usize,
}

impl Default for ConfigValidation {
    /// The rules the routes enforce ([`limits`]).
    fn default() -> Self {
        Self {
            letter_min: limits::LETTER_MIN,
            letter_max: limits::LETTER_MAX,
            review_min: limits::REVIEW_MIN,
            review_max: limits::REVIEW_MAX,
            reply_min: limits::REPLY_MIN,
            reply_max: limits::REPLY_MAX,
            comment_max: limits::COMMENT_MAX,
            selected_text_max: limits::SELECTED_TEXT_MAX,
            report_reason_max: limits::REPORT_REASON_MAX,
            staff_reason_max: limits::STAFF_REASON_MAX,
        }
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Live `originRetentionMonths` (3..=12), `troublingRetentionMonths` (12..=36),
/// the other retention numbers the privacy policy states, the optional appeal
/// contact (`retentionAppealContact`) and the `privacy*` company facts.
impl PublicConfig {
    pub fn from_settings(s: &EditableSystemSettings, locale_options: Vec<LocaleOption>) -> Self {
        let strings = |values: &[&str]| values.iter().map(|v| (*v).to_owned()).collect();
        Self {
            brand: ConfigBrand {
                name: s.brand_name.clone(),
                title: s.brand_title.clone(),
                tagline: s.brand_tagline.clone(),
                version: s.brand_version.clone(),
                commit: BUILD_COMMIT.map(str::to_owned),
                reading: Some(s.brand_reading.trim().to_owned()).filter(|r| !r.is_empty()),
                source_url: source_url(),
            },
            i18n: ConfigI18n {
                default_locale: s.default_locale.clone(),
                supported_locales: strings(SUPPORTED_LOCALES),
                locale_options,
            },
            theme: ConfigTheme {
                default_theme: s.default_theme.clone(),
                supported_themes: strings(SUPPORTED_THEMES),
            },
            resonance: ConfigResonance {
                default_max_replies: s.default_max_replies,
                expanded_max_replies: s.expanded_max_replies,
                harmonic_labels: strings(&RESONANCE_NODE_LABELS),
            },
            claiming: ConfigClaiming {
                lease_duration_minutes: s.lease_duration_minutes,
            },
            delivery: ConfigDelivery {
                delivery_delay_seconds: s.delivery_delay_seconds,
                reading_hours: s.reading_hours().map(|hours| ConfigReadingHours {
                    days: hours.days,
                    start: hours.start,
                    end: hours.end,
                    time_zone: default_time_zone().name().to_owned(),
                }),
            },
            session: ConfigSession {
                migration_code_prefix: s.migration_code_prefix.clone(),
                cookie_max_age_days: s.cookie_max_age_days,
            },
            privacy: ConfigPrivacy {
                origin_retention_months: s.origin_retention_months,
                troubling_retention_months: Some(s.troubling_retention_months),
                retention_appeal_contact: non_empty_trimmed(&s.retention_appeal_contact),
                staff_access_log_retention_months: Some(s.staff_access_log_retention_months),
                staff_code_alone: Some(s.staff_code_alone),
                staff_code_ban_days: Some(s.staff_code_ban_days),
                draft_retention_days: Some(s.draft_retention_days),
                expired_mailbox_letter_days: Some(s.expired_mailbox_letter_days),
                mailbox_retention_months: Some(s.mailbox_retention_months),
                moderation_log_retention_months: Some(s.moderation_log_retention_months),
                backup_retention_days: Some(s.backup_retention_days),
                preservation_hold_days: Some(s.preservation_hold_days),
                preservation_extension_days: Some(s.preservation_extension_days),
                operator_name: non_empty_trimmed(&s.privacy_operator_name),
                officer_name: non_empty_trimmed(&s.privacy_officer_name),
                contact: non_empty_trimmed(&s.privacy_contact),
                ai_processor_name: non_empty_trimmed(&s.privacy_ai_processor_name),
                ai_processing_region: AiProcessingRegion::from_setting(
                    &s.privacy_ai_processing_region,
                ),
                ai_processing_country: non_empty_trimmed(&s.privacy_ai_processing_country),
                policy_effective_date: non_empty_trimmed(&s.privacy_policy_effective_date),
            },
            support: ConfigSupport {
                enable_china_support_info: s.enable_china_support_info,
            },
            ai: ConfigAi {
                enabled: s.enable_ai,
                writing_sparks: s.enable_ai && s.enable_ai_writing_sparks,
                reply_coach: s.enable_ai && s.enable_ai_reply_coach,
                resonance_match: s.enable_ai && s.enable_ai_resonance_match,
                translation: s.enable_ai && s.enable_ai_translation,
            },
            validation: ConfigValidation::default(),
            counselor_pool: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_address_is_the_repository_at_the_built_commit() {
        let github = "https://github.com/example/letters";
        assert_eq!(
            source_url_of(github, Some("abc1234")).as_deref(),
            Some("https://github.com/example/letters/tree/abc1234")
        );
        // Without a commit, and on a host whose address for a commit is not known: the repository itself.
        assert_eq!(source_url_of(github, None).as_deref(), Some(github));
        assert_eq!(
            source_url_of(" https://git.example.org/letters/ ", Some("abc1234")).as_deref(),
            Some("https://git.example.org/letters")
        );
        // Nothing a page could not safely link.
        for unusable in [
            "",
            "   ",
            "http://example.org/x",
            "javascript:alert(1)",
            "git@github.com:a/b.git",
        ] {
            assert_eq!(source_url_of(unusable, Some("abc1234")), None, "{unusable}");
        }
        // This build names its own repository.
        let stated = source_url().expect("the workspace states its repository");
        assert!(stated.starts_with(env!("CARGO_PKG_REPOSITORY")), "{stated}");
    }

    #[test]
    fn reading_hours_are_absent_until_days_are_named() {
        let mut s = EditableSystemSettings::factory();
        let delivery = |s: &EditableSystemSettings| {
            serde_json::to_value(PublicConfig::from_settings(s, Vec::new())).unwrap()["delivery"]
                .clone()
        };
        assert!(delivery(&s).get("readingHours").is_none());
        s.reading_days = "MON,TUE,WED,THU,FRI".into();
        assert_eq!(
            delivery(&s)["readingHours"],
            serde_json::json!({"days": [1, 2, 3, 4, 5], "start": "09:00", "end": "18:00", "timeZone": default_time_zone().name()})
        );
    }

    #[test]
    fn the_korean_reading_is_absent_until_it_is_set() {
        let mut s = EditableSystemSettings::factory();
        let brand = |s: &EditableSystemSettings| {
            serde_json::to_value(PublicConfig::from_settings(s, Vec::new())).unwrap()["brand"]
                .clone()
        };
        assert_eq!(brand(&s)["name"], "46Hz");
        assert!(brand(&s).get("reading").is_none());
        s.brand_reading = "   ".into();
        assert!(brand(&s).get("reading").is_none());
        s.brand_reading = " 제틴 ".into();
        assert_eq!(brand(&s)["reading"], "제틴");
    }

    #[test]
    fn unpublished_privacy_facts_are_absent_and_the_numbers_are_live() {
        let config = PublicConfig::from_settings(&EditableSystemSettings::factory(), Vec::new());
        let json = serde_json::to_value(&config).unwrap();
        let privacy = json["privacy"].as_object().unwrap();
        for absent in [
            "retentionAppealContact",
            "operatorName",
            "officerName",
            "contact",
            "aiProcessorName",
            "aiProcessingRegion",
            "aiProcessingCountry",
            "policyEffectiveDate",
            "udpProbeEnabled",
        ] {
            assert!(!privacy.contains_key(absent), "{absent}");
        }
        assert_eq!(privacy["originRetentionMonths"], 3);
        assert_eq!(privacy["troublingRetentionMonths"], 12);
        assert_eq!(privacy["staffAccessLogRetentionMonths"], 24);
        assert_eq!(privacy["staffCodeAlone"], true);
        assert_eq!(privacy["staffCodeBanDays"], 30);
        assert_eq!(privacy["draftRetentionDays"], 7);
        assert_eq!(privacy["expiredMailboxLetterDays"], 180);
        assert_eq!(privacy["mailboxRetentionMonths"], 12);
        assert_eq!(privacy["moderationLogRetentionMonths"], 24);
        assert_eq!(privacy["backupRetentionDays"], 30);
        assert_eq!(privacy["preservationHoldDays"], 60);
        assert_eq!(privacy["preservationExtensionDays"], 30);
    }

    #[test]
    fn published_privacy_facts_are_trimmed_and_the_region_is_an_enum() {
        let mut s = EditableSystemSettings::factory();
        s.privacy_operator_name = " 46Hz LLC ".into();
        s.privacy_officer_name = "Representative".into();
        s.privacy_contact = " privacy@46hz.example ".into();
        s.privacy_ai_processor_name = "Example AI Inc.".into();
        s.privacy_ai_processing_region = "overseas".into();
        s.privacy_ai_processing_country = " United States ".into();
        s.privacy_policy_effective_date = "2026-12-01".into();
        s.staff_access_log_retention_months = 36;
        s.staff_code_alone = false;
        s.staff_code_ban_days = 14;
        let json = serde_json::to_value(PublicConfig::from_settings(&s, Vec::new())).unwrap();
        let privacy = &json["privacy"];
        assert_eq!(privacy["operatorName"], "46Hz LLC");
        assert_eq!(privacy["officerName"], "Representative");
        assert_eq!(privacy["contact"], "privacy@46hz.example");
        assert_eq!(privacy["aiProcessorName"], "Example AI Inc.");
        assert_eq!(privacy["aiProcessingRegion"], "OVERSEAS");
        assert_eq!(privacy["aiProcessingCountry"], "United States");
        assert_eq!(privacy["policyEffectiveDate"], "2026-12-01");
        assert_eq!(privacy["staffAccessLogRetentionMonths"], 36);
        assert_eq!(privacy["staffCodeAlone"], false);
        assert_eq!(privacy["staffCodeBanDays"], 14);
        // The UDP origin probe is gone: no server states it any more.
        assert!(privacy.get("udpProbeEnabled").is_none());

        assert_eq!(
            AiProcessingRegion::from_setting(" domestic "),
            Some(AiProcessingRegion::Domestic)
        );
        assert_eq!(AiProcessingRegion::from_setting(""), None);
        assert_eq!(AiProcessingRegion::from_setting("abroad"), None);
        assert_eq!(
            serde_json::to_value(AiProcessingRegion::Domestic).unwrap(),
            "DOMESTIC"
        );
    }
}
