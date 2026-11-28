//! Staff passkey ceremonies on the server side: the relying party, the
//! stateless challenges and their one-time use, reading the WebAuthn JSON a
//! browser sends (`PublicKeyCredential.toJSON()`), building the options it
//! needs (`parse*OptionsFromJSON`), and the checks every ceremony shares.
//! The cryptographic checks are [`hz_core::passkey`]'s; the routes live in
//! `routes::admin::{session, enroll, account, staff}`.
//!
//! Challenges are not stored: each one is signed with a key derived from
//! `HZ_SESSION_SECRET` and a random per-boot salt, and bound to what it was
//! issued for (sign-in, enrollment of an account, adding a passkey to an
//! account). A challenge answers once: its nonce is remembered in memory
//! until it expires ([`hz_core::passkey::CHALLENGE_TTL_SECS`]). A restart
//! chooses a fresh boot salt, so in-flight or already-answered challenges
//! never survive a restart (preventing replay across restarts, at the cost
//! of at most one retried ceremony); with several server instances each
//! instance keeps its own key as well.
//!
//! Nothing here logs a credential id, a user handle, client data or a
//! signature; refusals log the check that failed (and an account id when a
//! known passkey's counter failed the counter rule).

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, Duration, Utc};
use hz_core::ErrorCode;
use hz_core::passkey::{
    self as webauthn, AssertionResponse, CHALLENGE_TTL_SECS, ChallengePurpose, OpenedChallenge,
    PasskeyError, RegistrationResponse, RelyingParty, SUPPORTED_ALGORITHMS, VerifiedAssertion,
};
use hz_storage::{StaffAccount, StaffPasskey, StaffPasskeyUse};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::Value;

use crate::api::passkey::{
    PasskeyAuthenticatorSelection, PasskeyCreationOptions, PasskeyCredentialDescriptor,
    PasskeyCredentialParameter, PasskeyRelyingParty, PasskeyRequestOptions, PasskeyUser,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::Fields;
use crate::state::AppState;

/// HMAC context deriving the challenge key from `HZ_SESSION_SECRET`.
const CHALLENGE_KEY_CONTEXT: &[u8] = b"46hz-passkey-challenge-key\0";
/// The most answered challenges remembered at once. Only challenges this
/// server signed and that were answered within their lifetime are kept, and
/// the answering routes are rate limited, so the set stays far below this;
/// when it is full a ceremony is refused rather than forgetting a use.
pub const MAX_USED_CHALLENGES: usize = 100_000;
/// `PublicKeyCredential.type`.
pub const PUBLIC_KEY: &str = "public-key";
/// `userVerification` / `residentKey` of every ceremony.
pub const REQUIRED: &str = "required";
/// `attestation` of every registration.
pub const ATTESTATION_NONE: &str = "none";

/// The relying party, the challenge key and the challenges already answered.
/// `Debug` shows the relying party only.
pub struct Passkeys {
    rp: RelyingParty,
    key: [u8; 32],
    used: Mutex<HashMap<[u8; 16], DateTime<Utc>>>,
}

impl std::fmt::Debug for Passkeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Passkeys")
            .field("rp", &self.rp)
            .finish_non_exhaustive()
    }
}

impl Passkeys {
    /// `session_secret` is `HZ_SESSION_SECRET` (or the development process's
    /// ephemeral secret); a random 32-byte per-boot salt is mixed in so a
    /// restart invalidates in-flight challenges and prevents replay across
    /// restarts.
    pub fn new(session_secret: &[u8], rp: RelyingParty) -> Self {
        let mut boot_salt = [0u8; 32];
        SystemRandom::new()
            .fill(&mut boot_salt)
            .expect("system RNG unavailable");
        let secret = hmac::Key::new(hmac::HMAC_SHA256, session_secret);
        let mut ctx = hmac::Context::with_key(&secret);
        ctx.update(CHALLENGE_KEY_CONTEXT);
        ctx.update(&boot_salt);
        let mut key = [0u8; 32];
        key.copy_from_slice(ctx.sign().as_ref());
        Self {
            rp,
            key,
            used: Mutex::new(HashMap::new()),
        }
    }

