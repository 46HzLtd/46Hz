//! Sealed original raw text (`46hz-raw-v1`): the unmasked text of a letter,
//! reply or passage comment sealed at submission time.
//!
//! When a user submits a letter, reply or comment, the server signs the
//! unmasked original text with its FIPS 204 `ML-DSA-87` signing key and
//! encrypts it directly to the representative's pure post-quantum key(s)
//! (`ML-KEM-1024`, bound by `SLH-DSA-SHAKE-256s`) before storing the masked
//! text in the readable database columns. The server cannot open this seal;
//! only the representative's offline `hz-unseal` opens it on the key PC.
//!
//! Unlike `46hz-text-v3` (which is sealed at bundle export time and carries a
//! `disclosure_items.id` `itemId`), `46hz-raw-v1` is created at receipt time
//! and binds directly to `(kind, targetId, sealedAt, contentSha256)`.

use std::fmt;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::SealError;
use crate::copy::sha256_bytes;
use crate::origin::{OriginKind, check_id, check_rfc3339_secs, check_sha256_hex, pad_json};

/// Format tag of a submission-time sealed original text.
pub const SEALED_RAW_FORMAT: &str = "46hz-raw-v1";

/// Clear-text metadata bound inside a [`SealedRaw`] record and verified when
/// opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedRawBinding {
    pub kind: OriginKind,
    /// Id of the letter, reply or comment (`letters.id`, `replies.id`,
    /// `letter_comments.id`).
    pub target_id: String,
    /// When the original text was sealed: RFC 3339, UTC, whole seconds, `Z`.
    pub sealed_at: String,
    /// SHA-256 of `text` (UTF-8 bytes), 64 lowercase hexadecimal digits.
    pub content_sha256: String,
}

impl SealedRawBinding {
    /// Builds a validated binding in canonical form.
    pub fn new(
        kind: OriginKind,
        target_id: impl Into<String>,
        sealed_at: DateTime<Utc>,
        content_sha256: [u8; 32],
    ) -> Result<Self, SealError> {
        let binding = Self {
            kind,
            target_id: target_id.into(),
            sealed_at: sealed_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            content_sha256: hex::encode(content_sha256),
        };
        binding.validate()?;
        Ok(binding)
    }

    pub fn validate(&self) -> Result<(), SealError> {
        check_id("targetId", &self.target_id)?;
        check_rfc3339_secs("sealedAt", &self.sealed_at)?;
        check_sha256_hex("contentSha256", &self.content_sha256)
    }

    /// The JSON names of the fields that differ from `other`; empty when
    /// identical.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let mut differ = Vec::new();
        if self.kind != other.kind {
            differ.push("kind");
        }
        if self.target_id != other.target_id {
            differ.push("targetId");
        }
        if self.sealed_at != other.sealed_at {
            differ.push("sealedAt");
        }
        if self.content_sha256 != other.content_sha256 {
            differ.push("contentSha256");
        }
        differ
    }
}

/// The unmasked original text of a letter, reply or passage comment sealed at
/// submission time with [`crate::SealKeys::seal_raw`]. `Debug` never prints any
/// text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedRaw {
    pub format: String,
    pub binding: SealedRawBinding,
    /// Unmasked original text (letter draft or edited confirm text, reply raw
    /// text, or comment content).
    pub text: String,
    /// For replies: the unmasked accepted coached text (absent otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processed_text: Option<String>,
    /// For passage comments: the unmasked quoted passage (absent otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_text: Option<String>,
}

impl SealedRaw {
    /// Builds a [`SealedRaw`], computing `contentSha256` from `text`.
    pub fn new(
        kind: OriginKind,
        target_id: impl Into<String>,
        sealed_at: DateTime<Utc>,
        text: impl Into<String>,
        processed_text: Option<String>,
        selected_text: Option<String>,
    ) -> Result<Self, SealError> {
        let text = text.into();
        let binding =
            SealedRawBinding::new(kind, target_id, sealed_at, sha256_bytes(text.as_bytes()))?;
        let sealed = Self {
            format: SEALED_RAW_FORMAT.to_owned(),
            binding,
            text,
            processed_text,
            selected_text,
        };
        sealed.validate()?;
        Ok(sealed)
    }

    pub fn validate(&self) -> Result<(), SealError> {
        if self.format != SEALED_RAW_FORMAT {
            return Err(SealError::Format(format!(
                "format {:?} is not {SEALED_RAW_FORMAT}",
                self.format
            )));
        }
        self.binding.validate()?;
        if hex::encode(sha256_bytes(self.text.as_bytes())) != self.binding.content_sha256 {
            return Err(SealError::Format(
                "text SHA-256 does not match binding.contentSha256".to_owned(),
            ));
        }
        Ok(())
    }

