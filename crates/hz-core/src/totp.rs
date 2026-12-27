//! Time-based one-time codes (RFC 6238), the second step of a staff sign-in:
//! the six digits Google Authenticator and every other authenticator app
//! show for thirty seconds.
//!
//! The parameters are the ones all of those apps support without being told:
//! HMAC-SHA-1 over a 160-bit secret, six digits, thirty seconds. SHA-1 is
//! used as a keyed MAC here, which its known collisions do not touch.
//!
//! A code works for its own thirty seconds and the ones right before and
//! after ([`SKEW_STEPS`]: phones and servers drift), and only once: the
//! caller keeps the step of the last accepted code and passes it as `after`.

use chrono::{DateTime, TimeDelta, Utc};
use ring::hmac;

use crate::crypto::{constant_time_eq, random_bytes};

/// Bytes of a secret: the length of a SHA-1 block output, as RFC 4226 asks.
pub const SECRET_LEN: usize = 20;
/// Digits of a code.
pub const CODE_DIGITS: usize = 6;
/// Seconds one code is shown for.
pub const STEP_SECONDS: i64 = 30;
/// Steps before and after the current one whose code is accepted too.
pub const SKEW_STEPS: i64 = 1;
/// How early the next code counts where only the current one and the one before
/// it do ([`matching_step_alone`]).
pub const HURRY_SECONDS: i64 = 5;

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The secret an authenticator app and the server share. `Debug` never shows
/// it.
#[derive(Clone, PartialEq, Eq)]
pub struct TotpSecret([u8; SECRET_LEN]);

impl std::fmt::Debug for TotpSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TotpSecret(<redacted>)")
    }
}

impl TotpSecret {
    /// A fresh random secret.
    pub fn generate() -> Self {
        Self(random_bytes::<SECRET_LEN>())
    }

    /// `None` unless `bytes` has [`SECRET_LEN`] bytes.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// The secret as authenticator apps take it by hand: base32 (RFC 4648),
    /// 32 characters, no padding.
    pub fn base32(&self) -> String {
        base32(&self.0)
    }
}

fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// The step `now` falls in: whole thirty seconds since 1970.
pub fn step_at(now: DateTime<Utc>) -> i64 {
    now.timestamp().div_euclid(STEP_SECONDS)
}

/// The code of `step`: six digits, leading zeros kept.
pub fn code_at(secret: &TotpSecret, step: i64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &secret.0);
    let tag = hmac::sign(&key, &step.to_be_bytes());
    let tag = tag.as_ref();
    // RFC 4226 dynamic truncation: the low nibble of the last byte says
    // where the 31 bits are read from.
    let at = usize::from(tag[tag.len() - 1] & 0x0f);
    let word = u32::from_be_bytes([tag[at], tag[at + 1], tag[at + 2], tag[at + 3]]) & 0x7fff_ffff;
    format!("{:06}", word % 1_000_000)
}

/// A typed code as [`code_at`] writes it: spaces and hyphens are dropped
/// (apps show `123 456`), full-width digits (an East Asian input method)
/// count as digits. `None` unless exactly six digits are left.
pub fn normalize_code(typed: &str) -> Option<String> {
    let mut code = String::with_capacity(CODE_DIGITS);
    for c in typed.chars() {
        let digit = match c {
            '0'..='9' => c,
            '\u{ff10}'..='\u{ff19}' => char::from(b'0' + u8::try_from(u32::from(c) - 0xff10).ok()?),
            ' ' | '\t' | '-' | '\u{a0}' | '\u{3000}' => continue,
            _ => return None,
        };
        if code.len() == CODE_DIGITS {
            return None;
        }
        code.push(digit);
    }
    (code.len() == CODE_DIGITS).then_some(code)
}

/// The step whose code `typed` is, among the current one and its
/// [`SKEW_STEPS`] neighbours, when it is later than `after` (the step of the
/// last code accepted for this secret: no code works twice). Every candidate
/// is compared in constant time.
pub fn matching_step(
    secret: &TotpSecret,
    typed: &str,
    now: DateTime<Utc>,
    after: Option<i64>,
) -> Option<i64> {
    matching_within(secret, typed, now, after, SKEW_STEPS)
}

