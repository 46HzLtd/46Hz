//! The sealed origin record and the binding fields that tie it to its row.
//!
//! What is sealed (UTF-8 JSON, field names exactly as below):
//!
//! ```json
//! {
//!   "format": "46hz-origin-v4",
//!   "binding": {
//!     "recordId": "…", "kind": "letter", "targetId": "…",
//!     "collectedAt": "2026-11-12T08:30:00Z", "bodySha256": "<64 hex>"
//!   },
//!   "origin": {
//!     "ip": "203.0.113.7", "port": 50123, "userAgent": "…",
//!     "reportedDeviceModel": "samsung SM-S918N", "reportedOs": "Android 14",
//!     "server": { "ip": "198.51.100.1", "port": 443 }
//!   }
//! }
//! ```
//!
//! One format exists, `46hz-origin-v4` ([`ORIGIN_FORMAT`]): it is the only
//! one written and the only one read. `reportedDeviceModel` and `reportedOs`
//! (what the client said about itself; the `reported` prefix says so in the
//! record) and `server` (the address and port the request arrived at) are
//! there only when known. The tag says the record was sealed to pure
//! post-quantum v4 keys only (FIPS 203/204/205, see the crate doc). Records of
//! the earlier formats (`46hz-origin-v1`, `46hz-origin-v2`, `46hz-origin-v3`)
//! are refused by their tag, and unknown fields are refused (a stray `udpProbe`
//! too).
//!
//! The binding is also stored in clear next to the sealed value. After the
//! representative opens a record (`hz-unseal open`), the binding inside is
//! compared with the one stored outside: a sealed value copied onto another
//! row does not match.

use std::fmt;
use std::net::IpAddr;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::SealError;

/// The format tag of every origin record: the only one written and read.
pub const ORIGIN_FORMAT: &str = "46hz-origin-v4";

/// Longest User-Agent kept, in bytes; [`OriginSecret::new`] cuts a longer one
/// at a character boundary.
pub const MAX_USER_AGENT_BYTES: usize = 512;

/// Longest reported device model or operating system kept, in characters
/// (see [`reported_value`]).
pub const MAX_REPORTED_CHARS: usize = 64;

/// Characters a reported model or OS name may use besides ASCII letters and
/// digits.
const REPORTED_PUNCTUATION: &[u8] = b" .,-_()/+";

/// A device model or OS name as it may be kept: trimmed, non-empty, at most
/// [`MAX_REPORTED_CHARS`] characters of ASCII letters, digits, spaces and
/// `.,-_()/+` (what such names use; no `@` or `:`, so the value cannot carry
/// an address or a link). Anything else is `None`: dropped, never repaired.
pub fn reported_value(value: &str) -> Option<String> {
    let value = value.trim();
    is_reported_value(value).then(|| value.to_owned())
}

fn is_reported_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_REPORTED_CHARS
        && value == value.trim()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || REPORTED_PUNCTUATION.contains(&b))
}

/// Longest record or target id (ids are cuid2 strings today).
pub const MAX_ID_LEN: usize = 64;

/// The sealed JSON is padded with trailing spaces to a multiple of this many
/// bytes, so the size of a sealed value does not tell the length of the
/// address or the User-Agent inside (almost every record is one block).
pub const PAD_BLOCK: usize = 1024;

/// What the origin was collected for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OriginKind {
    Letter,
    Reply,
    /// A passage comment.
    Comment,
}

impl OriginKind {
    pub const ALL: [OriginKind; 3] = [OriginKind::Letter, OriginKind::Reply, OriginKind::Comment];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Letter => "letter",
            Self::Reply => "reply",
            Self::Comment => "comment",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

/// The row a sealed record belongs to. Not secret: stored in clear next to
/// the sealed value, and repeated inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OriginBinding {
    /// Id of the origin record row.
    pub record_id: String,
    pub kind: OriginKind,
    /// Id of the letter, reply or comment.
    pub target_id: String,
    /// When the origin was collected: RFC 3339, UTC, whole seconds, `Z`.
    pub collected_at: String,
    /// SHA-256 of the submitted text, lowercase hex.
    pub body_sha256: String,
}