    /// Validated compact UTF-8 JSON padded with trailing spaces to a multiple
    /// of [`crate::PAD_BLOCK`].
    pub fn to_json(&self) -> Result<Vec<u8>, SealError> {
        self.validate()?;
        let json = serde_json::to_vec(self).map_err(|e| SealError::Format(e.to_string()))?;
        Ok(pad_json(json))
    }

    /// Reads an opened raw record (tolerating a UTF-8 BOM) and validates it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, SealError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let sealed: Self =
            serde_json::from_slice(bytes).map_err(|e| SealError::Format(e.to_string()))?;
        sealed.validate()?;
        Ok(sealed)
    }

    /// Documentation values only, for `hz-unseal practice` and `selftest`.
    pub fn sample(sealed_at: DateTime<Utc>) -> Self {
        Self::new(
            OriginKind::Letter,
            "sample-raw-letter",
            sealed_at,
            "46Hz sealed raw text sample",
            None,
            None,
        )
        .expect("sample raw text is valid")
    }
}

impl fmt::Debug for SealedRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = |text: &Option<String>| match text {
            Some(text) => format!("<{} chars redacted>", text.chars().count()),
            None => "<none>".to_owned(),
        };
        f.debug_struct("SealedRaw")
            .field("format", &self.format)
            .field("binding", &self.binding)
            .field(
                "text",
                &format_args!("<{} chars redacted>", self.text.chars().count()),
            )
            .field("processed_text", &redacted(&self.processed_text))
            .field("selected_text", &redacted(&self.selected_text))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::PAD_BLOCK;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap()
    }

    #[test]
    fn json_shape_padding_and_roundtrip() {
        let sealed = SealedRaw::new(
            OriginKind::Reply,
            "reply_1",
            at(),
            "원문 답장 내용입니다.",
            Some("다듬은 답장 내용입니다.".to_owned()),
            None,
        )
        .unwrap();
        let bytes = sealed.to_json().unwrap();
        assert_eq!(bytes.len() % PAD_BLOCK, 0);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["format"], SEALED_RAW_FORMAT);
        assert_eq!(value["binding"]["kind"], "reply");
        assert_eq!(value["binding"]["targetId"], "reply_1");
        assert_eq!(value["binding"]["sealedAt"], "2026-12-05T12:00:00Z");
        assert_eq!(
            value["binding"]["contentSha256"],
            hex::encode(sha256_bytes("원문 답장 내용입니다.".as_bytes()))
        );
        assert_eq!(value["processedText"], "다듬은 답장 내용입니다.");
        assert!(value.get("selectedText").is_none());
        assert_eq!(SealedRaw::from_json(&bytes).unwrap(), sealed);
        let mut with_bom = b"\xEF\xBB\xBF".to_vec();
        with_bom.extend_from_slice(&bytes);
        assert_eq!(SealedRaw::from_json(&with_bom).unwrap(), sealed);
    }

    #[test]
    fn debug_hides_every_text() {
        let sealed = SealedRaw::new(
            OriginKind::Comment,
            "comment_1",
            at(),
            "secret raw comment body",
            Some("secret processed body".to_owned()),
            Some("secret quoted passage".to_owned()),
        )
        .unwrap();
        let printed = format!("{sealed:?} {sealed:#?}");
        for secret in [
            "secret raw comment body",
            "secret processed body",
            "secret quoted passage",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked in {printed}");
        }
        assert!(printed.contains("comment_1"));
    }

    #[test]
    fn rejects_changed_text_unknown_fields_and_bad_bindings() {
        let sealed = SealedRaw::sample(at());
        let bytes = sealed.to_json().unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        let mut changed = value.clone();
        changed["text"] = serde_json::json!("tampered raw text");
        assert!(SealedRaw::from_json(changed.to_string().as_bytes()).is_err());

        let mut unknown = value.clone();
        unknown["extra"] = serde_json::json!(1);
        assert!(SealedRaw::from_json(unknown.to_string().as_bytes()).is_err());

        for tag in ["46hz-text-v3", "46hz-raw-v2", "46HZ-RAW-V1", ""] {
            let mut bad = value.clone();
            bad["format"] = serde_json::json!(tag);
            assert!(SealedRaw::from_json(bad.to_string().as_bytes()).is_err());
        }

        let other = SealedRawBinding::new(
            OriginKind::Comment,
            "comment_9",
            at() + chrono::Duration::seconds(1),
            sha256_bytes(b"other"),
        )
        .unwrap();
        assert_eq!(
            sealed.binding.differences(&other),
            ["kind", "targetId", "sealedAt", "contentSha256"]
        );
        assert!(sealed.binding.differences(&sealed.binding).is_empty());
    }
}
