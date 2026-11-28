//! Sealed text (`46hz-text-v3`): the text of a letter, reply or passage
//! comment that an authority's paper names, sealed the moment the bundle for
//! that paper is made (plan P9).
//!
//! The text is in clear in the database while its letter exists, but it never
//! leaves the server in clear: the server signs it (`ML-DSA-87`) and encrypts
//! it to the representative's pure post-quantum key(s) (`ML-KEM-1024`), like
//! an origin record, and the bundle carries only that sealed value. The binding
//! ties it to the bundle item it was sealed for (`itemId`), to the letter,
//! reply or comment (`kind`, `targetId`), to the time of sealing and to the
//! text itself (`contentSha256`); [`crate::check_bundle_item`] compares it with
//! the signed manifest after hz-unseal opened it.
//!
//! `46hz-text-v3` has the fields earlier versions had; the new tag says the
//! text was sealed under the v4 pure post-quantum seal system. Texts tagged
//! `46hz-text-v1` or `46hz-text-v2` are refused.

use std::fmt;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::SealError;
use crate::copy::sha256_bytes;
use crate::origin::{OriginKind, check_id, check_rfc3339_secs, check_sha256_hex, pad_json};

/// Format tag of a text sealed for a bundle: the only one written and read.
pub const SEALED_TEXT_FORMAT: &str = "46hz-text-v3";

/// What a sealed text belongs to. Not secret: the signed manifest of the
/// bundle repeats it in clear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedTextBinding {
    /// Id of the bundle item (`disclosure_items.id`).
    pub item_id: String,
    pub kind: OriginKind,
    /// Id of the letter, reply or comment.
    pub target_id: String,
    /// When the text was sealed (the bundle's `createdAt`): RFC 3339, UTC,
    /// whole seconds, `Z`.
    pub sealed_at: String,
    /// SHA-256 of `text` (UTF-8 bytes), 64 lowercase hexadecimal digits.
    pub content_sha256: String,
}

impl SealedTextBinding {
    /// A binding in canonical form, validated.
    pub fn new(
        item_id: impl Into<String>,
        kind: OriginKind,
        target_id: impl Into<String>,
        sealed_at: DateTime<Utc>,
        content_sha256: [u8; 32],
    ) -> Result<Self, SealError> {
        let binding = Self {
            item_id: item_id.into(),
            kind,
            target_id: target_id.into(),
            sealed_at: sealed_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            content_sha256: hex::encode(content_sha256),
        };
        binding.validate()?;
        Ok(binding)
    }

    pub fn validate(&self) -> Result<(), SealError> {
        check_id("itemId", &self.item_id)?;
        check_id("targetId", &self.target_id)?;
        check_rfc3339_secs("sealedAt", &self.sealed_at)?;
        check_sha256_hex("contentSha256", &self.content_sha256)
    }

    /// The JSON names of the fields that differ from `other`; empty when the
    /// two are the same.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let mut differ = Vec::new();
        if self.item_id != other.item_id {
            differ.push("itemId");
        }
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

/// The text of one letter, reply or passage comment, sealed with
/// [`crate::SealKeys::seal_text`]. `Debug` never shows the text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedText {
    pub format: String,
    pub binding: SealedTextBinding,
    /// A letter's or reply's original text, or a comment's content.
    pub text: String,
    /// A letter's processed text or a reply's coached text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processed_text: Option<String>,
    /// The passage a comment was written on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_text: Option<String>,
}

impl SealedText {
    /// Builds a sealed text, computing `contentSha256` from `text`.
    pub fn new(
        item_id: impl Into<String>,
        kind: OriginKind,
        target_id: impl Into<String>,
        sealed_at: DateTime<Utc>,
        text: impl Into<String>,
        processed_text: Option<String>,
        selected_text: Option<String>,
    ) -> Result<Self, SealError> {
        let text = text.into();
        let binding = SealedTextBinding::new(
            item_id,
            kind,
            target_id,
            sealed_at,
            sha256_bytes(text.as_bytes()),
        )?;
        let sealed = Self {
            format: SEALED_TEXT_FORMAT.to_owned(),
            binding,
            text,
            processed_text,
            selected_text,
        };
        sealed.validate()?;
        Ok(sealed)
    }

