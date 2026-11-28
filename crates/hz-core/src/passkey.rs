//! Staff passkeys (WebAuthn Level 3): the relying party settings, stateless
//! challenges, and the checks of a registration and of an assertion. Pure
//! functions: no storage, no network and no clock (`now` is passed in).
//! Signatures are checked with `ring`, CBOR is read by [`crate::cbor`].
//!
//! Policy (the representative's decisions of 2026-11-21):
//! - Staff sign in only with a passkey: a discoverable credential, user
//!   verification required. The three words ([`crate::staff`]) only enroll
//!   the first one.
//! - Attestation `none`: the attestation statement is never evaluated (a
//!   `fmt` other than `none` is read and its statement ignored), so synced
//!   passkeys (iCloud Keychain, Google Password Manager, 1Password) are as
//!   welcome as device-bound ones.
//! - Algorithms: ES256, EdDSA (Ed25519) and RS256 (Windows Hello TPM keys).
//! - Kept per passkey: the credential id, its COSE public key, the
//!   algorithm, the signature counter and the backup flags. Nothing about
//!   the device (no AAGUID, no transports).
//! - The signature counter (WebAuthn L3 §7.2 step 22): 0 is accepted only
//!   while the stored counter is 0 (synced passkeys never count); any
//!   non-zero counter must strictly increase ([`sign_count_accepted`]).
//! - Cross-origin (iframe) ceremonies are refused.
//!
//! The relying party id and the allowed origins are deployment settings
//! ([`RelyingParty::from_env`], `HZ_WEBAUTHN_RP_ID` / `HZ_WEBAUTHN_ORIGINS`),
//! never live settings: changing the id makes every passkey useless.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ED25519, RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents,
    UnparsedPublicKey,
};
use serde::Deserialize;

use crate::cbor::{self, Value};
use crate::crypto::{constant_time_eq, random_bytes};

/// COSE algorithm ECDSA P-256 with SHA-256.
pub const COSE_ALG_ES256: i64 = -7;
/// COSE algorithm EdDSA (only the Ed25519 curve is accepted).
pub const COSE_ALG_EDDSA: i64 = -8;
/// COSE algorithm RSASSA-PKCS1-v1_5 with SHA-256 (2048 to 8192-bit keys).
pub const COSE_ALG_RS256: i64 = -257;
/// The algorithms a registration may use, in the order the server offers
/// them (`pubKeyCredParams`).
pub const SUPPORTED_ALGORITHMS: [i64; 3] = [COSE_ALG_ES256, COSE_ALG_EDDSA, COSE_ALG_RS256];

/// The longest credential id accepted (WebAuthn: at most 1023 bytes).
pub const MAX_CREDENTIAL_ID_BYTES: usize = 1023;
/// How long an issued challenge may be answered, in seconds (WebAuthn
/// ceremonies are short; the browser's own timeout is shorter).
pub const CHALLENGE_TTL_SECS: i64 = 300;
/// The relying party id of a development server.
pub const DEVELOPMENT_RP_ID: &str = "localhost";

/// `clientDataJSON.type` of a registration.
pub const CEREMONY_CREATE: &str = "webauthn.create";
/// `clientDataJSON.type` of an assertion.
pub const CEREMONY_GET: &str = "webauthn.get";

const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_BE: u8 = 0x08;
const FLAG_BS: u8 = 0x10;
const FLAG_AT: u8 = 0x40;
const FLAG_ED: u8 = 0x80;
const AUTH_DATA_MIN: usize = 37;
const AAGUID_BYTES: usize = 16;
const MIN_RSA_MODULUS_BYTES: usize = 256;
const MAX_RSA_MODULUS_BYTES: usize = 1024;
const MAX_RSA_EXPONENT_BYTES: usize = 4;

/// Why a ceremony was refused. The server answers every one of them the
/// same way to the client; the code is for its own log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PasskeyError {
    #[error("the client data is malformed")]
    ClientData,
    #[error("the ceremony type does not match")]
    CeremonyType,
    #[error("the challenge does not match or was not issued here")]
    Challenge,
    #[error("the challenge has expired")]
    ChallengeExpired,
    #[error("the origin is not allowed")]
    Origin,
    #[error("cross-origin ceremonies are refused")]
    CrossOrigin,
    #[error("the attestation object is malformed")]
    AttestationObject,
    #[error("the authenticator data is malformed")]
    AuthenticatorData,
    #[error("the authenticator data is for another relying party")]
    RpIdHash,
    #[error("the user was not present")]
    UserPresence,
    #[error("the user was not verified")]
    UserVerification,
    #[error("the backup flags are invalid or changed")]
    BackupFlags,
    #[error("the registration carries no credential")]
    NoCredential,
    #[error("the credential id is invalid or does not match")]
    CredentialId,
    #[error("the public key is malformed")]
    PublicKey,
    #[error("the algorithm is not supported")]
    Algorithm,
    #[error("the signature does not verify")]
    Signature,
    #[error("the signature counter went backwards")]
    Counter,
    #[error("the user handle does not match")]
    UserHandle,
}

