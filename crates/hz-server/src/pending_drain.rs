//! Pending local-PII masking payloads and background drain worker.
//!
//! When `HZ_AI_PII_ENABLED=true` and the loopback local PII model temporarily
//! fails during a letter, reply, or comment submission:
//!
//! 1. The unmasked original text is still sealed into `46hz-raw-v1` at receipt.
//! 2. The rule-masked text is encrypted with [`PendingTextCipher`]
//!    (`HZ_PENDING_TEXT_KEY`, AES-256-GCM bound to row kind + id) and stored in
//!    `pending_text`, while readable text columns stay empty (`""`) and
//!    `mask_state = 'PENDING'`.
//! 3. [`watch_pending_masking`] wakes periodically, decrypts pending rows oldest
//!    first, runs the local PII model, writes the fully masked text, clears
//!    `pending_text`, flips `mask_state = 'FULL'`, and emits any deferred
//!    moderation/counselor SSE events.
//!
//! **Privacy**: user text and decrypted payloads are never logged and are
//! zeroized as soon as masking finishes.

use std::collections::HashSet;
use std::time::Duration;

use hz_ai::offline::{screen_reply_risk_level, screen_risk_level};
use hz_ai::pii_local::MaskKind;
use hz_core::events::{CounselLetter, HzEvent, ModerationAlert};
use hz_core::moderation::action;
use hz_core::routing::should_show_support_resources;
use hz_core::{LetterPool, LetterStatus, ModerationTargetType, RiskLevel};
use hz_storage::{CompletePendingComment, CompletePendingLetter, CompletePendingReply};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zeroize::Zeroize;

use crate::secrets::{CipherError, PendingTextCipher};
use crate::state::AppState;

pub const KIND_LETTER: &str = "letter";
pub const KIND_REPLY: &str = "reply";
pub const KIND_COMMENT: &str = "comment";

const BATCH_SIZE: u32 = 32;
const DRAIN_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingLetterPayload {
    pub raw_text: String,
    pub processed_text: String,
    pub language: String,
}

