//! Sealed backup copy (`46hz-copy-v3`) created when an author deletes a
//! troubling letter (or a letter with troubling replies or comments).
//!
//! When deleted, the letter leaves normal user and staff views immediately,
//! while its original text (`rawText`), processed text (if any), and report
//! reasons are signed by the server (`ML-DSA-87`) and encrypted to the
//! representative's pure post-quantum key(s) (`ML-KEM-1024`) into
//! `sealed_items`, bound to its `itemId`, `letterId`, `troublingSince`,
//! `troublingReason` and `contentSha256`.
//!
//! `46hz-copy-v3` has the fields earlier versions had; the new tag says the
//! copy was sealed under the v4 pure post-quantum seal system. Copies tagged
//! `46hz-copy-v1` or `46hz-copy-v2` are refused.
//!
//! The same format carries what a preservation request kept (plan P9): each
//! letter, reply and comment that is deleted while an active request covers it
//! gets a copy of its own. A letter kept only for a request has the reason
//! `PRESERVATION_HOLD`. The copy of a reply or comment has an empty `rawText`,
//! that one writing in `replies` or `comments`, the reason
//! `PRESERVATION_HOLD_REPLY` or `PRESERVATION_HOLD_COMMENT`, and in
//! `troublingSince` when it was written. (Servers up to 1.3 put the covered
//! replies and comments of a deleted letter into the letter's own copy.)

use std::fmt;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::SealError;
use crate::origin::{check_id, check_rfc3339_secs, check_sha256_hex, pad_json};

/// Format tag of sealed copies of deleted troubling letters (v4 carries
/// submission-time `46hz-raw-v1` sealed originals alongside the masked text).
pub const SEALED_COPY_FORMAT: &str = "46hz-copy-v4";

/// Previous pure post-quantum sealed copy format kept readable by `hz-unseal`
/// so copies made before schema 18 continue to open and verify.
pub const SEALED_COPY_FORMAT_V3: &str = "46hz-copy-v3";

/// Maximum Unicode scalar values permitted in `troublingReason`.
pub const MAX_TROUBLING_REASON_CHARS: usize = 128;

/// The clear-text row metadata bound inside a [`SealedCopy`]. These fields are
/// repeated inside the ciphertext and verified against `sealed_items` when
/// opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedCopyBinding {
    /// Primary key of the `sealed_items` row.
    pub item_id: String,
    /// Deleted letter id (`letters.id`).
    pub letter_id: String,
    /// Earliest timestamp the letter (or one of its replies/comments) became
    /// troubling: RFC 3339, UTC, whole seconds, `Z`.
    pub troubling_since: String,
    /// Earliest non-PII escalation reason code.
    pub troubling_reason: String,
    /// SHA-256 of `rawText` UTF-8 bytes, 64 lowercase hexadecimal digits.
    pub content_sha256: String,
}

impl SealedCopyBinding {
    /// Builds a validated binding in canonical form (whole-second UTC `Z`
    /// timestamp, lowercase hex SHA-256).
    pub fn new(
        item_id: impl Into<String>,
        letter_id: impl Into<String>,
        troubling_since: DateTime<Utc>,
        troubling_reason: impl Into<String>,
        content_sha256: [u8; 32],
    ) -> Result<Self, SealError> {
        let binding = Self {
            item_id: item_id.into(),
            letter_id: letter_id.into(),
            troubling_since: troubling_since.to_rfc3339_opts(SecondsFormat::Secs, true),
            troubling_reason: troubling_reason.into(),
            content_sha256: hex::encode(content_sha256),
        };
        binding.validate()?;
        Ok(binding)
    }

    /// Checks every binding field is in canonical form.
    pub fn validate(&self) -> Result<(), SealError> {
        check_id("itemId", &self.item_id)?;
        check_id("letterId", &self.letter_id)?;
        check_rfc3339_secs("troublingSince", &self.troubling_since)?;
        check_reason(
            "troublingReason",
            &self.troubling_reason,
            Some(MAX_TROUBLING_REASON_CHARS),
        )?;
        check_sha256_hex("contentSha256", &self.content_sha256)
    }

