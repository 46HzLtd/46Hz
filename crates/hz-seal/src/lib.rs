//! # hz-seal
//!
//! The origin seal, writer side (v4 pure post-quantum): the network origin of a
//! submitted letter, reply or comment (the client address, its source port and
//! its User-Agent, the device model and operating system the client reported,
//! and the address and port the request arrived at) is signed by the server
//! with FIPS 204 `ML-DSA-87` and encrypted to the representative's FIPS 203
//! `ML-KEM-1024` public key (bound by FIPS 205 `SLH-DSA-SHAKE-256s`) the moment
//! it is collected. The server holds only public keys, so nothing on it can
//! open a sealed record; the representative opens one with the offline program
//! `hz-unseal` on the key PC, and only on a court-involved paper (see the
//! private compliance decisions, §3, §8 and §15-17).
//!
//! - [`origin`]: the sealed record ([`SealedOrigin`], format `46hz-origin-v4`)
//!   and the binding fields ([`OriginBinding`]) that tie it to its database row.
//! - [`text`]: the text of a letter, reply or comment sealed for a bundle
//!   ([`SealedText`], `46hz-text-v3`), and [`copy`]: the sealed copy of a
//!   deleted letter ([`SealedCopy`], `46hz-copy-v3`).
//! - [`keys`]: reading and checking the representative's pure post-quantum public
//!   keys ([`SealKeys`]) and sealing a record to them (`46hz-seal-v4`:
//!   `ML-KEM-1024` + `HKDF-SHA-512` + `AES-256-GCM` with full header AAD).
//!   Classical and hybrid OpenPGP keys are refused outright.
//! - [`signer`]: the server's own FIPS 204 `ML-DSA-87` signing key
//!   ([`SealSigner`]), its public half ([`SignerKey`]) and verification of an
//!   opened record ([`verify_unwrapped`] and its siblings). Every record is
//!   signed inside the encryption, so a record sealed by someone else fails the
//!   check.
//! - [`bundle`]: checking a bundle the server exported on an authority's paper
//!   (`46hz-bundle-v1`, defined in `hz-core`): the server's detached ML-DSA-87
//!   signature over its manifest, every opened item against that manifest, and
//!   the disclosure documents.
//! - [`inspect`]: [`sealed_recipients`], which reads the envelope header of a
//!   sealed value without decrypting anything.
//!
//! Zero classical asymmetric cryptography appears anywhere in this seal system:
//! confidentiality is pure FIPS 203 (`ML-KEM-1024`), server authenticity is
//! pure FIPS 204 (`ML-DSA-87`), and representative root identity and revocation
//! are pure hash-based FIPS 205 (`SLH-DSA-SHAKE-256s`). Bulk encryption uses
//! `AES-256-GCM` with `HKDF-SHA-512` and 256-bit SHA-256 fingerprints.
//!
//! Boundary: no code in this crate decrypts a sealed record or accepts, parses,
//! unlocks or makes a secret key of the representative's (`ml_kem::DecapsulationKey`,
//! `slh_dsa::SigningKey`, `argon2`, and `ring::aead::OpeningKey` are never
//! imported here). Opening lives only in the offline `hz-unseal` crate, which
//! nothing depends on. OpenSSL >= 3.5 (`openssl pkeyutl -decap` / `-verify`) is
//! the documented independent emergency fallback through standard SPKI/PKCS#8
//! PEM keys.

pub mod bundle;
pub mod copy;
pub mod format;
pub mod inspect;
pub mod keys;
pub mod origin;
pub mod raw;
pub mod signer;
pub mod text;

use std::path::PathBuf;

use chrono::{DateTime, Utc};

