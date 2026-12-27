//! The authenticator app of a staff account (RFC 6238, [`hz_core::totp`]):
//! the second step of every staff sign-in, and what opens a console that
//! locked itself.
//!
//! - **Secret at rest**: AES-256-GCM (`enc:v1:<base64>`), bound to the
//!   account, under a key derived from `HZ_SESSION_SECRET`
//!   ([`StaffCrypto::seal_authenticator`]). Rotating that secret makes the
//!   three words unmatchable as well, so a reset is due for every account
//!   either way, and a reset takes the app away.
//! - **Ticket**: what the first step answers and the second one brings back
//!   ([`StaffTicket`]), encrypted, so it says nothing to the page that holds
//!   it. A new app's secret travels only there until its first right code:
//!   nothing is stored for a sign-in nobody finished.
//! - **Codes**: each works once ([`check_code`] refuses the step of the last
//!   accepted one and everything before it; storage checks again inside the
//!   write). Tries are budgeted per account, wrong ones for a whole day.
//!
//! A development account (`dev_seeded`, public words, never in production)
//! has no app and is never asked.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, TimeZone, Utc};
use hz_core::ErrorCode;
use hz_core::totp::{self, TotpSecret};
use hz_storage::{StaffAccount, StaffPassphrase};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::StaffCrypto;
use crate::api::admin::{AuthenticatorEnrollment, StaffCodeStepResponse};
use crate::api::rfc3339;
use crate::error::{ApiError, ApiResult};
use crate::rate_limit::{RateRule, keys};
use crate::secrets::{CipherError, open_blob, seal_blob};
use crate::state::AppState;

/// How long the first step waits for the code of an app the holder has.
const CODE_TICKET_MINUTES: i64 = 5;
/// How long it waits while they still have to set the app up.
const ENROLLMENT_TICKET_MINUTES: i64 = 15;

/// Wrong codes one account may collect in [`WRONG_CODES_WINDOW_SECONDS`], as
/// a multiple of the per-window budget of the same rule
/// (`adminLoginMaxRequests`). Someone who learned the three words has three
/// chances in a million per try: without this the short window alone would
/// allow well over a thousand tries a day.
const WRONG_CODES_FACTOR: u32 = 4;
const WRONG_CODES_WINDOW_SECONDS: u32 = 24 * 60 * 60;

const SECRET_PREFIX: &str = "enc:v1:";
const TICKET_AAD: &[u8] = b"46hz:staff:ticket:v1";

fn secret_aad(account_id: &str) -> Vec<u8> {
    format!("46hz:staff:authenticator:v1:{account_id}").into_bytes()
}

/// What a ticket may be redeemed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TicketPurpose {
    /// `POST /admin/login/code`: the three words were right.
    SignIn,
    /// `POST /admin/account/authenticator/confirm`: the code of the app being
    /// replaced was right.
    ReplaceApp,
}

/// What the first of two steps established. `Debug` shows no secret.
#[derive(Clone, PartialEq, Eq)]
pub struct StaffTicket {
    pub purpose: TicketPurpose,
    pub account_id: String,
    /// The account's version when the first step read it: anything that
    /// changes the account in between ends the ticket.
    pub credential_version: i64,
    pub expires_at: DateTime<Utc>,
    /// The app to register with the first right code; `None` when the
    /// account has one, whose code is asked for.
    pub new_app: Option<TotpSecret>,
    /// The words' digest at the configured cost, when the stored one is
    /// older: written with the sign-in.
    pub upgraded_passphrase: Option<StaffPassphrase>,
}