    pub fn rp(&self) -> &RelyingParty {
        &self.rp
    }

    /// How long a challenge may be answered.
    pub fn ttl() -> Duration {
        Duration::seconds(CHALLENGE_TTL_SECS)
    }

    /// A new challenge for `purpose`, bound to `context` (the account it was
    /// issued for; empty for a sign-in, which names no account).
    pub fn issue(&self, purpose: ChallengePurpose, context: &[u8], now: DateTime<Utc>) -> Vec<u8> {
        webauthn::issue_challenge(&self.key, purpose, context, now)
    }

    fn used(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 16], DateTime<Utc>>> {
        self.used.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Verifies `challenge` for `purpose` and `context` without consuming its
    /// nonce yet: signed by this process, younger than [`Self::ttl`] and not
    /// already answered. Call [`Self::consume`] only after the rest of the
    /// ceremony verifies so unverified requests cannot fill the used set.
    pub fn open(
        &self,
        purpose: ChallengePurpose,
        context: &[u8],
        challenge: &[u8],
        now: DateTime<Utc>,
    ) -> Result<OpenedChallenge, PasskeyError> {
        let opened =
            webauthn::open_challenge(&self.key, purpose, context, challenge, now, Self::ttl())?;
        if self.used().contains_key(&opened.nonce) {
            return Err(PasskeyError::Challenge);
        }
        Ok(opened)
    }

    /// Consumes an [`OpenedChallenge`]: prunes expired nonces, re-checks that
    /// `opened.nonce` has not been used meanwhile, enforces
    /// [`MAX_USED_CHALLENGES`], and records the nonce until its expiry.
    pub fn consume(&self, opened: OpenedChallenge, now: DateTime<Utc>) -> Result<(), PasskeyError> {
        let mut used = self.used();
        used.retain(|_, expires_at| *expires_at > now);
        if used.contains_key(&opened.nonce) {
            return Err(PasskeyError::Challenge);
        }
        if used.len() >= MAX_USED_CHALLENGES {
            tracing::warn!(
                limit = MAX_USED_CHALLENGES,
                "too many passkey challenges answered at once: a ceremony was refused"
            );
            return Err(PasskeyError::Challenge);
        }
        used.insert(opened.nonce, opened.expires_at);
        Ok(())
    }

    /// Accepts `challenge` once: opens it for `purpose` and `context` and
    /// immediately consumes its nonce.
    pub fn claim(
        &self,
        purpose: ChallengePurpose,
        context: &[u8],
        challenge: &[u8],
        now: DateTime<Utc>,
    ) -> Result<(), PasskeyError> {
        let opened = self.open(purpose, context, challenge, now)?;
        self.consume(opened, now)
    }

    /// Answered challenges still remembered (tests).
    pub fn used_count(&self) -> usize {
        self.used().len()
    }
}

// ───────────────────────────── WebAuthn JSON ─────────────────────────────

/// Base64url bytes, also with the `=` padding some libraries add.
fn bytes(value: Option<&Value>) -> Option<Vec<u8>> {
    let text = value?.as_str()?;
    webauthn::from_base64url(text.trim_end_matches('='))
}

/// The credential id of a `PublicKeyCredential` JSON: `rawId` (or `id`
/// alone); both must say the same when both are sent, and `type` must be
/// `public-key` when it is sent.
fn credential_id(object: &serde_json::Map<String, Value>) -> Option<Vec<u8>> {
    if let Some(kind) = object.get("type").filter(|v| !v.is_null())
        && kind.as_str() != Some(PUBLIC_KEY)
    {
        return None;
    }
    let raw = bytes(object.get("rawId"));
    let id = bytes(object.get("id"));
    match (raw, id) {
        (Some(raw), Some(id)) if raw != id => None,
        (Some(raw), _) => Some(raw),
        (None, id) => id,
    }
    .filter(|id| !id.is_empty() && id.len() <= webauthn::MAX_CREDENTIAL_ID_BYTES)
}

/// An assertion (`AuthenticationResponseJSON`), decoded.
#[derive(Clone, PartialEq, Eq)]
pub struct AssertionJson {
    pub raw_id: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub user_handle: Option<Vec<u8>>,
}

impl std::fmt::Debug for AssertionJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssertionJson").finish_non_exhaustive()
    }
}