pub use bundle::{
    CheckedBundle, CheckedItem, CheckedRawAttachment, DisclosureDocuments, check_bundle,
    check_bundle_item, check_bundle_item_raw, disclosure_documents, edit_opened_file_name,
    edit_sealed_file_name, opened_file_name, raw_opened_file_name, raw_sealed_file_name,
    sealed_file_name,
};
pub use copy::{
    CopyComment, CopyReply, CopyReportReason, MAX_TROUBLING_REASON_CHARS, SEALED_COPY_FORMAT,
    SEALED_COPY_FORMAT_V3, SealedCopy, SealedCopyBinding,
};
pub use format::{
    ALG_CIPHER, ALG_KDF, ALG_KEM, ALG_ROOT, ALG_SIGNER, ARMOR_DETACHED_SIG, ARMOR_PUBLIC_KEY,
    ARMOR_REVOCATION, ARMOR_SEALED_RECORD, ARMOR_SECRET_KEY, ARMOR_SIGNER_PUBLIC,
    ARMOR_SIGNER_SECRET, EnvelopeRecipient, PublicKeyDoc, RevocationDoc, SEAL_ENVELOPE_FORMAT,
    SIGNED_RECORD_FORMAT, SealedEnvelope, SignedRecordPayload, SignerPublicDoc,
};
pub use inspect::{SealedRecipient, parse_sealed_envelope, sealed_recipients};
pub use keys::{
    EXPIRY_WARNING_DAYS, MAX_KEYS, Recipient, SealKeys, verify_public_key_doc,
    verify_revocation_doc,
};
pub use origin::{
    MAX_ID_LEN, MAX_REPORTED_CHARS, MAX_USER_AGENT_BYTES, ORIGIN_FORMAT, OriginBinding, OriginKind,
    OriginSecret, PAD_BLOCK, SealedOrigin, ServerEndpoint, reported_value,
};
pub use raw::{SEALED_RAW_FORMAT, SealedRaw, SealedRawBinding};
pub use signer::{
    GeneratedSigner, Opened, SealSigner, SignerKey, VerifiedCopy, VerifiedRaw, VerifiedRecord,
    VerifiedText, verify_unwrapped, verify_unwrapped_copy, verify_unwrapped_raw,
    verify_unwrapped_text,
};
pub use text::{SEALED_TEXT_FORMAT, SealedText, SealedTextBinding};

/// Everything that can go wrong reading keys or sealing a record.
#[derive(Debug, thiserror::Error)]
pub enum SealError {
    #[error(
        "this is a SECRET key: give the server the public key only (the public.asc hz-unseal wrote) and keep the secret key on the key PC"
    )]
    SecretKey,
    #[error(
        "not an armored 46Hz v4 public key (expected -----BEGIN 46HZ SEAL PUBLIC KEY V4-----): use the public.asc hz-unseal wrote"
    )]
    NotArmoredPublicKey,
    #[error("the file holds more than one key: give exactly one key per file")]
    MultipleKeys,
    #[error("cannot read the seal key: {0}")]
    Parse(String),
    #[error(
        "key {fingerprint} uses unsupported format {version}: only pure post-quantum v4 keys (what hz-unseal makes) are supported"
    )]
    UnsupportedVersion {
        fingerprint: String,
        version: String,
    },
    /// A root key algorithm other than FIPS 205 `SLH-DSA-SHAKE-256s`.
    #[error(
        "key {fingerprint} has a {algorithm} root key: the v4 seal takes only pure post-quantum SLH-DSA-SHAKE-256s root keys made with hz-unseal"
    )]
    PrimaryAlgorithm {
        fingerprint: String,
        algorithm: String,
    },
    #[error("key {fingerprint} has no valid SLH-DSA-SHAKE-256s binding signature")]
    NoSelfSignature { fingerprint: String },
    #[error("key {fingerprint} is revoked")]
    Revoked { fingerprint: String },
    #[error(
        "key {fingerprint} expired on {} (hz-unseal makes keys without expiry: make a new key and switch HZ_SEAL_PUBLIC_KEYS)",
        expired_at.format("%Y-%m-%d %H:%M UTC")
    )]
    Expired {
        fingerprint: String,
        expired_at: DateTime<Utc>,
    },
    /// A classical or hybrid OpenPGP key, or a non-ML-KEM-1024 encryption key.
    #[error(
        "key {fingerprint} is not a pure post-quantum v4 key ({algorithm}): the v4 seal takes only pure FIPS 203 ML-KEM-1024 + FIPS 205 SLH-DSA-SHAKE-256s keys made with hz-unseal (classical and hybrid OpenPGP keys are refused)"
    )]
    ClassicalKey {
        fingerprint: String,
        algorithm: String,
    },
    #[error(
        "key {fingerprint} has no usable ML-KEM-1024 encryption key ({reason}): use a public.asc made with hz-unseal"
    )]
    NoEncryptionSubkey { fingerprint: String, reason: String },
    #[error("at least one public key is required")]
    NoKeys,
    #[error("at most {MAX_KEYS} public keys are supported (got {0})")]
    TooManyKeys(usize),
    #[error("key {fingerprint} is listed more than once")]
    DuplicateKey { fingerprint: String },
    #[error("{path}: {error}", path = path.display())]
    KeyFile {
        path: PathBuf,
        #[source]
        error: Box<SealError>,
    },
    #[error("cannot read key file: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid sealed record: {0}")]
    Format(String),
    #[error("sealing failed: {0}")]
    Encrypt(String),
    #[error("invalid server signing key: {0}")]
    Signer(String),
    #[error("server signature check failed: {0}")]
    Signature(String),
    #[error("binding does not match: {0}")]
    Mismatch(String),
}
