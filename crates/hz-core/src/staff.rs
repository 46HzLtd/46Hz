//! Personal staff accounts: login ids, display names, passkey nicknames, the
//! WebAuthn user handle and the three enrollment words (word list,
//! generation, normalization, digest). `ring` only; nothing here touches
//! storage or the network. The passkey checks themselves live in
//! [`crate::passkey`].
//!
//! - Staff sign in only with a passkey. The three English words the server
//!   generates ([`generate_passphrase`]) are an enrollment credential: they
//!   enroll the account's first passkey once and never make a session on
//!   their own. They are valid for the live setting `staffEnrollmentDays`,
//!   are shown once when they are issued and only their digest is stored
//!   ([`passphrase_digest`]):
//!   `hex(HMAC-SHA256(staff_key, PBKDF2-HMAC-SHA256(words, salt, iterations)))`.
//!   The salt is a fixed context, because the enrollment has no login id to
//!   find a per-account salt with: the digest itself is what the account is
//!   looked up by. The HMAC with the server's staff key makes a stolen
//!   database unsearchable on its own, and the PBKDF2 makes every guess cost
//!   the server one run. The iteration count is stored next to the digest.
//! - The word list (`staff_words.txt`): 6,216 words of 3 to 8 lowercase
//!   letters from the EFF large wordlist (CC BY 3.0 US).
//! - The WebAuthn user handle ([`generate_webauthn_user_handle`]) is random
//!   per account and kept across resets, so a passkey enrolled after a reset
//!   replaces the stale one on the staff member's device.

use std::num::NonZeroU32;
use std::sync::LazyLock;

use ring::{hmac, pbkdf2};

use crate::crypto::random_bytes;

/// Login ids: lowercase `[a-z0-9._-]`, starting with a letter or digit. The
/// login id is the account's handle (server console, staff list, records);
/// it is never typed at sign-in.
pub const LOGIN_ID_MIN: usize = 3;
pub const LOGIN_ID_MAX: usize = 32;
/// Display names: trimmed, no control characters.
pub const DISPLAY_NAME_MIN: usize = 1;
pub const DISPLAY_NAME_MAX: usize = 40;
/// Passkey nicknames the holder gives: trimmed, no control characters.
pub const PASSKEY_NICKNAME_MIN: usize = 1;
pub const PASSKEY_NICKNAME_MAX: usize = 40;
/// Random bytes of a WebAuthn user handle (stored as 32 lowercase hex
/// characters; `user.id` is the UTF-8 bytes of that text).
pub const WEBAUTHN_USER_HANDLE_BYTES: usize = 16;

/// Words in an enrollment passphrase.
pub const PASSPHRASE_WORDS: usize = 3;
/// Longest word [`normalize_passphrase`] accepts (list words have 3 to 8
/// letters; the development phrases are not on the list).
pub const PASSPHRASE_WORD_MAX: usize = 16;
/// The fixed PBKDF2 salt of every passphrase digest (a context, not a
/// secret: the secret part is the server's staff key).
pub const PASSPHRASE_SALT: &[u8] = b"46hz-staff-passphrase-v1";
/// PBKDF2 iterations of a production server.
pub const PRODUCTION_PASSPHRASE_ITERATIONS: u32 = 600_000;
/// PBKDF2 iterations of a development server (cheap on purpose).
pub const DEVELOPMENT_PASSPHRASE_ITERATIONS: u32 = 10_000;
/// Stored counts above this are treated as corrupt (a bad row must not stall
/// a sign-in).
pub const MAX_PASSPHRASE_ITERATIONS: u32 = 10_000_000;
const STRETCHED_LEN: usize = 32;

// ───────────────────────────── identifiers ─────────────────────────────

/// The canonical login id: trimmed, lowercased, `3..=32` of `[a-z0-9._-]`
/// starting with a letter or digit; `None` otherwise.
pub fn normalize_login_id(raw: &str) -> Option<String> {
    let id = raw.trim().to_ascii_lowercase();
    let ok_len = (LOGIN_ID_MIN..=LOGIN_ID_MAX).contains(&id.len());
    let ok_chars = id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'));
    let ok_start = id
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    (ok_len && ok_chars && ok_start).then_some(id)
}

/// Field error code of a login id that [`normalize_login_id`] refuses.
pub const LOGIN_ID_PATTERN: &str = "pattern";

