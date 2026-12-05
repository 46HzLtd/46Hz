//! The representative's pure post-quantum public keys and sealing to them.
//!
//! A key is accepted only in the exact pure-PQC v4 shape `hz-unseal generate`
//! makes: one ASCII-armored `46HZ SEAL PUBLIC KEY V4` block per file carrying a
//! FIPS 205 `SLH-DSA-SHAKE-256s` root verifying key, a FIPS 203 `ML-KEM-1024`
//! encapsulation key, and a valid `SLH-DSA-SHAKE-256s` binding signature over
//! the canonical statement. Classical and hybrid OpenPGP keys are refused
//! outright (`SealError::ClassicalKey`), and secret keys are refused outright
//! (`SealError::SecretKey`).
//!
//! Writer side only: this module never imports `ml_kem::DecapsulationKey`,
//! `slh_dsa::SigningKey`, or AES-256-GCM decryption.

use std::fmt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat, Utc};
use ml_kem::{Encapsulate, EncapsulationKey, MlKem1024};
use pkcs8::{DecodePublicKey, EncodePublicKey};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use slh_dsa::signature::Verifier;
use slh_dsa::{Shake256s, Signature as SlhSignature, VerifyingKey as SlhVerifyingKey};
use zeroize::Zeroizing;

use crate::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KDF, ALG_KEM, ALG_ROOT, ARMOR_PUBLIC_KEY,
    ARMOR_REVOCATION, ARMOR_SEALED_RECORD, ARMOR_SECRET_KEY, ARMOR_SIGNER_SECRET, CEK_BYTES,
    EnvelopeRecipient, PUBLIC_KEY_FORMAT, PublicKeyDoc, REVOCATION_FORMAT, RevocationDoc,
    SEAL_ENVELOPE_FORMAT, SLH_DSA_SHAKE_256S_SIG_BYTES, SealedEnvelope, count_armor_blocks,
    decode_b64_exact, decode_single_armor, derive_wrap_key, encode_armor, encode_b64, envelope_aad,
    first_armor_label, kem_fingerprint, key_binding_statement, key_revocation_statement,
    root_fingerprint, wrap_cek_aad,
};
use crate::{SealError, SealSigner, SealedCopy, SealedOrigin, SealedRaw, SealedText};

/// The seal takes one or two keys (the representative's, and optionally a
/// second key of the representative's own).
pub const MAX_KEYS: usize = 2;

/// [`Recipient::expires_within`] warns this many days ahead.
pub const EXPIRY_WARNING_DAYS: i64 = 90;

/// How far ahead of this computer's clock a key's creation time may be.
const CLOCK_SLACK_SECS: i64 = 86_400;

/// One accepted pure post-quantum public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    /// 64-char uppercase hex SHA-256 fingerprint of the SLH-DSA-SHAKE-256s root key.
    pub fingerprint: String,
    /// 64-char uppercase hex SHA-256 fingerprint of the ML-KEM-1024 encryption key.
    pub encryption_fingerprint: String,
    /// User IDs verified by the SLH-DSA-SHAKE-256s binding signature.
    pub user_ids: Vec<String>,
    pub created_at: DateTime<Utc>,
    /// Optional expiry (`hz-unseal generate` sets `None`).
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expired {
    Refuse,
    Accept,
}

impl Recipient {
    /// Whether the key has expired at `now`.
    pub fn is_expired(&self, now: SystemTime) -> bool {
        self.expires_at.is_some_and(|at| at <= to_datetime(now))
    }

    /// Whether the key expires within [`EXPIRY_WARNING_DAYS`] of `now`.
    pub fn expires_within(&self, now: SystemTime) -> bool {
        self.expires_at
            .is_some_and(|at| at - to_datetime(now) <= chrono::Duration::days(EXPIRY_WARNING_DAYS))
    }
}

/// The checked pure post-quantum public keys records are sealed to. Holds no secret.
pub struct SealKeys {
    keys: Vec<(Recipient, EncapsulationKey<MlKem1024>)>,
}

impl fmt::Debug for SealKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.keys.iter().map(|(recipient, _)| recipient))
            .finish()
    }
}

impl SealKeys {
    /// Reads and checks one or two armored v4 public key files (an expired key
    /// is refused).
    pub fn load<P: AsRef<Path>>(paths: &[P], now: SystemTime) -> Result<Self, SealError> {
        Self::load_with(paths, now, Expired::Refuse)
    }