    /// The JSON names of binding fields that differ from `other`; empty when
    /// identical.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let mut differ = Vec::new();
        if self.item_id != other.item_id {
            differ.push("itemId");
        }
        if self.letter_id != other.letter_id {
            differ.push("letterId");
        }
        if self.troubling_since != other.troubling_since {
            differ.push("troublingSince");
        }
        if self.troubling_reason != other.troubling_reason {
            differ.push("troublingReason");
        }
        if self.content_sha256 != other.content_sha256 {
            differ.push("contentSha256");
        }
        differ
    }
}

/// One reply report reason preserved inside a deleted troubling letter's
/// sealed copy. Its `reason` text is hidden in `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyReportReason {
    pub reply_id: String,
    pub reason: String,
    /// UTC RFC 3339 whole seconds, `Z`.
    pub reported_at: String,
}

impl CopyReportReason {
    pub fn new(
        reply_id: impl Into<String>,
        reason: impl Into<String>,
        reported_at: DateTime<Utc>,
    ) -> Result<Self, SealError> {
        let entry = Self {
            reply_id: reply_id.into(),
            reason: reason.into(),
            reported_at: reported_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        };
        entry.validate()?;
        Ok(entry)
    }

    pub fn validate(&self) -> Result<(), SealError> {
        check_id("replyId", &self.reply_id)?;
        if self.reason.trim().is_empty() {
            return Err(SealError::Format(
                "reportReasons[].reason must not be empty".to_owned(),
            ));
        }
        check_rfc3339_secs("reportedAt", &self.reported_at)
    }
}

impl fmt::Debug for CopyReportReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CopyReportReason")
            .field("reply_id", &self.reply_id)
            .field(
                "reason",
                &format_args!("<{} chars redacted>", self.reason.chars().count()),
            )
            .field("reported_at", &self.reported_at)
            .finish()
    }
}

/// A reply kept inside a sealed copy because a preservation request covered
/// it when its letter was deleted. Its text is hidden in `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyReply {
    pub reply_id: String,
    pub raw_text: String,
    pub coached_text: String,
    /// UTC RFC 3339 whole seconds, `Z`.
    pub created_at: String,
    /// `46hz-copy-v4`: submission-time `46hz-raw-v1` sealed original text of
    /// this reply, carried verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sealed: Option<String>,
}

impl CopyReply {
    pub fn new(
        reply_id: impl Into<String>,
        raw_text: impl Into<String>,
        coached_text: impl Into<String>,
        created_at: DateTime<Utc>,
    ) -> Result<Self, SealError> {
        let entry = Self {
            reply_id: reply_id.into(),
            raw_text: raw_text.into(),
            coached_text: coached_text.into(),
            created_at: created_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            raw_sealed: None,
        };
        entry.validate()?;
        Ok(entry)
    }

    pub fn with_raw_sealed(mut self, raw_sealed: Option<String>) -> Self {
        self.raw_sealed = raw_sealed;
        self
    }

    pub fn validate(&self) -> Result<(), SealError> {
        check_id("replies[].replyId", &self.reply_id)?;
        check_rfc3339_secs("replies[].createdAt", &self.created_at)
    }
}

impl fmt::Debug for CopyReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CopyReply")
            .field("reply_id", &self.reply_id)
            .field(
                "raw_text",
                &format_args!("<{} chars redacted>", self.raw_text.chars().count()),
            )
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

/// A passage comment kept inside a sealed copy because a preservation request
/// covered it when it (or its letter) was deleted. Its text is hidden in
/// `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyComment {
    pub comment_id: String,
    pub selected_text: String,
    pub content: String,
    /// UTC RFC 3339 whole seconds, `Z`.
    pub created_at: String,
    /// `46hz-copy-v4`: submission-time `46hz-raw-v1` sealed original text of
    /// this comment, carried verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sealed: Option<String>,
}

impl CopyComment {
    pub fn new(
        comment_id: impl Into<String>,
        selected_text: impl Into<String>,
        content: impl Into<String>,
        created_at: DateTime<Utc>,
    ) -> Result<Self, SealError> {
        let entry = Self {
            comment_id: comment_id.into(),
            selected_text: selected_text.into(),
            content: content.into(),
            created_at: created_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            raw_sealed: None,
        };
        entry.validate()?;
        Ok(entry)
    }

    pub fn with_raw_sealed(mut self, raw_sealed: Option<String>) -> Self {
        self.raw_sealed = raw_sealed;
        self
    }

    pub fn validate(&self) -> Result<(), SealError> {
        check_id("comments[].commentId", &self.comment_id)?;
        check_rfc3339_secs("comments[].createdAt", &self.created_at)
    }
}