impl AssertionJson {
    /// Reads `AuthenticationResponseJSON`; `None` when it is not one. A
    /// `userHandle` of `null` or `""` counts as none.
    pub fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let raw_id = credential_id(object)?;
        let response = object.get("response")?.as_object()?;
        let user_handle = match response.get("userHandle") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.is_empty() => None,
            Some(other) => Some(bytes(Some(other)).filter(|h| !h.is_empty())?),
        };
        Some(Self {
            raw_id,
            client_data_json: bytes(response.get("clientDataJSON"))?,
            authenticator_data: bytes(response.get("authenticatorData"))?,
            signature: bytes(response.get("signature"))?,
            user_handle,
        })
    }

    pub fn response(&self) -> AssertionResponse<'_> {
        AssertionResponse {
            raw_id: &self.raw_id,
            client_data_json: &self.client_data_json,
            authenticator_data: &self.authenticator_data,
            signature: &self.signature,
            user_handle: self.user_handle.as_deref(),
        }
    }
}

/// A registration (`RegistrationResponseJSON`), decoded. The optional
/// `transports`, `publicKey`, `publicKeyAlgorithm` and `authenticatorData`
/// conveniences are ignored: the attestation object is what is verified.
#[derive(Clone, PartialEq, Eq)]
pub struct RegistrationJson {
    pub raw_id: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub attestation_object: Vec<u8>,
}

impl std::fmt::Debug for RegistrationJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistrationJson").finish_non_exhaustive()
    }
}

impl RegistrationJson {
    /// Reads `RegistrationResponseJSON`; `None` when it is not one.
    pub fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let raw_id = credential_id(object)?;
        let response = object.get("response")?.as_object()?;
        Some(Self {
            raw_id,
            client_data_json: bytes(response.get("clientDataJSON"))?,
            attestation_object: bytes(response.get("attestationObject"))?,
        })
    }

    pub fn response(&self) -> RegistrationResponse<'_> {
        RegistrationResponse {
            raw_id: &self.raw_id,
            client_data_json: &self.client_data_json,
            attestation_object: &self.attestation_object,
        }
    }
}

/// Reads the required credential `key` with `parse`: missing or not an
/// object is `type`, an object that is not the expected JSON is `invalid`.
pub fn credential_field<T>(
    f: &mut Fields<'_>,
    key: &str,
    parse: impl Fn(&Value) -> Option<T>,
) -> Option<T> {
    match f.raw(key) {
        Some(value @ Value::Object(_)) => {
            let parsed = parse(value);
            if parsed.is_none() {
                f.push(key, "invalid");
            }
            parsed
        }
        _ => {
            f.push(key, "type");
            None
        }
    }
}

/// The optional `nickname` of a new passkey, normalized
/// ([`hz_core::staff::normalize_passkey_nickname`]); absent or blank is none.
pub fn nickname_field(f: &mut Fields<'_>, required: bool) -> Option<String> {
    let raw = if required {
        f.string("nickname")?
    } else {
        f.opt_string("nickname").filter(|n| !n.is_empty())?
    };
    match hz_core::staff::normalize_passkey_nickname(&raw) {
        Ok(name) => Some(name),
        Err(code) => {
            f.push("nickname", &code);
            None
        }
    }
}

// ───────────────────────────── options ─────────────────────────────

