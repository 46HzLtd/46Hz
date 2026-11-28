//! Text length rules (UTF-16 code units after trimming, zod parity), the only
//! copy of these numbers. Published to clients by `GET /api/v1/config/public`
//! (`validation`, the `Default` of [`ConfigValidation`]). The OpenAPI document
//! carries the same values as the `ConfigValidation` property defaults, from
//! which the contract generator emits the client fallbacks
//! (`ConfigValidationDefaults` in the web types, `ConfigValidation.Defaults` in
//! the MAUI models).
//!
//! [`ConfigValidation`]: super::config::ConfigValidation

/// Letter draft (`POST /letters/preview` `rawText`).
pub const LETTER_MIN: usize = 40;
pub const LETTER_MAX: usize = 4000;
/// Reviewed letter (`POST /letters` `processedText`).
pub const REVIEW_MIN: usize = 20;
pub const REVIEW_MAX: usize = 4000;
/// Replies (`rawText`, `coachedText`, coaching `replyText`).
pub const REPLY_MIN: usize = 20;
pub const REPLY_MAX: usize = 3000;
/// Passage comments.
pub const COMMENT_MAX: usize = 1000;
pub const SELECTED_TEXT_MAX: usize = 500;
/// Feedback report reason.
pub const REPORT_REASON_MAX: usize = 800;
/// Staff `reason` of a moderation, risk override or suspension.
pub const STAFF_REASON_MAX: usize = 800;