impl fmt::Debug for CopyComment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CopyComment")
            .field("comment_id", &self.comment_id)
            .field(
                "content",
                &format_args!("<{} chars redacted>", self.content.chars().count()),
            )
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

/// Deleted troubling letter payload sealed with [`crate::SealKeys::seal_copy`].
/// Never leaks plaintext letter text or report notes through `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SealedCopy {
    pub format: String,
    pub binding: SealedCopyBinding,
    pub raw_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processed_text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub report_reasons: Vec<CopyReportReason>,
    /// Replies a preservation request covered (absent otherwise).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<CopyReply>,
    /// Passage comments a preservation request covered (absent otherwise).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<CopyComment>,
    /// `46hz-copy-v4`: submission-time `46hz-raw-v1` sealed original text of
    /// the letter, carried verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sealed: Option<String>,
    /// `46hz-copy-v4`: confirm-time `46hz-raw-v1` sealed edited text of the
    /// letter (when the letter was edited on confirmation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_sealed: Option<String>,
}

impl SealedCopy {
    /// Builds a [`SealedCopy`] computing `contentSha256` from `raw_text` UTF-8 bytes.
    pub fn new(
        item_id: impl Into<String>,
        letter_id: impl Into<String>,
        troubling_since: DateTime<Utc>,
        troubling_reason: impl Into<String>,
        raw_text: impl Into<String>,
        processed_text: Option<String>,
        report_reasons: Vec<CopyReportReason>,
    ) -> Result<Self, SealError> {
        let raw_text = raw_text.into();
        let digest = sha256_bytes(raw_text.as_bytes());
        let binding = SealedCopyBinding::new(
            item_id,
            letter_id,
            troubling_since,
            troubling_reason,
            digest,
        )?;
        Self::from_parts(binding, raw_text, processed_text, report_reasons)
    }

    /// Builds from a precomputed [`SealedCopyBinding`] and validates that
    /// `raw_text` matches `binding.content_sha256`.
    pub fn from_parts(
        binding: SealedCopyBinding,
        raw_text: impl Into<String>,
        processed_text: Option<String>,
        report_reasons: Vec<CopyReportReason>,
    ) -> Result<Self, SealError> {
        let copy = Self {
            format: SEALED_COPY_FORMAT.to_owned(),
            binding,
            raw_text: raw_text.into(),
            processed_text,
            report_reasons,
            replies: Vec::new(),
            comments: Vec::new(),
            raw_sealed: None,
            edit_sealed: None,
        };
        copy.validate()?;
        Ok(copy)
    }

    /// Attaches the submission-time (`raw_sealed`) and confirm-time
    /// (`edit_sealed`) `46hz-raw-v1` envelopes of the deleted letter.
    pub fn with_raw_seals(
        mut self,
        raw_sealed: Option<String>,
        edit_sealed: Option<String>,
    ) -> Result<Self, SealError> {
        self.raw_sealed = raw_sealed;
        self.edit_sealed = edit_sealed;
        self.validate()?;
        Ok(self)
    }