impl OriginBinding {
    /// A binding in its canonical form (time in whole seconds with `Z`,
    /// lowercase hex), validated.
    pub fn new(
        record_id: impl Into<String>,
        kind: OriginKind,
        target_id: impl Into<String>,
        collected_at: DateTime<Utc>,
        body_sha256: [u8; 32],
    ) -> Result<Self, SealError> {
        let binding = Self {
            record_id: record_id.into(),
            kind,
            target_id: target_id.into(),
            collected_at: collected_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            body_sha256: hex::encode(body_sha256),
        };
        binding.validate()?;
        Ok(binding)
    }

    /// Checks every field is in its canonical form.
    pub fn validate(&self) -> Result<(), SealError> {
        check_id("recordId", &self.record_id)?;
        check_id("targetId", &self.target_id)?;
        check_rfc3339_secs("collectedAt", &self.collected_at)?;
        check_sha256_hex("bodySha256", &self.body_sha256)
    }

    /// The JSON names of the fields that differ from `other`; empty when the
    /// two are the same.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let mut differ = Vec::new();
        if self.record_id != other.record_id {
            differ.push("recordId");
        }
        if self.kind != other.kind {
            differ.push("kind");
        }
        if self.target_id != other.target_id {
            differ.push("targetId");
        }
        if self.collected_at != other.collected_at {
            differ.push("collectedAt");
        }
        if self.body_sha256 != other.body_sha256 {
            differ.push("bodySha256");
        }
        differ
    }
}

pub(crate) fn check_rfc3339_secs(field: &str, value: &str) -> Result<(), SealError> {
    let canonical = DateTime::parse_from_rfc3339(value)
        .map(|t| {
            t.with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        })
        .map_err(|_| SealError::Format(format!("{field} {value:?} is not an RFC 3339 time")))?;
    if canonical != value {
        return Err(SealError::Format(format!(
            "{field} {value:?} must be UTC in whole seconds with a Z suffix ({canonical:?})"
        )));
    }
    Ok(())
}

pub(crate) fn check_sha256_hex(field: &str, value: &str) -> Result<(), SealError> {
    let hex_ok = value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex_ok {
        return Err(SealError::Format(format!(
            "{field} must be 64 lowercase hexadecimal digits"
        )));
    }
    Ok(())
}

pub(crate) fn check_id(field: &str, value: &str) -> Result<(), SealError> {
    let ok = !value.is_empty()
        && value.len() <= MAX_ID_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(SealError::Format(format!(
            "{field} must be 1-{MAX_ID_LEN} characters of [A-Za-z0-9_-]"
        )))
    }
}

/// The sealed part. Never stored, logged or printed in clear: its `Debug`
/// output hides every field.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OriginSecret {
    /// The client address (IPv4-mapped IPv6 addresses are stored as IPv4).
    pub ip: IpAddr,
    /// The client's source port, when the front end passes it on.
    pub port: Option<u16>,
    /// The User-Agent header without control characters, trimmed, at most
    /// [`MAX_USER_AGENT_BYTES`].
    pub user_agent: Option<String>,
    /// The device model the client reported about itself, a
    /// [`reported_value`]. Self-reported: it may be absent or untrue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_device_model: Option<String>,
    /// The operating system the client reported about itself, a
    /// [`reported_value`]. Self-reported: it may be absent or untrue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_os: Option<String>,
    /// Where the request arrived: the public listener's address
    /// and port. `None` when the server could not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerEndpoint>,
}

/// The address and port a request arrived at.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerEndpoint {
    pub ip: IpAddr,
    /// `None` when only the address is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

impl ServerEndpoint {
    /// IPv4-mapped IPv6 addresses become IPv4, like [`OriginSecret::ip`];
    /// port 0 is no port.
    pub fn new(ip: IpAddr, port: Option<u16>) -> Self {
        Self {
            ip: ip.to_canonical(),
            port: port.filter(|port| *port != 0),
        }
    }
}

impl fmt::Debug for ServerEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServerEndpoint(<sealed>)")
    }
}