impl PasskeyError {
    /// A stable snake_case name for logs (never shown to a client).
    pub const fn code(self) -> &'static str {
        match self {
            PasskeyError::ClientData => "client_data",
            PasskeyError::CeremonyType => "ceremony_type",
            PasskeyError::Challenge => "challenge",
            PasskeyError::ChallengeExpired => "challenge_expired",
            PasskeyError::Origin => "origin",
            PasskeyError::CrossOrigin => "cross_origin",
            PasskeyError::AttestationObject => "attestation_object",
            PasskeyError::AuthenticatorData => "authenticator_data",
            PasskeyError::RpIdHash => "rp_id_hash",
            PasskeyError::UserPresence => "user_presence",
            PasskeyError::UserVerification => "user_verification",
            PasskeyError::BackupFlags => "backup_flags",
            PasskeyError::NoCredential => "no_credential",
            PasskeyError::CredentialId => "credential_id",
            PasskeyError::PublicKey => "public_key",
            PasskeyError::Algorithm => "algorithm",
            PasskeyError::Signature => "signature",
            PasskeyError::Counter => "counter",
            PasskeyError::UserHandle => "user_handle",
        }
    }
}

// ───────────────────────────── base64url ─────────────────────────────

/// Base64url without padding: how WebAuthn JSON carries bytes.
pub fn base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The bytes of base64url text without padding; `None` for anything else.
pub fn from_base64url(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

// ───────────────────────────── relying party ─────────────────────────────

/// Which origins may run a ceremony.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllowedOrigins {
    /// Exactly these origins (`scheme://host[:port]`, lowercase, no default
    /// port).
    Exact(Vec<String>),
    /// Development: `http://` or `https://` on `localhost` (or a
    /// `*.localhost` name) at any port.
    AnyLocalhost,
}

/// Why the relying party settings were refused (an operator message, in
/// English like the rest of the server's configuration checks).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RpConfigError {
    #[error("HZ_WEBAUTHN_RP_ID is required in production")]
    MissingRpId,
    #[error(
        "HZ_WEBAUTHN_ORIGINS is required (in production, or with a relying party id other than localhost)"
    )]
    MissingOrigins,
    #[error("HZ_WEBAUTHN_RP_ID is not a domain name: {0}")]
    InvalidRpId(String),
    #[error("HZ_WEBAUTHN_RP_ID may not be localhost in production")]
    LocalhostRpId,
    #[error("HZ_WEBAUTHN_ORIGINS: {0} is not a scheme://host[:port] origin")]
    InvalidOrigin(String),
    #[error("HZ_WEBAUTHN_ORIGINS: {0} must use https in production")]
    InsecureOrigin(String),
    #[error("HZ_WEBAUTHN_ORIGINS: {0} may not be localhost in production")]
    LocalhostOrigin(String),
    #[error("HZ_WEBAUTHN_ORIGINS: {0} is not on the relying party id {1}")]
    ForeignOrigin(String, String),
}

/// The relying party: its id (a domain) and the origins allowed to use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelyingParty {
    rp_id: String,
    rp_id_hash: [u8; 32],
    origins: AllowedOrigins,
}

/// A parsed origin: scheme, host and the port when it is not the default.
struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    fn parse(text: &str) -> Option<Self> {
        let (scheme, rest) = text.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        if rest.is_empty() || rest.contains(['/', '?', '#', '@', '[', ']', '\\']) {
            return None;
        }
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) => {
                if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
                (host, Some(port))
            }
            None => (rest, None),
        };
        let host = host.to_ascii_lowercase();
        if !is_domain(&host) {
            return None;
        }
        let default = if scheme == "https" { 443 } else { 80 };
        Some(Self {
            scheme,
            host,
            port: port.filter(|p| *p != default),
        })
    }

    fn serialized(&self) -> String {
        match self.port {
            Some(port) => format!("{}://{}:{port}", self.scheme, self.host),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }
}

/// A lowercase DNS name: labels of `[a-z0-9-]` (1 to 63, no leading or
/// trailing hyphen), at most 253 characters, not an IPv4 address.
fn is_domain(name: &str) -> bool {
    let labels_ok = !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    let ipv4 = name
        .split('.')
        .all(|label| label.bytes().all(|b| b.is_ascii_digit()));
    labels_ok && !ipv4
}

fn is_localhost(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost")
}

