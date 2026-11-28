//! The device model and operating system a submission reports (compliance
//! phase P3).
//!
//! The exact model and OS go into the seal only, as `reportedDeviceModel` and
//! `reportedOs` ([`crate::origin`]), next to the full User-Agent. Staff see
//! the OS family ([`hz_core::OsFamily`]) and nothing more exact. Every value is
//! self-reported, so it may be absent or untrue, nothing here is used for a
//! decision, and none of it is ever logged.
//!
//! The single narrow exception is `GET /api/v1/diagnosis`
//! ([`crate::routes::diagnosis`]), which echoes the requester's own values
//! back to them alone (`Cache-Control: no-store`) without storing, logging,
//! tracing, or exposing them to staff.
//!
//! - Browsers: User-Agent Client Hints. Chromium sends `Sec-CH-UA-Platform`
//!   by default (secure contexts only); `Sec-CH-UA-Model` and
//!   `Sec-CH-UA-Platform-Version` come only after the page asked for them
//!   with `Accept-CH` ([`ACCEPT_CH`], sent on HTML pages by
//!   [`crate::security`] and by the standalone web server). Chromium sends
//!   those two to the page's own origin only, unless the page delegates them
//!   to the API's origin in `Permissions-Policy` (the standalone web server
//!   does when the API is on another origin). Other browsers send no hints:
//!   the OS family then comes from the User-Agent.
//! - Native apps: `X-Hz-Device-Model` and `X-Hz-Device-OS`, which they send
//!   on letter confirm, reply submit and comment creation only.
//!
//! A value is kept only when it is at most [`MAX_VALUE_CHARS`] characters of
//! ASCII letters, digits, spaces and `.,-_()/+` (what model and OS names
//! use; the rule is [`hz_seal::reported_value`]): no `@` or `:`, so a value
//! cannot carry an address or a link. Anything else is dropped, never
//! repaired.

use axum::http::{HeaderMap, header};
use hz_core::OsFamily;
use hz_core::ip::parse_user_agent;

/// Native apps' device model header (`<manufacturer> <model>`).
pub const MODEL_HEADER: &str = "x-hz-device-model";
/// Native apps' operating system header (`<name> <version>`).
pub const OS_HEADER: &str = "x-hz-device-os";
/// The high-entropy hints HTML pages ask browsers for.
pub const ACCEPT_CH: &str = "Sec-CH-UA-Model, Sec-CH-UA-Platform-Version";
/// Longest model or OS label kept.
pub const MAX_VALUE_CHARS: usize = hz_seal::MAX_REPORTED_CHARS;

const HINT_MODEL: &str = "sec-ch-ua-model";
const HINT_PLATFORM: &str = "sec-ch-ua-platform";
const HINT_PLATFORM_VERSION: &str = "sec-ch-ua-platform-version";
/// Longest platform version taken from a hint (`"15.0.0"`).
const MAX_VERSION_CHARS: usize = 16;

/// What a submission says about its device. `None` is "unknown". `Debug`
/// shows the OS family only: the model and the OS are sealed, never logged.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Device {
    /// The model the client reported (sealed).
    pub model: Option<String>,
    /// The operating system the client reported: a client hint or a native
    /// app's header (sealed). The User-Agent is not a report of its own.
    pub os: Option<String>,
    /// The family of [`os`](Self::os) or, without one, of the OS the
    /// User-Agent shows: the only part kept in clear.
    pub os_family: Option<OsFamily>,
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Device")
            .field("model", &self.model.as_ref().map(|_| "<sealed>"))
            .field("os", &self.os.as_ref().map(|_| "<sealed>"))
            .field("os_family", &self.os_family)
            .finish()
    }
}