/// The same for a code nothing else vouches for: the one of now and the one
/// right before (typing takes a moment), and the next one only for the last
/// [`HURRY_SECONDS`] before its time, for a phone or a server that is a little
/// off. About two codes count instead of three, so a guess is that much less
/// likely to hit. Used or not: the caller compares with the last one used.
pub fn matching_step_alone(secret: &TotpSecret, typed: &str, now: DateTime<Utc>) -> Option<i64> {
    let ahead = step_at(now + TimeDelta::seconds(HURRY_SECONDS)) - step_at(now);
    matching_within(secret, typed, now, None, ahead)
}

fn matching_within(
    secret: &TotpSecret,
    typed: &str,
    now: DateTime<Utc>,
    after: Option<i64>,
    ahead: i64,
) -> Option<i64> {
    let typed = normalize_code(typed)?;
    let current = step_at(now);
    let mut found = None;
    for step in current - SKEW_STEPS..=current + ahead {
        let same = constant_time_eq(code_at(secret, step).as_bytes(), typed.as_bytes());
        if same && after.is_none_or(|used| step > used) && found.is_none() {
            found = Some(step);
        }
    }
    found
}

/// Percent-encodes everything but the unreserved characters of RFC 3986.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The `otpauth://` address behind an enrolment QR code. `issuer` is the
/// service's name and `account` the holder's: the app lists the entry as
/// `issuer (account)`. A colon separates the two in the address, so neither
/// may hold one of its own.
pub fn otpauth_uri(secret: &TotpSecret, issuer: &str, account: &str) -> String {
    let part = |text: &str| encode(text.replace(':', " ").trim());
    let (issuer, account) = (part(issuer), part(account));
    format!(
        "otpauth://totp/{issuer}:{account}?secret={}&issuer={issuer}&algorithm=SHA1&digits={CODE_DIGITS}&period={STEP_SECONDS}",
        secret.base32()
    )
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    /// The secret of RFC 6238, appendix B (SHA-1).
    fn rfc() -> TotpSecret {
        TotpSecret::from_bytes(b"12345678901234567890").unwrap()
    }

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(seconds, 0).single().unwrap()
    }

    #[test]
    fn codes_match_the_rfc_vectors() {
        // The RFC lists eight digits; six-digit codes are their last six.
        for (seconds, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(code_at(&rfc(), step_at(at(seconds))), code, "{seconds}");
        }
    }

    #[test]
    fn a_code_works_in_its_step_and_the_neighbours_and_only_once() {
        let secret = rfc();
        let now = at(1_111_111_111);
        let step = step_at(now);
        for near in [step - 1, step, step + 1] {
            let code = code_at(&secret, near);
            assert_eq!(matching_step(&secret, &code, now, None), Some(near));
            // Used once, it and everything before it are over.
            assert_eq!(matching_step(&secret, &code, now, Some(near)), None);
            assert_eq!(
                matching_step(&secret, &code, now, Some(near - 1)),
                Some(near)
            );
        }
        for far in [step - 2, step + 2] {
            assert_eq!(
                matching_step(&secret, &code_at(&secret, far), now, None),
                None
            );
        }
        assert_eq!(matching_step(&secret, "000000", now, None), None);
    }

    #[test]
    fn typed_codes_are_read_the_way_people_type_them() {
        for typed in [
            "123456",
            " 123 456 ",
            "123-456",
            "１２３４５６",
            "123\u{a0}456",
        ] {
            assert_eq!(normalize_code(typed).as_deref(), Some("123456"), "{typed}");
        }
        for typed in ["", "12345", "1234567", "12345a", "123.456", "一二三四五六"] {
            assert_eq!(normalize_code(typed), None, "{typed}");
        }
    }

    #[test]
    fn secrets_are_written_in_base32() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "MY"),
            (b"fo", "MZXQ"),
            (b"foo", "MZXW6"),
            (b"foob", "MZXW6YQ"),
            (b"fooba", "MZXW6YTB"),
            (b"foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(bytes), text);
        }
        assert_eq!(rfc().base32(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        let (a, b) = (TotpSecret::generate(), TotpSecret::generate());
        assert_ne!(a, b);
        assert_eq!(a.base32().len(), 32);
        assert!(TotpSecret::from_bytes(b"short").is_none());
        assert_eq!(format!("{a:?}"), "TotpSecret(<redacted>)");
    }

    #[test]
    fn the_address_names_the_service_and_the_account() {
        assert_eq!(
            otpauth_uri(&rfc(), "Zetin", "운영진 1: 민"),
            "otpauth://totp/Zetin:%EC%9A%B4%EC%98%81%EC%A7%84%201%20%20%EB%AF%BC?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Zetin&algorithm=SHA1&digits=6&period=30"
        );
    }
}