/// `host` is the relying party id itself or a name below it.
fn host_on_rp(host: &str, rp_id: &str) -> bool {
    host == rp_id
        || host
            .strip_suffix(rp_id)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

impl RelyingParty {
    /// A development server: id `localhost`, any localhost origin.
    pub fn development() -> Self {
        Self::with(DEVELOPMENT_RP_ID.to_owned(), AllowedOrigins::AnyLocalhost)
    }

    fn with(rp_id: String, origins: AllowedOrigins) -> Self {
        let mut rp_id_hash = [0u8; 32];
        rp_id_hash.copy_from_slice(digest(&SHA256, rp_id.as_bytes()).as_ref());
        Self {
            rp_id,
            rp_id_hash,
            origins,
        }
    }

    /// The settings from `HZ_WEBAUTHN_RP_ID` and `HZ_WEBAUTHN_ORIGINS`
    /// (comma-separated); blank counts as unset.
    ///
    /// - Production: both are required, the id is a domain with at least one
    ///   dot and not localhost, every origin is `https://` on the id or a
    ///   name below it, not localhost.
    /// - Development: both unset is [`Self::development`]; an id of
    ///   localhost without origins allows any localhost origin; any other id
    ///   needs its origins (`http://` allowed).
    pub fn from_env(
        rp_id: Option<&str>,
        origins: Option<&str>,
        production: bool,
    ) -> Result<Self, RpConfigError> {
        let rp_id = rp_id.map(str::trim).filter(|s| !s.is_empty());
        let origins = origins.map(str::trim).filter(|s| !s.is_empty());
        if production {
            let rp_id = rp_id.ok_or(RpConfigError::MissingRpId)?;
            let origins = origins.ok_or(RpConfigError::MissingOrigins)?;
            let rp_id = Self::checked_rp_id(rp_id)?;
            if is_localhost(&rp_id) {
                return Err(RpConfigError::LocalhostRpId);
            }
            if !rp_id.contains('.') {
                return Err(RpConfigError::InvalidRpId(rp_id));
            }
            let list = Self::checked_origins(origins, &rp_id, true)?;
            return Ok(Self::with(rp_id, AllowedOrigins::Exact(list)));
        }
        if rp_id.is_none() && origins.is_none() {
            return Ok(Self::development());
        }
        let rp_id = Self::checked_rp_id(rp_id.unwrap_or(DEVELOPMENT_RP_ID))?;
        let allowed = match origins {
            Some(list) => AllowedOrigins::Exact(Self::checked_origins(list, &rp_id, false)?),
            None if rp_id == DEVELOPMENT_RP_ID => AllowedOrigins::AnyLocalhost,
            None => return Err(RpConfigError::MissingOrigins),
        };
        Ok(Self::with(rp_id, allowed))
    }

    fn checked_rp_id(raw: &str) -> Result<String, RpConfigError> {
        let rp_id = raw.to_ascii_lowercase();
        if is_domain(&rp_id) {
            Ok(rp_id)
        } else {
            Err(RpConfigError::InvalidRpId(raw.to_owned()))
        }
    }

    fn checked_origins(
        list: &str,
        rp_id: &str,
        production: bool,
    ) -> Result<Vec<String>, RpConfigError> {
        let mut origins = Vec::new();
        for raw in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let origin =
                Origin::parse(raw).ok_or_else(|| RpConfigError::InvalidOrigin(raw.to_owned()))?;
            if production && origin.scheme != "https" {
                return Err(RpConfigError::InsecureOrigin(raw.to_owned()));
            }
            if production && is_localhost(&origin.host) {
                return Err(RpConfigError::LocalhostOrigin(raw.to_owned()));
            }
            if !host_on_rp(&origin.host, rp_id) {
                return Err(RpConfigError::ForeignOrigin(
                    raw.to_owned(),
                    rp_id.to_owned(),
                ));
            }
            let serialized = origin.serialized();
            if !origins.contains(&serialized) {
                origins.push(serialized);
            }
        }
        if origins.is_empty() {
            return Err(RpConfigError::MissingOrigins);
        }
        Ok(origins)
    }

    /// The relying party id (`rp.id` of the options).
    pub fn rp_id(&self) -> &str {
        &self.rp_id
    }

    pub fn origins(&self) -> &AllowedOrigins {
        &self.origins
    }

    /// Whether `origin` (as `clientDataJSON.origin` states it) may run a
    /// ceremony.
    pub fn allows_origin(&self, origin: &str) -> bool {
        match &self.origins {
            AllowedOrigins::Exact(list) => list.iter().any(|allowed| allowed == origin),
            AllowedOrigins::AnyLocalhost => Origin::parse(origin).is_some_and(|parsed| {
                parsed.serialized() == origin
                    && is_localhost(&parsed.host)
                    && host_on_rp(&parsed.host, &self.rp_id)
            }),
        }
    }
}

// ───────────────────────────── challenges ─────────────────────────────

/// What a challenge was issued for. A challenge answers only the ceremony
/// it was issued for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengePurpose {
    /// Signing in (any account: the credential names it).
    Login,
    /// Enrolling the first passkey with the enrollment words.
    Enroll,
    /// A signed-in holder adding another passkey (and the fresh check of an
    /// existing one in the same ceremony).
    AddPasskey,
}

impl ChallengePurpose {
    const fn label(self) -> &'static [u8] {
        match self {
            ChallengePurpose::Login => b"login",
            ChallengePurpose::Enroll => b"enroll",
            ChallengePurpose::AddPasskey => b"add-passkey",
        }
    }
}

const CHALLENGE_LABEL: &[u8] = b"46hz-passkey-challenge-v1";
const CHALLENGE_VERSION: u8 = 1;
const CHALLENGE_NONCE_BYTES: usize = 16;
const CHALLENGE_BODY_BYTES: usize = 1 + 8 + CHALLENGE_NONCE_BYTES;
/// Length of an issued challenge: version, issue time (ms), nonce and an
/// HMAC-SHA256 tag.
pub const CHALLENGE_BYTES: usize = CHALLENGE_BODY_BYTES + 32;
/// How far in the future an issue time may lie (clock steps between
/// processes behind one key).
const CHALLENGE_CLOCK_SKEW_MS: i64 = 60_000;

/// A challenge that verified: the server keeps `nonce` until `expires_at`
/// to refuse a second use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenedChallenge {
    pub nonce: [u8; CHALLENGE_NONCE_BYTES],
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

fn challenge_tag(key: &[u8], purpose: ChallengePurpose, context: &[u8], body: &[u8]) -> hmac::Tag {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut signer = hmac::Context::with_key(&key);
    signer.update(CHALLENGE_LABEL);
    signer.update(&[0]);
    signer.update(purpose.label());
    signer.update(&[0]);
    signer.update(&(context.len() as u64).to_be_bytes());
    signer.update(context);
    signer.update(body);
    signer.sign()
}

/// A new stateless challenge for `purpose`, bound to `context` (for example
/// the account it was issued to; empty when it names none), signed with
/// `key` (derived from the server's secret).
pub fn issue_challenge(
    key: &[u8],
    purpose: ChallengePurpose,
    context: &[u8],
    now: DateTime<Utc>,
) -> Vec<u8> {
    let mut challenge = Vec::with_capacity(CHALLENGE_BYTES);
    challenge.push(CHALLENGE_VERSION);
    challenge.extend_from_slice(&now.timestamp_millis().to_be_bytes());
    challenge.extend_from_slice(&random_bytes::<CHALLENGE_NONCE_BYTES>());
    let tag = challenge_tag(key, purpose, context, &challenge);
    challenge.extend_from_slice(tag.as_ref());
    challenge
}

