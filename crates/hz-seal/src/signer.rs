//! The server's FIPS 204 `ML-DSA-87` signing key, and checking records against it.
//!
//! Every sealed record is signed inside the encryption with the server's pure
//! post-quantum `ML-DSA-87` signing key (`hz-server seal-signing-key`), so the
//! representative can tell a record the server made from one forged with the
//! public seal key. The signing key has no passphrase because the server signs
//! unattended; its file is private to the server account. It can only sign: it
//! opens nothing.

use std::fmt;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use ml_dsa::{
    EncodedSignature, Generate, Keypair, MlDsa87, Signature as MlDsaSignature, Signer,
    SigningKey as MlDsaSigningKey, Verifier, VerifyingKey as MlDsaVerifyingKey,
};
use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::format::{
    ALG_SIGNER, ARMOR_DETACHED_SIG, ARMOR_SEALED_RECORD, ARMOR_SIGNER_PUBLIC, ARMOR_SIGNER_SECRET,
    DETACHED_SIG_FORMAT, DetachedSigDoc, ML_DSA_87_SIG_BYTES, SIGNED_RECORD_FORMAT,
    SIGNER_PUBLIC_FORMAT, SIGNER_SECRET_FORMAT, SignedRecordPayload, SignerPublicDoc,
    count_armor_blocks, decode_b64, decode_b64_exact, decode_single_armor,
    detached_signature_input, encode_armor, encode_b64, first_armor_label, record_signature_input,
    signer_fingerprint,
};
use crate::keys::{decode_text, parse_utc_secs};
use crate::{SealError, SealedOrigin};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SignerSecretDoc {
    format: String,
    algorithm: String,
    label: String,
    created_at: String,
    private_key_pem: String,
    public_key_pem: String,
}

/// The server's FIPS 204 `ML-DSA-87` signing key, loaded. Its `Debug` output
/// shows the fingerprint only.
pub struct SealSigner {
    key: MlDsaSigningKey<MlDsa87>,
    public_doc: SignerPublicDoc,
    fingerprint: String,
}

impl fmt::Debug for SealSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealSigner")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// A newly made `ML-DSA-87` signing key: the secret half for the server's
/// private file, the public half for the representative.
pub struct GeneratedSigner {
    pub secret_armored: String,
    pub public_armored: String,
    pub fingerprint: String,
}