fn timeout_ms() -> u32 {
    u32::try_from(CHALLENGE_TTL_SECS * 1000).unwrap_or(u32::MAX)
}

fn descriptors(passkeys: &[StaffPasskey]) -> Vec<PasskeyCredentialDescriptor> {
    passkeys
        .iter()
        .map(|p| PasskeyCredentialDescriptor {
            kind: PUBLIC_KEY.to_owned(),
            id: webauthn::base64url(&p.credential_id),
        })
        .collect()
}

/// `PublicKeyCredentialRequestOptionsJSON` for `challenge`: user
/// verification required; `allow` empty for a sign-in (the authenticator
/// offers its discoverable credentials), the account's passkeys for the
/// fresh check before adding another.
pub fn request_options(
    rp: &RelyingParty,
    challenge: &[u8],
    allow: &[StaffPasskey],
) -> PasskeyRequestOptions {
    PasskeyRequestOptions {
        challenge: webauthn::base64url(challenge),
        timeout: timeout_ms(),
        rp_id: rp.rp_id().to_owned(),
        allow_credentials: descriptors(allow),
        user_verification: REQUIRED.to_owned(),
    }
}

/// `PublicKeyCredentialCreationOptionsJSON` of a new passkey for `account`:
/// a discoverable credential with user verification, ES256, EdDSA or RS256,
/// attestation `none`, never one of `exclude` again. `user.id` is the
/// account's WebAuthn user handle (kept across resets, so a passkey enrolled
/// after a reset replaces the stale one on the device), `user.name` its
/// login id and `user.displayName` its display name; `rp.name` is the live
/// brand name.
pub fn creation_options(
    rp: &RelyingParty,
    rp_name: &str,
    account: &StaffAccount,
    challenge: &[u8],
    exclude: &[StaffPasskey],
) -> PasskeyCreationOptions {
    PasskeyCreationOptions {
        rp: PasskeyRelyingParty {
            id: rp.rp_id().to_owned(),
            name: rp_name.to_owned(),
        },
        user: PasskeyUser {
            id: webauthn::base64url(account.webauthn_user_id()),
            name: account.login_id.clone(),
            display_name: account.display_name.clone(),
        },
        challenge: webauthn::base64url(challenge),
        pub_key_cred_params: SUPPORTED_ALGORITHMS
            .iter()
            .map(|alg| PasskeyCredentialParameter {
                kind: PUBLIC_KEY.to_owned(),
                alg: *alg,
            })
            .collect(),
        timeout: timeout_ms(),
        exclude_credentials: descriptors(exclude),
        authenticator_selection: PasskeyAuthenticatorSelection {
            resident_key: REQUIRED.to_owned(),
            require_resident_key: true,
            user_verification: REQUIRED.to_owned(),
        },
        attestation: ATTESTATION_NONE.to_owned(),
    }
}

// ───────────────────────────── shared checks ─────────────────────────────

/// Logs why a ceremony was refused (the check, never the data) and, for a
/// known passkey whose counter failed the counter rule, the account.
pub fn log_refusal(ceremony: &'static str, error: PasskeyError, account: Option<&str>) {
    if error == PasskeyError::Counter {
        tracing::warn!(
            ceremony,
            account = account.unwrap_or("-"),
            "a passkey's signature counter did not advance (a cloned authenticator?): refused"
        );
    } else {
        tracing::info!(ceremony, reason = error.code(), "passkey ceremony refused");
    }
}

/// The challenge a ceremony answers, verified for `purpose` and `context`
/// without consuming its nonce yet; a refusal is `refused`. Callers must call
/// [`consume_challenge`] only after the ceremony verifies.
pub fn open_challenge(
    state: &AppState,
    ceremony: &'static str,
    client_data_json: &[u8],
    purpose: ChallengePurpose,
    context: &[u8],
    refused: ErrorCode,
) -> ApiResult<(Vec<u8>, OpenedChallenge)> {
    let checked = webauthn::client_data_challenge(client_data_json).and_then(|challenge| {
        state
            .passkeys
            .open(purpose, context, &challenge, state.now())
            .map(|opened| (challenge, opened))
    });
    checked.map_err(|error| {
        log_refusal(ceremony, error, None);
        ApiError::new(refused)
    })
}