/// Checks a challenge [`issue_challenge`] made with the same key, purpose
/// and context, and that it is younger than `ttl` at `now`. It does not
/// remember uses: the caller refuses a nonce it saw before.
pub fn open_challenge(
    key: &[u8],
    purpose: ChallengePurpose,
    context: &[u8],
    challenge: &[u8],
    now: DateTime<Utc>,
    ttl: Duration,
) -> Result<OpenedChallenge, PasskeyError> {
    if challenge.len() != CHALLENGE_BYTES || challenge[0] != CHALLENGE_VERSION {
        return Err(PasskeyError::Challenge);
    }
    let (body, tag) = challenge.split_at(CHALLENGE_BODY_BYTES);
    let expected = challenge_tag(key, purpose, context, body);
    if !constant_time_eq(expected.as_ref(), tag) {
        return Err(PasskeyError::Challenge);
    }
    let mut millis = [0u8; 8];
    millis.copy_from_slice(&body[1..9]);
    let issued_ms = i64::from_be_bytes(millis);
    let issued_at = DateTime::from_timestamp_millis(issued_ms).ok_or(PasskeyError::Challenge)?;
    if issued_ms
        > now
            .timestamp_millis()
            .saturating_add(CHALLENGE_CLOCK_SKEW_MS)
    {
        return Err(PasskeyError::Challenge);
    }
    let expires_at = issued_at + ttl;
    if now >= expires_at {
        return Err(PasskeyError::ChallengeExpired);
    }
    let mut nonce = [0u8; CHALLENGE_NONCE_BYTES];
    nonce.copy_from_slice(&body[9..]);
    Ok(OpenedChallenge {
        nonce,
        issued_at,
        expires_at,
    })
}

// ───────────────────────────── client data ─────────────────────────────

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(rename = "crossOrigin", default)]
    cross_origin: Option<bool>,
    #[serde(rename = "topOrigin", default)]
    top_origin: Option<String>,
}

fn parse_client_data(json: &[u8]) -> Result<ClientData, PasskeyError> {
    serde_json::from_slice(json).map_err(|_| PasskeyError::ClientData)
}

/// The challenge a `clientDataJSON` answers (to look up or open before the
/// ceremony is verified against it).
pub fn client_data_challenge(client_data_json: &[u8]) -> Result<Vec<u8>, PasskeyError> {
    let data = parse_client_data(client_data_json)?;
    from_base64url(&data.challenge).ok_or(PasskeyError::Challenge)
}

fn check_client_data(
    client_data_json: &[u8],
    ceremony: &str,
    expected_challenge: &[u8],
    rp: &RelyingParty,
) -> Result<(), PasskeyError> {
    let data = parse_client_data(client_data_json)?;
    if data.kind != ceremony {
        return Err(PasskeyError::CeremonyType);
    }
    let challenge = from_base64url(&data.challenge).ok_or(PasskeyError::Challenge)?;
    if expected_challenge.is_empty() || !constant_time_eq(&challenge, expected_challenge) {
        return Err(PasskeyError::Challenge);
    }
    if !rp.allows_origin(&data.origin) {
        return Err(PasskeyError::Origin);
    }
    if data.cross_origin == Some(true) || data.top_origin.is_some() {
        return Err(PasskeyError::CrossOrigin);
    }
    Ok(())
}

// ───────────────────────────── authenticator data ─────────────────────────────

struct AuthenticatorData {
    rp_id_hash: [u8; 32],
    flags: u8,
    sign_count: u32,
    /// Credential id and the exact bytes of its COSE public key.
    credential: Option<(Vec<u8>, Vec<u8>)>,
}

fn parse_authenticator_data(bytes: &[u8]) -> Result<AuthenticatorData, PasskeyError> {
    if bytes.len() < AUTH_DATA_MIN {
        return Err(PasskeyError::AuthenticatorData);
    }
    let mut rp_id_hash = [0u8; 32];
    rp_id_hash.copy_from_slice(&bytes[..32]);
    let flags = bytes[32];
    let sign_count = u32::from_be_bytes([bytes[33], bytes[34], bytes[35], bytes[36]]);
    let mut pos = AUTH_DATA_MIN;
    let credential = if flags & FLAG_AT != 0 {
        if bytes.len() < pos + AAGUID_BYTES + 2 {
            return Err(PasskeyError::AuthenticatorData);
        }
        pos += AAGUID_BYTES;
        let id_len = usize::from(u16::from_be_bytes([bytes[pos], bytes[pos + 1]]));
        pos += 2;
        if id_len == 0 || id_len > MAX_CREDENTIAL_ID_BYTES {
            return Err(PasskeyError::CredentialId);
        }
        if bytes.len() < pos + id_len {
            return Err(PasskeyError::AuthenticatorData);
        }
        let credential_id = bytes[pos..pos + id_len].to_vec();
        pos += id_len;
        let (key, used) =
            cbor::decode_prefix(&bytes[pos..]).map_err(|_| PasskeyError::PublicKey)?;
        if key.as_map().is_none() {
            return Err(PasskeyError::PublicKey);
        }
        let key_bytes = bytes[pos..pos + used].to_vec();
        pos += used;
        Some((credential_id, key_bytes))
    } else {
        None
    };
    if flags & FLAG_ED != 0 {
        let (extensions, used) =
            cbor::decode_prefix(&bytes[pos..]).map_err(|_| PasskeyError::AuthenticatorData)?;
        if extensions.as_map().is_none() {
            return Err(PasskeyError::AuthenticatorData);
        }
        pos += used;
    }
    if pos != bytes.len() {
        return Err(PasskeyError::AuthenticatorData);
    }
    Ok(AuthenticatorData {
        rp_id_hash,
        flags,
        sign_count,
        credential,
    })
}

