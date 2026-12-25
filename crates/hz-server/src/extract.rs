//! Request body extraction and field validation (spec-api §1.1–§1.2).
//!
//! - [`JsonBody`]: a JSON object body. Non-empty bodies must be
//!   `Content-Type: application/json`; malformed JSON, a wrong content type or
//!   a body over the limit is `400 BAD_REQUEST`; an empty body is `{}`; a
//!   non-object is `422` (`*`/`type`).
//! - [`Fields`]: typed reads with the field-code vocabulary (`type`, `enum`,
//!   `length_{min}_{max}`, …). Wrong JSON types are `422 type`, never `400`.
//!   Strings are trimmed, their line ends become `\n`, and lengths count
//!   UTF-16 code units (zod parity).
//!
//! Handlers parse with `Fields` and call [`Fields::finish`]; request DTOs in
//! [`crate::api`] exist for the OpenAPI document.

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::header;
use axum::http::request::Parts;
use hz_core::settings::FieldError;
use hz_core::text::unix_lines;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::error::ApiError;

/// Default request body limit for `/api/v1` (spec-api §1.1).
pub const API_BODY_LIMIT: usize = 64 * 1024;
/// `PUT /admin/settings` body limit.
pub const SETTINGS_BODY_LIMIT: usize = 256 * 1024;

pub type JsonObject = Map<String, Value>;

/// `Debug` shows the key names only: bodies carry staff sign-in words,
/// migration codes, provider keys and letter text.
#[derive(Clone, Default, PartialEq)]
pub struct JsonBody(pub JsonObject);

impl std::fmt::Debug for JsonBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonBody")
            .field("keys", &self.0.keys().collect::<Vec<_>>())
            .finish()
    }
}

fn is_json_content_type(req: &Request) -> bool {
    req.headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(|v| v.trim().to_ascii_lowercase())
        .is_some_and(|v| {
            v == "application/json" || (v.starts_with("application/") && v.ends_with("+json"))
        })
}

impl<S: Send + Sync> FromRequest<S> for JsonBody {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let json = is_json_content_type(&req);
        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(|_| ApiError::bad_request())?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(JsonBody(Map::new()));
        }
        if !json {
            return Err(ApiError::bad_request());
        }
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) => Ok(JsonBody(map)),
            Ok(_) => Err(ApiError::field("*", "type")),
            Err(_) => Err(ApiError::bad_request()),
        }
    }
}

/// Path parameters; an undecodable segment is `400 BAD_REQUEST` (never
/// axum's plain-text rejection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiPath<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiPath<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        axum::extract::Path::<T>::from_request_parts(parts, state)
            .await
            .map(|p| ApiPath(p.0))
            .map_err(|_| ApiError::bad_request())
    }
}

/// Query string into `T`; a malformed query is `400 BAD_REQUEST`. Prefer
/// [`query_pairs`] + manual validation when field-level `422`s are needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiQuery<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        axum::extract::Query::<T>::from_request_parts(parts, state)
            .await
            .map(|q| ApiQuery(q.0))
            .map_err(|_| ApiError::bad_request())
    }
}

