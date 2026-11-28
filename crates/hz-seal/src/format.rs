//! Shared pure post-quantum v4 wire formats, armor framing, domain-separated
//! fingerprints, canonical signing inputs, HKDF key wrapping and AAD builders.
//!
//! Writer-side helpers only: nothing in this module decrypts a sealed record,
//! unwraps a CEK, or reads a representative secret key.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::digest::{SHA256, digest};
use ring::hkdf::{HKDF_SHA512, KeyType, Salt};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::SealError;

pub const ARMOR_PUBLIC_KEY: &str = "46HZ SEAL PUBLIC KEY V4";
pub const ARMOR_SECRET_KEY: &str = "46HZ SEAL SECRET KEY V4";
pub const ARMOR_REVOCATION: &str = "46HZ SEAL REVOCATION V4";
pub const ARMOR_SIGNER_SECRET: &str = "46HZ SERVER SIGNER SECRET V4";
pub const ARMOR_SIGNER_PUBLIC: &str = "46HZ SERVER SIGNER PUBLIC V4";
pub const ARMOR_DETACHED_SIG: &str = "46HZ SERVER SIGNATURE V4";
pub const ARMOR_SEALED_RECORD: &str = "46HZ SEALED RECORD V4";

pub const PUBLIC_KEY_FORMAT: &str = "46hz-seal-public-v4";
pub const SECRET_KEY_FORMAT: &str = "46hz-seal-secret-v4";
pub const SECRET_INNER_FORMAT: &str = "46hz-seal-secret-inner-v4";
pub const REVOCATION_FORMAT: &str = "46hz-seal-revocation-v4";
pub const SIGNER_SECRET_FORMAT: &str = "46hz-server-signer-secret-v4";
pub const SIGNER_PUBLIC_FORMAT: &str = "46hz-server-signer-public-v4";
pub const DETACHED_SIG_FORMAT: &str = "46hz-server-sig-v4";
pub const SEAL_ENVELOPE_FORMAT: &str = "46hz-seal-v4";
pub const SIGNED_RECORD_FORMAT: &str = "46hz-signed-record-v4";

pub const ALG_ROOT: &str = "SLH-DSA-SHAKE-256s";
pub const ALG_KEM: &str = "ML-KEM-1024";
pub const ALG_SIGNER: &str = "ML-DSA-87";
pub const ALG_KDF: &str = "HKDF-SHA-512";
pub const ALG_CIPHER: &str = "AES-256-GCM";

pub const ML_KEM_1024_CT_BYTES: usize = 1568;
pub const ML_DSA_87_SIG_BYTES: usize = 4627;
pub const SLH_DSA_SHAKE_256S_SIG_BYTES: usize = 29792;
pub const AES_GCM_NONCE_BYTES: usize = 12;
pub const AES_GCM_TAG_BYTES: usize = 16;
pub const CEK_BYTES: usize = 32;

/// Public representative key document stored inside `public.asc` and `secret.asc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicKeyDoc {
    pub format: String,
    pub user_id: String,
    pub created_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub root_algorithm: String,
    pub root_public_key_pem: String,
    pub encryption_algorithm: String,
    pub encryption_public_key_pem: String,
    pub binding_signature: String,
}

/// Revocation certificate document signed by the representative's SLH-DSA root key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevocationDoc {
    pub format: String,
    pub root_fingerprint: String,
    pub encryption_fingerprint: String,
    pub user_id: String,
    pub created_at: String,
    pub reason: String,
    pub signature: String,
}

/// Server signing key public half (`seal-signer.public.asc`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignerPublicDoc {
    pub format: String,
    pub algorithm: String,
    pub label: String,
    pub created_at: String,
    pub public_key_pem: String,
}

/// Server detached signature over a bundle manifest (`46HZ SERVER SIGNATURE V4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetachedSigDoc {
    pub format: String,
    pub algorithm: String,
    pub signer_fingerprint: String,
    pub signed_at: String,
    pub signature: String,
}

/// One recipient's ML-KEM-1024 key encapsulation and AES-256-GCM wrapped CEK.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvelopeRecipient {
    /// 64-character uppercase hex SHA-256 fingerprint of the ML-KEM-1024 SPKI key.
    pub key_id: String,
    /// Base64 of the 1,568-byte ML-KEM-1024 ciphertext.
    pub kem_ciphertext: String,
    /// Base64 of the 12-byte AES-256-GCM nonce used to wrap the CEK.
    pub wrap_nonce: String,
    /// Base64 of the 48-byte AES-256-GCM wrapped CEK (32 B key + 16 B tag).
    pub wrapped_cek: String,
}

/// Outer pure-PQC authenticated envelope (`46hz-seal-v4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedEnvelope {
    pub format: String,
    pub kem: String,
    pub kdf: String,
    pub cipher: String,
    pub recipients: Vec<EnvelopeRecipient>,
    /// Base64 of the 12-byte AES-256-GCM payload nonce.
    pub nonce: String,
    /// Base64 of the AES-256-GCM ciphertext + 16-byte tag over [`SignedRecordPayload`].
    pub ciphertext: String,
}