impl fmt::Debug for GeneratedSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedSigner")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl SealSigner {
    /// Makes a new FIPS 204 `ML-DSA-87` server signing key labeled
    /// `46Hz server origin signer (<label>)`.
    pub fn generate(label: &str) -> Result<GeneratedSigner, SealError> {
        let label: String = label.chars().filter(|c| !c.is_control()).collect();
        let full_label = format!("46Hz server origin signer ({})", label.trim());
        let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let sk = MlDsaSigningKey::<MlDsa87>::generate();
        let vk = sk.verifying_key();
        let private_key_pem = sk
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let public_key_pem = vk
            .to_public_key_pem(LineEnding::LF)
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let spki_der = vk
            .to_public_key_der()
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let fingerprint = signer_fingerprint(spki_der.as_bytes());

        let secret_doc = SignerSecretDoc {
            format: SIGNER_SECRET_FORMAT.to_owned(),
            algorithm: ALG_SIGNER.to_owned(),
            label: full_label.clone(),
            created_at: created_at.clone(),
            private_key_pem: (*private_key_pem).clone(),
            public_key_pem: public_key_pem.clone(),
        };
        let public_doc = SignerPublicDoc {
            format: SIGNER_PUBLIC_FORMAT.to_owned(),
            algorithm: ALG_SIGNER.to_owned(),
            label: full_label,
            created_at,
            public_key_pem,
        };
        let secret_bytes = Zeroizing::new(
            serde_json::to_vec(&secret_doc).map_err(|e| SealError::Signer(e.to_string()))?,
        );
        let public_bytes =
            serde_json::to_vec(&public_doc).map_err(|e| SealError::Signer(e.to_string()))?;
        Ok(GeneratedSigner {
            secret_armored: encode_armor(ARMOR_SIGNER_SECRET, &secret_bytes),
            public_armored: encode_armor(ARMOR_SIGNER_PUBLIC, &public_bytes),
            fingerprint,
        })
    }

    /// Reads the signing key file the server keeps. An error names the file.
    pub fn load(path: &Path) -> Result<Self, SealError> {
        let in_file = |error: SealError| SealError::KeyFile {
            path: path.to_path_buf(),
            error: Box::new(error),
        };
        let bytes = std::fs::read(path).map_err(|e| in_file(SealError::Io(e)))?;
        let text = decode_text(&bytes).ok_or_else(|| {
            in_file(SealError::Signer(
                "expected an armored 46Hz v4 server signing key made by hz-server seal-signing-key"
                    .to_owned(),
            ))
        })?;
        Self::from_armored(&text).map_err(in_file)
    }

    /// Checks an armored `ML-DSA-87` server signing key and performs a trial signature.
    pub fn from_armored(text: &str) -> Result<Self, SealError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if count_armor_blocks(text) > 1 {
            return Err(SealError::MultipleKeys);
        }
        match first_armor_label(text).as_deref() {
            Some(ARMOR_SIGNER_SECRET) => {}
            Some("PGP PRIVATE KEY BLOCK") => {
                return Err(SealError::Signer(
                    "this is an old classical OpenPGP signing key: make a new pure post-quantum ML-DSA-87 signing key with hz-server seal-signing-key".to_owned(),
                ));
            }
            Some(crate::format::ARMOR_SECRET_KEY) => {
                return Err(SealError::Signer(
                    "this is the representative's SECRET key, not a server signing key (never put the representative's key on the server)".to_owned(),
                ));
            }
            _ => {
                return Err(SealError::Signer(
                    "expected -----BEGIN 46HZ SERVER SIGNER SECRET V4----- made by hz-server seal-signing-key".to_owned(),
                ));
            }
        }
        let bytes = Zeroizing::new(
            decode_single_armor(text, ARMOR_SIGNER_SECRET)
                .map_err(|e| SealError::Signer(e.to_string()))?,
        );
        let doc: SignerSecretDoc =
            serde_json::from_slice(&bytes).map_err(|e| SealError::Signer(e.to_string()))?;
        if doc.format != SIGNER_SECRET_FORMAT {
            return Err(SealError::Signer(format!(
                "format {:?} is not {SIGNER_SECRET_FORMAT}",
                doc.format
            )));
        }
        if doc.algorithm != ALG_SIGNER {
            return Err(SealError::Signer(format!(
                "algorithm {:?} is not {ALG_SIGNER}",
                doc.algorithm
            )));
        }
        parse_utc_secs(&doc.created_at, "createdAt")
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let key = MlDsaSigningKey::<MlDsa87>::from_pkcs8_pem(&doc.private_key_pem)
            .map_err(|e| SealError::Signer(format!("invalid ML-DSA-87 private key: {e}")))?;
        let vk = key.verifying_key();
        let pub_from_doc =
            MlDsaVerifyingKey::<MlDsa87>::from_public_key_pem(&doc.public_key_pem)
                .map_err(|e| SealError::Signer(format!("invalid ML-DSA-87 public key: {e}")))?;
        let derived_der = vk
            .to_public_key_der()
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let doc_der = pub_from_doc
            .to_public_key_der()
            .map_err(|e| SealError::Signer(e.to_string()))?;
        if derived_der.as_bytes() != doc_der.as_bytes() {
            return Err(SealError::Signer(
                "public key in signing key file does not match private key".to_owned(),
            ));
        }
        let fingerprint = signer_fingerprint(derived_der.as_bytes());
        // Trial sign & verify proves the key works unattended.
        const TRIAL: &[u8] = b"46Hz v4 ML-DSA-87 seal signer trial";
        let sig = key.sign(TRIAL);
        vk.verify(TRIAL, &sig)
            .map_err(|e| SealError::Signer(format!("trial ML-DSA-87 signature failed: {e}")))?;

        let public_doc = SignerPublicDoc {
            format: SIGNER_PUBLIC_FORMAT.to_owned(),
            algorithm: ALG_SIGNER.to_owned(),
            label: doc.label,
            created_at: doc.created_at,
            public_key_pem: doc.public_key_pem,
        };
        Ok(Self {
            key,
            public_doc,
            fingerprint,
        })
    }

    /// The 64-char uppercase hex SHA-256 fingerprint of the server signing key.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The human-readable label (`46Hz server origin signer (<name>)`).
    pub fn label(&self) -> &str {
        &self.public_doc.label
    }

    /// The public half, armored, for the representative.
    pub fn public_armored(&self) -> Result<String, SealError> {
        let bytes =
            serde_json::to_vec(&self.public_doc).map_err(|e| SealError::Signer(e.to_string()))?;
        Ok(encode_armor(ARMOR_SIGNER_PUBLIC, &bytes))
    }

    /// Signs padded record JSON bytes into a [`SignedRecordPayload`] (`ML-DSA-87`).
    pub(crate) fn sign_record_payload(
        &self,
        padded_json: &[u8],
    ) -> Result<SignedRecordPayload, SealError> {
        let signed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let msg = record_signature_input(&signed_at, padded_json);
        let sig = self.key.sign(&msg);
        Ok(SignedRecordPayload {
            format: SIGNED_RECORD_FORMAT.to_owned(),
            algorithm: ALG_SIGNER.to_owned(),
            signer_fingerprint: self.fingerprint.clone(),
            signed_at,
            payload_base64: encode_b64(padded_json),
            signature_base64: encode_b64(sig.encode().as_slice()),
        })
    }

    /// A detached, armored FIPS 204 `ML-DSA-87` signature over `data` (signs the
    /// clear manifest of an exported `46hz-bundle-v1`).
    pub fn sign_detached(&self, data: &[u8]) -> Result<String, SealError> {
        let signed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let msg = detached_signature_input(&signed_at, data);
        let sig = self.key.sign(&msg);
        let doc = DetachedSigDoc {
            format: DETACHED_SIG_FORMAT.to_owned(),
            algorithm: ALG_SIGNER.to_owned(),
            signer_fingerprint: self.fingerprint.clone(),
            signed_at,
            signature: encode_b64(sig.encode().as_slice()),
        };
        let bytes = serde_json::to_vec(&doc).map_err(|e| SealError::Signer(e.to_string()))?;
        Ok(encode_armor(ARMOR_DETACHED_SIG, &bytes))
    }
}