impl OriginSecret {
    /// Canonicalizes the address and cleans and shortens the User-Agent
    /// (control characters dropped, trimmed, cut), so collecting an origin
    /// never fails on a long or odd header.
    pub fn new(ip: IpAddr, port: Option<u16>, user_agent: Option<&str>) -> Self {
        let user_agent = user_agent
            .map(|ua| ua.chars().filter(|c| !c.is_control()).collect::<String>())
            .map(|ua| ua.trim().to_owned())
            .filter(|ua| !ua.is_empty())
            .map(|ua| truncate_at_char_boundary(&ua, MAX_USER_AGENT_BYTES).to_owned());
        Self {
            ip: ip.to_canonical(),
            port,
            user_agent,
            reported_device_model: None,
            reported_os: None,
            server: None,
        }
    }

    /// Adds what the client reported about its device. A value that is not a
    /// [`reported_value`] is dropped, so collecting an origin never fails on
    /// an odd header.
    pub fn with_reported_device(mut self, model: Option<&str>, os: Option<&str>) -> Self {
        self.reported_device_model = model.and_then(reported_value);
        self.reported_os = os.and_then(reported_value);
        self
    }

    /// Adds where the request arrived (`None` leaves it unknown).
    pub fn with_server(mut self, server: Option<ServerEndpoint>) -> Self {
        self.server = server.map(|server| ServerEndpoint::new(server.ip, server.port));
        self
    }

    fn validate(&self) -> Result<(), SealError> {
        if let Some(ua) = &self.user_agent {
            if ua.len() > MAX_USER_AGENT_BYTES {
                return Err(SealError::Format(format!(
                    "userAgent is longer than {MAX_USER_AGENT_BYTES} bytes"
                )));
            }
            if ua.chars().any(char::is_control) {
                return Err(SealError::Format(
                    "userAgent holds control characters".to_owned(),
                ));
            }
        }
        for (field, value) in [
            ("reportedDeviceModel", &self.reported_device_model),
            ("reportedOs", &self.reported_os),
        ] {
            if value.as_deref().is_some_and(|v| !is_reported_value(v)) {
                return Err(SealError::Format(format!(
                    "{field} must be 1-{MAX_REPORTED_CHARS} characters of ASCII letters, digits, spaces and .,-_()/+"
                )));
            }
        }
        if self.server.is_some_and(|server| server.port == Some(0)) {
            return Err(SealError::Format("server.port must not be 0".to_owned()));
        }
        Ok(())
    }
}

impl fmt::Debug for OriginSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OriginSecret")
            .field("ip", &"<sealed>")
            .field("port", &"<sealed>")
            .field("user_agent", &"<sealed>")
            .field("reported_device_model", &"<sealed>")
            .field("reported_os", &"<sealed>")
            .field("server", &"<sealed>")
            .finish()
    }
}

fn truncate_at_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let end = (0..=max_bytes)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0);
    &text[..end]
}

/// One sealed origin record: what [`crate::SealKeys::seal`] encrypts and what
/// the representative gets back when opening it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedOrigin {
    /// Always [`ORIGIN_FORMAT`].
    pub format: String,
    pub binding: OriginBinding,
    pub origin: OriginSecret,
}

impl SealedOrigin {
    /// A record ([`ORIGIN_FORMAT`]).
    pub fn new(binding: OriginBinding, origin: OriginSecret) -> Self {
        Self {
            format: ORIGIN_FORMAT.to_owned(),
            binding,
            origin,
        }
    }

    /// A record with documentation values only (TEST-NET-1 addresses) and
    /// every optional field set, for trying the seal end to end
    /// (`hz-unseal selftest` and its restore drill).
    pub fn sample(collected_at: DateTime<Utc>) -> Self {
        let record_id = format!("sample-{}", collected_at.format("%Y%m%d%H%M%S"));
        let body = ring::digest::digest(&ring::digest::SHA256, b"46Hz origin seal sample");
        let mut body_sha256 = [0u8; 32];
        body_sha256.copy_from_slice(body.as_ref());
        let binding = OriginBinding::new(
            record_id,
            OriginKind::Letter,
            "sample-letter",
            collected_at,
            body_sha256,
        )
        .expect("the sample binding is valid");
        let origin = OriginSecret::new(
            IpAddr::from([192, 0, 2, 46]),
            Some(46046),
            Some("hz-unseal sample"),
        )
        .with_reported_device(Some("hz-unseal sample device"), Some("Sample OS 1"))
        .with_server(Some(ServerEndpoint::new(
            IpAddr::from([192, 0, 2, 1]),
            Some(443),
        )));
        Self::new(binding, origin)
    }

