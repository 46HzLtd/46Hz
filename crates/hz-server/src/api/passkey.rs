//! Staff passkey DTOs: the WebAuthn options the server hands a browser (the
//! JSON forms of WebAuthn Level 3, for `PublicKeyCredential.parse*OptionsFromJSON`),
//! the credential JSON it sends back (`PublicKeyCredential.toJSON()`), and the
//! staff's own view of their passkeys. Every byte string is base64url
//! without padding.
//!
//! The credential JSON carries public-key signatures only, never a secret;
//! its `Debug` still prints nothing of it (credential ids and user handles
//! stay out of logs). No device detail (AAGUID, transports) is kept.

use hz_core::Redacted;
use hz_core::settings::Bounds;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::api::{rfc3339, rfc3339_opt};

// ───────────────────────────── options ─────────────────────────────

/// `PublicKeyCredentialDescriptorJSON`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasskeyCredentialDescriptor {
    /// Always `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The credential id.
    pub id: String,
}

/// `PublicKeyCredentialRequestOptionsJSON`: what `navigator.credentials.get()`
/// needs. The challenge answers once, within `timeout` milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRequestOptions {
    pub challenge: String,
    /// Milliseconds the challenge stays valid.
    pub timeout: u32,
    /// The relying party id (`HZ_WEBAUTHN_RP_ID`).
    pub rp_id: String,
    /// Empty for a sign-in (the authenticator offers its discoverable
    /// passkeys); the account's passkeys for the fresh check before adding
    /// another.
    pub allow_credentials: Vec<PasskeyCredentialDescriptor>,
    /// Always `required`.
    pub user_verification: String,
}

/// `PublicKeyCredentialRpEntity`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasskeyRelyingParty {
    /// The relying party id (`HZ_WEBAUTHN_RP_ID`).
    pub id: String,
    /// The service's brand name (live `brandName`).
    pub name: String,
}

/// `PublicKeyCredentialUserEntityJSON`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyUser {
    /// The account's WebAuthn user handle (random, kept across resets).
    pub id: String,
    /// The account's login id.
    pub name: String,
    pub display_name: String,
}

/// `PublicKeyCredentialParameters`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasskeyCredentialParameter {
    /// Always `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    /// COSE algorithm: -7 (ES256), -8 (EdDSA), -257 (RS256).
    pub alg: i64,
}

/// `AuthenticatorSelectionCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAuthenticatorSelection {
    /// Always `required` (a discoverable credential).
    pub resident_key: String,
    /// Always `true`.
    pub require_resident_key: bool,
    /// Always `required`.
    pub user_verification: String,
}

/// `PublicKeyCredentialCreationOptionsJSON`: what `navigator.credentials.create()`
/// needs. The challenge answers once, within `timeout` milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCreationOptions {
    pub rp: PasskeyRelyingParty,
    pub user: PasskeyUser,
    pub challenge: String,
    /// ES256, EdDSA, RS256, in that order.
    pub pub_key_cred_params: Vec<PasskeyCredentialParameter>,
    /// Milliseconds the challenge stays valid.
    pub timeout: u32,
    /// The account's passkeys (never registered twice).
    pub exclude_credentials: Vec<PasskeyCredentialDescriptor>,
    pub authenticator_selection: PasskeyAuthenticatorSelection,
    /// Always `none` (synced passkeys are welcome).
    pub attestation: String,
}

/// `POST /admin/account/passkeys/options`: one challenge for both steps of
/// adding a passkey, first the fresh check of an existing one (`stepUp`),
/// then the new one (`creation`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddPasskeyOptionsResponse {
    pub step_up: PasskeyRequestOptions,
    pub creation: PasskeyCreationOptions,
}

// ───────────────────────────── credentials ─────────────────────────────

/// `AuthenticatorAssertionResponseJSON`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAssertionResponse {
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    pub authenticator_data: String,
    pub signature: String,
    /// The account's user handle (a discoverable credential always returns it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_handle: Option<String>,
}

/// `AuthenticationResponseJSON`: `PublicKeyCredential.toJSON()` of
/// `navigator.credentials.get()`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAssertion {
    pub id: String,
    pub raw_id: String,
    /// `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    pub response: PasskeyAssertionResponse,
    /// Ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_extension_results: Option<Value>,
    /// Ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authenticator_attachment: Option<String>,
}

impl std::fmt::Debug for PasskeyAssertion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyAssertion").finish_non_exhaustive()
    }
}

/// `AuthenticatorAttestationResponseJSON` (attestation `none`). The other
/// members browsers add (`transports`, `publicKey`, `publicKeyAlgorithm`,
/// `authenticatorData`) are ignored: the attestation object is verified.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAttestationResponse {
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    pub attestation_object: String,
}

/// `RegistrationResponseJSON`: `PublicKeyCredential.toJSON()` of
/// `navigator.credentials.create()`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRegistration {
    pub id: String,
    pub raw_id: String,
    /// `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    pub response: PasskeyAttestationResponse,
    /// Ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_extension_results: Option<Value>,
    /// Ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authenticator_attachment: Option<String>,
}

