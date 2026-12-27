//! Domain-level errors and the stable machine-readable API error vocabulary.
//!
//! Clients never display server text: they map `ErrorCode` to a locale key
//! (`error.<code>` in `shared/locales/*.json`).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    #[error("invalid {kind} value: {value}")]
    InvalidEnum { kind: &'static str, value: String },
    #[error("validation failed on {field}: {code}")]
    Validation { field: String, code: String },
}

macro_rules! error_codes {
    ($($variant:ident => $wire:literal, $status:literal;)+) => {
        /// Stable UPPER_SNAKE error codes returned as `{ "error": { "code": ... } }`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
        pub enum ErrorCode {
            $(#[serde(rename = $wire)] $variant,)+
        }

        impl ErrorCode {
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $(ErrorCode::$variant => $wire,)+ }
            }

            /// HTTP status the server pairs with this code.
            pub const fn http_status(self) -> u16 {
                match self { $(ErrorCode::$variant => $status,)+ }
            }

            /// Locale key clients render for this code.
            pub fn locale_key(self) -> String {
                format!("error.{}", self.as_str())
            }
        }
    };
}

error_codes! {
    BadRequest => "BAD_REQUEST", 400;
    ValidationFailed => "VALIDATION_FAILED", 422;
    Unauthenticated => "UNAUTHENTICATED", 401;
    Forbidden => "FORBIDDEN", 403;
    Suspended => "SUSPENDED", 403;
    // Onboarding with the age band `UNDER_14`: no account is created and
    // nothing is stored. Clients show the support screen and the youth line
    // themselves, without the server; this is the answer to one that asked
    // anyway.
    Under14 => "UNDER_14", 403;
    NotFound => "NOT_FOUND", 404;
    Conflict => "CONFLICT", 409;
    RateLimited => "RATE_LIMITED", 429;
    InvalidCode => "INVALID_CODE", 401;
    EmptyCode => "EMPTY_CODE", 400;
    // Only the answer to a retired `{passcode}` login body (an app or page
    // from before personal staff accounts).
    InvalidPasscode => "INVALID_PASSCODE", 401;
    // Staff sign-in or word rotation refused: unknown or replaced words,
    // a disabled account, a development account in production (one answer for
    // all, so none is revealed).
    InvalidCredentials => "INVALID_CREDENTIALS", 401;
    // Newly issued unused words were right but older than
    // `staffEnrollmentDays`: an admin or the server console issues new ones.
    EnrollmentExpired => "ENROLLMENT_EXPIRED", 401;
    // The six digits of the authenticator app were wrong, too old or already
    // used (staff sign-in, unlocking the console, replacing the app).
    StaffCodeInvalid => "STAFF_CODE_INVALID", 401;
    // The second step of a staff sign-in came too late (five minutes after
    // the words), or the account changed in between: start with the words
    // again.
    StaffSignInExpired => "STAFF_SIGN_IN_EXPIRED", 401;
    // The six digits alone sign nobody in here now: the operator asks for the
    // three words as well (`staffCodeAlone`), or too many wrong codes came
    // from this connection. The code was not looked at.
    StaffWordsRequired => "STAFF_WORDS_REQUIRED", 401;
    // The console was left alone for `staffIdleLockMinutes`: the session is
    // still there and opens again with the code of the authenticator app.
    StaffLocked => "STAFF_LOCKED", 423;
    LoginIdTaken => "LOGIN_ID_TAKEN", 409;
    // The change would leave no ACTIVE ADMIN account.
    LastAdmin => "LAST_ADMIN", 409;
    // An admin may not change their own role or status, nor reset themselves.
    SelfChangeRefused => "SELF_CHANGE_REFUSED", 409;
    CannotReplyOwnLetter => "CANNOT_REPLY_OWN_LETTER", 403;
    // Someone who said they are 14 to 17 may not claim or answer letters of
    // the peer pool: counselors answer their own letters. Sent with its
    // localized `message` (clients older than this code cannot render it).
    MinorPeerReply => "MINOR_PEER_REPLY", 403;
    IneligibleLetter => "INELIGIBLE_LETTER", 409;
    AlreadyReplied => "ALREADY_REPLIED", 409;
    ResonanceLimitReached => "RESONANCE_LIMIT_REACHED", 409;
    LockedByAnother => "LOCKED_BY_ANOTHER", 423;
    LeaseRequired => "LEASE_REQUIRED", 409;
    InvalidTransition => "INVALID_TRANSITION", 409;
    AlreadyExpanded => "ALREADY_EXPANDED", 409;
    LetterMasked => "LETTER_MASKED", 409;
    CommentLimitReached => "COMMENT_LIMIT_REACHED", 409;
    CommentCrisisSignal => "COMMENT_CRISIS_SIGNAL", 422;
    CommentBlocked => "COMMENT_BLOCKED", 422;
    // Preview rejected as spam (offline repetitive/promotional heuristic,
    // recent duplicate, or AI spam signal; never used when crisis risk is
    // HIGH or BLOCKED). Clients keep the writer's original text intact and
    // copy it to the clipboard while explaining the reason in `fields`.
    SpamDetected => "SPAM_DETECTED", 422;
    // Peer reply pool paused because the account's internal safety trust
    // score fell below `trustReplyBlockThreshold`. Own letters, inbox and
    // EXIT support remain available.
    TrustRestricted => "TRUST_RESTRICTED", 403;
    // The consent to the processing of sensitive information changed and the
    // person has not agreed to the new wording yet
    // (`REQUIRED_CONSENT_VERSION`). Reading, deleting, reporting and support
    // stay open. An app older than this code shows its general error only, so
    // the apps that can ask have to reach people before a server requires it.
    ConsentRequired => "CONSENT_REQUIRED", 403;
    DraftNotFound => "DRAFT_NOT_FOUND", 404;
    FeedbackExists => "FEEDBACK_EXISTS", 409;
    AiUnavailable => "AI_UNAVAILABLE", 503;
    Internal => "INTERNAL", 500;
    // A request shaped by an app built before a field became required, which
    // that app can never send (today: onboarding without the
    // sensitive-information consent, API schema 10): the person must update
    // the app. 422, the status that request always had (426 means a protocol
    // upgrade and needs an `Upgrade` header). A build that predates this code
    // falls back on the status (its generic "couldn't understand" text) and
    // never reads `message`; the body still carries the server's localized
    // words there for clients that do (third-party clients, curl).
    ClientUpdateRequired => "CLIENT_UPDATE_REQUIRED", 422;
}