/// Decoded `key=value` pairs of a query string (lenient; last value wins).
pub fn query_pairs(query: Option<&str>) -> std::collections::BTreeMap<String, String> {
    let decode = |s: &str| {
        let s = s.replace('+', " ");
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            match (
                bytes[i],
                s.get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok()),
            ) {
                (b'%', Some(b)) => {
                    out.push(b);
                    i += 3;
                }
                (b, _) => {
                    out.push(b);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    query
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// `true` | `1` → `Some(true)`, `false` | `0` → `Some(false)`, else `None`.
pub fn parse_bool_param(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Length in UTF-16 code units (JavaScript `String.length`).
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Collects field errors while reading a JSON object. `Debug` shows the key
/// names and the collected errors, never the values.
pub struct Fields<'a> {
    obj: &'a JsonObject,
    errors: Vec<FieldError>,
}

impl std::fmt::Debug for Fields<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fields")
            .field("keys", &self.obj.keys().collect::<Vec<_>>())
            .field("errors", &self.errors)
            .finish()
    }
}

impl<'a> Fields<'a> {
    pub fn new(obj: &'a JsonObject) -> Self {
        Self {
            obj,
            errors: Vec::new(),
        }
    }

    /// The raw value; JSON `null` counts as absent.
    pub fn raw(&self, key: &str) -> Option<&'a Value> {
        self.obj.get(key).filter(|v| !v.is_null())
    }

    /// First present key among `keys` (aliases).
    pub fn raw_any<'k>(&self, keys: &[&'k str]) -> Option<(&'k str, &'a Value)> {
        keys.iter().find_map(|k| self.raw(k).map(|v| (*k, v)))
    }

    pub fn has(&self, key: &str) -> bool {
        self.raw(key).is_some()
    }

    pub fn push(&mut self, field: &str, code: &str) {
        self.errors.push(FieldError::new(field, code));
    }

    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }

    /// Optional string (trimmed, line ends as `\n`); a non-string is `type`.
    pub fn opt_string(&mut self, key: &str) -> Option<String> {
        match self.raw(key)? {
            Value::String(s) => Some(unix_lines(s.trim()).into_owned()),
            _ => {
                self.push(key, "type");
                None
            }
        }
    }

    /// Required string (trimmed); missing or non-string is `type`.
    pub fn string(&mut self, key: &str) -> Option<String> {
        if !self.has(key) {
            self.push(key, "type");
            return None;
        }
        self.opt_string(key)
    }

    /// Required string kept verbatim (credentials are read as typed and
    /// normalized by their own rules); missing or non-string is `type`.
    pub fn verbatim_string(&mut self, key: &str) -> Option<String> {
        match self.raw(key) {
            Some(Value::String(s)) => Some(s.clone()),
            _ => {
                self.push(key, "type");
                None
            }
        }
    }

    /// Optional verbatim string (absent or `null` → `None`); a non-string is `type`.
    pub fn opt_verbatim_string(&mut self, key: &str) -> Option<String> {
        match self.raw(key)? {
            Value::String(s) => Some(s.clone()),
            _ => {
                self.push(key, "type");
                None
            }
        }
    }

    /// Required trimmed string with `min..=max` UTF-16 units (`length_{min}_{max}`).
    pub fn string_len(&mut self, key: &str, min: usize, max: usize) -> Option<String> {
        let value = self.string(key)?;
        self.check_len(key, value, min, max)
    }

    /// Optional trimmed string with a length rule (absent → `None`, no error).
    pub fn opt_string_len(&mut self, key: &str, min: usize, max: usize) -> Option<String> {
        let value = self.opt_string(key)?;
        self.check_len(key, value, min, max)
    }

    fn check_len(&mut self, key: &str, value: String, min: usize, max: usize) -> Option<String> {
        let n = utf16_len(&value);
        if n < min || n > max {
            self.push(key, &format!("length_{min}_{max}"));
            None
        } else {
            Some(value)
        }
    }

    pub fn opt_bool(&mut self, key: &str) -> Option<bool> {
        match self.raw(key)? {
            Value::Bool(b) => Some(*b),
            _ => {
                self.push(key, "type");
                None
            }
        }
    }

    /// Optional integer in `min..=max` (`range_{min}_{max}`; non-integers `type`).
    pub fn opt_int(&mut self, key: &str, min: i64, max: i64) -> Option<i64> {
        let value = self.raw(key)?;
        match value.as_i64() {
            Some(n) if (min..=max).contains(&n) => Some(n),
            Some(_) => {
                self.push(key, &format!("range_{min}_{max}"));
                None
            }
            None => {
                self.push(key, "type");
                None
            }
        }
    }

    /// Optional wire enum: non-string `type`, unknown value `enum`.
    pub fn opt_enum<E>(&mut self, key: &str, parse: impl Fn(&str) -> Option<E>) -> Option<E> {
        match self.raw(key)? {
            Value::String(s) => match parse(s.trim()) {
                Some(v) => Some(v),
                None => {
                    self.push(key, "enum");
                    None
                }
            },
            _ => {
                self.push(key, "type");
                None
            }
        }
    }

    /// Required wire enum: missing is `type`.
    pub fn enum_value<E>(&mut self, key: &str, parse: impl Fn(&str) -> Option<E>) -> Option<E> {
        if !self.has(key) {
            self.push(key, "type");
            return None;
        }
        self.opt_enum(key, parse)
    }

    /// `422 VALIDATION_FAILED` with every collected error, else `Ok`.
    pub fn finish(self) -> Result<(), ApiError> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(ApiError::validation(self.errors))
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use hz_core::ReplyType;
    use serde_json::json;

    use super::*;

    async fn extract(content_type: Option<&str>, body: &'static str) -> Result<JsonBody, ApiError> {
        let mut builder = Request::builder().method("POST").uri("/");
        if let Some(ct) = content_type {
            builder = builder.header(header::CONTENT_TYPE, ct);
        }
        JsonBody::from_request(builder.body(Body::from(body)).unwrap(), &()).await
    }

    #[tokio::test]
    async fn body_rules() {
        assert_eq!(extract(None, "").await.unwrap(), JsonBody::default());
        assert_eq!(extract(None, "  \n").await.unwrap(), JsonBody::default());
        let ok = extract(Some("application/json; charset=utf-8"), r#"{"a":1}"#)
            .await
            .unwrap();
        assert_eq!(ok.0["a"], 1);
        assert_eq!(
            extract(Some("text/plain"), r#"{"a":1}"#).await.unwrap_err(),
            ApiError::bad_request()
        );
        assert_eq!(
            extract(None, r#"{"a":1}"#).await.unwrap_err(),
            ApiError::bad_request(),
            "a body without a JSON content type is refused (CSRF)"
        );
        assert_eq!(
            extract(Some("application/json"), "{oops")
                .await
                .unwrap_err(),
            ApiError::bad_request()
        );
        assert_eq!(
            extract(Some("application/json"), "[1]").await.unwrap_err(),
            ApiError::field("*", "type")
        );
    }

    #[tokio::test]
    async fn debug_output_shows_key_names_never_values() {
        let body = extract(
            Some("application/json"),
            r#"{"passcode":"hunter2-staff-passcode","migrationCode":"46HZ-ABCD-EFGH","rawText":"a private letter line","aiApiKey":"AQ.secret"}"#,
        )
        .await
        .unwrap();
        let mut fields = Fields::new(&body.0);
        fields.string_len("rawText", 1, 5);
        let printed = format!("{body:?} {body:#?} {fields:?} {fields:#?}");
        for secret in ["hunter2", "46HZ-ABCD", "private letter line", "AQ.secret"] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        for shown in ["passcode", "migrationCode", "rawText", "length_1_5"] {
            assert!(printed.contains(shown), "{shown} missing: {printed}");
        }
    }

    #[test]
    fn field_vocabulary() {
        let obj = json!({
            "text": "  hello  ",
            "num": "7",
            "kind": "COMFORT",
            "bad": "NOPE",
            "flag": true,
            "n": 5,
            "big": 99,
            "emoji": "😀😀",
            "lines": "one\rtwo\r\nthree\n",
            "nil": null
        });
        let obj = obj.as_object().unwrap();
        let mut f = Fields::new(obj);
        assert_eq!(f.string("text").as_deref(), Some("hello"));
        assert_eq!(f.opt_string("nil"), None);
        assert_eq!(
            f.enum_value("kind", ReplyType::parse),
            Some(ReplyType::Comfort)
        );
        assert_eq!(f.opt_bool("flag"), Some(true));
        assert_eq!(f.opt_int("n", 1, 10), Some(5));
        assert_eq!(
            f.string_len("emoji", 4, 4).as_deref(),
            Some("😀😀"),
            "UTF-16 units"
        );
        assert_eq!(
            f.string_len("lines", 13, 13).as_deref(),
            Some("one\ntwo\nthree"),
            "a line end is one unit, whichever kind was sent"
        );
        assert_eq!(
            f.verbatim_string("lines").as_deref(),
            Some("one\rtwo\r\nthree\n"),
            "credentials are read as typed"
        );
        assert!(!f.has_errors());
        f.string("missing");
        f.opt_bool("num");
        f.enum_value("bad", ReplyType::parse);
        f.opt_int("big", 1, 50);
        f.string_len("text", 6, 10);
        f.opt_string_len("absent", 1, 2);
        let err = f.finish().unwrap_err();
        assert_eq!(
            err.fields,
            vec![
                FieldError::new("missing", "type"),
                FieldError::new("num", "type"),
                FieldError::new("bad", "enum"),
                FieldError::new("big", "range_1_50"),
                FieldError::new("text", "length_6_10"),
            ]
        );
    }
}
