//! Pillar A — Zero-PII credential primitives.
//!
//! Migration codes (`46HZ-XXXX-XXXX`) and session tokens are random secrets
//! handed to the user exactly once. Only digests are stored: a plain SHA-256
//! for 256-bit session tokens, and a peppered HMAC-SHA256 for the low-entropy
//! migration codes ([`MigrationCodeHasher`]).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

use crate::settings::MIGRATION_CODE_ALPHABET;

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    SystemRandom::new()
        .fill(&mut buf)
        .expect("system RNG unavailable");
    buf
}

/// Lowercase hex SHA-256 digest.
pub fn sha256_hex(input: impl AsRef<[u8]>) -> String {
    hex::encode(digest(&SHA256, input.as_ref()).as_ref())
}

/// Lowercase hex SHA-256 digest of everything `reader` yields, read in
/// pieces: for files too large to hold in memory (a database backup).
pub fn sha256_hex_reader(mut reader: impl std::io::Read) -> std::io::Result<String> {
    let mut context = ring::digest::Context::new(&SHA256);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        context.update(&buffer[..read]);
    }
    Ok(hex::encode(context.finish().as_ref()))
}

/// SHA-256 fed in pieces, for a digest over values that are never held in
/// memory together (the rows of a table during an engine transfer).
pub struct Sha256Stream(ring::digest::Context);

impl Sha256Stream {
    pub fn new() -> Self {
        Self(ring::digest::Context::new(&SHA256))
    }

    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// The digest of everything fed so far.
    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out.copy_from_slice(self.0.finish().as_ref());
        out
    }
}

impl Default for Sha256Stream {
    fn default() -> Self {
        Self::new()
    }
}

/// `prefix` + 4 chars + `-` + 4 chars from the unambiguous Crockford-variant
/// alphabet (no `I`, `O`, `0`, `1`). Example: `46HZ-K7QX-M2PA`.
pub fn generate_migration_code(prefix: &str) -> String {
    let alphabet = MIGRATION_CODE_ALPHABET.as_bytes();
    let bytes = random_bytes::<8>();
    let mut code = String::with_capacity(prefix.len() + 9);
    code.push_str(prefix);
    for (i, b) in bytes.iter().enumerate() {
        if i == 4 {
            code.push('-');
        }
        code.push(alphabet[usize::from(*b) % alphabet.len()] as char);
    }
    code
}

/// Canonicalizes user input: trims, uppercases, strips inner whitespace and
/// prepends the prefix when the user typed only `XXXX-XXXX`.
pub fn normalize_migration_code(raw: &str, prefix: &str) -> Option<String> {
    let compact: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    if compact.is_empty() {
        return None;
    }
    let upper_prefix = prefix.to_uppercase();
    Some(if compact.starts_with(&upper_prefix) {
        compact
    } else {
        format!("{upper_prefix}{compact}")
    })
}

/// Keyed digest stored in `users.migration_code_hash`.
///
/// A migration code carries only ~40 bits of entropy (8 symbols × 5 bits), so
/// an unkeyed SHA-256 could be brute-forced offline from a leaked database.
/// HMAC-SHA256 under a server-side pepper (`HZ_MIGRATION_CODE_PEPPER`, never
/// persisted in the database) keeps lookups deterministic while making a
/// database-only leak useless. Rotating the pepper invalidates every code.
#[derive(Clone)]
pub struct MigrationCodeHasher {
    key: hmac::Key,
}

impl MigrationCodeHasher {
    /// Minimum pepper length in bytes.
    pub const MIN_PEPPER_LEN: usize = 32;

    pub fn new(pepper: &[u8]) -> Result<Self, crate::error::DomainError> {
        if pepper.len() < Self::MIN_PEPPER_LEN {
            return Err(crate::error::DomainError::Validation {
                field: "migrationCodePepper".into(),
                code: format!("min_length_{}", Self::MIN_PEPPER_LEN),
            });
        }
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, pepper),
        })
    }

    /// Lowercase hex HMAC-SHA256 of the normalized `46HZ-XXXX-XXXX` code.
    pub fn hash(&self, normalized_code: &str) -> String {
        hex::encode(hmac::sign(&self.key, normalized_code.as_bytes()).as_ref())
    }
}

impl std::fmt::Debug for MigrationCodeHasher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MigrationCodeHasher(<redacted>)")
    }
}

/// 256-bit opaque session token (base64url, no padding).
pub fn generate_session_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// Digest stored in `users.session_token_hash`.
pub fn hash_session_token(token: &str) -> String {
    sha256_hex(token)
}

/// `Letter XXXXX` — five base36 characters from a random u32.
pub fn generate_anonymous_handle() -> String {
    let n = u32::from_be_bytes(random_bytes::<4>());
    let mut digits = Vec::new();
    let mut value = n;
    loop {
        digits.push(std::char::from_digit(value % 36, 36).unwrap());
        value /= 36;
        if value == 0 {
            break;
        }
    }
    let base36: String = digits.iter().rev().collect::<String>().to_uppercase();
    let mut suffix: String = base36.chars().take(5).collect();
    while suffix.len() < 5 {
        suffix.push('0');
    }
    format!("Letter {suffix}")
}

/// Constant-time comparison for secrets and digests.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Stateless HMAC-SHA256 signer for staff (admin/moderator) session tokens.
#[derive(Clone)]
pub struct TokenSigner {
    key: hmac::Key,
}