    /// [`Self::load`] accepting a key whose only fault is its expiry (so a
    /// running server can still restart and warn loudly).
    pub fn load_accepting_expired<P: AsRef<Path>>(
        paths: &[P],
        now: SystemTime,
    ) -> Result<Self, SealError> {
        Self::load_with(paths, now, Expired::Accept)
    }

    fn load_with<P: AsRef<Path>>(
        paths: &[P],
        now: SystemTime,
        expired: Expired,
    ) -> Result<Self, SealError> {
        let mut keys = Vec::with_capacity(paths.len());
        for path in paths {
            let path = path.as_ref();
            let in_file = |error: SealError| SealError::KeyFile {
                path: path.to_path_buf(),
                error: Box::new(error),
            };
            let bytes = std::fs::read(path).map_err(|e| in_file(SealError::Io(e)))?;
            let text =
                decode_text(&bytes).ok_or_else(|| in_file(SealError::NotArmoredPublicKey))?;
            keys.push(check_public_key_armored(&text, now, expired).map_err(in_file)?);
        }
        Self::from_checked(keys)
    }

    /// Checks one or two armored public keys given as text (refusing expired keys).
    pub fn from_armored(texts: &[&str], now: SystemTime) -> Result<Self, SealError> {
        let keys = texts
            .iter()
            .map(|text| check_public_key_armored(text, now, Expired::Refuse))
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_checked(keys)
    }

    /// [`Self::from_armored`] accepting a key whose only fault is its expiry.
    pub fn from_armored_accepting_expired(
        texts: &[&str],
        now: SystemTime,
    ) -> Result<Self, SealError> {
        let keys = texts
            .iter()
            .map(|text| check_public_key_armored(text, now, Expired::Accept))
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_checked(keys)
    }

    fn from_checked(
        keys: Vec<(Recipient, EncapsulationKey<MlKem1024>)>,
    ) -> Result<Self, SealError> {
        match keys.len() {
            0 => return Err(SealError::NoKeys),
            n if n > MAX_KEYS => return Err(SealError::TooManyKeys(n)),
            _ => {}
        }
        for (i, (recipient, _)) in keys.iter().enumerate() {
            if keys[..i].iter().any(|(earlier, _)| {
                earlier.fingerprint == recipient.fingerprint
                    || earlier.encryption_fingerprint == recipient.encryption_fingerprint
            }) {
                return Err(SealError::DuplicateKey {
                    fingerprint: recipient.fingerprint.clone(),
                });
            }
        }
        Ok(Self { keys })
    }

    pub fn recipients(&self) -> impl Iterator<Item = &Recipient> {
        self.keys.iter().map(|(recipient, _)| recipient)
    }

    /// The earliest expiry among the keys, if any key expires.
    pub fn earliest_expiry(&self) -> Option<DateTime<Utc>> {
        self.recipients().filter_map(|r| r.expires_at).min()
    }

    /// Signs a [`SealedOrigin`] (`46hz-origin-v4`) with `signer` (FIPS 204
    /// `ML-DSA-87`) and seals it to every recipient key (`46hz-seal-v4`:
    /// FIPS 203 `ML-KEM-1024` + `HKDF-SHA-512` + `AES-256-GCM` with AAD).
    pub fn seal(&self, record: &SealedOrigin, signer: &SealSigner) -> Result<String, SealError> {
        self.seal_plaintext(record.to_json()?, signer)
    }

    /// Signs a [`SealedCopy`] (`46hz-copy-v3`) with `signer` and seals it.
    pub fn seal_copy(&self, copy: &SealedCopy, signer: &SealSigner) -> Result<String, SealError> {
        self.seal_plaintext(copy.to_json()?, signer)
    }

    /// Signs a [`SealedText`] (`46hz-text-v3`) with `signer` and seals it.
    pub fn seal_text(&self, text: &SealedText, signer: &SealSigner) -> Result<String, SealError> {
        self.seal_plaintext(text.to_json()?, signer)
    }

    /// Signs a [`SealedRaw`] (`46hz-raw-v1`) with `signer` and seals it.
    pub fn seal_raw(&self, raw: &SealedRaw, signer: &SealSigner) -> Result<String, SealError> {
        self.seal_plaintext(raw.to_json()?, signer)
    }