/// The public half of the server's FIPS 204 `ML-DSA-87` signing key, checked:
/// what `hz-unseal` verifies records and bundle manifests against.
pub struct SignerKey {
    key: MlDsaVerifyingKey<MlDsa87>,
    label: String,
    public_key_pem: String,
    fingerprint: String,
}

impl fmt::Debug for SignerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignerKey")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl SignerKey {
    /// Checks one armored `46HZ SERVER SIGNER PUBLIC V4` block.
    pub fn from_armored(text: &str) -> Result<Self, SealError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if count_armor_blocks(text) > 1 {
            return Err(SealError::MultipleKeys);
        }
        match first_armor_label(text).as_deref() {
            Some(ARMOR_SIGNER_PUBLIC) => {}
            Some(
                ARMOR_SIGNER_SECRET
                | crate::format::ARMOR_SECRET_KEY
                | "ENCRYPTED PRIVATE KEY"
                | "PRIVATE KEY"
                | "PGP PRIVATE KEY BLOCK",
            ) => {
                return Err(SealError::Signer(
                    "this is a SECRET key: it stays on the server or key PC; give the public half (the .public.asc file)".to_owned(),
                ));
            }
            Some("PGP PUBLIC KEY BLOCK") => {
                return Err(SealError::Signer(
                    "this is an old classical OpenPGP signing key: v4 requires the server's ML-DSA-87 seal-signer.public.asc".to_owned(),
                ));
            }
            Some(crate::format::ARMOR_PUBLIC_KEY) => {
                return Err(SealError::Signer(
                    "this is the representative's seal public key, not the server signing key"
                        .to_owned(),
                ));
            }
            _ => return Err(SealError::NotArmoredPublicKey),
        }
        let bytes = decode_single_armor(text, ARMOR_SIGNER_PUBLIC)
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let doc: SignerPublicDoc =
            serde_json::from_slice(&bytes).map_err(|e| SealError::Parse(e.to_string()))?;
        if doc.format != SIGNER_PUBLIC_FORMAT {
            return Err(SealError::Signer(format!(
                "format {:?} is not {SIGNER_PUBLIC_FORMAT}",
                doc.format
            )));
        }
        if doc.algorithm != ALG_SIGNER {
            return Err(SealError::Signer(format!(
                "algorithm {:?} is not {ALG_SIGNER}",
                doc.algorithm
            )));
        }
        parse_utc_secs(&doc.created_at, "createdAt")
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let key = MlDsaVerifyingKey::<MlDsa87>::from_public_key_pem(&doc.public_key_pem)
            .map_err(|e| SealError::Signer(format!("invalid ML-DSA-87 public key: {e}")))?;
        let der = key
            .to_public_key_der()
            .map_err(|e| SealError::Signer(e.to_string()))?;
        let fingerprint = signer_fingerprint(der.as_bytes());
        Ok(Self {
            key,
            label: doc.label,
            public_key_pem: doc.public_key_pem,
            fingerprint,
        })
    }

    /// Reads a server signing public key file. An error names the file.
    pub fn load(path: &Path) -> Result<Self, SealError> {
        let in_file = |error: SealError| SealError::KeyFile {
            path: path.to_path_buf(),
            error: Box::new(error),
        };
        let bytes = std::fs::read(path).map_err(|e| in_file(SealError::Io(e)))?;
        let text = decode_text(&bytes).ok_or_else(|| in_file(SealError::NotArmoredPublicKey))?;
        Self::from_armored(&text).map_err(in_file)
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The human-readable label (`46Hz server origin signer (<name>)`).
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Standard SPKI PEM (`-----BEGIN PUBLIC KEY-----`) of the server's ML-DSA-87
    /// verifying key, for independent verification with OpenSSL 3.5+.
    pub fn public_key_pem(&self) -> &str {
        &self.public_key_pem
    }

    /// Verifies a detached `ML-DSA-87` signature made by
    /// [`SealSigner::sign_detached`] over `data`.
    pub fn verify_detached(
        &self,
        data: &[u8],
        armored_signature: &str,
    ) -> Result<Option<DateTime<Utc>>, SealError> {
        let bytes = decode_single_armor(armored_signature.trim(), ARMOR_DETACHED_SIG)
            .map_err(|e| SealError::Signature(format!("not a v4 server signature: {e}")))?;
        let doc: DetachedSigDoc = serde_json::from_slice(&bytes)
            .map_err(|e| SealError::Signature(format!("invalid v4 signature JSON: {e}")))?;
        if doc.format != DETACHED_SIG_FORMAT || doc.algorithm != ALG_SIGNER {
            return Err(SealError::Signature(format!(
                "unsupported signature format {:?} / algorithm {:?}",
                doc.format, doc.algorithm
            )));
        }
        if !doc
            .signer_fingerprint
            .eq_ignore_ascii_case(&self.fingerprint)
        {
            return Err(SealError::Signature(format!(
                "signature names server key {}, not {}",
                doc.signer_fingerprint, self.fingerprint
            )));
        }
        let signed_at = parse_utc_secs(&doc.signed_at, "signedAt")
            .map_err(|e| SealError::Signature(e.to_string()))?;
        let sig_bytes = decode_b64_exact::<ML_DSA_87_SIG_BYTES>(&doc.signature, "signature")
            .map_err(|e| SealError::Signature(e.to_string()))?;
        let encoded: EncodedSignature<MlDsa87> = sig_bytes.into();
        let signature = MlDsaSignature::<MlDsa87>::decode(&encoded).ok_or_else(|| {
            SealError::Signature("malformed ML-DSA-87 signature bytes".to_owned())
        })?;
        let msg = detached_signature_input(&doc.signed_at, data);
        self.key.verify(&msg, &signature).map_err(|_| {
            SealError::Signature(format!(
                "the signature does not verify with the server key {}: the signed text was changed, or another key signed it",
                self.fingerprint
            ))
        })?;
        Ok(Some(signed_at))
    }
}