impl Zeroize for PendingLetterPayload {
    fn zeroize(&mut self) {
        self.raw_text.zeroize();
        self.processed_text.zeroize();
        self.language.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingReplyPayload {
    pub raw_text: String,
    pub coached_text: String,
    pub language: String,
}

impl Zeroize for PendingReplyPayload {
    fn zeroize(&mut self) {
        self.raw_text.zeroize();
        self.coached_text.zeroize();
        self.language.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCommentPayload {
    pub selected_text: String,
    pub content: String,
    pub language: String,
}

impl Zeroize for PendingCommentPayload {
    fn zeroize(&mut self) {
        self.selected_text.zeroize();
        self.content.zeroize();
        self.language.zeroize();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingPayloadError {
    Cipher(CipherError),
    Json,
}

impl PendingPayloadError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Cipher(CipherError::NotEncrypted) => "not_encrypted",
            Self::Cipher(CipherError::Malformed) => "malformed_ciphertext",
            Self::Cipher(CipherError::Authentication) => "authentication_failed",
            Self::Json => "malformed_json",
        }
    }
}

fn encrypt_json<T: Serialize>(
    cipher: &PendingTextCipher,
    kind: &str,
    id: &str,
    payload: &T,
) -> String {
    let mut json = serde_json::to_string(payload).expect("pending payload serializes to JSON");
    let encrypted = cipher.encrypt(kind, id, &json);
    json.zeroize();
    encrypted
}

fn decrypt_json<T: for<'de> Deserialize<'de>>(
    cipher: &PendingTextCipher,
    kind: &str,
    id: &str,
    value: &str,
) -> Result<T, PendingPayloadError> {
    let mut json = cipher
        .decrypt(kind, id, value)
        .map_err(PendingPayloadError::Cipher)?;
    let parsed = serde_json::from_str(&json).map_err(|_| PendingPayloadError::Json);
    json.zeroize();
    parsed
}

pub fn encrypt_letter(
    cipher: &PendingTextCipher,
    letter_id: &str,
    payload: &PendingLetterPayload,
) -> String {
    encrypt_json(cipher, KIND_LETTER, letter_id, payload)
}

pub fn decrypt_letter(
    cipher: &PendingTextCipher,
    letter_id: &str,
    value: &str,
) -> Result<PendingLetterPayload, PendingPayloadError> {
    decrypt_json(cipher, KIND_LETTER, letter_id, value)
}

pub fn encrypt_reply(
    cipher: &PendingTextCipher,
    reply_id: &str,
    payload: &PendingReplyPayload,
) -> String {
    encrypt_json(cipher, KIND_REPLY, reply_id, payload)
}

pub fn decrypt_reply(
    cipher: &PendingTextCipher,
    reply_id: &str,
    value: &str,
) -> Result<PendingReplyPayload, PendingPayloadError> {
    decrypt_json(cipher, KIND_REPLY, reply_id, value)
}

pub fn encrypt_comment(
    cipher: &PendingTextCipher,
    comment_id: &str,
    payload: &PendingCommentPayload,
) -> String {
    encrypt_json(cipher, KIND_COMMENT, comment_id, payload)
}

pub fn decrypt_comment(
    cipher: &PendingTextCipher,
    comment_id: &str,
    value: &str,
) -> Result<PendingCommentPayload, PendingPayloadError> {
    decrypt_json(cipher, KIND_COMMENT, comment_id, value)
}

/// Summary of one drain pass (counts only, never text).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainReport {
    pub letters_drained: usize,
    pub replies_drained: usize,
    pub comments_drained: usize,
    pub decrypt_failed: usize,
    pub aborted_model_unavailable: bool,
}

impl DrainReport {
    pub fn total_drained(&self) -> usize {
        self.letters_drained + self.replies_drained + self.comments_drained
    }
}

/// Runs one oldest-first drain pass across pending letters, replies, and
/// comments. Stops early if the local PII model returns an error so a dead
/// model is not hammered.
pub async fn drain_pending_once(state: &AppState) -> DrainReport {
    let mut report = DrainReport::default();
    let Some(local_pii) = state.local_pii.as_deref() else {
        return report;
    };

    // 1. Letters (oldest first).
    let mut skipped_letters = HashSet::new();
    loop {
        let batch = match state.storage.list_pending_masking_letters(BATCH_SIZE).await {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    error = %err,
                    "failed to list pending-masking letters"
                );
                break;
            }
        };
        let mut progressed = false;
        for row in batch {
            if skipped_letters.contains(&row.id) {
                continue;
            }
            let Some(encrypted) = row.pending_text.as_deref() else {
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    kind = KIND_LETTER,
                    id = %row.id,
                    reason = "missing_pending_text",
                    "skipping pending-masking row without encrypted payload"
                );
                report.decrypt_failed += 1;
                skipped_letters.insert(row.id);
                continue;
            };
            let mut payload = match decrypt_letter(&state.pending_cipher, &row.id, encrypted) {
                Ok(p) => p,
                Err(err) => {
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_LETTER,
                        id = %row.id,
                        reason = err.code(),
                        "failed to decrypt pending-masking row; check HZ_PENDING_TEXT_KEY"
                    );
                    report.decrypt_failed += 1;
                    skipped_letters.insert(row.id);
                    continue;
                }
            };
            let raw_res = match local_pii
                .mask(&payload.raw_text, &payload.language, MaskKind::Letter)
                .await
            {
                Ok(res) => res,
                Err(err) => {
                    payload.zeroize();
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_LETTER,
                        code = %err.code(),
                        "local PII model unavailable during drain; retrying next tick"
                    );
                    report.aborted_model_unavailable = true;
                    return report;
                }
            };
            let (masked_processed, proc_risk_hint) = if payload.processed_text == payload.raw_text {
                (raw_res.masked_text.clone(), raw_res.risk_hint)
            } else {
                match local_pii
                    .mask(&payload.processed_text, &payload.language, MaskKind::Letter)
                    .await
                {
                    Ok(res) => (res.masked_text, res.risk_hint),
                    Err(err) => {
                        payload.zeroize();
                        tracing::warn!(
                            target: "hz_server::pending_drain",
                            kind = KIND_LETTER,
                            code = %err.code(),
                            "local PII model unavailable during drain; retrying next tick"
                        );
                        report.aborted_model_unavailable = true;
                        return report;
                    }
                }
            };
            payload.zeroize();

            let mut risk_level = row
                .risk_level
                .max(raw_res.risk_hint.minimum_risk_level())
                .max(proc_risk_hint.minimum_risk_level());
            if let Some(level) = screen_risk_level(&raw_res.masked_text) {
                risk_level = risk_level.max(level);
            }
            if let Some(level) = screen_risk_level(&masked_processed) {
                risk_level = risk_level.max(level);
            }
            let now = state.now();
            match state
                .storage
                .complete_pending_letter_masking(
                    CompletePendingLetter {
                        id: row.id.clone(),
                        raw_text: raw_res.masked_text,
                        processed_text: masked_processed,
                        risk_level,
                    },
                    now,
                )
                .await
            {
                Ok(Some(letter)) => {
                    progressed = true;
                    report.letters_drained += 1;
                    if letter.status != LetterStatus::Draft {
                        if should_show_support_resources(letter.risk_level) {
                            state.bus.publish(HzEvent::ModerationAlert(ModerationAlert {
                                target_type: ModerationTargetType::Letter.as_str().to_owned(),
                                target_id: letter.id.clone(),
                                risk_level: letter.risk_level,
                                action: action::SAFETY_ROUTED.to_owned(),
                                at: now,
                            }));
                        }
                        if letter.pool == LetterPool::Counselor
                            && letter.status != LetterStatus::Rejected
                        {
                            state.bus.publish(HzEvent::CounselLetter(CounselLetter {
                                letter_id: letter.id.clone(),
                                risk_level: letter.risk_level,
                                at: now,
                            }));
                        }
                    }
                }
                Ok(None) => {
                    skipped_letters.insert(row.id);
                }
                Err(err) => {
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_LETTER,
                        id = %row.id,
                        error = %err,
                        "failed to persist completed pending-masking letter"
                    );
                    skipped_letters.insert(row.id);
                }
            }
        }
        if !progressed {
            break;
        }
    }

    // 2. Replies (oldest first).
    let mut skipped_replies = HashSet::new();
    loop {
        let batch = match state.storage.list_pending_masking_replies(BATCH_SIZE).await {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    error = %err,
                    "failed to list pending-masking replies"
                );
                break;
            }
        };
        let mut progressed = false;
        for row in batch {
            if skipped_replies.contains(&row.id) {
                continue;
            }
            let Some(encrypted) = row.pending_text.as_deref() else {
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    kind = KIND_REPLY,
                    id = %row.id,
                    reason = "missing_pending_text",
                    "skipping pending-masking row without encrypted payload"
                );
                report.decrypt_failed += 1;
                skipped_replies.insert(row.id);
                continue;
            };
            let mut payload = match decrypt_reply(&state.pending_cipher, &row.id, encrypted) {
                Ok(p) => p,
                Err(err) => {
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_REPLY,
                        id = %row.id,
                        reason = err.code(),
                        "failed to decrypt pending-masking row; check HZ_PENDING_TEXT_KEY"
                    );
                    report.decrypt_failed += 1;
                    skipped_replies.insert(row.id);
                    continue;
                }
            };
            let raw_res = match local_pii
                .mask(&payload.raw_text, &payload.language, MaskKind::Reply)
                .await
            {
                Ok(res) => res,
                Err(err) => {
                    payload.zeroize();
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_REPLY,
                        code = %err.code(),
                        "local PII model unavailable during drain; retrying next tick"
                    );
                    report.aborted_model_unavailable = true;
                    return report;
                }
            };
            let (masked_coached, coached_risk_hint) = if payload.coached_text == payload.raw_text {
                (raw_res.masked_text.clone(), raw_res.risk_hint)
            } else {
                match local_pii
                    .mask(&payload.coached_text, &payload.language, MaskKind::Reply)
                    .await
                {
                    Ok(res) => (res.masked_text, res.risk_hint),
                    Err(err) => {
                        payload.zeroize();
                        tracing::warn!(
                            target: "hz_server::pending_drain",
                            kind = KIND_REPLY,
                            code = %err.code(),
                            "local PII model unavailable during drain; retrying next tick"
                        );
                        report.aborted_model_unavailable = true;
                        return report;
                    }
                }
            };
            payload.zeroize();

            let mut risk_level = row
                .risk_level
                .unwrap_or(RiskLevel::Sensitive)
                .max(raw_res.risk_hint.minimum_risk_level())
                .max(coached_risk_hint.minimum_risk_level());
            if let Some(level) = screen_reply_risk_level(&raw_res.masked_text) {
                risk_level = risk_level.max(level);
            }
            if let Some(level) = screen_reply_risk_level(&masked_coached) {
                risk_level = risk_level.max(level);
            }
            let now = state.now();
            match state
                .storage
                .complete_pending_reply_masking(
                    CompletePendingReply {
                        id: row.id.clone(),
                        raw_text: raw_res.masked_text,
                        coached_text: masked_coached,
                        risk_level,
                    },
                    now,
                )
                .await
            {
                Ok(Some(reply)) => {
                    progressed = true;
                    report.replies_drained += 1;
                    if reply.risk_level.is_some_and(should_show_support_resources) {
                        state.bus.publish(HzEvent::ModerationAlert(ModerationAlert {
                            target_type: ModerationTargetType::Reply.as_str().to_owned(),
                            target_id: reply.id.clone(),
                            risk_level: reply.risk_level.unwrap_or(risk_level),
                            action: action::SAFETY_ROUTED.to_owned(),
                            at: now,
                        }));
                    }
                }
                Ok(None) => {
                    skipped_replies.insert(row.id);
                }
                Err(err) => {
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_REPLY,
                        id = %row.id,
                        error = %err,
                        "failed to persist completed pending-masking reply"
                    );
                    skipped_replies.insert(row.id);
                }
            }
        }
        if !progressed {
            break;
        }
    }

    // 3. Comments (oldest first).
    let mut skipped_comments = HashSet::new();
    loop {
        let batch = match state
            .storage
            .list_pending_masking_comments(BATCH_SIZE)
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    error = %err,
                    "failed to list pending-masking comments"
                );
                break;
            }
        };
        let mut progressed = false;
        for row in batch {
            if skipped_comments.contains(&row.id) {
                continue;
            }
            let Some(encrypted) = row.pending_text.as_deref() else {
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    kind = KIND_COMMENT,
                    id = %row.id,
                    reason = "missing_pending_text",
                    "skipping pending-masking row without encrypted payload"
                );
                report.decrypt_failed += 1;
                skipped_comments.insert(row.id);
                continue;
            };
            let mut payload = match decrypt_comment(&state.pending_cipher, &row.id, encrypted) {
                Ok(p) => p,
                Err(err) => {
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_COMMENT,
                        id = %row.id,
                        reason = err.code(),
                        "failed to decrypt pending-masking row; check HZ_PENDING_TEXT_KEY"
                    );
                    report.decrypt_failed += 1;
                    skipped_comments.insert(row.id);
                    continue;
                }
            };
            let content_res = match local_pii
                .mask(&payload.content, &payload.language, MaskKind::Comment)
                .await
            {
                Ok(res) => res,
                Err(err) => {
                    payload.zeroize();
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_COMMENT,
                        code = %err.code(),
                        "local PII model unavailable during drain; retrying next tick"
                    );
                    report.aborted_model_unavailable = true;
                    return report;
                }
            };
            let masked_selected = if payload.selected_text.is_empty() {
                String::new()
            } else {
                match local_pii
                    .mask(&payload.selected_text, &payload.language, MaskKind::Comment)
                    .await
                {
                    Ok(res) => res.masked_text,
                    Err(err) => {
                        payload.zeroize();
                        tracing::warn!(
                            target: "hz_server::pending_drain",
                            kind = KIND_COMMENT,
                            code = %err.code(),
                            "local PII model unavailable during drain; retrying next tick"
                        );
                        report.aborted_model_unavailable = true;
                        return report;
                    }
                }
            };
            payload.zeroize();

            match state
                .storage
                .complete_pending_comment_masking(
                    CompletePendingComment {
                        id: row.id.clone(),
                        selected_text: masked_selected,
                        content: content_res.masked_text,
                    },
                    state.now(),
                )
                .await
            {
                Ok(true) => {
                    progressed = true;
                    report.comments_drained += 1;
                }
                Ok(false) => {
                    skipped_comments.insert(row.id);
                }
                Err(err) => {
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = KIND_COMMENT,
                        id = %row.id,
                        error = %err,
                        "failed to persist completed pending-masking comment"
                    );
                    skipped_comments.insert(row.id);
                }
            }
        }
        if !progressed {
            break;
        }
    }

    report
}

/// Background daemon started when `HZ_AI_PII_ENABLED=true`. Periodically drains
/// rows parked in `mask_state = 'PENDING'` until `stop` turns `true`.
pub async fn watch_pending_masking(state: AppState, mut stop: watch::Receiver<bool>) {
    loop {
        let stopped = tokio::select! {
            _ = stop.wait_for(|stopped| *stopped) => true,
            () = tokio::time::sleep(DRAIN_INTERVAL) => false,
        };
        if stopped {
            break;
        }
        let report = drain_pending_once(&state).await;
        if report.total_drained() > 0 {
            tracing::info!(
                target: "hz_server::pending_drain",
                letters = report.letters_drained,
                replies = report.replies_drained,
                comments = report.comments_drained,
                decrypt_failed = report.decrypt_failed,
                "drained pending local-PII masking rows"
            );
        }
    }
}