    fn seal_plaintext(&self, plaintext: Vec<u8>, signer: &SealSigner) -> Result<String, SealError> {
        if self.recipients().any(|r| {
            r.fingerprint == signer.fingerprint()
                || r.encryption_fingerprint == signer.fingerprint()
        }) {
            return Err(SealError::Signer(format!(
                "key {} is both a seal key and the signing key: the server must never hold a key that opens records",
                signer.fingerprint()
            )));
        }

        let inner = signer.sign_record_payload(&plaintext)?;
        let inner_bytes = Zeroizing::new(
            serde_json::to_vec(&inner).map_err(|e| SealError::Encrypt(e.to_string()))?,
        );

        let rng = SystemRandom::new();
        let mut cek = Zeroizing::new([0u8; CEK_BYTES]);
        rng.fill(&mut *cek)
            .map_err(|_| SealError::Encrypt("OS RNG failed for CEK".to_owned()))?;
        let mut payload_nonce = [0u8; AES_GCM_NONCE_BYTES];
        rng.fill(&mut payload_nonce)
            .map_err(|_| SealError::Encrypt("OS RNG failed for payload nonce".to_owned()))?;

        let mut env_recipients = Vec::with_capacity(self.keys.len());
        for (recipient, ek) in &self.keys {
            let (ct, ss) = ek.encapsulate();
            let mut ss_buf = Zeroizing::new([0u8; CEK_BYTES]);
            ss_buf.copy_from_slice(ss.as_slice());

            let kek = derive_wrap_key(
                &ss_buf[..],
                &recipient.encryption_fingerprint,
                ct.as_slice(),
            );
            let mut wrap_nonce = [0u8; AES_GCM_NONCE_BYTES];
            rng.fill(&mut wrap_nonce)
                .map_err(|_| SealError::Encrypt("OS RNG failed for wrap nonce".to_owned()))?;
            let wrap_aad = wrap_cek_aad(&recipient.encryption_fingerprint, ct.as_slice());

            let mut wrapped = cek.to_vec();
            let wrap_key = LessSafeKey::new(
                UnboundKey::new(&AES_256_GCM, &kek[..])
                    .map_err(|_| SealError::Encrypt("AES-256-GCM wrap key init".to_owned()))?,
            );
            wrap_key
                .seal_in_place_append_tag(
                    Nonce::assume_unique_for_key(wrap_nonce),
                    Aad::from(&wrap_aad),
                    &mut wrapped,
                )
                .map_err(|_| SealError::Encrypt("AES-256-GCM CEK wrap failed".to_owned()))?;

            env_recipients.push(EnvelopeRecipient {
                key_id: recipient.encryption_fingerprint.clone(),
                kem_ciphertext: encode_b64(ct.as_slice()),
                wrap_nonce: encode_b64(&wrap_nonce),
                wrapped_cek: encode_b64(&wrapped),
            });
        }

        let aad = envelope_aad(
            ALG_KEM,
            ALG_KDF,
            ALG_CIPHER,
            &payload_nonce,
            &env_recipients,
        );
        let mut ciphertext = inner_bytes.to_vec();
        let data_key = LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &cek[..])
                .map_err(|_| SealError::Encrypt("AES-256-GCM data key init".to_owned()))?,
        );
        data_key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(payload_nonce),
                Aad::from(&aad),
                &mut ciphertext,
            )
            .map_err(|_| SealError::Encrypt("AES-256-GCM payload seal failed".to_owned()))?;

        let envelope = SealedEnvelope {
            format: SEAL_ENVELOPE_FORMAT.to_owned(),
            kem: ALG_KEM.to_owned(),
            kdf: ALG_KDF.to_owned(),
            cipher: ALG_CIPHER.to_owned(),
            recipients: env_recipients,
            nonce: encode_b64(&payload_nonce),
            ciphertext: encode_b64(&ciphertext),
        };
        let env_bytes =
            serde_json::to_vec(&envelope).map_err(|e| SealError::Encrypt(e.to_string()))?;
        Ok(encode_armor(ARMOR_SEALED_RECORD, &env_bytes))
    }
}

/// Verifies a parsed [`PublicKeyDoc`] (SLH-DSA-SHAKE-256s binding signature,
/// ML-KEM-1024 encapsulation key, timestamps, trial encapsulation) and returns
/// its checked [`Recipient`] and [`EncapsulationKey`].
pub fn verify_public_key_doc(
    doc: &PublicKeyDoc,
    now: SystemTime,
) -> Result<(Recipient, EncapsulationKey<MlKem1024>), SealError> {
    verify_public_key_doc_with(doc, now, Expired::Refuse)
}