/// A trimmed display name of `1..=40` characters without control
/// characters, or the field error code (`length_1_40`, `control_chars`).
pub fn normalize_display_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    let n = name.chars().count();
    if !(DISPLAY_NAME_MIN..=DISPLAY_NAME_MAX).contains(&n) {
        return Err(format!("length_{DISPLAY_NAME_MIN}_{DISPLAY_NAME_MAX}"));
    }
    if name.chars().any(char::is_control) {
        return Err("control_chars".to_owned());
    }
    Ok(name.to_owned())
}

/// A trimmed passkey nickname of `1..=40` characters without control
/// characters, or the field error code (`length_1_40`, `control_chars`).
pub fn normalize_passkey_nickname(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    let n = name.chars().count();
    if !(PASSKEY_NICKNAME_MIN..=PASSKEY_NICKNAME_MAX).contains(&n) {
        return Err(format!(
            "length_{PASSKEY_NICKNAME_MIN}_{PASSKEY_NICKNAME_MAX}"
        ));
    }
    if name.chars().any(char::is_control) {
        return Err("control_chars".to_owned());
    }
    Ok(name.to_owned())
}

/// A new WebAuthn user handle: 16 random bytes as 32 lowercase hex
/// characters. It names no person (WebAuthn forbids personal data there)
/// and is unique per account.
pub fn generate_webauthn_user_handle() -> String {
    hex::encode(random_bytes::<WEBAUTHN_USER_HANDLE_BYTES>())
}

// ───────────────────────── enrollment words ─────────────────────────

/// `staff_words.txt`, one word per line. `lines()` also reads a checkout
/// that turned the line endings into CRLF.
const WORD_LIST: &str = include_str!("staff_words.txt");

static WORDS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    WORD_LIST
        .lines()
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .collect()
});

/// The words a passphrase is drawn from.
pub fn passphrase_words() -> &'static [&'static str] {
    &WORDS
}

/// The index a 32-bit `draw` selects among `n` choices, or `None` when the
/// draw has to be thrown away: draws at or above the largest multiple of `n`
/// below 2^32 would make the first indexes more likely (modulo bias).
fn index_of_draw(draw: u32, n: u32) -> Option<u32> {
    let span = u64::from(u32::MAX) + 1;
    let zone = span - span % u64::from(n);
    (u64::from(draw) < zone).then(|| draw % n)
}

/// A uniformly random index below `n` (rejection sampling).
fn random_index(n: usize) -> usize {
    let n = u32::try_from(n).expect("the word list fits in 32 bits");
    loop {
        let draw = u32::from_be_bytes(random_bytes::<4>());
        if let Some(index) = index_of_draw(draw, n) {
            return index as usize;
        }
    }
}

/// New enrollment words: three words drawn uniformly and independently
/// from the list, joined by single spaces (`abacus river stone`). It is
/// already in the form [`normalize_passphrase`] returns.
pub fn generate_passphrase() -> String {
    let words = passphrase_words();
    (0..PASSPHRASE_WORDS)
        .map(|_| words[random_index(words.len())])
        .collect::<Vec<_>>()
        .join(" ")
}

/// The canonical form of a typed passphrase: ASCII-lowercased, split on runs
/// of whitespace, `-`, `,` or `.`, exactly three words of 1 to 16 ASCII
/// letters, joined by single spaces. `None` for anything else. The words do
/// not have to be on the list (the development phrases are not).
pub fn normalize_passphrase(input: &str) -> Option<String> {
    let lowered = input.to_ascii_lowercase();
    let words: Vec<&str> = lowered
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | ',' | '.'))
        .filter(|word| !word.is_empty())
        .collect();
    let ok = words.len() == PASSPHRASE_WORDS
        && words.iter().all(|word| {
            word.len() <= PASSPHRASE_WORD_MAX && word.bytes().all(|b| b.is_ascii_lowercase())
        });
    ok.then(|| words.join(" "))
}

/// A stored iteration count that may be used (`1..=10,000,000`).
pub fn stored_iterations(stored: i64) -> Option<NonZeroU32> {
    u32::try_from(stored)
        .ok()
        .filter(|n| *n <= MAX_PASSPHRASE_ITERATIONS)
        .and_then(NonZeroU32::new)
}

