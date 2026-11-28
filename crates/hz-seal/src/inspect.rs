//! Who a sealed value is sealed to, read from its envelope header alone.
//!
//! [`sealed_recipients`] dearmors a sealed value and reads its clear recipient
//! headers without decrypting anything or needing any secret, so it is safe
//! anywhere (`hz-server`'s graph included). `hz-unseal` uses it before asking
//! for the passphrase: a legacy OpenPGP seal (`SEALED_CLASSICAL`) or a seal to
//! another key (`NOT_RECIPIENT`) is distinguished cleanly before any unlock.

use crate::SealError;
use crate::format::{
    ALG_CIPHER, ALG_KDF, ALG_KEM, ARMOR_SEALED_RECORD, SEAL_ENVELOPE_FORMAT, SealedEnvelope,
    decode_single_armor, first_armor_label,
};

/// One recipient entry of a sealed value's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedRecipient {
    /// Envelope version: 4 for pure post-quantum `46hz-seal-v4`; 3 for legacy
    /// OpenPGP messages (which `hz-unseal` refuses as `SEALED_CLASSICAL`).
    pub version: u8,
    /// Recipient encryption key id: 64-char uppercase hex SHA-256 fingerprint
    /// of the ML-KEM-1024 SPKI key for v4; `None` for legacy OpenPGP.
    pub key_id: Option<String>,
    /// Key-encapsulation algorithm (`"ML-KEM-1024"` for v4; `"OpenPGP"` for legacy).
    pub algorithm: Option<String>,
}

impl SealedRecipient {
    /// Whether the recipient key id is an all-zero wildcard (never accepted).
    pub fn is_wildcard(&self) -> bool {
        self.key_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b == b'0'))
    }

    /// Whether this is exactly what the v4 seal writes: version 4, pure
    /// FIPS 203 `ML-KEM-1024`, naming a non-wildcard 64-hex recipient key id.
    pub fn is_post_quantum(&self) -> bool {
        self.version == 4
            && self.algorithm.as_deref() == Some(ALG_KEM)
            && !self.is_wildcard()
            && self
                .key_id
                .as_deref()
                .is_some_and(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    /// Whether this recipient names `key_id` (case-insensitive, never matching a wildcard).
    pub fn is_for(&self, key_id: &str) -> bool {
        let needle = key_id.trim();
        !needle.is_empty()
            && !self.is_wildcard()
            && self
                .key_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(needle))
    }
}

/// Parses an armored `46hz-seal-v4` envelope without decrypting anything.
pub fn parse_sealed_envelope(armored: &str) -> Result<SealedEnvelope, SealError> {
    let bad = |why: String| SealError::Format(format!("not a v4 sealed value: {why}"));
    let bytes = decode_single_armor(armored, ARMOR_SEALED_RECORD).map_err(|e| match e {
        SealError::Format(msg) => bad(msg),
        other => other,
    })?;
    let env: SealedEnvelope =
        serde_json::from_slice(&bytes).map_err(|e| bad(format!("invalid envelope JSON: {e}")))?;
    if env.format != SEAL_ENVELOPE_FORMAT {
        return Err(bad(format!(
            "format {:?} is not {SEAL_ENVELOPE_FORMAT}",
            env.format
        )));
    }
    if env.kem != ALG_KEM {
        return Err(bad(format!("kem {:?} is not {ALG_KEM}", env.kem)));
    }
    if env.kdf != ALG_KDF {
        return Err(bad(format!("kdf {:?} is not {ALG_KDF}", env.kdf)));
    }
    if env.cipher != ALG_CIPHER {
        return Err(bad(format!("cipher {:?} is not {ALG_CIPHER}", env.cipher)));
    }
    if env.recipients.is_empty() {
        return Err(bad("envelope carries no recipients".to_owned()));
    }
    Ok(env)
}

/// Lists the recipients of an armored sealed value without decrypting it.
///
/// A legacy OpenPGP block (`-----BEGIN PGP MESSAGE-----`) is recognised and
/// returned as a non-v4 (`version: 3`, `algorithm: "OpenPGP"`) recipient so
/// callers can report `SEALED_CLASSICAL` clearly before asking for a passphrase.
pub fn sealed_recipients(armored: &str) -> Result<Vec<SealedRecipient>, SealError> {
    if first_armor_label(armored).as_deref() == Some("PGP MESSAGE") {
        return Ok(vec![SealedRecipient {
            version: 3,
            key_id: None,
            algorithm: Some("OpenPGP".to_owned()),
        }]);
    }
    let env = parse_sealed_envelope(armored)?;
    Ok(env
        .recipients
        .into_iter()
        .map(|r| SealedRecipient {
            version: 4,
            key_id: Some(r.key_id),
            algorithm: Some(env.kem.clone()),
        })
        .collect())
}