/// A signed v4 inner record (`46hz-signed-record-v4` UTF-8 JSON) with only the
/// outer encryption removed, ready for server signature verification.
pub enum Opened<'a> {
    /// Decrypted `46hz-signed-record-v4` JSON bytes (from `hz-unseal` in memory
    /// or from the OpenSSL 3.5+ fallback).
    Bytes(&'a [u8]),
}

impl<'a> From<&'a [u8]> for Opened<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        Self::Bytes(bytes)
    }
}

impl<'a> From<&'a Vec<u8>> for Opened<'a> {
    fn from(bytes: &'a Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

impl<'a> From<&'a Zeroizing<Vec<u8>>> for Opened<'a> {
    fn from(bytes: &'a Zeroizing<Vec<u8>>) -> Self {
        Self::Bytes(bytes.as_slice())
    }
}

impl<'a, const N: usize> From<&'a [u8; N]> for Opened<'a> {
    fn from(bytes: &'a [u8; N]) -> Self {
        Self::Bytes(bytes)
    }
}

fn redacted(json: &[u8]) -> String {
    format!("<{} bytes redacted>", json.len())
}

/// An origin record whose `ML-DSA-87` server signature verified.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedRecord {
    pub record: SealedOrigin,
    /// The JSON exactly as signed (padding included), wiped on drop.
    pub json: Zeroizing<Vec<u8>>,
    pub signer_fingerprint: String,
    pub signed_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for VerifiedRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedRecord")
            .field("record", &self.record)
            .field("json", &redacted(&self.json))
            .field("signer_fingerprint", &self.signer_fingerprint)
            .field("signed_at", &self.signed_at)
            .finish()
    }
}