/// Marks an [`OpenedChallenge`] used after the ceremony verified; a refusal is
/// `refused`.
pub fn consume_challenge(
    state: &AppState,
    ceremony: &'static str,
    opened: OpenedChallenge,
    refused: ErrorCode,
) -> ApiResult<()> {
    state
        .passkeys
        .consume(opened, state.now())
        .map_err(|error| {
            log_refusal(ceremony, error, None);
            ApiError::new(refused)
        })
}

/// Verifies `assertion` against the stored `passkey` of `account` for
/// `challenge`; what to write back on the passkey. A refusal is `refused`.
#[allow(clippy::too_many_arguments)]
pub fn verify_assertion(
    state: &AppState,
    ceremony: &'static str,
    challenge: &[u8],
    passkey: &StaffPasskey,
    account: &StaffAccount,
    assertion: &AssertionJson,
    require_user_handle: bool,
    refused: ErrorCode,
) -> ApiResult<StaffPasskeyUse> {
    webauthn::verify_assertion(
        state.passkeys.rp(),
        challenge,
        &passkey.stored_credential(account),
        &assertion.response(),
        require_user_handle,
    )
    .map(|verified: VerifiedAssertion| StaffPasskeyUse {
        passkey_id: passkey.id.clone(),
        sign_count: verified.sign_count,
        backup_state: verified.backup_state,
    })
    .map_err(|error| {
        log_refusal(ceremony, error, Some(&account.id));
        ApiError::new(refused)
    })
}

/// The name of an account's next passkey when its holder gave none:
/// `admin.passkeyDefaultNickname` ("Passkey 2") in the request's locale.
pub fn default_nickname(locale: &str, existing: i64) -> String {
    let number = existing.saturating_add(1).to_string();
    let name = hz_core::i18n::translate(
        locale,
        "admin.passkeyDefaultNickname",
        &[("number", number.as_str())],
    );
    hz_core::staff::normalize_passkey_nickname(&name).unwrap_or(number)
}

#[cfg(test)]
mod tests {
    use hz_core::passkey::testing::SoftAuthenticator;
    use serde_json::json;

    use super::*;

    const SECRET: &[u8] = b"46hz-test-only-session-secret-000000001";

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    #[test]
    fn challenges_answer_once_for_their_purpose_and_context() {
        let keys = Passkeys::new(SECRET, RelyingParty::development());
        let challenge = keys.issue(ChallengePurpose::Enroll, b"acct-1", now());
        // Another purpose or context does not open it (and does not use it up).
        for (purpose, context) in [
            (ChallengePurpose::Login, &b"acct-1"[..]),
            (ChallengePurpose::AddPasskey, b"acct-1"),
            (ChallengePurpose::Enroll, b"acct-2"),
            (ChallengePurpose::Enroll, b""),
        ] {
            assert_eq!(
                keys.claim(purpose, context, &challenge, now()),
                Err(PasskeyError::Challenge)
            );
        }
        assert_eq!(keys.used_count(), 0);
        assert_eq!(
            keys.claim(ChallengePurpose::Enroll, b"acct-1", &challenge, now()),
            Ok(())
        );
        assert_eq!(
            keys.claim(ChallengePurpose::Enroll, b"acct-1", &challenge, now()),
            Err(PasskeyError::Challenge),
            "used up"
        );
        assert_eq!(keys.used_count(), 1);
        // Another server secret signed nothing here.
        let other = Passkeys::new(b"another-session-secret-0000000000000000", keys.rp.clone());
        let foreign = other.issue(ChallengePurpose::Login, b"", now());
        assert_eq!(
            keys.claim(ChallengePurpose::Login, b"", &foreign, now()),
            Err(PasskeyError::Challenge)
        );
        // Expired: refused; the remembered nonce is dropped once it expired.
        let late = keys.issue(ChallengePurpose::Login, b"", now());
        let after = now() + Passkeys::ttl();
        assert_eq!(
            keys.claim(ChallengePurpose::Login, b"", &late, after),
            Err(PasskeyError::ChallengeExpired)
        );
        let fresh = keys.issue(ChallengePurpose::Login, b"", after);
        assert_eq!(
            keys.claim(ChallengePurpose::Login, b"", &fresh, after),
            Ok(())
        );
        assert_eq!(keys.used_count(), 1, "the first one was forgotten");
        assert!(!format!("{keys:?}").contains("key:"), "{keys:?}");
    }