impl std::fmt::Debug for StaffTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffTicket")
            .field("purpose", &self.purpose)
            .field("account_id", &self.account_id)
            .field("expires_at", &self.expires_at)
            .field("new_app", &self.new_app.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct TicketWire {
    purpose: TicketPurpose,
    account_id: String,
    credential_version: i64,
    expires_ms: i64,
    new_app: Option<String>,
    upgraded: Option<(String, u32)>,
}

impl StaffCrypto {
    /// The secret of an account's app as storage keeps it.
    pub fn seal_authenticator(&self, account_id: &str, secret: &TotpSecret) -> String {
        let blob = seal_blob(
            &self.authenticator_key,
            &secret_aad(account_id),
            secret.expose(),
        );
        format!("{SECRET_PREFIX}{}", STANDARD.encode(blob))
    }

    /// Inverse of [`Self::seal_authenticator`].
    pub fn open_authenticator(
        &self,
        account_id: &str,
        sealed: &str,
    ) -> Result<TotpSecret, CipherError> {
        let encoded = sealed
            .strip_prefix(SECRET_PREFIX)
            .ok_or(CipherError::NotEncrypted)?;
        let blob = STANDARD
            .decode(encoded)
            .map_err(|_| CipherError::Malformed)?;
        let secret = open_blob(&self.authenticator_key, &secret_aad(account_id), &blob)?;
        TotpSecret::from_bytes(&secret).ok_or(CipherError::Malformed)
    }

    /// The opaque text of `ticket`.
    pub fn seal_ticket(&self, ticket: &StaffTicket) -> String {
        let wire = TicketWire {
            purpose: ticket.purpose,
            account_id: ticket.account_id.clone(),
            credential_version: ticket.credential_version,
            expires_ms: ticket.expires_at.timestamp_millis(),
            new_app: ticket.new_app.as_ref().map(|s| STANDARD.encode(s.expose())),
            upgraded: ticket
                .upgraded_passphrase
                .as_ref()
                .map(|p| (p.digest.clone(), p.iterations)),
        };
        let plain =
            Zeroizing::new(serde_json::to_vec(&wire).expect("a ticket always serializes to JSON"));
        URL_SAFE_NO_PAD.encode(seal_blob(&self.ticket_key, TICKET_AAD, &plain))
    }

    /// The ticket behind `sealed`, when this server issued it for `purpose`
    /// and it has not expired at `now`.
    pub fn open_ticket(
        &self,
        sealed: &str,
        purpose: TicketPurpose,
        now: DateTime<Utc>,
    ) -> Option<StaffTicket> {
        let blob = URL_SAFE_NO_PAD.decode(sealed).ok()?;
        let plain = open_blob(&self.ticket_key, TICKET_AAD, &blob).ok()?;
        let wire: TicketWire = serde_json::from_slice(&plain).ok()?;
        let expires_at = Utc.timestamp_millis_opt(wire.expires_ms).single()?;
        if wire.purpose != purpose || expires_at <= now {
            return None;
        }
        let new_app = match wire.new_app {
            Some(encoded) => {
                let bytes = Zeroizing::new(STANDARD.decode(encoded).ok()?);
                Some(TotpSecret::from_bytes(&bytes)?)
            }
            None => None,
        };
        Some(StaffTicket {
            purpose: wire.purpose,
            account_id: wire.account_id,
            credential_version: wire.credential_version,
            expires_at,
            new_app,
            upgraded_passphrase: wire
                .upgraded
                .map(|(digest, iterations)| StaffPassphrase { digest, iterations }),
        })
    }
}

/// The modules of the QR code of `text`, one string of `0` (light) and `1`
/// (dark) per row, without the quiet zone around it. The page draws them as
/// shapes, so no markup or image comes from the server. Empty when the text
/// does not fit any QR code: the key is shown beside it either way.
pub fn qr_rows(text: &str) -> Vec<String> {
    let Ok(qr) = QrCode::encode_text(text, QrCodeEcc::Medium) else {
        return Vec::new();
    };
    (0..qr.size())
        .map(|y| {
            (0..qr.size())
                .map(|x| if qr.get_module(x, y) { '1' } else { '0' })
                .collect()
        })
        .collect()
}

/// What a holder needs to put `secret` into their app. The entry is named
/// after the service (`brandName`) and the account's handle.
fn enrollment(
    state: &AppState,
    account: &StaffAccount,
    secret: &TotpSecret,
) -> AuthenticatorEnrollment {
    let issuer = state.settings().brand_name;
    let otpauth_uri = totp::otpauth_uri(secret, &issuer, &account.login_id);
    AuthenticatorEnrollment {
        secret: secret.base32(),
        qr_rows: qr_rows(&otpauth_uri),
        otpauth_uri,
        issuer,
        account_name: account.login_id.clone(),
    }
}

/// Issues the ticket of the second step and says what the holder does next:
/// type the code of the app they have, or register one first (`new_app`).
pub fn code_step(
    state: &AppState,
    account: &StaffAccount,
    purpose: TicketPurpose,
    new_app: Option<TotpSecret>,
    upgraded_passphrase: Option<StaffPassphrase>,
) -> StaffCodeStepResponse {
    let minutes = if new_app.is_some() {
        ENROLLMENT_TICKET_MINUTES
    } else {
        CODE_TICKET_MINUTES
    };
    let expires_at = state.now() + Duration::minutes(minutes);
    let enrollment = new_app.as_ref().map(|s| enrollment(state, account, s));
    let ticket = StaffTicket {
        purpose,
        account_id: account.id.clone(),
        credential_version: account.credential_version,
        expires_at,
        new_app,
        upgraded_passphrase,
    };
    StaffCodeStepResponse {
        ticket: state.staff_crypto.seal_ticket(&ticket),
        expires_at: rfc3339(expires_at),
        enrollment,
    }
}

/// The app `account` has: its secret and the step of its last accepted code.
/// A secret that does not open (a database moved to a server with another
/// `HZ_SESSION_SECRET`) is an operator's problem, not a wrong code.
pub fn registered_app(
    state: &AppState,
    account: &StaffAccount,
) -> ApiResult<Option<(TotpSecret, i64)>> {
    let Some(app) = &account.authenticator else {
        return Ok(None);
    };
    match state
        .staff_crypto
        .open_authenticator(&account.id, &app.secret)
    {
        Ok(secret) => Ok(Some((secret, app.last_step))),
        Err(error) => {
            tracing::error!(
                account = %account.id,
                %error,
                "the stored authenticator secret of a staff account does not open: reset the account"
            );
            Err(ApiError::internal())
        }
    }
}

/// One try at a code of `account`: its budgets first
/// (`staff_code:<account>` for tries, `staff_code_wrong:<account>` for the
/// wrong ones of a day), then the code itself. Answers the step for storage
/// to use up. The budgets belong to the credential version, so a reset gives
/// the holder fresh ones at once.
pub fn check_code(
    state: &AppState,
    account: &StaffAccount,
    secret: &TotpSecret,
    typed: &str,
    after: Option<i64>,
) -> ApiResult<i64> {
    let settings = state.settings();
    let (max, _) = RateRule::AdminLogin.limits(&settings);
    let wrong = keys::staff_code_wrong(&account.id, account.credential_version);
    let budget = max.saturating_mul(WRONG_CODES_FACTOR);
    if let Some(refused) = state
        .rate_limiter
        .refusal(&wrong, budget, WRONG_CODES_WINDOW_SECONDS)
    {
        return Err(ApiError::rate_limited(refused.retry_after_secs()));
    }
    state.rate_limiter.enforce(
        &keys::staff_code(&account.id, account.credential_version),
        RateRule::AdminLogin,
        &settings,
    )?;
    match totp::matching_step(secret, typed, state.now(), after) {
        Some(step) => Ok(step),
        None => {
            state
                .rate_limiter
                .check(&wrong, budget, WRONG_CODES_WINDOW_SECONDS);
            Err(ErrorCode::StaffCodeInvalid.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    fn crypto(secret: &[u8]) -> StaffCrypto {
        StaffCrypto::new(secret, NonZeroU32::new(1_000).unwrap())
    }

    fn now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_800_000_000, 0).single().unwrap()
    }

    #[test]
    fn a_sealed_secret_opens_only_for_its_account_and_key() {
        let ours = crypto(b"46hz-test-only-session-secret-000000001");
        let secret = TotpSecret::generate();
        let sealed = ours.seal_authenticator("a-1", &secret);
        assert!(sealed.starts_with(SECRET_PREFIX), "{sealed}");
        assert!(!sealed.contains(&secret.base32()));
        assert_ne!(sealed, ours.seal_authenticator("a-1", &secret), "nonce");
        assert_eq!(ours.open_authenticator("a-1", &sealed), Ok(secret));
        assert_eq!(
            ours.open_authenticator("a-2", &sealed),
            Err(CipherError::Authentication)
        );
        assert_eq!(
            crypto(b"46hz-test-only-session-secret-000000002").open_authenticator("a-1", &sealed),
            Err(CipherError::Authentication)
        );
        assert_eq!(
            ours.open_authenticator("a-1", "plain"),
            Err(CipherError::NotEncrypted)
        );
        assert_eq!(
            ours.open_authenticator("a-1", "enc:v1:AAAA"),
            Err(CipherError::Malformed)
        );
    }

    #[test]
    fn a_ticket_works_for_its_purpose_until_it_expires() {
        let ours = crypto(b"46hz-test-only-session-secret-000000001");
        let ticket = StaffTicket {
            purpose: TicketPurpose::SignIn,
            account_id: "a-1".into(),
            credential_version: 3,
            expires_at: now() + Duration::minutes(5),
            new_app: Some(TotpSecret::generate()),
            upgraded_passphrase: Some(StaffPassphrase {
                digest: "digest".into(),
                iterations: 600_000,
            }),
        };
        let sealed = ours.seal_ticket(&ticket);
        let open = |purpose, at| ours.open_ticket(&sealed, purpose, at);
        assert_eq!(open(TicketPurpose::SignIn, now()), Some(ticket.clone()));
        assert_eq!(open(TicketPurpose::ReplaceApp, now()), None);
        assert_eq!(open(TicketPurpose::SignIn, ticket.expires_at), None);
        let theirs = crypto(b"46hz-test-only-session-secret-000000002");
        assert_eq!(
            theirs.open_ticket(&sealed, TicketPurpose::SignIn, now()),
            None
        );
        let mut forged = sealed.clone().into_bytes();
        forged[20] ^= 1;
        let forged = String::from_utf8(forged).unwrap();
        assert_eq!(
            ours.open_ticket(&forged, TicketPurpose::SignIn, now()),
            None
        );
        assert_eq!(ours.open_ticket("", TicketPurpose::SignIn, now()), None);
        // Neither its text nor its Debug says whose it is or what it holds.
        let base32 = ticket.new_app.as_ref().unwrap().base32();
        assert!(!sealed.contains("a-1") && !format!("{ticket:?}").contains(&base32));
    }

    #[test]
    fn a_qr_code_is_a_square_of_modules_with_its_three_finders() {
        let rows = qr_rows("otpauth://totp/46Hz:admin?secret=JBSWY3DPEHPK3PXP&issuer=46Hz");
        let size = rows.len();
        assert!(size >= 21 && (size - 17).is_multiple_of(4), "{size}");
        assert!(rows.iter().all(|r| r.len() == size));
        assert!(
            rows.iter()
                .all(|r| r.bytes().all(|b| matches!(b, b'0' | b'1')))
        );
        let finder = [
            "1111111", "1000001", "1011101", "1011101", "1011101", "1000001", "1111111",
        ];
        for (i, line) in finder.iter().enumerate() {
            assert_eq!(&rows[i][..7], *line, "top left");
            assert_eq!(&rows[i][size - 7..], *line, "top right");
            assert_eq!(&rows[size - 7 + i][..7], *line, "bottom left");
        }
        assert!(qr_rows(&"x".repeat(5_000)).is_empty());
    }
}