/// Reads the device model and OS from a request's headers: client hints
/// first, then the native apps' headers, then (OS family only) the
/// User-Agent.
pub fn from_headers(headers: &HeaderMap) -> Device {
    let model = header_value(headers, HINT_MODEL)
        .and_then(structured_string)
        .and_then(|model| clean(&model))
        .or_else(|| header_value(headers, MODEL_HEADER).and_then(clean));
    let os = hinted_os(headers).or_else(|| header_value(headers, OS_HEADER).and_then(clean));
    let os_family = os.as_deref().and_then(OsFamily::from_os_name).or_else(|| {
        // Read leniently, like the sealed copy: a stray non-ASCII byte in
        // a User-Agent must not hide its OS family.
        headers
            .get(header::USER_AGENT)
            .map(|ua| parse_user_agent(String::from_utf8_lossy(ua.as_bytes()).trim()).os)
            .filter(|os| *os != "Unknown")
            .and_then(OsFamily::from_os_name)
    });
    Device {
        model,
        os,
        os_family,
    }
}

/// The OS from `Sec-CH-UA-Platform` and, when sent, its version.
fn hinted_os(headers: &HeaderMap) -> Option<String> {
    let platform = header_value(headers, HINT_PLATFORM)
        .and_then(structured_string)
        .and_then(|p| clean(&p))
        .filter(|p| !p.eq_ignore_ascii_case("unknown"))?;
    let version = header_value(headers, HINT_PLATFORM_VERSION)
        .and_then(structured_string)
        .filter(|v| {
            v.len() <= MAX_VERSION_CHARS
                && !v.is_empty()
                && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        });
    clean(&os_label(&platform, version.as_deref()))
}

/// `Windows` + `15.0.0` → `Windows 11` (Windows reports its release through
/// the platform version: 13 and up is Windows 11, 1 to 12 is Windows 10);
/// anything else → the platform and its version without trailing `.0`s
/// (`Android` + `14.0.0` → `Android 14`).
fn os_label(platform: &str, version: Option<&str>) -> String {
    let Some(version) = version else {
        return platform.to_owned();
    };
    let major = version
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok());
    if platform.eq_ignore_ascii_case("windows") {
        return match major {
            Some(13..) => "Windows 11".to_owned(),
            Some(1..=12) => "Windows 10".to_owned(),
            _ => platform.to_owned(),
        };
    }
    let mut parts: Vec<&str> = version.split('.').collect();
    while parts.len() > 1 && parts.last().is_some_and(|p| p.chars().all(|c| c == '0')) {
        parts.pop();
    }
    match parts.as_slice() {
        [] | [""] => platform.to_owned(),
        [only] if only.chars().all(|c| c == '0') => platform.to_owned(),
        _ => format!("{platform} {}", parts.join(".")),
    }
}

fn header_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The value of an RFC 8941 sf-string (`"Pixel 7"` → `Pixel 7`): quoted, with
/// only `\"` and `\\` escapes and printable ASCII inside. `None` when the
/// value is not one.
fn structured_string(raw: &str) -> Option<String> {
    let inner = raw.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                escaped @ ('"' | '\\') => out.push(escaped),
                _ => return None,
            },
            '"' => return None,
            ' '..='~' => out.push(c),
            _ => return None,
        }
    }
    Some(out)
}