    #[test]
    fn challenges_do_not_survive_a_restart() {
        let before = Passkeys::new(SECRET, RelyingParty::development());
        let challenge = before.issue(ChallengePurpose::Login, b"", now());
        // Even with the exact same session secret and timestamp, a restarted
        // process picks a fresh per-boot salt and refuses prior challenges.
        let after = Passkeys::new(SECRET, RelyingParty::development());
        assert_eq!(
            after.open(ChallengePurpose::Login, b"", &challenge, now()),
            Err(PasskeyError::Challenge)
        );
        assert_eq!(
            after.claim(ChallengePurpose::Login, b"", &challenge, now()),
            Err(PasskeyError::Challenge)
        );
        assert_eq!(after.used_count(), 0);
    }

    #[test]
    fn open_does_not_consume_nonce() {
        let keys = Passkeys::new(SECRET, RelyingParty::development());
        let challenge = keys.issue(ChallengePurpose::Login, b"", now());
        let opened = keys
            .open(ChallengePurpose::Login, b"", &challenge, now())
            .unwrap();
        assert_eq!(keys.used_count(), 0);
        // Opening again before consuming still succeeds (e.g. after a failed
        // verification attempt, an unconsumed nonce never grows `used`).
        let racing = keys
            .open(ChallengePurpose::Login, b"", &challenge, now())
            .unwrap();
        assert_eq!(keys.used_count(), 0);
        assert_eq!(keys.consume(opened, now()), Ok(()));
        assert_eq!(keys.used_count(), 1);
        assert_eq!(
            keys.open(ChallengePurpose::Login, b"", &challenge, now()),
            Err(PasskeyError::Challenge)
        );
        assert_eq!(keys.consume(racing, now()), Err(PasskeyError::Challenge));
        assert_eq!(keys.used_count(), 1);
    }

    #[test]
    fn webauthn_json_is_read_strictly() {
        let mut key = SoftAuthenticator::es256("localhost");
        let registration = key.register(b"challenge", "http://localhost", b"handle");
        let json = registration.to_json();
        let parsed = RegistrationJson::parse(&json).unwrap();
        assert_eq!(parsed.raw_id, registration.raw_id);
        assert_eq!(parsed.attestation_object, registration.attestation_object);
        let assertion = key.assert(b"challenge", "http://localhost");
        let parsed = AssertionJson::parse(&assertion.to_json()).unwrap();
        assert_eq!(parsed.signature, assertion.signature);
        assert_eq!(parsed.user_handle.as_deref(), Some(&b"handle"[..]));
        assert!(!format!("{parsed:?}").contains("signature"));

        // Padding is tolerated; a null or empty user handle is none.
        let mut padded = assertion.to_json();
        padded["response"]["signature"] = json!(format!(
            "{}==",
            padded["response"]["signature"].as_str().unwrap()
        ));
        padded["response"]["userHandle"] = Value::Null;
        let parsed = AssertionJson::parse(&padded).unwrap();
        assert_eq!(parsed.signature, assertion.signature);
        assert_eq!(parsed.user_handle, None);
        padded["response"]["userHandle"] = json!("");
        assert_eq!(AssertionJson::parse(&padded).unwrap().user_handle, None);

        // Not the right shape.
        for broken in [
            json!({"id": "AAAA", "rawId": "BBBB", "response": json["response"].clone()}),
            json!({"rawId": json["rawId"].clone(), "type": "password", "response": json["response"].clone()}),
            json!({"rawId": json["rawId"].clone()}),
            json!({"rawId": "", "response": json["response"].clone()}),
            json!({"rawId": "not base64url!", "response": json["response"].clone()}),
            json!("a string"),
        ] {
            assert!(RegistrationJson::parse(&broken).is_none(), "{broken}");
        }
        let mut no_signature = assertion.to_json();
        no_signature["response"]
            .as_object_mut()
            .unwrap()
            .remove("signature");
        assert!(AssertionJson::parse(&no_signature).is_none());
        let mut bad_handle = assertion.to_json();
        bad_handle["response"]["userHandle"] = json!(7);
        assert!(AssertionJson::parse(&bad_handle).is_none());
    }