fn verify_public_key_doc_with(
    doc: &PublicKeyDoc,
    now: SystemTime,
    expired: Expired,
) -> Result<(Recipient, EncapsulationKey<MlKem1024>), SealError> {
    if doc.format != PUBLIC_KEY_FORMAT {
        return Err(SealError::UnsupportedVersion {
            fingerprint: "unknown".to_owned(),
            version: doc.format.clone(),
        });
    }
    if doc.root_algorithm != ALG_ROOT {
        return Err(SealError::PrimaryAlgorithm {
            fingerprint: "unknown".to_owned(),
            algorithm: doc.root_algorithm.clone(),
        });
    }
    let root_vk = SlhVerifyingKey::<Shake256s>::from_public_key_pem(&doc.root_public_key_pem)
        .map_err(|e| SealError::Parse(format!("invalid SLH-DSA-SHAKE-256s public key: {e}")))?;
    let root_der = root_vk
        .to_public_key_der()
        .map_err(|e| SealError::Parse(format!("cannot encode SLH-DSA-SHAKE-256s SPKI: {e}")))?;
    let root_fpr = root_fingerprint(root_der.as_bytes());

    if doc.encryption_algorithm != ALG_KEM {
        return Err(SealError::ClassicalKey {
            fingerprint: root_fpr,
            algorithm: doc.encryption_algorithm.clone(),
        });
    }
    let ek = EncapsulationKey::<MlKem1024>::from_public_key_pem(&doc.encryption_public_key_pem)
        .map_err(|e| SealError::NoEncryptionSubkey {
            fingerprint: root_fpr.clone(),
            reason: format!("invalid ML-KEM-1024 public key: {e}"),
        })?;
    let kem_der = ek
        .to_public_key_der()
        .map_err(|e| SealError::Parse(format!("cannot encode ML-KEM-1024 SPKI: {e}")))?;
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    let user_id = doc.user_id.trim();
    if user_id.is_empty() || user_id.chars().any(char::is_control) {
        return Err(SealError::Parse(
            "userId must be non-empty and contain no control characters".to_owned(),
        ));
    }
    let created_at = parse_utc_secs(&doc.created_at, "createdAt")?;
    let now_dt = to_datetime(now);
    if created_at - now_dt > chrono::Duration::seconds(CLOCK_SLACK_SECS) {
        return Err(SealError::Parse(format!(
            "key {root_fpr} is dated in the future ({})",
            doc.created_at
        )));
    }
    let expires_at = match &doc.expires_at {
        Some(raw) => {
            let at = parse_utc_secs(raw, "expiresAt")?;
            if at <= created_at {
                return Err(SealError::Parse(format!(
                    "key {root_fpr} expires before it was created"
                )));
            }
            Some(at)
        }
        None => None,
    };

    // Verify FIPS 205 SLH-DSA-SHAKE-256s binding signature.
    let sig_bytes = decode_b64_exact::<SLH_DSA_SHAKE_256S_SIG_BYTES>(
        &doc.binding_signature,
        "bindingSignature",
    )
    .map_err(|_| SealError::NoSelfSignature {
        fingerprint: root_fpr.clone(),
    })?;
    let sig = SlhSignature::<Shake256s>::try_from(sig_bytes.as_slice()).map_err(|_| {
        SealError::NoSelfSignature {
            fingerprint: root_fpr.clone(),
        }
    })?;
    let statement = key_binding_statement(
        &doc.user_id,
        &doc.created_at,
        doc.expires_at.as_deref(),
        &root_fpr,
        &kem_fpr,
    );
    root_vk
        .verify(statement.as_bytes(), &sig)
        .map_err(|_| SealError::NoSelfSignature {
            fingerprint: root_fpr.clone(),
        })?;

    if expired == Expired::Refuse
        && let Some(at) = expires_at
        && at <= now_dt
    {
        return Err(SealError::Expired {
            fingerprint: root_fpr,
            expired_at: at,
        });
    }

    // Trial encapsulation proves the ML-KEM-1024 public key works.
    let _ = ek.encapsulate();

    Ok((
        Recipient {
            fingerprint: root_fpr,
            encryption_fingerprint: kem_fpr,
            user_ids: vec![doc.user_id.clone()],
            created_at,
            expires_at,
        },
        ek,
    ))
}