    /// Adds the replies and passage comments a preservation request covered
    /// (`hz_storage::SealedCopyInput::replies` / `comments`) and validates.
    pub fn with_thread(
        mut self,
        replies: Vec<CopyReply>,
        comments: Vec<CopyComment>,
    ) -> Result<Self, SealError> {
        self.replies = replies;
        self.comments = comments;
        self.validate()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<(), SealError> {
        let is_v3 = match self.format.as_str() {
            SEALED_COPY_FORMAT => false,
            SEALED_COPY_FORMAT_V3 => true,
            _ => {
                return Err(SealError::Format(format!(
                    "format {:?} is not {SEALED_COPY_FORMAT} (or {SEALED_COPY_FORMAT_V3})",
                    self.format
                )));
            }
        };
        if is_v3
            && (self.raw_sealed.is_some()
                || self.edit_sealed.is_some()
                || self.replies.iter().any(|r| r.raw_sealed.is_some())
                || self.comments.iter().any(|c| c.raw_sealed.is_some()))
        {
            return Err(SealError::Format(format!(
                "{SEALED_COPY_FORMAT_V3} does not carry rawSealed or editSealed fields"
            )));
        }
        self.binding.validate()?;
        let expected = hex::encode(sha256_bytes(self.raw_text.as_bytes()));
        if expected != self.binding.content_sha256 {
            return Err(SealError::Format(
                "rawText SHA-256 does not match binding.contentSha256".to_owned(),
            ));
        }
        for reason in &self.report_reasons {
            reason.validate()?;
        }
        for reply in &self.replies {
            reply.validate()?;
        }
        for comment in &self.comments {
            comment.validate()?;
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

    /// Reads an opened copy (tolerates a UTF-8 BOM) and validates it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, SealError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let copy: Self =
            serde_json::from_slice(bytes).map_err(|e| SealError::Format(e.to_string()))?;
        copy.validate()?;
        Ok(copy)
    }

    /// Documentation-only sample for `hz-unseal selftest`.
    pub fn sample(troubling_since: DateTime<Utc>) -> Self {
        let item_id = format!("sample-copy-{}", troubling_since.format("%Y%m%d%H%M%S"));
        let report = CopyReportReason::new("sample-reply", "Sample report reason", troubling_since)
            .expect("sample report reason is valid");
        Self::new(
            item_id,
            "sample-troubling-letter",
            troubling_since,
            "LETTER_REJECTED",
            "46Hz sealed copy sample",
            Some("46Hz sealed copy sample".to_owned()),
            vec![report],
        )
        .expect("sample copy is valid")
    }
}

impl fmt::Debug for SealedCopy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedCopy")
            .field("format", &self.format)
            .field("binding", &self.binding)
            .field(
                "raw_text",
                &format_args!("<{} chars redacted>", self.raw_text.chars().count()),
            )
            .field(
                "processed_text",
                &match &self.processed_text {
                    Some(text) => format!("<{} chars redacted>", text.chars().count()),
                    None => "<none>".to_owned(),
                },
            )
            .field(
                "report_reasons",
                &format_args!("<{} items redacted>", self.report_reasons.len()),
            )
            .field(
                "replies",
                &format_args!("<{} items redacted>", self.replies.len()),
            )
            .field(
                "comments",
                &format_args!("<{} items redacted>", self.comments.len()),
            )
            .field(
                "raw_sealed",
                &self
                    .raw_sealed
                    .as_ref()
                    .map(|s| format!("<{} bytes>", s.len())),
            )
            .field(
                "edit_sealed",
                &self
                    .edit_sealed
                    .as_ref()
                    .map(|s| format!("<{} bytes>", s.len())),
            )
            .finish()
    }
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

fn check_reason(field: &str, value: &str, max_chars: Option<usize>) -> Result<(), SealError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed != value {
        return Err(SealError::Format(format!(
            "{field} must be non-empty without leading or trailing whitespace"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(SealError::Format(format!(
            "{field} holds control characters"
        )));
    }
    if let Some(max) = max_chars
        && trimmed.chars().count() > max
    {
        return Err(SealError::Format(format!(
            "{field} is longer than {max} characters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::PAD_BLOCK;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 15, 12, 30, 0).unwrap()
    }

    #[test]
    fn json_shape_padding_and_roundtrip() {
        let report = CopyReportReason::new("reply-1", "Harmful encouragement", at()).unwrap();
        let copy = SealedCopy::new(
            "copy_1",
            "letter_1",
            at(),
            "LETTER_REJECTED",
            "Original author draft with Korean 한국어",
            Some("AI processed version".into()),
            vec![report],
        )
        .unwrap();
        let bytes = copy.to_json().unwrap();
        assert_eq!(bytes.len() % PAD_BLOCK, 0);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["format"], SEALED_COPY_FORMAT);
        assert_eq!(value["binding"]["itemId"], "copy_1");
        assert_eq!(value["binding"]["letterId"], "letter_1");
        assert_eq!(value["binding"]["troublingSince"], "2026-11-15T12:30:00Z");
        assert_eq!(value["binding"]["troublingReason"], "LETTER_REJECTED");
        assert_eq!(SealedCopy::from_json(&bytes).unwrap(), copy);
    }

    #[test]
    fn redacted_debug_hides_text_and_report_reasons() {
        let report = CopyReportReason::new("reply-1", "secret report detail", at()).unwrap();
        let copy = SealedCopy::new(
            "copy_1",
            "letter_1",
            at(),
            "REPLY_REPORTED",
            "very private author letter text",
            Some("masked processed text".into()),
            vec![report],
        )
        .unwrap();
        let out = format!("{copy:?}");
        for secret in [
            "very private author letter text",
            "masked processed text",
            "secret report detail",
        ] {
            assert!(!out.contains(secret), "{secret} leaked in {out}");
        }
        assert!(out.contains("copy_1"));
        assert!(out.contains("letter_1"));
    }

    #[test]
    fn rejects_unknown_fields_and_hash_mismatch() {
        let copy = SealedCopy::sample(at());
        let bytes = copy.to_json().unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        let mut wrong_hash = value.clone();
        wrong_hash["rawText"] = serde_json::json!("tampered text");
        assert!(SealedCopy::from_json(wrong_hash.to_string().as_bytes()).is_err());

        let mut unknown = value.clone();
        unknown["extra"] = serde_json::json!(1);
        assert!(SealedCopy::from_json(unknown.to_string().as_bytes()).is_err());

        // The tags before v3, and any unknown version, are refused.
        for tag in [
            "46hz-copy-v1",
            "46hz-copy-v2",
            "46hz-copy-v5",
            "46HZ-COPY-V4",
            "46hz-text-v3",
            "",
        ] {
            let mut old = value.clone();
            old["format"] = serde_json::json!(tag);
            let err = SealedCopy::from_json(old.to_string().as_bytes()).unwrap_err();
            assert!(
                err.to_string().contains("is not 46hz-copy-v4"),
                "{tag}: {err}"
            );
        }
        assert_eq!(SEALED_COPY_FORMAT, "46hz-copy-v4");

        // Legacy 46hz-copy-v3 without rawSealed / editSealed still reads.
        let mut legacy = value.clone();
        legacy["format"] = serde_json::json!(SEALED_COPY_FORMAT_V3);
        let legacy_copy = SealedCopy::from_json(legacy.to_string().as_bytes()).unwrap();
        assert_eq!(legacy_copy.format, SEALED_COPY_FORMAT_V3);
        // Legacy v3 refuses rawSealed.
        legacy["rawSealed"] = serde_json::json!("armored");
        assert!(SealedCopy::from_json(legacy.to_string().as_bytes()).is_err());

        value["binding"]["extra"] = serde_json::json!(1);
        assert!(SealedCopy::from_json(value.to_string().as_bytes()).is_err());
    }

    #[test]
    fn a_hold_copy_carries_the_covered_thread_and_hides_it() {
        // A copy kept only for a preservation request that covers one reply
        // and one comment: no letter text, the reason says why it exists.
        let copy = SealedCopy::new(
            "copy_2",
            "letter_2",
            at(),
            "PRESERVATION_HOLD",
            "",
            None,
            Vec::new(),
        )
        .unwrap()
        .with_thread(
            vec![CopyReply::new("reply_1", "held reply body", "held coached body", at()).unwrap()],
            vec![CopyComment::new("comment_1", "held passage", "held comment body", at()).unwrap()],
        )
        .unwrap();
        let bytes = copy.to_json().unwrap();
        assert_eq!(bytes.len() % PAD_BLOCK, 0);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["rawText"], "");
        assert_eq!(value["replies"][0]["replyId"], "reply_1");
        assert_eq!(value["replies"][0]["createdAt"], "2026-11-15T12:30:00Z");
        assert_eq!(value["comments"][0]["content"], "held comment body");
        assert!(value.get("reportReasons").is_none());
        assert_eq!(SealedCopy::from_json(&bytes).unwrap(), copy);

        let printed = format!("{copy:?} {:?} {:?}", copy.replies[0], copy.comments[0]);
        for secret in [
            "held reply body",
            "held coached body",
            "held passage",
            "held comment body",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked in {printed}");
        }
        assert!(printed.contains("reply_1") && printed.contains("comment_1"));

        // A copy without a thread serializes as before (no empty arrays).
        let plain = SealedCopy::sample(at());
        let plain_json: serde_json::Value =
            serde_json::from_slice(&plain.to_json().unwrap()).unwrap();
        assert!(plain_json.get("replies").is_none() && plain_json.get("comments").is_none());

        // Ids and times of the thread are checked like the rest.
        assert!(CopyReply::new("bad id", "a", "b", at()).is_err());
        let mut broken = copy.clone();
        broken.comments[0].created_at = "2026-11-15 12:30".into();
        assert!(broken.validate().is_err());
    }
}