    #[test]
    fn options_require_a_discoverable_verified_credential() {
        let rp = RelyingParty::development();
        let now = Utc::now();
        let account = StaffAccount {
            id: "acct-1".into(),
            login_id: "mira".into(),
            display_name: "Mira".into(),
            role: hz_core::StaffRole::Admin,
            status: hz_core::StaffAccountStatus::Active,
            passphrase_digest: None,
            passphrase_iterations: None,
            enrollment_expires_at: None,
            webauthn_user_handle: "0123456789abcdef0123456789abcdef".into(),
            passkeys: 1,
            credential_version: 1,
            dev_seeded: false,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            created_by: None,
            is_representative: false,
        };
        let existing = StaffPasskey {
            id: "pk-1".into(),
            account_id: "acct-1".into(),
            credential_id: vec![1, 2, 3],
            public_key_cose: vec![],
            alg: -7,
            sign_count: 0,
            backup_eligible: false,
            backup_state: false,
            nickname: "Laptop".into(),
            created_at: now,
            last_used_at: None,
        };
        let creation = serde_json::to_value(creation_options(
            &rp,
            "Zetin",
            &account,
            b"challenge",
            std::slice::from_ref(&existing),
        ))
        .unwrap();
        assert_eq!(creation["rp"], json!({"id": "localhost", "name": "Zetin"}));
        assert_eq!(
            creation["user"],
            json!({
                "id": webauthn::base64url(account.webauthn_user_handle.as_bytes()),
                "name": "mira",
                "displayName": "Mira",
            })
        );
        assert_eq!(creation["challenge"], webauthn::base64url(b"challenge"));
        assert_eq!(
            creation["pubKeyCredParams"],
            json!([
                {"type": "public-key", "alg": -7},
                {"type": "public-key", "alg": -8},
                {"type": "public-key", "alg": -257},
            ])
        );
        assert_eq!(creation["timeout"], 300_000);
        assert_eq!(
            creation["excludeCredentials"],
            json!([{"type": "public-key", "id": "AQID"}])
        );
        assert_eq!(
            creation["authenticatorSelection"],
            json!({"residentKey": "required", "requireResidentKey": true, "userVerification": "required"})
        );
        assert_eq!(creation["attestation"], "none");

        let request = serde_json::to_value(request_options(&rp, b"challenge", &[])).unwrap();
        assert_eq!(
            request,
            json!({
                "challenge": webauthn::base64url(b"challenge"),
                "timeout": 300_000,
                "rpId": "localhost",
                "allowCredentials": [],
                "userVerification": "required",
            })
        );
    }

    #[test]
    fn default_nicknames_are_numbered_in_the_request_locale() {
        for locale in ["ko_KR", "en_US", "zh_CN"] {
            let name = default_nickname(locale, 1);
            assert!(name.contains('2'), "{locale}: {name}");
            assert!(!name.contains("{number}"), "{locale}: {name}");
            assert!(hz_core::staff::normalize_passkey_nickname(&name).is_ok());
        }
    }
}