/// The relying party, presence, verification and backup checks every
/// ceremony shares.
fn check_authenticator_data(
    data: &AuthenticatorData,
    rp: &RelyingParty,
) -> Result<(), PasskeyError> {
    if !constant_time_eq(&data.rp_id_hash, &rp.rp_id_hash) {
        return Err(PasskeyError::RpIdHash);
    }
    if data.flags & FLAG_UP == 0 {
        return Err(PasskeyError::UserPresence);
    }
    if data.flags & FLAG_UV == 0 {
        return Err(PasskeyError::UserVerification);
    }
    // A credential that cannot be backed up cannot be backed up now.
    if data.flags & FLAG_BS != 0 && data.flags & FLAG_BE == 0 {
        return Err(PasskeyError::BackupFlags);
    }
    Ok(())
}

// ───────────────────────────── COSE keys ─────────────────────────────

/// A public key read from its COSE form.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PublicKey {
    /// Uncompressed SEC1 point `04 || x || y`.
    Es256([u8; 65]),
    Ed25519([u8; 32]),
    /// Modulus and exponent, big-endian without leading zeros.
    Rs256 {
        n: Vec<u8>,
        e: Vec<u8>,
    },
}

fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let first = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    &bytes[first..]
}

/// The key and its algorithm from the bytes of a COSE_Key.
fn parse_cose_key(bytes: &[u8]) -> Result<(PublicKey, i64), PasskeyError> {
    let key = cbor::decode(bytes).map_err(|_| PasskeyError::PublicKey)?;
    if key.as_map().is_none() {
        return Err(PasskeyError::PublicKey);
    }
    let int = |label: i128| key.get_int(label).and_then(Value::as_integer);
    let bytes_of = |label: i128| key.get_int(label).and_then(Value::as_bytes);
    let kty = int(1).ok_or(PasskeyError::PublicKey)?;
    let alg = int(3).ok_or(PasskeyError::PublicKey)?;
    let alg = i64::try_from(alg).map_err(|_| PasskeyError::Algorithm)?;
    if !SUPPORTED_ALGORITHMS.contains(&alg) {
        return Err(PasskeyError::Algorithm);
    }
    let parsed = match (alg, kty) {
        (COSE_ALG_ES256, 2) => {
            let (Some(x), Some(y)) = (bytes_of(-2), bytes_of(-3)) else {
                return Err(PasskeyError::PublicKey);
            };
            if int(-1) != Some(1) || x.len() != 32 || y.len() != 32 {
                return Err(PasskeyError::PublicKey);
            }
            let mut point = [0u8; 65];
            point[0] = 0x04;
            point[1..33].copy_from_slice(x);
            point[33..].copy_from_slice(y);
            PublicKey::Es256(point)
        }
        (COSE_ALG_EDDSA, 1) => {
            let x = bytes_of(-2).ok_or(PasskeyError::PublicKey)?;
            if int(-1) != Some(6) || x.len() != 32 {
                return Err(PasskeyError::PublicKey);
            }
            let mut point = [0u8; 32];
            point.copy_from_slice(x);
            PublicKey::Ed25519(point)
        }
        (COSE_ALG_RS256, 3) => {
            let (Some(n), Some(e)) = (bytes_of(-1), bytes_of(-2)) else {
                return Err(PasskeyError::PublicKey);
            };
            let n = strip_leading_zeros(n);
            let e = strip_leading_zeros(e);
            if !(MIN_RSA_MODULUS_BYTES..=MAX_RSA_MODULUS_BYTES).contains(&n.len())
                || !(n.len() > MIN_RSA_MODULUS_BYTES || n[0] >= 0x80)
                || e.is_empty()
                || e.len() > MAX_RSA_EXPONENT_BYTES
                || e[e.len() - 1] & 1 == 0
                || (e.len() == 1 && e[0] < 3)
            {
                return Err(PasskeyError::PublicKey);
            }
            PublicKey::Rs256 {
                n: n.to_vec(),
                e: e.to_vec(),
            }
        }
        _ => return Err(PasskeyError::PublicKey),
    };
    Ok((parsed, alg))
}

fn verify_signature(key: &PublicKey, message: &[u8], signature: &[u8]) -> Result<(), PasskeyError> {
    let checked = match key {
        PublicKey::Es256(point) => {
            UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point).verify(message, signature)
        }
        PublicKey::Ed25519(point) => {
            UnparsedPublicKey::new(&ED25519, point).verify(message, signature)
        }
        PublicKey::Rs256 { n, e } => {
            RsaPublicKeyComponents { n, e }.verify(&RSA_PKCS1_2048_8192_SHA256, message, signature)
        }
    };
    checked.map_err(|_| PasskeyError::Signature)
}

// ───────────────────────────── registration ─────────────────────────────

/// What the browser returned from `navigator.credentials.create()`, decoded
/// from base64url.
#[derive(Debug, Clone, Copy)]
pub struct RegistrationResponse<'a> {
    /// `rawId`: must be the credential id inside the authenticator data.
    pub raw_id: &'a [u8],
    pub client_data_json: &'a [u8],
    pub attestation_object: &'a [u8],
}