    pub fn validate(&self) -> Result<(), SealError> {
        if self.format != SEALED_TEXT_FORMAT {
            return Err(SealError::Format(format!(
                "format {:?} is not {SEALED_TEXT_FORMAT}",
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

    /// Validated compact UTF-8 JSON, padded with trailing spaces to a
    /// multiple of [`crate::PAD_BLOCK`].
    pub fn to_json(&self) -> Result<Vec<u8>, SealError> {
        self.validate()?;
        let json = serde_json::to_vec(self).map_err(|e| SealError::Format(e.to_string()))?;
        Ok(pad_json(json))
    }

    /// Reads an opened text (a UTF-8 byte order mark is tolerated) and
    /// validates it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, SealError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let sealed: Self =
            serde_json::from_slice(bytes).map_err(|e| SealError::Format(e.to_string()))?;
        sealed.validate()?;
        Ok(sealed)
    }

    /// Documentation values only, for `hz-unseal selftest`.
    pub fn sample(sealed_at: DateTime<Utc>) -> Self {
        Self::new(
            format!("sample-text-{}", sealed_at.format("%Y%m%d%H%M%S")),
            OriginKind::Letter,
            "sample-letter",
            sealed_at,
            "46Hz sealed text sample",
            Some("46Hz sealed text sample".to_owned()),
            None,
        )
        .expect("sample text is valid")
    }
}

impl fmt::Debug for SealedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = |text: &Option<String>| match text {
            Some(text) => format!("<{} chars redacted>", text.chars().count()),
            None => "<none>".to_owned(),
        };
        f.debug_struct("SealedText")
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
        Utc.with_ymd_and_hms(2026, 11, 16, 3, 4, 5).unwrap()
    }

    #[test]
    fn json_shape_padding_and_roundtrip() {
        let sealed = SealedText::new(
            "item_1",
            OriginKind::Comment,
            "comment_1",
            at(),
            "이 문장이 오래 남아요.",
            None,
            Some("마음".to_owned()),
        )
        .unwrap();
        let bytes = sealed.to_json().unwrap();
        assert_eq!(bytes.len() % PAD_BLOCK, 0);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["format"], SEALED_TEXT_FORMAT);
        assert_eq!(value["binding"]["itemId"], "item_1");
        assert_eq!(value["binding"]["kind"], "comment");
        assert_eq!(value["binding"]["targetId"], "comment_1");
        assert_eq!(value["binding"]["sealedAt"], "2026-11-16T03:04:05Z");
        assert_eq!(
            value["binding"]["contentSha256"],
            hex::encode(sha256_bytes("이 문장이 오래 남아요.".as_bytes()))
        );
        assert_eq!(value["selectedText"], "마음");
        assert!(value.get("processedText").is_none());
        assert_eq!(SealedText::from_json(&bytes).unwrap(), sealed);
        let mut with_bom = b"\xEF\xBB\xBF".to_vec();
        with_bom.extend_from_slice(&bytes);
        assert_eq!(SealedText::from_json(&with_bom).unwrap(), sealed);
    }

    #[test]
    fn debug_hides_every_text() {
        let sealed = SealedText::new(
            "item_1",
            OriginKind::Reply,
            "reply_1",
            at(),
            "very private reply text",
            Some("coached private text".to_owned()),
            Some("selected private text".to_owned()),
        )
        .unwrap();
        let printed = format!("{sealed:?} {sealed:#?}");
        for secret in [
            "very private reply text",
            "coached private text",
            "selected private text",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked in {printed}");
        }
        assert!(printed.contains("item_1") && printed.contains("reply_1"));
    }

    #[test]
    fn rejects_a_changed_text_unknown_fields_and_bad_bindings() {
        let sealed = SealedText::sample(at());
        let bytes = sealed.to_json().unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        let mut changed = value.clone();
        changed["text"] = serde_json::json!("another text");
        assert!(SealedText::from_json(changed.to_string().as_bytes()).is_err());

        let mut unknown = value.clone();
        unknown["extra"] = serde_json::json!(1);
        assert!(SealedText::from_json(unknown.to_string().as_bytes()).is_err());

        for tag in [
            "46hz-text-v1",
            "46hz-text-v2",
            "46hz-copy-v3",
            "46hz-text-v4",
            "46HZ-TEXT-V3",
            "",
        ] {
            let mut format = value.clone();
            format["format"] = serde_json::json!(tag);
            let err = SealedText::from_json(format.to_string().as_bytes()).unwrap_err();
            assert!(
                err.to_string().contains("is not 46hz-text-v3"),
                "{tag}: {err}"
            );
        }
        assert_eq!(SEALED_TEXT_FORMAT, "46hz-text-v3");

        let mut time = value;
        time["binding"]["sealedAt"] = serde_json::json!("2026-11-16T12:04:05+09:00");
        assert!(SealedText::from_json(time.to_string().as_bytes()).is_err());

        assert!(
            SealedText::new(
                "bad id",
                OriginKind::Letter,
                "letter",
                at(),
                "text",
                None,
                None
            )
            .is_err()
        );

        let other = SealedTextBinding::new(
            "item_2",
            OriginKind::Reply,
            "reply_9",
            at() + chrono::Duration::seconds(1),
            sha256_bytes(b"x"),
        )
        .unwrap();
        assert_eq!(
            sealed.binding.differences(&other),
            ["itemId", "kind", "targetId", "sealedAt", "contentSha256"]
        );
        assert!(sealed.binding.differences(&sealed.binding).is_empty());
    }
}
