//! Canonical localization catalog embedded from `shared/locales/*.json`.
//!
//! The Rust server never hardcodes user-facing copy. Where it must render text
//! (offline anonymizer tokens, crisis resource seeds, compliance packets) it
//! looks the key up here. Semantics match the web translator: exact locale →
//! `ko_KR` fallback → the key itself; `debug` returns raw keys; `{name}`
//! placeholders are replaced verbatim.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::domain::{DEBUG_LOCALE, SUPPORTED_LOCALES};

pub const DEFAULT_LOCALE: &str = "ko_KR";

const KO_KR: &str = include_str!("../../../shared/locales/ko_KR.json");
const EN_US: &str = include_str!("../../../shared/locales/en_US.json");
const ZH_CN: &str = include_str!("../../../shared/locales/zh_CN.json");

type Dictionary = HashMap<String, String>;

static CATALOG: LazyLock<HashMap<&'static str, Dictionary>> = LazyLock::new(|| {
    let parse = |name: &str, text: &str| -> Dictionary {
        serde_json::from_str(text)
            .unwrap_or_else(|e| panic!("shared/locales/{name}.json is invalid: {e}"))
    };
    HashMap::from([
        ("ko_KR", parse("ko_KR", KO_KR)),
        ("en_US", parse("en_US", EN_US)),
        ("zh_CN", parse("zh_CN", ZH_CN)),
    ])
});

/// Maps arbitrary input to a supported locale (or `debug`), defaulting to `ko_KR`.
pub fn normalize_locale(value: &str) -> &'static str {
    if value == DEBUG_LOCALE {
        return DEBUG_LOCALE;
    }
    SUPPORTED_LOCALES
        .iter()
        .copied()
        .find(|l| *l == value)
        .unwrap_or(DEFAULT_LOCALE)
}