/// Inner server-signed record payload decrypted from [`SealedEnvelope`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedRecordPayload {
    pub format: String,
    pub algorithm: String,
    pub signer_fingerprint: String,
    pub signed_at: String,
    /// Base64 of the exact padded JSON bytes (`46hz-origin-v4`, `46hz-copy-v3`, or `46hz-text-v3`).
    pub payload_base64: String,
    /// Base64 of the 4,627-byte ML-DSA-87 signature over [`record_signature_input`].
    pub signature_base64: String,
}

/// Encodes `bytes` as a PEM-style ASCII armor block with 64-column base64 lines.
pub fn encode_armor(label: &str, bytes: &[u8]) -> String {
    let encoded = BASE64.encode(bytes);
    let mut out = String::with_capacity(encoded.len() + label.len() * 2 + 64);
    out.push_str("-----BEGIN ");
    out.push_str(label);
    out.push_str("-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
        out.push('\n');
    }
    out.push_str("-----END ");
    out.push_str(label);
    out.push_str("-----\n");
    out
}

/// Reads the label of the first `-----BEGIN ...-----` line in `text`, if any.
pub fn first_armor_label(text: &str) -> Option<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines().find_map(|line| {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix("-----BEGIN ")?;
        let label = rest.strip_suffix("-----")?;
        (!label.is_empty()).then(|| label.to_owned())
    })
}

/// Counts `-----BEGIN ...-----` lines in `text` (non-colon-prefixed).
pub fn count_armor_blocks(text: &str) -> usize {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines()
        .filter(|line| {
            let trimmed = line.trim();
            trimmed.starts_with("-----BEGIN ") && trimmed.ends_with("-----")
        })
        .count()
}

/// Decodes a single ASCII-armored block matching `expected_label`.
pub fn decode_single_armor(text: &str, expected_label: &str) -> Result<Vec<u8>, SealError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if count_armor_blocks(text) > 1 {
        return Err(SealError::MultipleKeys);
    }
    let begin = format!("-----BEGIN {expected_label}-----");
    let end = format!("-----END {expected_label}-----");
    let mut lines = text.lines().map(str::trim);
    let mut found_begin = false;
    for line in &mut lines {
        if line == begin {
            found_begin = true;
            break;
        }
    }
    if !found_begin {
        return Err(SealError::Format(format!("expected armor header {begin}")));
    }
    let mut b64 = String::new();
    let mut found_end = false;
    for line in lines {
        if line == end {
            found_end = true;
            break;
        }
        if line.is_empty() {
            continue;
        }
        b64.push_str(line);
    }
    if !found_end {
        return Err(SealError::Format(format!("missing armor footer {end}")));
    }
    BASE64
        .decode(b64.as_bytes())
        .map_err(|e| SealError::Format(format!("invalid base64 in {expected_label}: {e}")))
}

fn domain_fingerprint(domain: &[u8], spki_der: &[u8]) -> String {
    let mut ctx = ring::digest::Context::new(&SHA256);
    ctx.update(domain);
    ctx.update(spki_der);
    hex::encode_upper(ctx.finish().as_ref())
}

/// 64-character uppercase hex SHA-256 fingerprint of a representative's SLH-DSA root SPKI DER.
pub fn root_fingerprint(spki_der: &[u8]) -> String {
    domain_fingerprint(b"46hz-v4-root-fpr\0", spki_der)
}

/// 64-character uppercase hex SHA-256 fingerprint of a representative's ML-KEM-1024 SPKI DER.
pub fn kem_fingerprint(spki_der: &[u8]) -> String {
    domain_fingerprint(b"46hz-v4-kem-fpr\0", spki_der)
}

/// 64-character uppercase hex SHA-256 fingerprint of a server's ML-DSA-87 SPKI DER.
pub fn signer_fingerprint(spki_der: &[u8]) -> String {
    domain_fingerprint(b"46hz-v4-signer-fpr\0", spki_der)
}

/// Canonical UTF-8 statement signed by the representative's SLH-DSA-SHAKE-256s
/// root key to bind `userId`, timestamps, and the `ML-KEM-1024` encryption key.
pub fn key_binding_statement(
    user_id: &str,
    created_at: &str,
    expires_at: Option<&str>,
    root_fpr: &str,
    kem_fpr: &str,
) -> String {
    let exp = expires_at.unwrap_or("never");
    format!(
        "46hz-v4-key-binding\n\
         userId={user_id}\n\
         createdAt={created_at}\n\
         expiresAt={exp}\n\
         rootFingerprint={root_fpr}\n\
         encryptionAlgorithm={ALG_KEM}\n\
         encryptionFingerprint={kem_fpr}\n"
    )
}

/// Canonical UTF-8 statement signed by the representative's SLH-DSA-SHAKE-256s
/// root key for a revocation certificate.
pub fn key_revocation_statement(
    root_fpr: &str,
    kem_fpr: &str,
    user_id: &str,
    created_at: &str,
    reason: &str,
) -> String {
    format!(
        "46hz-v4-key-revocation\n\
         rootFingerprint={root_fpr}\n\
         encryptionFingerprint={kem_fpr}\n\
         userId={user_id}\n\
         createdAt={created_at}\n\
         reason={reason}\n"
    )
}