/// A deleted troubling letter copy (`46hz-copy-v3`) whose server signature verified.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedCopy {
    pub copy: crate::copy::SealedCopy,
    pub json: Zeroizing<Vec<u8>>,
    pub signer_fingerprint: String,
    pub signed_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for VerifiedCopy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedCopy")
            .field("copy", &self.copy)
            .field("json", &redacted(&self.json))
            .field("signer_fingerprint", &self.signer_fingerprint)
            .field("signed_at", &self.signed_at)
            .finish()
    }
}

/// A text sealed for a bundle (`46hz-text-v3`) whose server signature verified.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedText {
    pub text: crate::text::SealedText,
    pub json: Zeroizing<Vec<u8>>,
    pub signer_fingerprint: String,
    pub signed_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for VerifiedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedText")
            .field("text", &self.text)
            .field("json", &redacted(&self.json))
            .field("signer_fingerprint", &self.signer_fingerprint)
            .field("signed_at", &self.signed_at)
            .finish()
    }
}

/// A submission-time sealed original text (`46hz-raw-v1`) whose server
/// signature verified.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedRaw {
    pub raw: crate::raw::SealedRaw,
    pub json: Zeroizing<Vec<u8>>,
    pub signer_fingerprint: String,
    pub signed_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for VerifiedRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedRaw")
            .field("raw", &self.raw)
            .field("json", &redacted(&self.json))
            .field("signer_fingerprint", &self.signer_fingerprint)
            .field("signed_at", &self.signed_at)
            .finish()
    }
}

/// Checks an opened `46hz-raw-v1` sealed original text against `signer`.
pub fn verify_unwrapped_raw<'a>(
    opened: impl Into<Opened<'a>>,
    signer: &SignerKey,
) -> Result<VerifiedRaw, SealError> {
    let (json, signed_at) = verify_signed_message(opened.into(), signer)?;
    let raw = crate::raw::SealedRaw::from_json(&json)?;
    Ok(VerifiedRaw {
        raw,
        json,
        signer_fingerprint: signer.fingerprint.clone(),
        signed_at,
    })
}

/// Checks an opened `46hz-text-v3` sealed text against `signer`.
pub fn verify_unwrapped_text<'a>(
    opened: impl Into<Opened<'a>>,
    signer: &SignerKey,
) -> Result<VerifiedText, SealError> {
    let (json, signed_at) = verify_signed_message(opened.into(), signer)?;
    let text = crate::text::SealedText::from_json(&json)?;
    Ok(VerifiedText {
        text,
        json,
        signer_fingerprint: signer.fingerprint.clone(),
        signed_at,
    })
}