/// Trimmed, non-empty, at most [`MAX_VALUE_CHARS`] of ASCII letters, digits
/// and ` .,-_()/+`: the one rule of what the seal takes as a reported value.
fn clean(value: &str) -> Option<String> {
    hz_seal::reported_value(value)
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (name, value) in pairs {
            h.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        h
    }

    fn device(pairs: &[(&'static str, &str)]) -> Device {
        from_headers(&headers(pairs))
    }

    #[test]
    fn client_hints_give_the_model_and_os() {
        let d = device(&[
            ("sec-ch-ua-model", "\"Pixel 7\""),
            ("sec-ch-ua-platform", "\"Android\""),
            ("sec-ch-ua-platform-version", "\"14.0.0\""),
            (
                "user-agent",
                "Mozilla/5.0 (Linux; Android 10; K) Chrome/130.0 Mobile",
            ),
        ]);
        assert_eq!(d.model.as_deref(), Some("Pixel 7"));
        assert_eq!(d.os.as_deref(), Some("Android 14"));
        assert_eq!(d.os_family, Some(OsFamily::Android));
        // Desktop Chromium sends an empty model and no version until asked.
        let d = device(&[
            ("sec-ch-ua-model", "\"\""),
            ("sec-ch-ua-platform", "\"macOS\""),
        ]);
        assert_eq!(
            d,
            Device {
                model: None,
                os: Some("macOS".into()),
                os_family: Some(OsFamily::Macos),
            }
        );
        assert_eq!(
            device(&[
                ("sec-ch-ua-platform", "\"macOS\""),
                ("sec-ch-ua-platform-version", "\"14.5.0\""),
            ])
            .os
            .as_deref(),
            Some("macOS 14.5")
        );
    }

    #[test]
    fn windows_versions_map_to_releases() {
        let os = |version: &str| {
            device(&[
                ("sec-ch-ua-platform", "\"Windows\""),
                ("sec-ch-ua-platform-version", version),
            ])
            .os
        };
        assert_eq!(os("\"15.0.0\"").as_deref(), Some("Windows 11"));
        assert_eq!(os("\"13.0.0\"").as_deref(), Some("Windows 11"));
        assert_eq!(os("\"10.0.0\"").as_deref(), Some("Windows 10"));
        assert_eq!(os("\"1.0.0\"").as_deref(), Some("Windows 10"));
        assert_eq!(os("\"0.3.0\"").as_deref(), Some("Windows"));
        // A version that is not digits and dots is ignored, not the platform.
        assert_eq!(os("\"11; DROP\"").as_deref(), Some("Windows"));
        assert_eq!(os("not-quoted").as_deref(), Some("Windows"));
    }

    #[test]
    fn native_headers_are_used_when_no_hints_came() {
        let d = device(&[
            ("x-hz-device-model", "samsung SM-S918N"),
            ("x-hz-device-os", "Android 14"),
            ("user-agent", "46Hz-Android/1.0.0"),
        ]);
        assert_eq!(d.model.as_deref(), Some("samsung SM-S918N"));
        assert_eq!(d.os.as_deref(), Some("Android 14"));
        assert_eq!(d.os_family, Some(OsFamily::Android));
        // Hints win over the native headers.
        let d = device(&[
            ("sec-ch-ua-model", "\"Pixel 7\""),
            ("sec-ch-ua-platform", "\"Android\""),
            ("x-hz-device-model", "Other"),
            ("x-hz-device-os", "Other 1"),
        ]);
        assert_eq!(d.model.as_deref(), Some("Pixel 7"));
        assert_eq!(d.os.as_deref(), Some("Android"));
        // A named OS outside the list is `other`; the family follows what
        // was reported, not the User-Agent.
        let d = device(&[
            ("x-hz-device-os", "Other 1"),
            ("user-agent", "Mozilla/5.0 (X11; Linux x86_64)"),
        ]);
        assert_eq!(d.os.as_deref(), Some("Other 1"));
        assert_eq!(d.os_family, Some(OsFamily::Other));
        let d = device(&[("x-hz-device-os", "Windows 11")]);
        assert_eq!(d.os_family, Some(OsFamily::Windows));
    }

    #[test]
    fn the_user_agent_gives_the_os_family_last() {
        let d = device(&[(
            "user-agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Firefox/133.0",
        )]);
        assert_eq!(
            d,
            Device {
                model: None,
                os: None,
                os_family: Some(OsFamily::Windows),
            },
            "the User-Agent gives a family, not a reported OS"
        );
        assert_eq!(device(&[("user-agent", "curl/8.0")]), Device::default());
        assert_eq!(device(&[]), Device::default());
        // "Unknown" from a hint falls through to the User-Agent.
        let d = device(&[
            ("sec-ch-ua-platform", "\"Unknown\""),
            ("user-agent", "Mozilla/5.0 (X11; Linux x86_64)"),
        ]);
        assert_eq!(d.os, None);
        assert_eq!(d.os_family, Some(OsFamily::Linux));
        for (ua, family) in [
            (
                "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0)",
                OsFamily::Chromeos,
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)",
                OsFamily::Ios,
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
                OsFamily::Macos,
            ),
            ("Mozilla/5.0 (Linux; Android 14; K)", OsFamily::Android),
        ] {
            assert_eq!(
                device(&[("user-agent", ua)]).os_family,
                Some(family),
                "{ua}"
            );
        }
    }

    #[test]
    fn debug_shows_the_family_only() {
        let d = device(&[
            ("x-hz-device-model", "samsung SM-S918N"),
            ("x-hz-device-os", "Android 14"),
        ]);
        let printed = format!("{d:?} {d:#?}");
        assert!(
            !printed.contains("SM-S918N") && !printed.contains("Android 14"),
            "{printed}"
        );
        assert!(
            printed.contains("Android") && printed.contains("<sealed>"),
            "{printed}"
        );
    }

    #[test]
    fn bad_values_are_dropped_not_repaired() {
        let long = "x".repeat(MAX_VALUE_CHARS + 1);
        let exact = "x".repeat(MAX_VALUE_CHARS);
        for bad in [long.as_str(), "", "   ", "tab\there"] {
            assert_eq!(device(&[("x-hz-device-model", bad)]).model, None, "{bad:?}");
        }
        assert_eq!(
            device(&[("x-hz-device-model", &exact)]).model.as_deref(),
            Some(exact.as_str())
        );
        assert_eq!(
            device(&[("x-hz-device-model", "  Pixel 9  ")])
                .model
                .as_deref(),
            Some("Pixel 9")
        );
        // Not valid UTF-8 / not ASCII: dropped.
        let mut h = HeaderMap::new();
        h.insert(
            MODEL_HEADER,
            HeaderValue::from_bytes("Galaxy \u{00e9}".as_bytes()).unwrap(),
        );
        assert_eq!(from_headers(&h).model, None);
        // Broken sf-strings.
        for bad in [
            "\"unterminated",
            "\"bad \\n escape\"",
            "\"in\"side\"",
            "plain",
        ] {
            assert_eq!(device(&[("sec-ch-ua-model", bad)]).model, None, "{bad:?}");
        }
        // Escapes parse, but a quote is not a model character.
        assert_eq!(
            structured_string("\"say \\\"hi\\\"\"").as_deref(),
            Some("say \"hi\"")
        );
        assert_eq!(
            device(&[("sec-ch-ua-model", "\"say \\\"hi\\\"\"")]).model,
            None
        );
    }

    #[test]
    fn values_cannot_carry_addresses_or_links() {
        for bad in [
            "mail me: someone@example.com",
            "http://example.com/x",
            "someone@example.com",
            "a;b",
            "<b>",
            "x=1",
        ] {
            assert_eq!(device(&[("x-hz-device-model", bad)]).model, None, "{bad:?}");
            assert_eq!(device(&[("x-hz-device-os", bad)]).os, None, "{bad:?}");
        }
        for good in [
            "Micro-Star International Co., Ltd. MS-7D25",
            "Surface Laptop (7th Edition)",
            "SM-S918N",
            "Galaxy Z Fold6 5G",
            "HUAWEI P60/Pro+",
        ] {
            assert_eq!(
                device(&[("x-hz-device-model", good)]).model.as_deref(),
                Some(good)
            );
        }
    }

    #[test]
    fn a_stray_byte_in_the_user_agent_keeps_its_os_family() {
        let mut h = HeaderMap::new();
        h.insert(
            header::USER_AGENT,
            HeaderValue::from_bytes(b"Mozilla/5.0 (Linux; Android 14; SM-S918N) App \xea\xb0\x80")
                .unwrap(),
        );
        assert_eq!(from_headers(&h).os_family, Some(OsFamily::Android));
    }
}