/// A registration that verified: what is stored for the new passkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedRegistration {
    pub credential_id: Vec<u8>,
    /// The COSE_Key exactly as the authenticator wrote it.
    pub public_key_cose: Vec<u8>,
    /// One of [`SUPPORTED_ALGORITHMS`].
    pub alg: i64,
    pub sign_count: u32,
    pub backup_eligible: bool,
    pub backup_state: bool,
}

/// Verifies a registration (WebAuthn L3 §7.1, attestation `none`): the
/// client data (type, challenge, origin, not cross-origin), the attestation
/// object's shape, the relying party id hash, user presence and
/// verification, the backup flags, the credential id and a COSE key of a
/// supported algorithm.
pub fn verify_registration(
    rp: &RelyingParty,
    expected_challenge: &[u8],
    response: &RegistrationResponse<'_>,
) -> Result<VerifiedRegistration, PasskeyError> {
    check_client_data(
        response.client_data_json,
        CEREMONY_CREATE,
        expected_challenge,
        rp,
    )?;
    let object =
        cbor::decode(response.attestation_object).map_err(|_| PasskeyError::AttestationObject)?;
    let fmt = object
        .get_text("fmt")
        .and_then(Value::as_text)
        .ok_or(PasskeyError::AttestationObject)?;
    let statement = object
        .get_text("attStmt")
        .and_then(Value::as_map)
        .ok_or(PasskeyError::AttestationObject)?;
    let auth_data = object
        .get_text("authData")
        .and_then(Value::as_bytes)
        .ok_or(PasskeyError::AttestationObject)?;
    // `none` carries an empty statement; any other statement is ignored
    // (the server trusts no attestation).
    if fmt == "none" && !statement.is_empty() {
        return Err(PasskeyError::AttestationObject);
    }
    let data = parse_authenticator_data(auth_data)?;
    check_authenticator_data(&data, rp)?;
    let (credential_id, public_key_cose) = data.credential.ok_or(PasskeyError::NoCredential)?;
    if credential_id != response.raw_id {
        return Err(PasskeyError::CredentialId);
    }
    let (_, alg) = parse_cose_key(&public_key_cose)?;
    Ok(VerifiedRegistration {
        credential_id,
        public_key_cose,
        alg,
        sign_count: data.sign_count,
        backup_eligible: data.flags & FLAG_BE != 0,
        backup_state: data.flags & FLAG_BS != 0,
    })
}

// ───────────────────────────── assertion ─────────────────────────────

/// What the browser returned from `navigator.credentials.get()`, decoded
/// from base64url.
#[derive(Debug, Clone, Copy)]
pub struct AssertionResponse<'a> {
    /// `rawId`: the credential the server looked up.
    pub raw_id: &'a [u8],
    pub client_data_json: &'a [u8],
    pub authenticator_data: &'a [u8],
    pub signature: &'a [u8],
    /// `userHandle`, when the authenticator returned one (always for a
    /// discoverable credential).
    pub user_handle: Option<&'a [u8]>,
}

/// A stored passkey as the assertion is checked against it.
#[derive(Debug, Clone, Copy)]
pub struct StoredCredential<'a> {
    pub credential_id: &'a [u8],
    pub public_key_cose: &'a [u8],
    pub alg: i64,
    pub sign_count: u32,
    pub backup_eligible: bool,
    /// The account's WebAuthn user handle (`user.id` of the registration).
    pub user_handle: &'a [u8],
}

/// An assertion that verified: what is stored back on the passkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedAssertion {
    pub sign_count: u32,
    pub backup_state: bool,
}

/// Verifies an assertion (WebAuthn L3 §7.2): the credential and user
/// handle (required when `require_user_handle` is `true`, as for a
/// discoverable sign-in without `allowCredentials`), the client data (type,
/// challenge, origin, not cross-origin), the relying party id hash, user
/// presence and verification, the backup flags (the eligibility never
/// changes), the signature over `authenticatorData || SHA-256(clientDataJSON)`
/// and the counter rule.
pub fn verify_assertion(
    rp: &RelyingParty,
    expected_challenge: &[u8],
    stored: &StoredCredential<'_>,
    response: &AssertionResponse<'_>,
    require_user_handle: bool,
) -> Result<VerifiedAssertion, PasskeyError> {
    if response.raw_id != stored.credential_id {
        return Err(PasskeyError::CredentialId);
    }
    match response.user_handle {
        Some(handle) if handle != stored.user_handle => return Err(PasskeyError::UserHandle),
        None if require_user_handle => return Err(PasskeyError::UserHandle),
        _ => {}
    }
    check_client_data(
        response.client_data_json,
        CEREMONY_GET,
        expected_challenge,
        rp,
    )?;
    let data = parse_authenticator_data(response.authenticator_data)?;
    if data.credential.is_some() {
        return Err(PasskeyError::AuthenticatorData);
    }
    check_authenticator_data(&data, rp)?;
    if (data.flags & FLAG_BE != 0) != stored.backup_eligible {
        return Err(PasskeyError::BackupFlags);
    }
    let (key, alg) = parse_cose_key(stored.public_key_cose)?;
    if alg != stored.alg {
        return Err(PasskeyError::Algorithm);
    }
    let mut message = Vec::with_capacity(response.authenticator_data.len() + 32);
    message.extend_from_slice(response.authenticator_data);
    message.extend_from_slice(digest(&SHA256, response.client_data_json).as_ref());
    verify_signature(&key, &message, response.signature)?;
    if !sign_count_accepted(stored.sign_count, data.sign_count) {
        return Err(PasskeyError::Counter);
    }
    Ok(VerifiedAssertion {
        sign_count: data.sign_count,
        backup_state: data.flags & FLAG_BS != 0,
    })
}