    /// Checks the format tag (exactly [`ORIGIN_FORMAT`]) and every field.
    pub fn validate(&self) -> Result<(), SealError> {
        if self.format != ORIGIN_FORMAT {
            return Err(SealError::Format(format!(
                "format {:?} is not {ORIGIN_FORMAT}",
                self.format
            )));
        }
        self.binding.validate()?;
        self.origin.validate()
    }

    /// The bytes that are sealed: validated, compact UTF-8 JSON, padded with
    /// trailing spaces (still valid JSON) to a multiple of [`PAD_BLOCK`].
    pub fn to_json(&self) -> Result<Vec<u8>, SealError> {
        self.validate()?;
        let json = serde_json::to_vec(self).map_err(|e| SealError::Format(e.to_string()))?;
        Ok(pad_json(json))
    }

    /// Reads an opened record (a UTF-8 byte order mark from an editor is
    /// tolerated) and validates it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, SealError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let record: Self =
            serde_json::from_slice(bytes).map_err(|e| SealError::Format(e.to_string()))?;
        record.validate()?;
        Ok(record)
    }
}

pub(crate) fn pad_json(mut json: Vec<u8>) -> Vec<u8> {
    let padded = json.len().div_ceil(PAD_BLOCK).max(1) * PAD_BLOCK;
    json.resize(padded, b' ');
    json
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 12, 8, 30, 0).unwrap()
    }

    fn binding() -> OriginBinding {
        OriginBinding::new("rec_01", OriginKind::Reply, "reply-9", at(), [0xab; 32]).unwrap()
    }

    #[test]
    fn json_has_the_documented_shape() {
        let record = SealedOrigin::new(
            binding(),
            OriginSecret::new("203.0.113.7".parse().unwrap(), Some(50123), Some("UA/1")),
        );
        let value: serde_json::Value = serde_json::from_slice(&record.to_json().unwrap()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "format": "46hz-origin-v4",
                "binding": {
                    "recordId": "rec_01",
                    "kind": "reply",
                    "targetId": "reply-9",
                    "collectedAt": "2026-11-12T08:30:00Z",
                    "bodySha256": "ab".repeat(32),
                },
                "origin": { "ip": "203.0.113.7", "port": 50123, "userAgent": "UA/1" },
            })
        );
        assert_eq!(
            SealedOrigin::from_json(&record.to_json().unwrap()).unwrap(),
            record
        );
        assert_eq!(record.format, ORIGIN_FORMAT);
    }

    #[test]
    fn the_reported_device_the_arrival_address_and_comments() {
        let comment =
            OriginBinding::new("rec_02", OriginKind::Comment, "comment-3", at(), [0xcd; 32])
                .unwrap();
        let origin = OriginSecret::new("203.0.113.7".parse().unwrap(), Some(50123), Some("UA/1"))
            .with_reported_device(Some(" samsung SM-S918N "), Some("Android 14"))
            .with_server(Some(ServerEndpoint::new(
                "::ffff:198.51.100.1".parse().unwrap(),
                Some(443),
            )));
        let record = SealedOrigin::new(comment, origin);
        let value: serde_json::Value = serde_json::from_slice(&record.to_json().unwrap()).unwrap();
        assert_eq!(value["format"], "46hz-origin-v4");
        assert_eq!(value["binding"]["kind"], "comment");
        assert_eq!(
            value["origin"],
            serde_json::json!({
                "ip": "203.0.113.7", "port": 50123, "userAgent": "UA/1",
                "reportedDeviceModel": "samsung SM-S918N",
                "reportedOs": "Android 14",
                "server": { "ip": "198.51.100.1", "port": 443 },
            })
        );
        assert_eq!(
            SealedOrigin::from_json(&record.to_json().unwrap()).unwrap(),
            record
        );

        // An address without a port: the port is left out, never invented.
        let only_ip = ServerEndpoint::new("2001:db8::1".parse().unwrap(), Some(0));
        assert_eq!(only_ip.port, None);
        assert_eq!(
            serde_json::to_value(only_ip).unwrap(),
            serde_json::json!({ "ip": "2001:db8::1" })
        );
        let back: ServerEndpoint = serde_json::from_str(r#"{"ip":"2001:db8::1"}"#).unwrap();
        assert_eq!(back, only_ip);
        assert!(serde_json::from_str::<ServerEndpoint>(r#"{"ip":"192.0.2.1","x":1}"#).is_err());

        // Nothing sealed shows in Debug.
        let debug = format!("{record:?}");
        for secret in ["SM-S918N", "Android 14", "198.51.100.1", "443"] {
            assert!(!debug.contains(secret), "{debug}");
        }
        assert_eq!(format!("{only_ip:?}"), "ServerEndpoint(<sealed>)");
    }

    #[test]
    fn reported_values_are_dropped_not_repaired() {
        let base = || OriginSecret::new("203.0.113.7".parse().unwrap(), None, None);
        let exact = "x".repeat(MAX_REPORTED_CHARS);
        let long = "x".repeat(MAX_REPORTED_CHARS + 1);
        assert_eq!(reported_value(&exact).as_deref(), Some(exact.as_str()));
        assert_eq!(reported_value("  Pixel 9  ").as_deref(), Some("Pixel 9"));
        for bad in [
            long.as_str(),
            "",
            "   ",
            "tab\there",
            "someone@example.com",
            "http://example.com/x",
            "a;b",
            "Galaxy \u{e9}",
        ] {
            assert_eq!(reported_value(bad), None, "{bad:?}");
            let secret = base().with_reported_device(Some(bad), Some(bad));
            assert_eq!(secret.reported_device_model, None, "{bad:?}");
            assert_eq!(secret.reported_os, None, "{bad:?}");
        }
        for good in [
            "Micro-Star International Co., Ltd. MS-7D25",
            "Surface Laptop (7th Edition)",
            "HUAWEI P60/Pro+",
            "Windows 11",
        ] {
            assert_eq!(reported_value(good).as_deref(), Some(good));
        }
        // One value does not depend on the other.
        let secret = base().with_reported_device(None, Some("Android 14"));
        assert_eq!(
            (secret.reported_device_model, secret.reported_os.as_deref()),
            (None, Some("Android 14"))
        );

        // A record read back holds the same rule: nothing odd can be inside.
        let good = SealedOrigin::new(
            binding(),
            base().with_reported_device(Some("Pixel 9"), Some("Android 15")),
        );
        let json = good.to_json().unwrap();
        for (field, bad) in [
            ("reportedDeviceModel", serde_json::json!(long)),
            ("reportedDeviceModel", serde_json::json!(" Pixel 9")),
            ("reportedOs", serde_json::json!("a@b")),
            ("reportedOs", serde_json::json!("")),
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(&json).unwrap();
            value["origin"][field] = bad.clone();
            assert!(
                SealedOrigin::from_json(value.to_string().as_bytes()).is_err(),
                "{field} = {bad}"
            );
        }
        let mut value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        value["origin"]["server"] = serde_json::json!({ "ip": "192.0.2.1", "port": 0 });
        assert!(SealedOrigin::from_json(value.to_string().as_bytes()).is_err());
        let mut odd = good.clone();
        odd.origin.reported_os = Some("a:b".to_owned());
        assert!(odd.to_json().is_err(), "an invalid record is never sealed");
    }

    #[test]
    fn records_of_the_earlier_formats_are_refused() {
        // Exactly what the server sealed before the reset: v1 (with a UDP
        // origin probe) and v2. Both are refused by their tag, and the same
        // content relabelled v3 is refused for the stray udpProbe.
        let v1 = serde_json::json!({
            "format": "46hz-origin-v1",
            "binding": {
                "recordId": "rec_01",
                "kind": "reply",
                "targetId": "reply-9",
                "collectedAt": "2026-11-12T08:30:00Z",
                "bodySha256": "ab".repeat(32),
            },
            "origin": {
                "ip": "203.0.113.7", "port": null, "userAgent": null,
                "udpProbe": [{ "ip": "198.51.100.20", "port": 61000 }],
            },
        });
        assert!(SealedOrigin::from_json(v1.to_string().as_bytes()).is_err());
        // Without the probe the old tag alone refuses it ...
        let mut without_probe = v1.clone();
        without_probe["origin"]
            .as_object_mut()
            .unwrap()
            .remove("udpProbe");
        let err = SealedOrigin::from_json(without_probe.to_string().as_bytes()).unwrap_err();
        assert!(
            err.to_string()
                .contains("\"46hz-origin-v1\" is not 46hz-origin-v4"),
            "{err}"
        );
        // ... relabelled v4 it reads, and a stray udpProbe in a v4 record is
        // refused.
        let mut relabelled = without_probe.clone();
        relabelled["format"] = ORIGIN_FORMAT.into();
        assert_eq!(
            SealedOrigin::from_json(relabelled.to_string().as_bytes())
                .unwrap()
                .binding,
            binding()
        );
        relabelled["origin"]["udpProbe"] = v1["origin"]["udpProbe"].clone();
        let err = SealedOrigin::from_json(relabelled.to_string().as_bytes()).unwrap_err();
        assert!(err.to_string().contains("udpProbe"), "{err}");

        for stale in ["46hz-origin-v2", "46hz-origin-v3"] {
            let mut old_val: serde_json::Value =
                serde_json::from_slice(&SealedOrigin::sample(at()).to_json().unwrap()).unwrap();
            old_val["format"] = stale.into();
            let err = SealedOrigin::from_json(old_val.to_string().as_bytes()).unwrap_err();
            assert!(
                err.to_string()
                    .contains(&format!("\"{stale}\" is not 46hz-origin-v4")),
                "{err}"
            );
        }

        // A record with an old tag is never sealed either.
        let mut old = SealedOrigin::sample(at());
        old.format = "46hz-origin-v3".to_owned();
        assert!(old.to_json().is_err());
    }

    #[test]
    fn the_format_and_the_kinds_parse_their_tags() {
        assert_eq!(ORIGIN_FORMAT, "46hz-origin-v4");
        for kind in OriginKind::ALL {
            assert_eq!(OriginKind::parse(kind.as_str()), Some(kind));
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.as_str())
            );
        }
        assert_eq!(OriginKind::Comment.as_str(), "comment");
        assert_eq!(OriginKind::parse("post"), None);
    }
    #[test]
    fn origin_is_canonicalized_and_bounded() {
        let mapped: IpAddr = "::ffff:198.51.100.4".parse().unwrap();
        let secret = OriginSecret::new(mapped, None, Some("  \t "));
        assert_eq!(secret.ip, "198.51.100.4".parse::<IpAddr>().unwrap());
        assert_eq!(secret.user_agent, None);

        // 300 two-byte characters: cut to 256 characters (512 bytes), never mid-character.
        let long = "é".repeat(300);
        let secret = OriginSecret::new(mapped, Some(1), Some(&long));
        let ua = secret.user_agent.unwrap();
        assert_eq!(ua.len(), MAX_USER_AGENT_BYTES);
        assert_eq!(ua.chars().count(), 256);
        let odd = format!("a{}", "é".repeat(300));
        let ua = OriginSecret::new(mapped, None, Some(&odd))
            .user_agent
            .unwrap();
        assert_eq!(ua.len(), MAX_USER_AGENT_BYTES - 1);
    }

    #[test]
    fn debug_hides_the_sealed_fields() {
        let record = SealedOrigin::new(
            binding(),
            OriginSecret::new(
                "203.0.113.77".parse().unwrap(),
                Some(54321),
                Some("SecretAgent/9"),
            ),
        );
        let debug = format!("{record:?}");
        for secret in ["203.0.113.77", "54321", "SecretAgent"] {
            assert!(!debug.contains(secret), "{debug}");
        }
        assert!(
            debug.contains("rec_01"),
            "the binding is not secret: {debug}"
        );
    }

    #[test]
    fn binding_validation() {
        assert!(OriginBinding::new("", OriginKind::Letter, "x", at(), [0; 32]).is_err());
        assert!(OriginBinding::new("a b", OriginKind::Letter, "x", at(), [0; 32]).is_err());
        assert!(
            OriginBinding::new("a".repeat(65), OriginKind::Letter, "x", at(), [0; 32]).is_err()
        );
        assert!(OriginBinding::new("a".repeat(64), OriginKind::Letter, "x", at(), [0; 32]).is_ok());

        let mut b = binding();
        b.collected_at = "2026-11-12T17:30:00+09:00".to_owned();
        assert!(b.validate().is_err(), "not UTC");
        b.collected_at = "2026-11-12T08:30:00.5Z".to_owned();
        assert!(b.validate().is_err(), "fractional seconds");
        b.collected_at = "yesterday".to_owned();
        assert!(b.validate().is_err());
        let mut b = binding();
        b.body_sha256 = "AB".repeat(32);
        assert!(b.validate().is_err(), "uppercase hex");
        b.body_sha256 = "ab".repeat(31);
        assert!(b.validate().is_err(), "short");
    }

    #[test]
    fn differences_name_the_fields() {
        let a = binding();
        assert!(a.differences(&a.clone()).is_empty());
        let mut b = a.clone();
        b.record_id = "rec_02".to_owned();
        b.body_sha256 = "cd".repeat(32);
        assert_eq!(a.differences(&b), vec!["recordId", "bodySha256"]);
        let mut c = a.clone();
        c.kind = OriginKind::Letter;
        c.target_id = "letter-1".to_owned();
        c.collected_at = "2026-11-12T08:30:01Z".to_owned();
        assert_eq!(a.differences(&c), vec!["kind", "targetId", "collectedAt"]);
    }

    #[test]
    fn from_json_rejects_wrong_or_extra_fields() {
        let good = SealedOrigin::sample(at()).to_json().unwrap();
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend_from_slice(&good);
        assert!(
            SealedOrigin::from_json(&bom).is_ok(),
            "an editor's BOM is tolerated"
        );

        for unknown in [
            "46hz-origin-v1",
            "46hz-origin-v2",
            "46hz-origin-v3",
            "46hz-origin-v5",
            "46HZ-ORIGIN-V4",
            "",
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(&good).unwrap();
            value["format"] = unknown.into();
            assert!(
                SealedOrigin::from_json(value.to_string().as_bytes()).is_err(),
                "{unknown:?}"
            );
        }

        let mut value: serde_json::Value = serde_json::from_slice(&good).unwrap();
        value["origin"]["extra"] = 1.into();
        assert!(SealedOrigin::from_json(value.to_string().as_bytes()).is_err());

        let mut value: serde_json::Value = serde_json::from_slice(&good).unwrap();
        value["origin"]["ip"] = "not an address".into();
        assert!(SealedOrigin::from_json(value.to_string().as_bytes()).is_err());

        assert!(SealedOrigin::from_json(b"").is_err());
    }

    #[test]
    fn sample_uses_documentation_values() {
        let sample = SealedOrigin::sample(at());
        assert_eq!(sample.binding.record_id, "sample-20261112083000");
        assert_eq!(sample.origin.ip, "192.0.2.46".parse::<IpAddr>().unwrap());
        sample.validate().unwrap();
        assert_eq!(sample.format, ORIGIN_FORMAT);
        // The sample shows every optional field.
        assert_eq!(
            sample.origin.reported_device_model.as_deref(),
            Some("hz-unseal sample device")
        );
        assert_eq!(sample.origin.reported_os.as_deref(), Some("Sample OS 1"));
        assert_eq!(
            sample.origin.user_agent.as_deref(),
            Some("hz-unseal sample")
        );
        assert_eq!(sample.origin.port, Some(46046));
        let server = sample.origin.server.unwrap();
        assert_eq!(server.ip, "192.0.2.1".parse::<IpAddr>().unwrap());
        assert_eq!(server.port, Some(443));
        assert_eq!(sample.to_json().unwrap().len(), PAD_BLOCK);
    }
}