impl From<crate::lease::ClaimError> for ErrorCode {
    fn from(value: crate::lease::ClaimError) -> Self {
        use crate::lease::ClaimError as C;
        match value {
            C::NotFound => ErrorCode::NotFound,
            C::CannotReplyOwnLetter => ErrorCode::CannotReplyOwnLetter,
            C::MinorResponder => ErrorCode::MinorPeerReply,
            C::IneligibleLetter => ErrorCode::IneligibleLetter,
            C::AlreadyReplied => ErrorCode::AlreadyReplied,
            C::ResonanceLimitReached => ErrorCode::ResonanceLimitReached,
            C::LockedByAnother => ErrorCode::LockedByAnother,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_serialize_as_wire_strings() {
        assert_eq!(
            serde_json::to_string(&ErrorCode::LockedByAnother).unwrap(),
            "\"LOCKED_BY_ANOTHER\""
        );
        assert_eq!(ErrorCode::RateLimited.http_status(), 429);
        assert_eq!(ErrorCode::Under14.as_str(), "UNDER_14");
        assert_eq!(ErrorCode::Under14.http_status(), 403);
        assert_eq!(ErrorCode::Under14.locale_key(), "error.UNDER_14");
        assert_eq!(
            ErrorCode::ClientUpdateRequired.as_str(),
            "CLIENT_UPDATE_REQUIRED"
        );
        assert_eq!(ErrorCode::ClientUpdateRequired.http_status(), 422);
        assert_eq!(
            ErrorCode::Unauthenticated.locale_key(),
            "error.UNAUTHENTICATED"
        );
        // The codes of the retired passkeys and of the first, optional
        // authenticator step are gone (the present one answers 202).
        for gone in [
            "OTP_REQUIRED",
            "PASSKEY_REFUSED",
            "PASSKEY_LIMIT_REACHED",
            "LAST_PASSKEY",
        ] {
            assert!(!ErrorCode::ALL.iter().any(|c| c.as_str() == gone), "{gone}");
        }
        for (code, wire, status) in [
            (ErrorCode::InvalidCredentials, "INVALID_CREDENTIALS", 401),
            (ErrorCode::EnrollmentExpired, "ENROLLMENT_EXPIRED", 401),
            (ErrorCode::StaffCodeInvalid, "STAFF_CODE_INVALID", 401),
            (ErrorCode::StaffSignInExpired, "STAFF_SIGN_IN_EXPIRED", 401),
            (ErrorCode::StaffWordsRequired, "STAFF_WORDS_REQUIRED", 401),
            (ErrorCode::StaffLocked, "STAFF_LOCKED", 423),
            (ErrorCode::MinorPeerReply, "MINOR_PEER_REPLY", 403),
            (ErrorCode::SpamDetected, "SPAM_DETECTED", 422),
            (ErrorCode::TrustRestricted, "TRUST_RESTRICTED", 403),
            (ErrorCode::ConsentRequired, "CONSENT_REQUIRED", 403),
        ] {
            assert_eq!((code.as_str(), code.http_status()), (wire, status));
        }
    }

    #[test]
    fn every_code_has_a_locale_key_in_all_locales() {
        let missing: Vec<_> = ErrorCode::ALL
            .iter()
            .map(|c| c.locale_key())
            .filter(|k| !crate::i18n::has_key(k))
            .collect();
        assert!(missing.is_empty(), "missing locale keys: {missing:?}");
    }

    #[test]
    fn claim_errors_map_to_matching_codes() {
        for e in [
            crate::lease::ClaimError::LockedByAnother,
            crate::lease::ClaimError::ResonanceLimitReached,
            crate::lease::ClaimError::AlreadyReplied,
            crate::lease::ClaimError::MinorResponder,
        ] {
            assert_eq!(ErrorCode::from(e).as_str(), e.code());
        }
    }
}