/// Looks up `key` for `locale` and applies `{placeholder}` replacements.
pub fn translate(locale: &str, key: &str, replacements: &[(&str, &str)]) -> String {
    if locale == DEBUG_LOCALE {
        return key.to_owned();
    }
    let template = CATALOG
        .get(normalize_locale(locale))
        .and_then(|d| d.get(key))
        .or_else(|| CATALOG.get(DEFAULT_LOCALE).and_then(|d| d.get(key)))
        .map(String::as_str)
        .unwrap_or(key);
    replacements
        .iter()
        .fold(template.to_owned(), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
}

pub fn t(locale: &str, key: &str) -> String {
    translate(locale, key, &[])
}

/// True when every locale defines `key`.
pub fn has_key(key: &str) -> bool {
    SUPPORTED_LOCALES
        .iter()
        .all(|l| CATALOG.get(l).is_some_and(|d| d.contains_key(key)))
}

/// Number of keys in the canonical (`ko_KR`) dictionary.
pub fn key_count() -> usize {
    CATALOG.get(DEFAULT_LOCALE).map_or(0, HashMap::len)
}

/// Keys present in one locale but missing in another (empty = 100% parity).
pub fn parity_gaps() -> Vec<(String, String)> {
    let mut gaps = Vec::new();
    for a in SUPPORTED_LOCALES {
        for b in SUPPORTED_LOCALES {
            if a == b {
                continue;
            }
            for key in CATALOG[a].keys() {
                if !CATALOG[b].contains_key(key) {
                    gaps.push(((*b).to_owned(), key.clone()));
                }
            }
        }
    }
    gaps.sort();
    gaps.dedup();
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_have_full_key_parity() {
        assert!(key_count() > 700);
        assert_eq!(parity_gaps(), Vec::<(String, String)>::new());
    }

    #[test]
    fn translation_fallback_chain() {
        let any_key = CATALOG[DEFAULT_LOCALE].keys().next().unwrap().clone();
        assert_eq!(translate("debug", &any_key, &[]), any_key);
        assert_eq!(t("xx_XX", &any_key), t("ko_KR", &any_key));
        assert_eq!(t("en_US", "no.such.key"), "no.such.key");
        assert_eq!(normalize_locale("en_US"), "en_US");
        assert_eq!(normalize_locale("fr_FR"), "ko_KR");
    }

    /// The consent version a client sends at onboarding is the one shipped
    /// with the wording it showed (`onboarding.consentVersion`): the same in
    /// every locale, and the constant this build stores for its own seeds.
    /// Change both, with the `onboarding.consent*` text, in one commit.
    #[test]
    fn the_consent_version_names_the_shipped_wording() {
        // Asking again means asking for the wording this build ships.
        if let Some(required) = crate::domain::REQUIRED_CONSENT_VERSION {
            assert_eq!(required, crate::domain::SENSITIVE_CONSENT_VERSION);
        }
        for locale in SUPPORTED_LOCALES {
            assert_eq!(
                t(locale, "onboarding.consentVersion"),
                crate::domain::SENSITIVE_CONSENT_VERSION,
                "{locale}"
            );
            // The retention months in the wording come from live settings.
            let retention = t(locale, "onboarding.consentRetention");
            assert!(
                retention.contains("{originMonths}") && retention.contains("{troublingMonths}"),
                "{locale}: {retention}"
            );
            assert!(
                !retention.chars().any(|c| c.is_ascii_digit()),
                "{locale}: no month count is written into the text: {retention}"
            );
        }
        assert!(crate::domain::is_valid_consent_version(
            crate::domain::SENSITIVE_CONSENT_VERSION
        ));
    }

    /// Whoever is asked again reads first what changed (`consent.changes`,
    /// one point per line). The summary names the wording it is about, so a
    /// new wording cannot go out with the summary of the one before it.
    #[test]
    fn the_summary_of_what_changed_is_about_the_shipped_wording() {
        let points = |locale| t(locale, "consent.changes").lines().count();
        for locale in SUPPORTED_LOCALES {
            let title = t(locale, "consent.changesTitle");
            assert!(
                title.contains(crate::domain::SENSITIVE_CONSENT_VERSION),
                "{locale}: {title}"
            );
            assert!(
                t(locale, "consent.changes")
                    .lines()
                    .all(|point| !point.is_empty() && point.trim() == point),
                "{locale}: no empty point"
            );
            assert_eq!(
                points(locale),
                points(DEFAULT_LOCALE),
                "{locale}: the same points in every language"
            );
        }
    }

    /// The privacy policy (`privacy.*`, P12) states every retention period
    /// from the live settings, never as a number written into the text, and
    /// says where AI processing happens only through the settings-driven
    /// sentences (no fixed "no overseas transfer" claim).
    #[test]
    fn the_privacy_policy_states_live_numbers_only_through_placeholders() {
        let live = [
            ("privacy.retentionOrigin", &["originMonths"][..]),
            ("privacy.retentionTroubling", &["troublingMonths"][..]),
            ("privacy.retentionSealedCopy", &["troublingMonths"][..]),
            ("privacy.retentionStaffLog", &["staffLogMonths"][..]),
            ("privacy.retentionDraft", &["draftDays"][..]),
            (
                "privacy.retentionExpiredMailbox",
                &["expiredMailboxDays"][..],
            ),
            ("privacy.retentionBackup", &["backupDays"][..]),
            ("privacy.retentionHold", &["extensionDays", "holdDays"][..]),
            ("privacy.retentionAccount", &["cookieDays"][..]),
            ("privacy.collectDevice", &["cookieDays"][..]),
            ("home.pillar3Desc", &["originRetentionMonths"][..]),
        ];
        for locale in SUPPORTED_LOCALES {
            for (key, names) in live {
                let text = t(locale, key);
                assert_ne!(text, key, "{locale}: {key} exists");
                for name in names {
                    assert!(
                        text.contains(&format!("{{{name}}}")),
                        "{locale} {key}: {text}"
                    );
                }
                let without = names.iter().fold(text.clone(), |acc, name| {
                    acc.replace(&format!("{{{name}}}"), "")
                });
                assert!(
                    !without.chars().any(|c| c.is_ascii_digit()) || key == "home.pillar3Desc",
                    "{locale} {key}: no period is written into the text: {text}"
                );
            }
            // The company facts are filled in from settings.
            for (key, name) in [
                ("privacy.effectiveDate", "date"),
                ("privacy.aiOverseas", "country"),
                ("privacy.overseasCountry", "country"),
                ("privacy.overseasRecipient", "processor"),
                ("privacy.rightsObjection", "contact"),
            ] {
                assert!(
                    t(locale, key).contains(&format!("{{{name}}}")),
                    "{locale} {key}"
                );
            }
            for key in [
                "privacy.aiDomestic",
                "privacy.aiRegionUnpublished",
                "privacy.notPublished",
                "privacy.noConsentBadge",
                "privacy.link",
            ] {
                assert_ne!(t(locale, key), key, "{locale}: {key} exists");
            }
        }
        // No fixed copy anywhere claims there is no transfer abroad or that
        // no personal data is collected.
        for locale in SUPPORTED_LOCALES {
            for (key, text) in CATALOG[locale].iter() {
                let lower = text.to_lowercase();
                for claim in [
                    "국외 이전 없",
                    "국외 이전은 없",
                    "no overseas transfer",
                    "not transferred abroad",
                    "不会跨境",
                    "无跨境",
                    "zero pii",
                    "제로 pii",
                    "개인정보 제로",
                ] {
                    assert!(!lower.contains(claim), "{locale} {key}: {text}");
                }
            }
        }
    }

    #[test]
    fn placeholders_are_replaced() {
        // Synthetic template via the fallback path: unknown keys echo back.
        assert_eq!(
            translate("en_US", "{count} letters", &[("count", "7")]),
            "7 letters"
        );
    }
}
