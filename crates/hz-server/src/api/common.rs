//! Shared wire shapes: the error envelope and timestamp formatting.

use chrono::{DateTime, SecondsFormat, Utc};
use hz_core::ErrorCode;
use hz_core::settings::FieldError;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `{ "error": { "code": "…", "fields": [...]?, "message": "…"? } }` — every non-2xx JSON body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ErrorDetail {
    /// Stable error code; clients render the `error.<CODE>` locale key.
    pub code: ErrorCode,
    /// Present for `VALIDATION_FAILED` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<FieldError>>,
    /// The server's `error.<CODE>` text in the request's locale. Present only
    /// for a code that older clients cannot know (`CLIENT_UPDATE_REQUIRED`).
    /// The 46Hz clients render their own locale key (or, for a code they do
    /// not know, a text chosen by the HTTP status) and do not show this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// RFC 3339 UTC with milliseconds (`2026-11-02T03:04:05.123Z`).
pub fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn rfc3339_opt(at: Option<DateTime<Utc>>) -> Option<String> {
    at.map(rfc3339)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn timestamps_always_carry_milliseconds() {
        let at = Utc.with_ymd_and_hms(2026, 11, 2, 3, 4, 5).unwrap();
        assert_eq!(rfc3339(at), "2026-11-02T03:04:05.000Z");
        assert_eq!(rfc3339_opt(None), None);
    }
}