/// The digest of a normalized passphrase, the only form that is stored:
/// `hex(HMAC-SHA256(staff_key, PBKDF2-HMAC-SHA256(passphrase,
/// PASSPHRASE_SALT, iterations)))`. Deterministic, so an account is found by
/// it. Blocks for one PBKDF2 run.
pub fn passphrase_digest(staff_key: &[u8], passphrase: &str, iterations: NonZeroU32) -> String {
    let mut stretched = [0u8; STRETCHED_LEN];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iterations,
        PASSPHRASE_SALT,
        passphrase.as_bytes(),
        &mut stretched,
    );
    let key = hmac::Key::new(hmac::HMAC_SHA256, staff_key);
    hex::encode(hmac::sign(&key, &stretched))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iterations(n: u32) -> NonZeroU32 {
        NonZeroU32::new(n).unwrap()
    }

    #[test]
    fn login_ids_are_normalized_or_refused() {
        assert_eq!(
            normalize_login_id("  Mira.K_2 ").as_deref(),
            Some("mira.k_2")
        );
        assert_eq!(normalize_login_id("abc").as_deref(), Some("abc"));
        assert_eq!(
            normalize_login_id(&"a".repeat(32)).map(|s| s.len()),
            Some(32)
        );
        for bad in [
            "ab",
            "",
            "_admin",
            ".x1",
            "-x1",
            "has space",
            "한글아이디",
            &"a".repeat(33),
            "a@b.c",
        ] {
            assert_eq!(normalize_login_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn display_names_are_trimmed_and_bounded() {
        assert_eq!(normalize_display_name("  Dev admin ").unwrap(), "Dev admin");
        assert_eq!(
            normalize_display_name(&"가".repeat(40))
                .unwrap()
                .chars()
                .count(),
            40
        );
        assert_eq!(normalize_display_name("   ").unwrap_err(), "length_1_40");
        assert_eq!(
            normalize_display_name(&"가".repeat(41)).unwrap_err(),
            "length_1_40"
        );
        assert_eq!(
            normalize_display_name("a\u{7}b").unwrap_err(),
            "control_chars"
        );
    }

    #[test]
    fn the_word_list_is_6216_sorted_unique_short_words() {
        let words = passphrase_words();
        assert_eq!(words.len(), 6_216);
        assert_eq!((words[0], words[words.len() - 1]), ("abacus", "zoom"));
        for word in words {
            assert!(
                (3..=8).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase()),
                "{word}"
            );
        }
        // Strictly ascending as given: sorted, and so without duplicates.
        for pair in words.windows(2) {
            assert!(pair[0] < pair[1], "{} then {}", pair[0], pair[1]);
        }
    }

    #[test]
    fn generated_passphrases_are_three_list_words_in_canonical_form() {
        let words = passphrase_words();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let phrase = generate_passphrase();
            let parts: Vec<&str> = phrase.split(' ').collect();
            assert_eq!(parts.len(), PASSPHRASE_WORDS, "{phrase}");
            for part in &parts {
                assert!(words.binary_search(part).is_ok(), "{phrase}");
            }
            assert_eq!(
                normalize_passphrase(&phrase).as_deref(),
                Some(phrase.as_str())
            );
            seen.insert(phrase);
        }
        // 6,216^3 phrases: 200 draws never repeat in practice.
        assert_eq!(seen.len(), 200);
    }

    #[test]
    fn draws_above_the_last_whole_multiple_are_thrown_away() {
        // 2^32 = 690,953 * 6,216 + 3,448: the last 3,448 draws are rejected,
        // every other draw maps to its remainder.
        let n = 6_216;
        let zone = 4_294_963_848_u32;
        assert_eq!((u64::from(u32::MAX) + 1) % u64::from(n), 3_448);
        assert_eq!(index_of_draw(0, n), Some(0));
        assert_eq!(index_of_draw(6_215, n), Some(6_215));
        assert_eq!(index_of_draw(6_216, n), Some(0));
        assert_eq!(index_of_draw(zone - 1, n), Some(6_215));
        assert_eq!(index_of_draw(zone, n), None);
        assert_eq!(index_of_draw(u32::MAX, n), None);
        // A power of two divides 2^32: nothing is rejected.
        assert_eq!(index_of_draw(u32::MAX, 8), Some(7));
        for _ in 0..1_000 {
            assert!(random_index(7) < 7);
        }
    }

    #[test]
    fn typed_passphrases_are_normalized_or_refused() {
        for typed in [
            "abacus river stone",
            "  Abacus   RIVER\tstone \n",
            "abacus-river-stone",
            "abacus, river, stone",
            "abacus.river.stone",
            "abacus - river , stone.",
        ] {
            assert_eq!(
                normalize_passphrase(typed).as_deref(),
                Some("abacus river stone"),
                "{typed}"
            );
        }
        // Not on the list, still a passphrase (the development phrases).
        assert_eq!(
            normalize_passphrase("local dev admin").as_deref(),
            Some("local dev admin")
        );
        assert_eq!(
            normalize_passphrase(&format!("a b {}", "c".repeat(16))).map(|p| p.len()),
            Some(20)
        );
        for bad in [
            "",
            "   ",
            "abacus river",
            "abacus river stone extra",
            "abacus river st0ne",
            "abacus river stone!",
            "abacus_river_stone",
            "abacus/river/stone",
            "abacus river 돌",
            "abacus river stoné",
            &format!("a b {}", "c".repeat(17)),
        ] {
            assert_eq!(normalize_passphrase(bad), None, "{bad}");
        }
    }

    #[test]
    fn passphrase_digests_are_keyed_deterministic_and_cost_bound() {
        let key = [7u8; 32];
        let digest = passphrase_digest(&key, "abacus river stone", iterations(1_000));
        assert_eq!(digest.len(), 64);
        assert!(
            digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_eq!(
            digest,
            passphrase_digest(&key, "abacus river stone", iterations(1_000)),
            "no random salt: the account is looked up by it"
        );
        assert_ne!(
            digest,
            passphrase_digest(&key, "abacus river stony", iterations(1_000))
        );
        assert_ne!(
            digest,
            passphrase_digest(&key, "abacus river stone", iterations(1_001))
        );
        assert_ne!(
            digest,
            passphrase_digest(&[8u8; 32], "abacus river stone", iterations(1_000)),
            "another staff key"
        );
        // The construction, spelled out.
        let mut stretched = [0u8; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            iterations(1_000),
            b"46hz-staff-passphrase-v1",
            b"abacus river stone",
            &mut stretched,
        );
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &key), &stretched);
        assert_eq!(digest, hex::encode(tag));
        assert!(!digest.contains(&hex::encode(stretched)));
        // PBKDF2-HMAC-SHA256 itself (RFC 7914 section 11 vector, c = 1).
        let mut out = [0u8; 64];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            iterations(1),
            b"salt",
            b"passwd",
            &mut out,
        );
        assert_eq!(
            hex::encode(out),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
    }

    #[test]
    fn stored_iteration_counts_are_bounded() {
        assert_eq!(stored_iterations(600_000), Some(iterations(600_000)));
        assert_eq!(stored_iterations(1), Some(iterations(1)));
        assert_eq!(stored_iterations(10_000_000), Some(iterations(10_000_000)));
        for bad in [0, -1, 10_000_001, i64::MAX] {
            assert_eq!(stored_iterations(bad), None, "{bad}");
        }
    }

    #[test]
    fn passkey_nicknames_are_trimmed_and_bounded() {
        assert_eq!(
            normalize_passkey_nickname("  업무용 노트북 ").unwrap(),
            "업무용 노트북"
        );
        assert_eq!(
            normalize_passkey_nickname(&"키".repeat(40))
                .unwrap()
                .chars()
                .count(),
            40
        );
        for bad in ["", "   ", &"키".repeat(41)] {
            assert_eq!(normalize_passkey_nickname(bad).unwrap_err(), "length_1_40");
        }
        assert_eq!(
            normalize_passkey_nickname("phone\nkey").unwrap_err(),
            "control_chars"
        );
    }

    #[test]
    fn user_handles_are_random_hex_of_sixteen_bytes() {
        let handle = generate_webauthn_user_handle();
        assert_eq!(handle.len(), 2 * WEBAUTHN_USER_HANDLE_BYTES);
        assert!(
            handle
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        // WebAuthn caps `user.id` at 64 bytes.
        assert!(handle.len() <= 64);
        assert_ne!(handle, generate_webauthn_user_handle());
    }
}