impl TokenSigner {
    pub fn new(secret: &[u8]) -> Self {
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret),
        }
    }

    /// A fresh random secret for processes started without `HZ_SESSION_SECRET`.
    pub fn ephemeral() -> Self {
        Self::new(&random_bytes::<32>())
    }

    /// `payload.signature`, both base64url.
    pub fn sign(&self, payload: &str) -> String {
        let tag = hmac::sign(&self.key, payload.as_bytes());
        format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(payload),
            URL_SAFE_NO_PAD.encode(tag.as_ref())
        )
    }

    /// `HMAC-SHA256(secret, data)` as lowercase hex, cut to `hex_chars`
    /// (at most 64). Callers domain-separate `data` from token payloads.
    pub fn mac_hex(&self, data: &[u8], hex_chars: usize) -> String {
        let tag = hmac::sign(&self.key, data);
        let mut hex: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        hex.truncate(hex_chars);
        hex
    }

    /// Returns the payload when the signature is valid.
    pub fn verify(&self, token: &str) -> Option<String> {
        let (payload_b64, sig_b64) = token.split_once('.')?;
        let payload = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
        let sig = URL_SAFE_NO_PAD.decode(sig_b64).ok()?;
        hmac::verify(&self.key, &payload, &sig).ok()?;
        String::from_utf8(payload).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_codes_use_prefix_and_safe_alphabet() {
        for _ in 0..200 {
            let code = generate_migration_code("46HZ-");
            assert_eq!(code.len(), 14, "{code}");
            assert!(code.starts_with("46HZ-"));
            assert_eq!(&code[9..10], "-");
            assert!(
                code[5..]
                    .chars()
                    .filter(|c| *c != '-')
                    .all(|c| MIGRATION_CODE_ALPHABET.contains(c))
            );
        }
    }

    #[test]
    fn normalization_accepts_partial_and_lowercase_codes() {
        assert_eq!(
            normalize_migration_code(" k7qx-m2pa ", "46HZ-").unwrap(),
            "46HZ-K7QX-M2PA"
        );
        assert_eq!(
            normalize_migration_code("46hz-K7QX-M2PA", "46HZ-").unwrap(),
            "46HZ-K7QX-M2PA"
        );
        assert_eq!(normalize_migration_code("   ", "46HZ-"), None);
    }

    #[test]
    fn migration_code_digests_are_keyed_and_deterministic() {
        let code = "46HZ-K7QX-M2PA";
        let hasher = MigrationCodeHasher::new(&[7u8; 32]).unwrap();
        let h = hasher.hash(code);
        assert_eq!(h.len(), 64);
        assert_ne!(h, code);
        assert_eq!(h, hasher.hash(code));
        // An attacker with only the database (no pepper) cannot recompute it.
        assert_ne!(h, sha256_hex(code));
        assert_ne!(h, MigrationCodeHasher::new(&[8u8; 32]).unwrap().hash(code));
        // RFC 4231-style sanity: HMAC-SHA256 matches ring's reference output.
        let reference = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, &[7u8; 32]),
            code.as_bytes(),
        );
        assert_eq!(h, hex::encode(reference.as_ref()));
        assert!(MigrationCodeHasher::new(b"too-short").is_err());
        assert_eq!(format!("{hasher:?}"), "MigrationCodeHasher(<redacted>)");
        assert_eq!(
            sha256_hex("46hz"),
            "db42e51d4fe113b13581c644dc1c2597925d8eba1b229f6f2e73c29c5d48ae43"
        );
    }

    #[test]
    fn a_digest_read_in_pieces_equals_the_digest_of_the_bytes() {
        assert_eq!(
            sha256_hex_reader(&b"46hz"[..]).unwrap(),
            "db42e51d4fe113b13581c644dc1c2597925d8eba1b229f6f2e73c29c5d48ae43"
        );
        assert_eq!(sha256_hex_reader(&b""[..]).unwrap(), sha256_hex(b""));
        // Longer than one 64 KiB piece, and not a multiple of it.
        let long: Vec<u8> = (0..200_003u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(
            sha256_hex_reader(std::io::Cursor::new(&long)).unwrap(),
            sha256_hex(&long)
        );
    }

    #[test]
    fn a_digest_fed_in_pieces_equals_the_digest_of_the_bytes() {
        let mut stream = Sha256Stream::new();
        stream.update(b"46");
        stream.update(b"");
        stream.update(b"hz");
        assert_eq!(hex::encode(stream.finish()), sha256_hex("46hz"));
        assert_eq!(
            hex::encode(Sha256Stream::default().finish()),
            sha256_hex(b"")
        );
    }

    #[test]
    fn session_tokens_are_high_entropy() {
        let a = generate_session_token();
        assert_eq!(a.len(), 43);
        assert_ne!(a, generate_session_token());
        assert_eq!(hash_session_token(&a).len(), 64);
    }

    #[test]
    fn handles_look_like_letter_xxxxx() {
        let h = generate_anonymous_handle();
        assert!(h.starts_with("Letter "));
        assert_eq!(h.len(), 12);
        assert!(
            h[7..]
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        );
    }

    #[test]
    fn signer_detects_tampering() {
        let signer = TokenSigner::new(b"test-secret");
        let token = signer.sign("ADMIN|1893456000");
        assert_eq!(signer.verify(&token).as_deref(), Some("ADMIN|1893456000"));
        let mut forged = token.clone();
        forged.replace_range(0..2, "QQ");
        assert!(signer.verify(&forged).is_none());
        assert!(TokenSigner::new(b"other").verify(&token).is_none());
    }

    #[test]
    fn mac_hex_is_keyed_and_truncated() {
        let signer = TokenSigner::new(b"test-secret");
        let full = signer.mac_hex(b"passcode", 64);
        assert_eq!(full.len(), 64);
        assert!(
            full.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(signer.mac_hex(b"passcode", 16), full[..16]);
        assert_ne!(
            TokenSigner::new(b"other").mac_hex(b"passcode", 16),
            full[..16]
        );
        assert_ne!(signer.mac_hex(b"passcode2", 16), full[..16]);
    }
}