/// Verifies a `RevocationDoc` against the representative's `PublicKeyDoc`
/// (FIPS 205 `SLH-DSA-SHAKE-256s`).
pub fn verify_revocation_doc(
    revocation: &RevocationDoc,
    public: &PublicKeyDoc,
) -> Result<(), SealError> {
    if revocation.format != REVOCATION_FORMAT {
        return Err(SealError::Format(format!(
            "revocation format {:?} is not {REVOCATION_FORMAT}",
            revocation.format
        )));
    }
    let root_vk = SlhVerifyingKey::<Shake256s>::from_public_key_pem(&public.root_public_key_pem)
        .map_err(|e| SealError::Parse(format!("invalid SLH-DSA-SHAKE-256s public key: {e}")))?;
    let root_der = root_vk
        .to_public_key_der()
        .map_err(|e| SealError::Parse(e.to_string()))?;
    let root_fpr = root_fingerprint(root_der.as_bytes());
    let ek = EncapsulationKey::<MlKem1024>::from_public_key_pem(&public.encryption_public_key_pem)
        .map_err(|e| SealError::Parse(e.to_string()))?;
    let kem_der = ek
        .to_public_key_der()
        .map_err(|e| SealError::Parse(e.to_string()))?;
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    if !revocation.root_fingerprint.eq_ignore_ascii_case(&root_fpr)
        || !revocation
            .encryption_fingerprint
            .eq_ignore_ascii_case(&kem_fpr)
    {
        return Err(SealError::Mismatch(
            "revocation certificate does not match this key's fingerprints".to_owned(),
        ));
    }
    let sig_bytes =
        decode_b64_exact::<SLH_DSA_SHAKE_256S_SIG_BYTES>(&revocation.signature, "signature")?;
    let sig = SlhSignature::<Shake256s>::try_from(sig_bytes.as_slice())
        .map_err(|_| SealError::Signature("invalid SLH-DSA-SHAKE-256s signature".to_owned()))?;
    let statement = key_revocation_statement(
        &revocation.root_fingerprint,
        &revocation.encryption_fingerprint,
        &revocation.user_id,
        &revocation.created_at,
        &revocation.reason,
    );
    root_vk
        .verify(statement.as_bytes(), &sig)
        .map_err(|_| SealError::Signature("revocation signature does not verify".to_owned()))
}

fn contains_secret_armor(text: &str) -> bool {
    text.lines().any(|line| {
        matches!(
            line.trim()
                .strip_prefix("-----BEGIN ")
                .and_then(|s| s.strip_suffix("-----")),
            Some(
                ARMOR_SECRET_KEY
                    | ARMOR_SIGNER_SECRET
                    | "ENCRYPTED PRIVATE KEY"
                    | "PRIVATE KEY"
                    | "PGP PRIVATE KEY BLOCK"
            )
        )
    })
}

fn check_public_key_armored(
    text: &str,
    now: SystemTime,
    expired: Expired,
) -> Result<(Recipient, EncapsulationKey<MlKem1024>), SealError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if contains_secret_armor(text) {
        return Err(SealError::SecretKey);
    }
    if count_armor_blocks(text) > 1 {
        return Err(SealError::MultipleKeys);
    }
    match first_armor_label(text).as_deref() {
        Some(ARMOR_PUBLIC_KEY) => {}
        Some("PGP PUBLIC KEY BLOCK") => {
            return Err(SealError::ClassicalKey {
                fingerprint: "OpenPGP".to_owned(),
                algorithm: "OpenPGP (classical or hybrid v3)".to_owned(),
            });
        }
        Some(ARMOR_REVOCATION) => {
            return Err(SealError::Revoked {
                fingerprint: "revocation-block".to_owned(),
            });
        }
        _ => return Err(SealError::NotArmoredPublicKey),
    }
    let bytes = decode_single_armor(text, ARMOR_PUBLIC_KEY)?;
    let doc: PublicKeyDoc =
        serde_json::from_slice(&bytes).map_err(|e| SealError::Parse(e.to_string()))?;
    verify_public_key_doc_with(&doc, now, expired)
}

/// The text of a key file: UTF-8 (with or without BOM) or UTF-16 with BOM.
pub(crate) fn decode_text(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], from: fn([u8; 2]) -> u16| {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return None;
        }
        let units: Vec<u16> = pairs.iter().map(|pair| from(*pair)).collect();
        String::from_utf16(&units).ok()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

pub(crate) fn parse_utc_secs(raw: &str, field: &str) -> Result<DateTime<Utc>, SealError> {
    let dt = DateTime::parse_from_rfc3339(raw)
        .map_err(|e| SealError::Parse(format!("{field} is not RFC 3339: {e}")))?
        .with_timezone(&Utc);
    let canonical = dt.to_rfc3339_opts(SecondsFormat::Secs, true);
    if canonical != raw {
        return Err(SealError::Parse(format!(
            "{field} must be UTC whole seconds ending in Z (got {raw:?})"
        )));
    }
    Ok(dt)
}

fn to_datetime(time: SystemTime) -> DateTime<Utc> {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    DateTime::from_timestamp(secs, 0).unwrap_or_default()
}