/// Domain-separated bytes signed by the server's ML-DSA-87 key over an inner record.
pub fn record_signature_input(signed_at: &str, padded_json: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + signed_at.len() + 1 + padded_json.len());
    out.extend_from_slice(b"46hz-v4-record-sig\0");
    out.extend_from_slice(signed_at.as_bytes());
    out.push(0);
    out.extend_from_slice(padded_json);
    out
}

/// Domain-separated bytes signed by the server's ML-DSA-87 key for a detached
/// signature (such as a `46hz-bundle-v1` manifest).
pub fn detached_signature_input(signed_at: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(22 + signed_at.len() + 1 + data.len());
    out.extend_from_slice(b"46hz-v4-detached-sig\0");
    out.extend_from_slice(signed_at.as_bytes());
    out.push(0);
    out.extend_from_slice(data);
    out
}

struct KeyLen32;
impl KeyType for KeyLen32 {
    fn len(&self) -> usize {
        CEK_BYTES
    }
}

/// Derives a 32-byte AES-256-GCM key-wrapping key from an ML-KEM-1024 shared
/// secret using HKDF-SHA-512, bound to the recipient's fingerprint and KEM ciphertext.
pub fn derive_wrap_key(
    shared_secret: &[u8],
    kem_fpr: &str,
    kem_ct: &[u8],
) -> Zeroizing<[u8; CEK_BYTES]> {
    let mut salt_in = Vec::with_capacity(18 + kem_fpr.len() + kem_ct.len());
    salt_in.extend_from_slice(b"46hz-v4-kem-salt\0");
    salt_in.extend_from_slice(kem_fpr.as_bytes());
    salt_in.extend_from_slice(kem_ct);
    let salt_hash = digest(&SHA256, &salt_in);
    let salt = Salt::new(HKDF_SHA512, salt_hash.as_ref());
    let prk = salt.extract(shared_secret);
    let info = [b"46hz-v4-wrap-cek\0".as_slice(), kem_fpr.as_bytes()];
    let okm = prk
        .expand(&info, KeyLen32)
        .expect("32 bytes fits HKDF-SHA-512");
    let mut out = Zeroizing::new([0u8; CEK_BYTES]);
    okm.fill(&mut *out).expect("HKDF fill 32 bytes");
    out
}

/// Associated data authenticated when wrapping a CEK for one recipient.
pub fn wrap_cek_aad(kem_fpr: &str, kem_ct: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(18 + kem_fpr.len() + kem_ct.len());
    aad.extend_from_slice(b"46hz-v4-cek-wrap\0");
    aad.extend_from_slice(kem_fpr.as_bytes());
    aad.extend_from_slice(kem_ct);
    aad
}

/// Associated data authenticated by the outer AES-256-GCM encryption of
/// [`SealedEnvelope`], committing to every envelope header and recipient entry.
pub fn envelope_aad(
    kem: &str,
    kdf: &str,
    cipher: &str,
    nonce: &[u8],
    recipients: &[EnvelopeRecipient],
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(160 + recipients.len() * 256);
    aad.extend_from_slice(SEAL_ENVELOPE_FORMAT.as_bytes());
    aad.push(0);
    aad.extend_from_slice(kem.as_bytes());
    aad.push(0);
    aad.extend_from_slice(kdf.as_bytes());
    aad.push(0);
    aad.extend_from_slice(cipher.as_bytes());
    aad.push(0);
    aad.extend_from_slice(nonce);
    aad.push(0);
    aad.extend_from_slice(&(recipients.len() as u32).to_be_bytes());
    for r in recipients {
        aad.extend_from_slice(r.key_id.as_bytes());
        aad.push(0);
        aad.extend_from_slice(r.kem_ciphertext.as_bytes());
        aad.push(0);
        aad.extend_from_slice(r.wrap_nonce.as_bytes());
        aad.push(0);
        aad.extend_from_slice(r.wrapped_cek.as_bytes());
        aad.push(0);
    }
    aad
}

/// Decodes a base64 field with an exact expected byte length.
pub fn decode_b64_exact<const N: usize>(value: &str, field: &str) -> Result<[u8; N], SealError> {
    let bytes = BASE64
        .decode(value.as_bytes())
        .map_err(|e| SealError::Format(format!("invalid base64 in {field}: {e}")))?;
    bytes.try_into().map_err(|v: Vec<u8>| {
        SealError::Format(format!("{field}: expected {N} bytes, got {}", v.len()))
    })
}

/// Decodes an arbitrary-length base64 field.
pub fn decode_b64(value: &str, field: &str) -> Result<Vec<u8>, SealError> {
    BASE64
        .decode(value.as_bytes())
        .map_err(|e| SealError::Format(format!("invalid base64 in {field}: {e}")))
}

/// Base64-encodes raw bytes (standard alphabet with padding).
pub fn encode_b64(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}
