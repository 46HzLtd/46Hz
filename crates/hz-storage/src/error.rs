//! Storage errors and their mapping onto stable API error codes.

use hz_core::ErrorCode;
use hz_core::lease::ClaimError;

pub type StorageResult<T> = Result<T, StorageError>;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("record not found")]
    NotFound,
    #[error("operation not permitted for this user")]
    Forbidden,
    #[error("draft letter not found")]
    DraftNotFound,
    /// The letter's content is masked (`hz_core::routing::should_mask_letter_content`),
    /// so it takes no passage comments or resonance expansion (`409 LETTER_MASKED`).
    #[error("letter content is masked")]
    LetterMasked,
    /// The author already holds `commentMaxPerUser` passage comments on the
    /// letter (`409 COMMENT_LIMIT_REACHED`).
    #[error("the author holds the most comments allowed on this letter")]
    CommentLimitReached,
    #[error(transparent)]
    Claim(#[from] ClaimError),
    #[error("an active reply lease is required")]
    LeaseRequired,
    /// The responder already holds `claimMaxActivePerResponder` active leases
    /// on other letters (`409 CONFLICT`, field `claim` / `too_many_active`).
    #[error("too many active reply leases")]
    TooManyActiveClaims,
    #[error("invalid status transition {from} -> {to}")]
    InvalidTransition { from: String, to: String },
    #[error("feedback already submitted")]
    FeedbackExists,
    /// Another staff account already has this login id (`409 LOGIN_ID_TAKEN`).
    #[error("the staff login id is taken")]
    LoginIdTaken,
    /// Another staff account already holds this passphrase digest: the
    /// caller generates other words and tries again (never shown to a
    /// client unless every try collides).
    #[error("the staff passphrase digest is taken")]
    PassphraseTaken,
    /// The enrollment words are not (or no longer) those of an ACTIVE
    /// account: used up, replaced by a reset, or the account was disabled
    /// meanwhile (`401 INVALID_CREDENTIALS`, the same answer as unknown
    /// words).
    #[error("the enrollment words do not enroll this account")]
    EnrollmentRefused,
    /// The enrollment words were right but expired (`401 ENROLLMENT_EXPIRED`).
    #[error("the enrollment words have expired")]
    EnrollmentExpired,
    /// A passkey with this credential id is already stored (`409 CONFLICT`).
    #[error("the passkey credential id is taken")]
    PasskeyTaken,
    /// The account already holds `staffPasskeysMax` passkeys
    /// (`409 PASSKEY_LIMIT_REACHED`).
    #[error("the account holds the most passkeys allowed")]
    PasskeyLimitReached,
    /// The holder tried to remove their own last passkey (`409 LAST_PASSKEY`).
    #[error("the last passkey of an account cannot be removed by its holder")]
    LastPasskey,
    /// The passkey of a fresh check is gone, not the account's, or its
    /// counter went back since the check (`400 PASSKEY_REFUSED`).
    #[error("the passkey check no longer holds")]
    PasskeyRefused,
    /// The change would leave no ACTIVE ADMIN account (`409 LAST_ADMIN`).
    #[error("the last active admin cannot be demoted, disabled or reset")]
    LastAdmin,
    /// An admin changing their own role or status, or resetting themselves
    /// (`409 SELF_CHANGE_REFUSED`).
    #[error("staff cannot change their own role or status")]
    SelfChangeRefused,
    #[error("unique constraint violated: {0}")]
    Conflict(String),
    #[error("invalid input: {field}")]
    Validation { field: String, code: String },
    #[error("database error: {0}")]
    Database(String),
    #[error("corrupt row: {0}")]
    Corrupt(String),
}

impl StorageError {
    pub fn code(&self) -> ErrorCode {
        match self {
            StorageError::NotFound => ErrorCode::NotFound,
            StorageError::Forbidden => ErrorCode::Forbidden,
            StorageError::DraftNotFound => ErrorCode::DraftNotFound,
            StorageError::LetterMasked => ErrorCode::LetterMasked,
            StorageError::CommentLimitReached => ErrorCode::CommentLimitReached,
            StorageError::Claim(e) => ErrorCode::from(*e),
            StorageError::LeaseRequired => ErrorCode::LeaseRequired,
            StorageError::TooManyActiveClaims => ErrorCode::Conflict,
            StorageError::InvalidTransition { .. } => ErrorCode::InvalidTransition,
            StorageError::FeedbackExists => ErrorCode::FeedbackExists,
            StorageError::LoginIdTaken => ErrorCode::LoginIdTaken,
            StorageError::PassphraseTaken => ErrorCode::Conflict,
            StorageError::EnrollmentRefused => ErrorCode::InvalidCredentials,
            StorageError::EnrollmentExpired => ErrorCode::EnrollmentExpired,
            StorageError::PasskeyTaken => ErrorCode::Conflict,
            StorageError::PasskeyLimitReached => ErrorCode::PasskeyLimitReached,
            StorageError::LastPasskey => ErrorCode::LastPasskey,
            StorageError::PasskeyRefused => ErrorCode::PasskeyRefused,
            StorageError::LastAdmin => ErrorCode::LastAdmin,
            StorageError::SelfChangeRefused => ErrorCode::SelfChangeRefused,
            StorageError::Conflict(_) => ErrorCode::Conflict,
            StorageError::Validation { .. } => ErrorCode::ValidationFailed,
            StorageError::Database(_) | StorageError::Corrupt(_) => ErrorCode::Internal,
        }
    }

    pub fn validation(field: &str, code: &str) -> Self {
        StorageError::Validation {
            field: field.to_owned(),
            code: code.to_owned(),
        }
    }
}