impl std::fmt::Debug for PasskeyRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyRegistration")
            .finish_non_exhaustive()
    }
}

// ───────────────────────────── requests ─────────────────────────────

/// `POST /admin/enroll/options`: the account's enrollment words.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnrollOptionsRequest {
    /// The three enrollment words an admin or the server console issued.
    /// Case does not matter; the words may be separated by spaces, `-`, `,`
    /// or `.`.
    pub passphrase: String,
}

// `Debug` hides the words.
impl std::fmt::Debug for EnrollOptionsRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollOptionsRequest")
            .field("passphrase", &Redacted)
            .finish()
    }
}

/// `POST /admin/enroll`: the words again and the new passkey.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnrollRequest {
    /// The same enrollment words as for the options.
    pub passphrase: String,
    pub credential: PasskeyRegistration,
    /// The holder's name for the passkey (1 to 40 characters); without one
    /// the server numbers it ("Passkey 1").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
}

// `Debug` hides the words.
impl std::fmt::Debug for EnrollRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollRequest")
            .field("passphrase", &Redacted)
            .field("nickname", &self.nickname)
            .finish_non_exhaustive()
    }
}

/// `POST /admin/account/passkeys`: the fresh check of an existing passkey
/// and the new one, both answering the challenge of the same options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddPasskeyRequest {
    pub step_up: PasskeyAssertion,
    pub credential: PasskeyRegistration,
    /// The holder's name for the passkey (1 to 40 characters); without one
    /// the server numbers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
}

/// `PATCH /admin/account/passkeys/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenamePasskeyRequest {
    /// 1 to 40 characters after trimming, no control characters.
    pub nickname: String,
}

// ───────────────────────────── staff passkeys ─────────────────────────────

/// One passkey of a staff account: no key material and no device detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPasskeyDto {
    pub id: String,
    pub nickname: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// The last sign-in or fresh check with it; `null` before the first.
    #[schema(required = true, format = DateTime)]
    pub last_used_at: Option<String>,
    /// A synced passkey (backed up by a password manager or platform
    /// account) rather than one bound to a single device.
    pub backed_up: bool,
}

impl StaffPasskeyDto {
    pub fn from_passkey(passkey: &hz_storage::StaffPasskey) -> Self {
        Self {
            id: passkey.id.clone(),
            nickname: passkey.nickname.clone(),
            created_at: rfc3339(passkey.created_at),
            last_used_at: rfc3339_opt(passkey.last_used_at),
            backed_up: passkey.backup_state,
        }
    }
}

/// Input rules of the passkey forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPasskeyLimits {
    /// Characters after trimming; no control characters.
    pub nickname: Bounds,
    /// Passkeys one account may hold (live `staffPasskeysMax`).
    pub max: u32,
}

impl StaffPasskeyLimits {
    pub fn new(max: u32) -> Self {
        use hz_core::staff::{PASSKEY_NICKNAME_MAX, PASSKEY_NICKNAME_MIN};
        Self {
            nickname: Bounds::lengths(PASSKEY_NICKNAME_MIN, PASSKEY_NICKNAME_MAX),
            max,
        }
    }
}

/// `GET /admin/account/passkeys` and `GET /admin/staff/{id}/passkeys`: the
/// account's passkeys, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StaffPasskeyListResponse {
    pub items: Vec<StaffPasskeyDto>,
    pub limits: StaffPasskeyLimits,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn credential_json_keeps_the_webauthn_names_and_never_debug_prints() {
        let assertion: PasskeyAssertion = serde_json::from_value(json!({
            "id": "id-marker",
            "rawId": "id-marker",
            "type": "public-key",
            "response": {
                "clientDataJSON": "client-data-marker",
                "authenticatorData": "auth-data-marker",
                "signature": "signature-marker",
                "userHandle": "handle-marker",
            },
            "clientExtensionResults": {},
        }))
        .unwrap();
        let back = serde_json::to_value(&assertion).unwrap();
        assert_eq!(back["response"]["clientDataJSON"], "client-data-marker");
        assert_eq!(back["rawId"], "id-marker");
        let enroll = EnrollRequest {
            passphrase: "enroll words marker".into(),
            credential: serde_json::from_value(json!({
                "id": "id-marker",
                "rawId": "id-marker",
                "type": "public-key",
                "response": {"clientDataJSON": "c", "attestationObject": "attestation-marker"},
            }))
            .unwrap(),
            nickname: Some("Laptop".into()),
        };
        let options = EnrollOptionsRequest {
            passphrase: "options words marker".into(),
        };
        let printed = format!("{assertion:?} {enroll:?} {options:?} {enroll:#?}");
        for secret in [
            "id-marker",
            "client-data-marker",
            "signature-marker",
            "handle-marker",
            "attestation-marker",
            "enroll words marker",
            "options words marker",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("Laptop"));
        assert_eq!(
            serde_json::to_value(&enroll).unwrap()["credential"]["response"]["attestationObject"],
            "attestation-marker"
        );
    }
}
