//! The API error envelope (contract §5):
//! `{"error":{"code":"VALIDATION_FAILED","fields":[{"field":"rawText","code":"length_40_4000"}]}}`.
//!
//! The HTTP status always comes from [`ErrorCode::http_status`]. Clients
//! render the `error.<CODE>` locale key; the only prose a body carries is the
//! optional `message` of [`ApiError::localized`], the shared-locale text of
//! a code that the client may not know yet (`CLIENT_UPDATE_REQUIRED`).

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hz_core::ErrorCode;
use hz_core::i18n;
use hz_core::settings::FieldError;
use hz_storage::StorageError;
use serde::Serialize;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: ErrorCode,
    /// Only for `VALIDATION_FAILED` (and conflicts such as
    /// `claim` / `too_many_active`).
    pub fields: Vec<FieldError>,
    /// `Retry-After` seconds for `RATE_LIMITED`.
    pub retry_after: Option<u64>,
    /// `error.<CODE>` in the request's locale, for a client that cannot know
    /// the code (see [`ApiError::localized`]).
    pub message: Option<String>,
}

impl ApiError {
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            fields: Vec::new(),
            retry_after: None,
            message: None,
        }
    }

    pub fn with_fields(code: ErrorCode, fields: Vec<FieldError>) -> Self {
        Self {
            code,
            fields,
            retry_after: None,
            message: None,
        }
    }

    /// `code` with its `error.<CODE>` text from the shared locales in
    /// `locale` as `message`. Only for a code that clients built before it
    /// cannot render themselves; today no 46Hz client reads `message` (an
    /// old one falls back on the HTTP status, a current one renders its own
    /// key), so it serves third-party clients and any later build that shows
    /// it for an unknown code.
    pub fn localized(code: ErrorCode, locale: &str) -> Self {
        Self {
            message: Some(i18n::t(locale, &code.locale_key())),
            ..Self::new(code)
        }
    }

    /// `422 VALIDATION_FAILED` with the given field errors.
    pub fn validation(fields: Vec<FieldError>) -> Self {
        Self::with_fields(ErrorCode::ValidationFailed, fields)
    }

    /// `422 VALIDATION_FAILED` for one field.
    pub fn field(field: &str, code: &str) -> Self {
        Self::validation(vec![FieldError::new(field, code)])
    }

    /// `429 RATE_LIMITED` + `Retry-After` (at least 1 second).
    pub fn rate_limited(retry_after_secs: u64) -> Self {
        Self {
            retry_after: Some(retry_after_secs.max(1)),
            ..Self::new(ErrorCode::RateLimited)
        }
    }

    pub fn bad_request() -> Self {
        Self::new(ErrorCode::BadRequest)
    }

    pub fn unauthenticated() -> Self {
        Self::new(ErrorCode::Unauthenticated)
    }

    pub fn forbidden() -> Self {
        Self::new(ErrorCode::Forbidden)
    }

    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound)
    }

    pub fn internal() -> Self {
        Self::new(ErrorCode::Internal)
    }

    pub fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl From<ErrorCode> for ApiError {
    fn from(code: ErrorCode) -> Self {
        Self::new(code)
    }
}

impl From<StorageError> for ApiError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::Validation { field, code } => Self::field(&field, &code),
            StorageError::TooManyActiveClaims => Self::with_fields(
                ErrorCode::Conflict,
                vec![FieldError::new("claim", "too_many_active")],
            ),
            StorageError::Database(_) | StorageError::Corrupt(_) => {
                // Driver messages carry no request data; never echo them to clients.
                tracing::error!(error = %err, "storage failure");
                Self::internal()
            }
            other => Self::new(other.code()),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code.as_str())
    }
}

impl std::error::Error for ApiError {}

#[derive(Serialize)]
struct Envelope<'a> {
    error: Detail<'a>,
}

#[derive(Serialize)]
struct Detail<'a> {
    code: ErrorCode,
    #[serde(skip_serializing_if = "<[FieldError]>::is_empty")]
    fields: &'a [FieldError],
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = serde_json::to_vec(&Envelope {
            error: Detail {
                code: self.code,
                fields: &self.fields,
                message: self.message.as_deref(),
            },
        })
        .unwrap_or_else(|_| br#"{"error":{"code":"INTERNAL"}}"#.to_vec());
        let mut response = (self.status(), body).into_response();
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        if let Some(seconds) = self.retry_after
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            headers.insert(header::RETRY_AFTER, value);
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    async fn body(err: ApiError) -> (StatusCode, Option<String>, serde_json::Value) {
        let response = err.into_response();
        let status = response.status();
        let retry = response
            .headers()
            .get(header::RETRY_AFTER)
            .map(|v| v.to_str().unwrap().to_owned());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, retry, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn envelope_shapes() {
        let (status, _, json) = body(ApiError::new(ErrorCode::LockedByAnother)).await;
        assert_eq!(status, StatusCode::LOCKED);
        assert_eq!(
            json,
            serde_json::json!({"error":{"code":"LOCKED_BY_ANOTHER"}})
        );

        let (status, _, json) = body(ApiError::field("rawText", "length_40_4000")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            json,
            serde_json::json!({"error":{"code":"VALIDATION_FAILED","fields":[{"field":"rawText","code":"length_40_4000"}]}})
        );

        let (status, retry, _) = body(ApiError::rate_limited(0)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(retry.as_deref(), Some("1"));

        // A code an older client cannot know carries its words in the
        // request's locale, from the shared catalog.
        let (status, _, json) = body(ApiError::localized(
            ErrorCode::ClientUpdateRequired,
            "en_US",
        ))
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            json,
            serde_json::json!({"error":{
                "code":"CLIENT_UPDATE_REQUIRED",
                "message": i18n::t("en_US", "error.CLIENT_UPDATE_REQUIRED"),
            }})
        );
        assert_ne!(json["error"]["message"], "error.CLIENT_UPDATE_REQUIRED");
    }

    #[test]
    fn storage_errors_map_to_codes_without_details() {
        assert_eq!(
            ApiError::from(StorageError::Database("secret detail".into())),
            ApiError::internal()
        );
        assert_eq!(
            ApiError::from(StorageError::DraftNotFound).code,
            ErrorCode::DraftNotFound
        );
        assert_eq!(
            ApiError::from(StorageError::Claim(
                hz_core::lease::ClaimError::LockedByAnother
            ))
            .code,
            ErrorCode::LockedByAnother
        );
        let validation = ApiError::from(StorageError::validation("language", "unsupported_locale"));
        assert_eq!(validation.fields[0].field, "language");
        let capped = ApiError::from(StorageError::TooManyActiveClaims);
        assert_eq!(capped.code, ErrorCode::Conflict);
        assert_eq!(capped.status(), StatusCode::CONFLICT);
        assert_eq!(
            capped.fields,
            vec![FieldError::new("claim", "too_many_active")]
        );
    }
}