/// Checks an opened `46hz-origin-v4` record against `signer`.
pub fn verify_unwrapped<'a>(
    opened: impl Into<Opened<'a>>,
    signer: &SignerKey,
) -> Result<VerifiedRecord, SealError> {
    let (json, signed_at) = verify_signed_message(opened.into(), signer)?;
    let record = SealedOrigin::from_json(&json)?;
    Ok(VerifiedRecord {
        record,
        json,
        signer_fingerprint: signer.fingerprint.clone(),
        signed_at,
    })
}

/// Checks an opened `46hz-copy-v3` sealed copy against `signer`.
pub fn verify_unwrapped_copy<'a>(
    opened: impl Into<Opened<'a>>,
    signer: &SignerKey,
) -> Result<VerifiedCopy, SealError> {
    let (json, signed_at) = verify_signed_message(opened.into(), signer)?;
    let copy = crate::copy::SealedCopy::from_json(&json)?;
    Ok(VerifiedCopy {
        copy,
        json,
        signer_fingerprint: signer.fingerprint.clone(),
        signed_at,
    })
}

type SignedData = (Zeroizing<Vec<u8>>, Option<DateTime<Utc>>);

/// Verifies a decrypted `46hz-signed-record-v4` payload with `signer` (`ML-DSA-87`).
pub(crate) fn verify_signed_message(
    opened: Opened<'_>,
    signer: &SignerKey,
) -> Result<SignedData, SealError> {
    let Opened::Bytes(raw) = opened;
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    if let Ok(text) = std::str::from_utf8(raw)
        && matches!(
            first_armor_label(text).as_deref(),
            Some(ARMOR_SEALED_RECORD | "PGP MESSAGE")
        )
    {
        return Err(SealError::Signature(
            "the record is still encrypted: open it with hz-unseal open (or the OpenSSL 3.5+ fallback) first".to_owned(),
        ));
    }
    let payload: SignedRecordPayload = serde_json::from_slice(raw)
        .map_err(|e| SealError::Signature(format!("not a decrypted v4 signed record: {e}")))?;
    if payload.format != SIGNED_RECORD_FORMAT {
        return Err(SealError::Signature(format!(
            "signed record format {:?} is not {SIGNED_RECORD_FORMAT}",
            payload.format
        )));
    }
    if payload.algorithm != ALG_SIGNER {
        return Err(SealError::Signature(format!(
            "signed record algorithm {:?} is not {ALG_SIGNER}",
            payload.algorithm
        )));
    }
    if !payload
        .signer_fingerprint
        .eq_ignore_ascii_case(&signer.fingerprint)
    {
        return Err(SealError::Signature(format!(
            "record was signed by server key {}, not {}",
            payload.signer_fingerprint, signer.fingerprint
        )));
    }
    let signed_at = parse_utc_secs(&payload.signed_at, "signedAt")
        .map_err(|e| SealError::Signature(e.to_string()))?;
    let json = Zeroizing::new(
        decode_b64(&payload.payload_base64, "payloadBase64")
            .map_err(|e| SealError::Signature(e.to_string()))?,
    );
    let sig_bytes =
        decode_b64_exact::<ML_DSA_87_SIG_BYTES>(&payload.signature_base64, "signatureBase64")
            .map_err(|e| SealError::Signature(e.to_string()))?;
    let encoded: EncodedSignature<MlDsa87> = sig_bytes.into();
    let signature = MlDsaSignature::<MlDsa87>::decode(&encoded)
        .ok_or_else(|| SealError::Signature("malformed ML-DSA-87 signature bytes".to_owned()))?;
    let msg = record_signature_input(&payload.signed_at, &json);
    signer.key.verify(&msg, &signature).map_err(|_| {
        SealError::Signature(format!(
            "the signature does not verify with the server key {}: the record was changed, or another key signed it",
            signer.fingerprint
        ))
    })?;
    Ok((json, Some(signed_at)))
}
