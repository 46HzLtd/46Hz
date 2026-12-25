//! Shared wire shapes: the error envelope and timestamp formatting.

use chrono::{DateTime, SecondsFormat, Utc};
use hz_core::ErrorCode;
use hz_core::settings::FieldError;
use hz_core::text::unix_lines;
use serde::{Deserialize, Serialize, Serializer};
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

/// Serializes a person's text with `\n` line ends. What the Windows app sent
/// before the intake did that (`Fields::opt_string`) is stored with `\r`; it
/// stays as it was sealed and hashed, and is only shown with its lines.
pub fn text_lines<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&unix_lines(text))
}

/// [`text_lines`] for a text that may be hidden (`null`).
pub fn opt_text_lines<S: Serializer>(
    text: &Option<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match text {
        Some(text) => text_lines(text, serializer),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn stored_text_is_shown_with_its_lines() {
        #[derive(Serialize)]
        struct Shown {
            #[serde(serialize_with = "text_lines")]
            text: String,
            #[serde(serialize_with = "opt_text_lines")]
            kept: Option<String>,
            #[serde(serialize_with = "opt_text_lines")]
            hidden: Option<String>,
        }
        let shown = Shown {
            text: "one\rtwo".into(),
            kept: Some("one\r\ntwo".into()),
            hidden: None,
        };
        assert_eq!(
            serde_json::to_value(shown).unwrap(),
            serde_json::json!({ "text": "one\ntwo", "kept": "one\ntwo", "hidden": null })
        );
    }

    #[test]
    fn timestamps_always_carry_milliseconds() {
        let at = Utc.with_ymd_and_hms(2026, 11, 2, 3, 4, 5).unwrap();
        assert_eq!(rfc3339(at), "2026-11-02T03:04:05.000Z");
        assert_eq!(rfc3339_opt(None), None);
    }
}
