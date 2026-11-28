//! Request locale resolution (spec-api §1.4) and the locale option list.
//!
//! Order: explicit value → `X-Hz-Locale` (MAUI) → `46hz_locale` cookie →
//! `Accept-Language` → live `defaultLocale`. The admin-only `debug` pseudo
//! locale is honored only with a valid ADMIN staff session.

use axum::http::{HeaderMap, header};
use hz_core::domain::{DEBUG_LOCALE, SUPPORTED_LOCALES, is_supported_locale};
use hz_core::i18n;

use crate::api::session::LocaleOption;
use crate::cookies::{LOCALE_COOKIE, get_cookie};

pub const LOCALE_HEADER: &str = "x-hz-locale";

/// The value if it is a supported locale, or `debug` for admins.
pub fn accept_locale(value: &str, is_admin: bool) -> Option<String> {
    let value = value.trim();
    if is_supported_locale(value) || (value == DEBUG_LOCALE && is_admin) {
        Some(value.to_owned())
    } else {
        None
    }
}

/// v0.2.2 `resolveLocaleFromAcceptLanguage`: q-sorted (ties keep order);
/// the first entry's primary tag wins when it is ko/en/zh, else the first
/// supported primary anywhere in the list.
pub fn locale_from_accept_language(value: &str) -> Option<&'static str> {
    let map = |primary: &str| match primary {
        "ko" => Some("ko_KR"),
        "en" => Some("en_US"),
        "zh" => Some("zh_CN"),
        _ => None,
    };
    let mut entries: Vec<(usize, f64, String)> = value
        .split(',')
        .enumerate()
        .filter_map(|(index, part)| {
            let mut pieces = part.split(';');
            let tag = pieces.next()?.trim().to_ascii_lowercase();
            if tag.is_empty() || tag == "*" {
                return None;
            }
            let q = pieces
                .filter_map(|p| p.trim().strip_prefix("q="))
                .next()
                .map(|q| q.trim().parse::<f64>().unwrap_or(1.0))
                .unwrap_or(1.0);
            let q = if q.is_nan() { 1.0 } else { q.clamp(0.0, 1.0) };
            (q > 0.0).then_some((index, q, tag))
        })
        .collect();
    entries.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let primary = |tag: &str| tag.split('-').next().unwrap_or("").to_owned();
    if let Some(found) = entries.first().and_then(|(_, _, t)| map(&primary(t))) {
        return Some(found);
    }
    entries.iter().find_map(|(_, _, t)| map(&primary(t)))
}

/// spec-api §1.4 `resolve_request_locale`.
pub fn resolve_request_locale(
    explicit: Option<&str>,
    headers: &HeaderMap,
    is_admin: bool,
    default_locale: &str,
) -> String {
    if let Some(found) = explicit.and_then(|v| accept_locale(v, is_admin)) {
        return found;
    }
    if let Some(found) = headers
        .get(LOCALE_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| accept_locale(v, is_admin))
    {
        return found;
    }
    if let Some(found) =
        get_cookie(headers, LOCALE_COOKIE).and_then(|v| accept_locale(&v, is_admin))
    {
        return found;
    }
    if let Some(found) = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .and_then(locale_from_accept_language)
    {
        return found.to_owned();
    }
    if is_supported_locale(default_locale) {
        default_locale.to_owned()
    } else {
        i18n::DEFAULT_LOCALE.to_owned()
    }
}

/// Endonym label keys in the shared locale catalog.
fn label_key(locale: &str) -> &'static str {
    match locale {
        "en_US" => "common.langEn",
        "zh_CN" => "common.langZh",
        _ => "common.langKo",
    }
}

/// The three standard locales (labels from the shared catalog), plus
/// `debug` for admins.
pub fn locale_options(include_debug: bool) -> Vec<LocaleOption> {
    let mut options: Vec<LocaleOption> = SUPPORTED_LOCALES
        .iter()
        .map(|locale| LocaleOption {
            value: (*locale).to_owned(),
            label: i18n::t(locale, label_key(locale)),
        })
        .collect();
    if include_debug {
        options.push(LocaleOption {
            value: DEBUG_LOCALE.to_owned(),
            label: DEBUG_LOCALE.to_owned(),
        });
    }
    options
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn accept_language_parity_vectors() {
        assert_eq!(
            locale_from_accept_language("en-GB,en;q=0.9,ko-KR;q=0.8"),
            Some("en_US")
        );
        assert_eq!(locale_from_accept_language("zh-CN,zh;q=0.9"), Some("zh_CN"));
        assert_eq!(
            locale_from_accept_language("ko-KR,ko;q=0.9,en;q=0.8"),
            Some("ko_KR")
        );
        assert_eq!(locale_from_accept_language("de-DE,de;q=0.9"), None);
        assert_eq!(
            locale_from_accept_language("de;q=1,en;q=0.5"),
            Some("en_US")
        );
        assert_eq!(
            locale_from_accept_language("en;q=0.1,zh;q=0.9"),
            Some("zh_CN")
        );
        assert_eq!(locale_from_accept_language("ko;q=0,*"), None);
    }

    #[test]
    fn resolution_order() {
        let mut h = HeaderMap::new();
        assert_eq!(resolve_request_locale(None, &h, false, "ko_KR"), "ko_KR");
        h.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static("en-US"));
        assert_eq!(resolve_request_locale(None, &h, false, "ko_KR"), "en_US");
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("46hz_locale=zh_CN"),
        );
        assert_eq!(
            resolve_request_locale(None, &h, false, "ko_KR"),
            "zh_CN",
            "cookie beats header"
        );
        h.insert(LOCALE_HEADER, HeaderValue::from_static("ko_KR"));
        assert_eq!(resolve_request_locale(None, &h, false, "en_US"), "ko_KR");
        assert_eq!(
            resolve_request_locale(Some("en_US"), &h, false, "ko_KR"),
            "en_US"
        );
        assert_eq!(
            resolve_request_locale(Some("fr_FR"), &h, false, "ko_KR"),
            "ko_KR",
            "invalid ignored"
        );
    }

    #[test]
    fn debug_is_admin_only() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("46hz_locale=debug"),
        );
        assert_eq!(resolve_request_locale(None, &h, false, "en_US"), "en_US");
        assert_eq!(resolve_request_locale(None, &h, true, "en_US"), "debug");
        assert_eq!(
            resolve_request_locale(Some("debug"), &HeaderMap::new(), false, "ko_KR"),
            "ko_KR"
        );
    }

    #[test]
    fn options_come_from_the_catalog() {
        let plain = locale_options(false);
        assert_eq!(
            plain.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(),
            vec!["ko_KR", "en_US", "zh_CN"]
        );
        assert!(
            plain
                .iter()
                .all(|o| !o.label.is_empty() && !o.label.starts_with("common."))
        );
        assert_eq!(locale_options(true).last().unwrap().value, "debug");
    }
}