/// The counter rule (WebAuthn L3 §7.2 step 22): accepted when both are 0
/// (synced passkeys never count) or when `received` is strictly greater than
/// `stored`; an equal non-zero counter or 0 after a non-zero stored counter
/// is refused (it may be a clone).
pub const fn sign_count_accepted(stored: u32, received: u32) -> bool {
    received > stored || (received == 0 && stored == 0)
}

/// The counter stored after an accepted assertion: the highest one seen.
pub const fn next_sign_count(stored: u32, received: u32) -> u32 {
    if received > stored { received } else { stored }
}

/// The algorithm of a stored COSE key, when it is one this server accepts
/// (a check for rows read back from storage).
pub fn cose_key_algorithm(public_key_cose: &[u8]) -> Result<i64, PasskeyError> {
    parse_cose_key(public_key_cose).map(|(_, alg)| alg)
}

// ───────────────────────────── software authenticator ─────────────────────────────

/// A software authenticator for tests (`testing` feature): it registers and
/// signs like a platform authenticator would, with an ES256 or Ed25519 key
/// made by `ring`. Never compiled into a release build of the server.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair};
    use serde_json::json;

    use super::*;

    enum Signer {
        Es256(EcdsaKeyPair),
        Ed25519(Ed25519KeyPair),
    }

    /// One passkey on a pretend device.
    pub struct SoftAuthenticator {
        signer: Signer,
        rp_id: String,
        credential_id: Vec<u8>,
        user_handle: Option<Vec<u8>>,
        /// The counter the last ceremony reported.
        pub sign_count: u32,
        /// Added to `sign_count` before every assertion (0: a synced passkey
        /// that never counts).
        pub counter_step: u32,
        pub user_present: bool,
        pub user_verified: bool,
        pub backup_eligible: bool,
        pub backup_state: bool,
    }

    impl std::fmt::Debug for SoftAuthenticator {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("SoftAuthenticator")
                .field("rp_id", &self.rp_id)
                .field("alg", &self.alg())
                .field("sign_count", &self.sign_count)
                .finish_non_exhaustive()
        }
    }

    /// The result of [`SoftAuthenticator::register`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Registration {
        pub raw_id: Vec<u8>,
        pub client_data_json: Vec<u8>,
        pub attestation_object: Vec<u8>,
    }

    impl Registration {
        pub fn response(&self) -> RegistrationResponse<'_> {
            RegistrationResponse {
                raw_id: &self.raw_id,
                client_data_json: &self.client_data_json,
                attestation_object: &self.attestation_object,
            }
        }

        /// `PublicKeyCredential.toJSON()` of the registration
        /// (`RegistrationResponseJSON`).
        pub fn to_json(&self) -> serde_json::Value {
            json!({
                "id": base64url(&self.raw_id),
                "rawId": base64url(&self.raw_id),
                "type": "public-key",
                "response": {
                    "clientDataJSON": base64url(&self.client_data_json),
                    "attestationObject": base64url(&self.attestation_object),
                },
                "clientExtensionResults": {},
            })
        }
    }

    /// The result of [`SoftAuthenticator::assert`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Assertion {
        pub raw_id: Vec<u8>,
        pub client_data_json: Vec<u8>,
        pub authenticator_data: Vec<u8>,
        pub signature: Vec<u8>,
        pub user_handle: Option<Vec<u8>>,
    }

    impl Assertion {
        pub fn response(&self) -> AssertionResponse<'_> {
            AssertionResponse {
                raw_id: &self.raw_id,
                client_data_json: &self.client_data_json,
                authenticator_data: &self.authenticator_data,
                signature: &self.signature,
                user_handle: self.user_handle.as_deref(),
            }
        }

        /// `PublicKeyCredential.toJSON()` of the assertion
        /// (`AuthenticationResponseJSON`).
        pub fn to_json(&self) -> serde_json::Value {
            json!({
                "id": base64url(&self.raw_id),
                "rawId": base64url(&self.raw_id),
                "type": "public-key",
                "response": {
                    "clientDataJSON": base64url(&self.client_data_json),
                    "authenticatorData": base64url(&self.authenticator_data),
                    "signature": base64url(&self.signature),
                    "userHandle": self.user_handle.as_deref().map(base64url),
                },
                "clientExtensionResults": {},
            })
        }
    }

    /// A `clientDataJSON` the way browsers write it.
    pub fn client_data_json(ceremony: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "type": ceremony,
            "challenge": base64url(challenge),
            "origin": origin,
            "crossOrigin": false,
        }))
        .expect("JSON")
    }

    /// The COSE_Key of an ES256 public point (`04 || x || y`).
    pub fn cose_es256(point: &[u8]) -> Vec<u8> {
        cbor::encode(&Value::Map(vec![
            (Value::Integer(1), Value::Integer(2)),
            (Value::Integer(3), Value::Integer(COSE_ALG_ES256.into())),
            (Value::Integer(-1), Value::Integer(1)),
            (Value::Integer(-2), Value::Bytes(point[1..33].to_vec())),
            (Value::Integer(-3), Value::Bytes(point[33..65].to_vec())),
        ]))
    }

    /// The COSE_Key of an Ed25519 public key.
    pub fn cose_ed25519(public_key: &[u8]) -> Vec<u8> {
        cbor::encode(&Value::Map(vec![
            (Value::Integer(1), Value::Integer(1)),
            (Value::Integer(3), Value::Integer(COSE_ALG_EDDSA.into())),
            (Value::Integer(-1), Value::Integer(6)),
            (Value::Integer(-2), Value::Bytes(public_key.to_vec())),
        ]))
    }

    /// An attestation object with format `none`.
    pub fn attestation_object_none(authenticator_data: &[u8]) -> Vec<u8> {
        cbor::encode(&Value::Map(vec![
            (Value::Text("fmt".into()), Value::Text("none".into())),
            (Value::Text("attStmt".into()), Value::Map(vec![])),
            (
                Value::Text("authData".into()),
                Value::Bytes(authenticator_data.to_vec()),
            ),
        ]))
    }

    impl SoftAuthenticator {
        fn new(signer: Signer, rp_id: &str) -> Self {
            Self {
                signer,
                rp_id: rp_id.to_owned(),
                credential_id: random_bytes::<16>().to_vec(),
                user_handle: None,
                sign_count: 0,
                counter_step: 1,
                user_present: true,
                user_verified: true,
                backup_eligible: false,
                backup_state: false,
            }
        }

        /// A device-bound ES256 passkey whose counter goes up by one.
        pub fn es256(rp_id: &str) -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
                .expect("P-256 key");
            let pair =
                EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
                    .expect("P-256 key");
            Self::new(Signer::Es256(pair), rp_id)
        }

        /// A device-bound Ed25519 passkey whose counter goes up by one.
        pub fn ed25519(rp_id: &str) -> Self {
            let pair =
                Ed25519KeyPair::from_seed_unchecked(&random_bytes::<32>()).expect("Ed25519 key");
            Self::new(Signer::Ed25519(pair), rp_id)
        }

        /// The same passkey as a synced one: backed up and never counting.
        pub fn synced(mut self) -> Self {
            self.backup_eligible = true;
            self.backup_state = true;
            self.counter_step = 0;
            self
        }

        pub fn credential_id(&self) -> &[u8] {
            &self.credential_id
        }

        pub fn rp_id(&self) -> &str {
            &self.rp_id
        }

        pub fn alg(&self) -> i64 {
            match self.signer {
                Signer::Es256(_) => COSE_ALG_ES256,
                Signer::Ed25519(_) => COSE_ALG_EDDSA,
            }
        }

        /// The COSE_Key of this passkey.
        pub fn public_key_cose(&self) -> Vec<u8> {
            match &self.signer {
                Signer::Es256(pair) => cose_es256(pair.public_key().as_ref()),
                Signer::Ed25519(pair) => cose_ed25519(pair.public_key().as_ref()),
            }
        }

        /// The flags byte this authenticator sets.
        pub fn flags(&self, attested: bool) -> u8 {
            let mut flags = 0;
            for (on, bit) in [
                (self.user_present, FLAG_UP),
                (self.user_verified, FLAG_UV),
                (self.backup_eligible, FLAG_BE),
                (self.backup_state, FLAG_BS),
                (attested, FLAG_AT),
            ] {
                if on {
                    flags |= bit;
                }
            }
            flags
        }

        /// Authenticator data for `rp_id` at the current counter, with the
        /// attested credential (zero AAGUID) when `attested`.
        pub fn authenticator_data(&self, attested: bool) -> Vec<u8> {
            let mut data = digest(&SHA256, self.rp_id.as_bytes()).as_ref().to_vec();
            data.push(self.flags(attested));
            data.extend_from_slice(&self.sign_count.to_be_bytes());
            if attested {
                data.extend_from_slice(&[0u8; AAGUID_BYTES]);
                let len = u16::try_from(self.credential_id.len()).expect("short id");
                data.extend_from_slice(&len.to_be_bytes());
                data.extend_from_slice(&self.credential_id);
                data.extend_from_slice(&self.public_key_cose());
            }
            data
        }

        /// The signature of `message` with this passkey's key.
        pub fn sign(&self, message: &[u8]) -> Vec<u8> {
            match &self.signer {
                Signer::Es256(pair) => pair
                    .sign(&SystemRandom::new(), message)
                    .expect("ECDSA signature")
                    .as_ref()
                    .to_vec(),
                Signer::Ed25519(pair) => pair.sign(message).as_ref().to_vec(),
            }
        }

        /// `navigator.credentials.create()` for `user_handle` at `origin`.
        pub fn register(
            &mut self,
            challenge: &[u8],
            origin: &str,
            user_handle: &[u8],
        ) -> Registration {
            self.user_handle = Some(user_handle.to_vec());
            Registration {
                raw_id: self.credential_id.clone(),
                client_data_json: client_data_json(CEREMONY_CREATE, challenge, origin),
                attestation_object: attestation_object_none(&self.authenticator_data(true)),
            }
        }

        /// `navigator.credentials.get()` at `origin`: the counter moves on
        /// by `counter_step` first.
        pub fn assert(&mut self, challenge: &[u8], origin: &str) -> Assertion {
            self.sign_count = self.sign_count.saturating_add(self.counter_step);
            let client_data = client_data_json(CEREMONY_GET, challenge, origin);
            self.signed_assertion(client_data, self.authenticator_data(false))
        }

        /// An assertion over arbitrary client and authenticator data, signed
        /// correctly (for tests that tamper with the signed parts).
        pub fn signed_assertion(
            &self,
            client_data_json: Vec<u8>,
            authenticator_data: Vec<u8>,
        ) -> Assertion {
            let mut message = authenticator_data.clone();
            message.extend_from_slice(digest(&SHA256, &client_data_json).as_ref());
            Assertion {
                raw_id: self.credential_id.clone(),
                signature: self.sign(&message),
                client_data_json,
                authenticator_data,
                user_handle: self.user_handle.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests;
