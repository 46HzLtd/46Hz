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
//! 3. [`watch_pending_masking`] wakes periodically, decrypts the pending rows
//!    (crises first, then the oldest), runs the local PII model, writes the
//!    fully masked text, clears `pending_text`, flips `mask_state = 'FULL'`, and
//!    emits the moderation/counselor SSE events that say it can be read.
//! 4. A text the model cannot answer for as a whole is read in parts. One that
//!    still fails goes to the back and is tried again later
//!    ([`MaskingRetries`]): it never stops the rows behind it.
//!
//! A letter or reply that reads as a crisis is announced to staff when it is
//! sent, also while it waits here (`maskingPending` in `moderation.alert`).
//!
//! **Privacy**: user text and decrypted payloads are never logged and are
//! zeroized as soon as masking finishes.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use hz_ai::offline::{screen_reply_risk_level, screen_risk_level};
use hz_ai::pii_local::{LocalPiiClient, LocalPiiResult, MaskKind, failure_is_about_the_text};
use hz_core::events::{CounselLetter, HzEvent, ModerationAlert};
use hz_core::moderation::action;
use hz_core::routing::should_show_support_resources;
use hz_core::{LetterPool, LetterStatus, ModerationTargetType, RiskLevel};
use hz_storage::{
    CompletePendingComment, CompletePendingLetter, CompletePendingReply, PendingMaskingItem,
    PendingMaskingKind, StorageError,
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zeroize::Zeroize;

use crate::secrets::{CipherError, PendingTextCipher};
use crate::state::AppState;

pub const KIND_LETTER: &str = "letter";
pub const KIND_REPLY: &str = "reply";
pub const KIND_COMMENT: &str = "comment";

const DRAIN_INTERVAL: Duration = Duration::from_secs(10);
/// Rows one pass looks at; far more than ever wait.
const QUEUE_ROWS: u32 = 10_000;
/// Rows one pass tries before the queue is read again.
const PASS_ROWS: usize = 32;
/// Rows that may fail in one pass; failing takes the model longest, and a crisis
/// that came meanwhile must not wait for all of them.
const PASS_FAILURES: usize = 3;
/// The wait after the first failure of a row; it doubles with each further one.
const FIRST_RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(10 * 60);
/// A crisis keeps its place before all others until it has failed so often.
const CRISIS_TRIES: u32 = 3;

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
    /// Rows the model answered nothing usable for; they are tried again later.
    pub masking_failed: usize,
    pub aborted_model_unavailable: bool,
    /// The pass ended at [`PASS_ROWS`] or [`PASS_FAILURES`]; more rows wait.
    pub more: bool,
}

impl DrainReport {
    pub fn total_drained(&self) -> usize {
        self.letters_drained + self.replies_drained + self.comments_drained
    }
}

/// Rows that failed before: how often, and when to try again. A row that keeps
/// failing goes behind every other one and is tried ever more rarely, so it
/// never holds up the queue. Kept in memory only: a restart tries each at once.
/// Times are [`hz_scheduler::Clock::monotonic`] readings.
#[derive(Debug, Default)]
pub struct MaskingRetries(HashMap<PendingMaskingItem, Retry>);

#[derive(Debug, Default)]
struct Retry {
    failures: u32,
    not_before: Duration,
    /// The model went down while it read this text.
    suspected: bool,
}

impl MaskingRetries {
    fn failures(&self, item: &PendingMaskingItem) -> u32 {
        self.0.get(item).map_or(0, |retry| retry.failures)
    }

    /// Lower goes first; the order of the queue holds among equals.
    fn rank(&self, item: &PendingMaskingItem) -> u32 {
        match self.failures(item) {
            failures if item.crisis && failures < CRISIS_TRIES => 0,
            failures => failures,
        }
    }

    fn is_due(&self, item: &PendingMaskingItem, now: Duration) -> bool {
        self.0.get(item).is_none_or(|retry| retry.not_before <= now)
    }

    /// Notes a failure and returns how many there were.
    fn failed(&mut self, item: &PendingMaskingItem, now: Duration) -> u32 {
        let retry = self.0.entry(item.clone()).or_default();
        retry.failures += 1;
        let wait = FIRST_RETRY * (1 << (retry.failures - 1).min(10));
        retry.not_before = now + wait.min(LONGEST_RETRY);
        retry.failures
    }

    /// Notes that the model went down while it read this text. That is chance
    /// the first time and costs nothing; from the second time on it is the text
    /// (`true`).
    fn took_the_model_down(&mut self, item: &PendingMaskingItem) -> bool {
        let retry = self.0.entry(item.clone()).or_default();
        std::mem::replace(&mut retry.suspected, true)
    }

    /// The database refused the row, which says nothing about its text.
    fn refused(&mut self, item: &PendingMaskingItem, now: Duration) {
        self.0.entry(item.clone()).or_default().not_before = now + FIRST_RETRY;
    }

    /// Forgets the rows that no longer wait.
    fn keep_only(&mut self, waiting: &[PendingMaskingItem]) {
        if !self.0.is_empty() {
            let waiting: HashSet<&PendingMaskingItem> = waiting.iter().collect();
            self.0.retain(|item, _| waiting.contains(item));
        }
    }
}

/// What became of one row in a pass.
enum Outcome {
    Drained,
    /// It no longer waits, or its writer changed it meanwhile.
    Left,
    /// The database refused it this time.
    Refused,
    /// Its encrypted text cannot be read with this server's key.
    Unreadable(&'static str),
    /// The model gave no usable answer (an error code).
    Failed(String),
}

/// Masks `text`; one the model cannot answer for as a whole is read in parts.
async fn mask(
    client: &LocalPiiClient,
    text: &str,
    language: &str,
    kind: MaskKind,
) -> Result<LocalPiiResult, Outcome> {
    match client.mask(text, language, kind).await {
        Err(err) if failure_is_about_the_text(&err) => {
            client.mask_in_parts(text, language, kind).await
        }
        result => result,
    }
    .map(|mut masked| {
        // PostgreSQL stores no NUL, and would refuse the row each time.
        masked.masked_text.retain(|c| c != '\0');
        masked
    })
    .map_err(|err| Outcome::Failed(err.code()))
}

/// Runs one drain pass over the letters, replies and comments that wait: the
/// crises first, then the oldest, and behind them the rows that failed before
/// (a crisis only after [`CRISIS_TRIES`]).
///
/// One text the model cannot mask never stops the others, not even one that
/// takes the model down with it. The model is asked about a fixed text first and
/// after each failure. When it does not answer, the pass ends and no row counts as
/// failed, so an outage costs none its place; only a row that was being read when
/// the model went down a second time does.
pub async fn drain_pending_once(state: &AppState, retries: &mut MaskingRetries) -> DrainReport {
    let mut report = DrainReport::default();
    let Some(local_pii) = state.local_pii.as_deref() else {
        return report;
    };
    let mut queue = match state.storage.pending_masking_queue(QUEUE_ROWS).await {
        Ok(queue) => queue,
        Err(err) => {
            tracing::warn!(
                target: "hz_server::pending_drain",
                error = %err,
                "failed to list the rows that wait for masking"
            );
            return report;
        }
    };
    retries.keep_only(&queue);
    let now = state.clock.monotonic();
    queue.retain(|item| retries.is_due(item, now));
    if queue.is_empty() {
        return report;
    }
    queue.sort_by_key(|item| retries.rank(item));

    if !model_answers(local_pii).await {
        report.aborted_model_unavailable = true;
        return report;
    }
    let mut refused = 0;
    for (done, item) in queue.iter().enumerate() {
        if done == PASS_ROWS || report.masking_failed + refused == PASS_FAILURES {
            // A database that refuses writes gets a pause.
            report.more = refused == 0;
            break;
        }
        let outcome = match item.kind {
            PendingMaskingKind::Letter => drain_letter(state, local_pii, &item.id).await,
            PendingMaskingKind::Reply => drain_reply(state, local_pii, &item.id).await,
            PendingMaskingKind::Comment => drain_comment(state, local_pii, &item.id).await,
        };
        match outcome {
            Outcome::Drained => match item.kind {
                PendingMaskingKind::Letter => report.letters_drained += 1,
                PendingMaskingKind::Reply => report.replies_drained += 1,
                PendingMaskingKind::Comment => report.comments_drained += 1,
            },
            Outcome::Left => {}
            Outcome::Refused => {
                refused += 1;
                retries.refused(item, state.clock.monotonic());
            }
            Outcome::Unreadable(reason) => {
                report.decrypt_failed += 1;
                let failures = retries.failed(item, state.clock.monotonic());
                tracing::warn!(
                    target: "hz_server::pending_drain",
                    kind = ?item.kind,
                    id = %item.id,
                    reason,
                    failures,
                    "failed to decrypt a row that waits for masking; check HZ_PENDING_TEXT_KEY"
                );
            }
            Outcome::Failed(code) => {
                let answers = model_answers(local_pii).await;
                if answers || retries.took_the_model_down(item) {
                    report.masking_failed += 1;
                    let failures = retries.failed(item, state.clock.monotonic());
                    tracing::warn!(
                        target: "hz_server::pending_drain",
                        kind = ?item.kind,
                        id = %item.id,
                        %code,
                        failures,
                        "the local PII model could not mask this text; it is tried again later and the others go on"
                    );
                }
                if !answers {
                    report.aborted_model_unavailable = true;
                    break;
                }
            }
        }
    }
    report
}

async fn model_answers(client: &LocalPiiClient) -> bool {
    match client.check().await {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(
                target: "hz_server::pending_drain",
                code = %err.code(),
                "local PII model unavailable during drain; retrying next tick"
            );
            false
        }
    }
}

async fn drain_letter(state: &AppState, local_pii: &LocalPiiClient, id: &str) -> Outcome {
    let row = match state.storage.pending_masking_letter(id).await {
        Ok(Some(row)) => row,
        Ok(None) => return Outcome::Left,
        Err(err) => return storage_failed(id, &err),
    };
    let Some(encrypted) = row.pending_text.as_deref() else {
        return Outcome::Unreadable("missing_pending_text");
    };
    let mut payload = match decrypt_letter(&state.pending_cipher, id, encrypted) {
        Ok(payload) => payload,
        Err(err) => return Outcome::Unreadable(err.code()),
    };
    let masked = mask_both(
        local_pii,
        &payload.raw_text,
        &payload.processed_text,
        &payload.language,
        MaskKind::Letter,
    )
    .await;
    payload.zeroize();
    let (raw, processed) = match masked {
        Ok(masked) => masked,
        Err(outcome) => return outcome,
    };

    let mut risk_level = row
        .risk_level
        .combine_for_letter(raw.risk_hint.minimum_risk_level())
        .combine_for_letter(processed.risk_hint.minimum_risk_level());
    for text in [&raw.masked_text, &processed.masked_text] {
        if let Some(level) = screen_risk_level(text) {
            risk_level = risk_level.combine_for_letter(level);
        }
    }
    let now = state.now();
    let update = CompletePendingLetter {
        id: row.id,
        masked_from: encrypted.to_owned(),
        raw_text: raw.masked_text,
        processed_text: processed.masked_text,
        risk_level,
    };
    let letter = match state
        .storage
        .complete_pending_letter_masking(update, now)
        .await
    {
        Ok(Some(letter)) => letter,
        Ok(None) => return Outcome::Left,
        Err(err) => return storage_failed(id, &err),
    };
    if letter.status != LetterStatus::Draft {
        // Again for a letter announced while it waited: now it can be opened.
        if should_show_support_resources(letter.risk_level) {
            announce(state, ModerationTargetType::Letter, id, letter.risk_level);
        }
        if letter.pool == LetterPool::Counselor && letter.status != LetterStatus::Rejected {
            state.bus.publish(HzEvent::CounselLetter(CounselLetter {
                letter_id: letter.id,
                risk_level: letter.risk_level,
                at: now,
            }));
        }
    }
    Outcome::Drained
}

async fn drain_reply(state: &AppState, local_pii: &LocalPiiClient, id: &str) -> Outcome {
    let row = match state.storage.pending_masking_reply(id).await {
        Ok(Some(row)) => row,
        Ok(None) => return Outcome::Left,
        Err(err) => return storage_failed(id, &err),
    };
    let Some(encrypted) = row.pending_text.as_deref() else {
        return Outcome::Unreadable("missing_pending_text");
    };
    let mut payload = match decrypt_reply(&state.pending_cipher, id, encrypted) {
        Ok(payload) => payload,
        Err(err) => return Outcome::Unreadable(err.code()),
    };
    let masked = mask_both(
        local_pii,
        &payload.raw_text,
        &payload.coached_text,
        &payload.language,
        MaskKind::Reply,
    )
    .await;
    payload.zeroize();
    let (raw, coached) = match masked {
        Ok(masked) => masked,
        Err(outcome) => return outcome,
    };

    let mut risk_level = row
        .risk_level
        .unwrap_or(RiskLevel::Sensitive)
        .max(raw.risk_hint.minimum_risk_level())
        .max(coached.risk_hint.minimum_risk_level());
    for text in [&raw.masked_text, &coached.masked_text] {
        if let Some(level) = screen_reply_risk_level(text) {
            risk_level = risk_level.max(level);
        }
    }
    let update = CompletePendingReply {
        id: row.id,
        raw_text: raw.masked_text,
        coached_text: coached.masked_text,
        risk_level,
    };
    match state
        .storage
        .complete_pending_reply_masking(update, state.now())
        .await
    {
        Ok(Some(reply)) => {
            if reply.risk_level.is_some_and(should_show_support_resources) {
                let level = reply.risk_level.unwrap_or(risk_level);
                announce(state, ModerationTargetType::Reply, id, level);
            }
            Outcome::Drained
        }
        Ok(None) => Outcome::Left,
        Err(err) => storage_failed(id, &err),
    }
}

async fn drain_comment(state: &AppState, local_pii: &LocalPiiClient, id: &str) -> Outcome {
    let row = match state.storage.pending_masking_comment(id).await {
        Ok(Some(row)) => row,
        Ok(None) => return Outcome::Left,
        Err(err) => return storage_failed(id, &err),
    };
    let Some(encrypted) = row.pending_text.as_deref() else {
        return Outcome::Unreadable("missing_pending_text");
    };
    let mut payload = match decrypt_comment(&state.pending_cipher, id, encrypted) {
        Ok(payload) => payload,
        Err(err) => return Outcome::Unreadable(err.code()),
    };
    let masked = async {
        let content = mask(
            local_pii,
            &payload.content,
            &payload.language,
            MaskKind::Comment,
        )
        .await?;
        let selected = if payload.selected_text.is_empty() {
            String::new()
        } else {
            mask(
                local_pii,
                &payload.selected_text,
                &payload.language,
                MaskKind::Comment,
            )
            .await?
            .masked_text
        };
        Ok((content.masked_text, selected))
    }
    .await;
    payload.zeroize();
    let (content, selected_text) = match masked {
        Ok(masked) => masked,
        Err(outcome) => return outcome,
    };
    let update = CompletePendingComment {
        id: row.id,
        selected_text,
        content,
    };
    match state
        .storage
        .complete_pending_comment_masking(update, state.now())
        .await
    {
        Ok(true) => Outcome::Drained,
        Ok(false) => Outcome::Left,
        Err(err) => storage_failed(id, &err),
    }
}

/// Masks what was written and what is shown of it (often the same text).
async fn mask_both(
    client: &LocalPiiClient,
    written: &str,
    shown: &str,
    language: &str,
    kind: MaskKind,
) -> Result<(LocalPiiResult, LocalPiiResult), Outcome> {
    let first = mask(client, written, language, kind).await?;
    let second = if shown == written {
        first.clone()
    } else {
        mask(client, shown, language, kind).await?
    };
    Ok((first, second))
}

fn announce(state: &AppState, target: ModerationTargetType, id: &str, risk_level: RiskLevel) {
    state.bus.publish(HzEvent::ModerationAlert(ModerationAlert {
        target_type: target.as_str().to_owned(),
        target_id: id.to_owned(),
        risk_level,
        action: action::SAFETY_ROUTED.to_owned(),
        at: state.now(),
        masking_pending: None,
    }));
}

fn storage_failed(id: &str, err: &StorageError) -> Outcome {
    tracing::warn!(
        target: "hz_server::pending_drain",
        %id,
        error = %err,
        "the database refused a row that waits for masking"
    );
    Outcome::Refused
}

/// Background daemon started when `HZ_AI_PII_ENABLED=true`. Periodically drains
/// rows parked in `mask_state = 'PENDING'` until `stop` turns `true`.
pub async fn watch_pending_masking(state: AppState, mut stop: watch::Receiver<bool>) {
    let mut retries = MaskingRetries::default();
    let mut wait = DRAIN_INTERVAL;
    loop {
        let stopped = tokio::select! {
            _ = stop.wait_for(|stopped| *stopped) => true,
            () = tokio::time::sleep(wait) => false,
        };
        if stopped {
            break;
        }
        let report = drain_pending_once(&state, &mut retries).await;
        // A long queue goes on at once, and a crisis that came meanwhile is
        // first in the next pass.
        wait = if report.more {
            Duration::ZERO
        } else {
            DRAIN_INTERVAL
        };
        if report.total_drained() > 0 {
            tracing::info!(
                target: "hz_server::pending_drain",
                letters = report.letters_drained,
                replies = report.replies_drained,
                comments = report.comments_drained,
                decrypt_failed = report.decrypt_failed,
                masking_failed = report.masking_failed,
                "drained pending local-PII masking rows"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, crisis: bool) -> PendingMaskingItem {
        PendingMaskingItem {
            kind: PendingMaskingKind::Letter,
            id: id.to_owned(),
            crisis,
            updated_at: chrono::DateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_crisis_keeps_its_place_for_its_first_tries() {
        let (crisis, plain) = (item("crisis", true), item("plain", false));
        let mut retries = MaskingRetries::default();
        let start = Duration::ZERO;
        let ranks: Vec<_> = (0..5)
            .map(|_| {
                retries.failed(&crisis, start);
                retries.failed(&plain, start);
                (retries.rank(&crisis), retries.rank(&plain))
            })
            .collect();
        assert_eq!(ranks, [(0, 1), (0, 2), (3, 3), (4, 4), (5, 5)]);
        // The text its writer sends instead starts afresh.
        let changed = PendingMaskingItem {
            updated_at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::seconds(1),
            ..crisis
        };
        assert!(retries.is_due(&changed, start) && retries.failures(&changed) == 0);
        // Neither an outage nor the database costs a text its place.
        assert!(!retries.took_the_model_down(&changed));
        assert!(retries.is_due(&changed, start));
        retries.refused(&changed, start);
        assert!(!retries.is_due(&changed, start) && retries.is_due(&changed, FIRST_RETRY));
        assert_eq!(retries.failures(&changed), 0);
        assert!(retries.took_the_model_down(&changed));
    }

    #[test]
    fn a_row_that_keeps_failing_is_tried_ever_more_rarely() {
        let (bad, good) = (item("bad", false), item("good", false));
        let start = Duration::from_secs(1_000);
        let mut retries = MaskingRetries::default();
        assert!(retries.is_due(&bad, start));
        let mut waits = Vec::new();
        for _ in 0..40 {
            retries.failed(&bad, start);
            waits.push((retries.0[&bad].not_before - start).as_secs());
        }
        assert_eq!(waits[..6], [30, 60, 120, 240, 480, 600]);
        assert!(waits[5..].iter().all(|wait| *wait == 600), "{waits:?}");
        assert!(!retries.is_due(&bad, start + Duration::from_secs(599)));
        assert!(retries.is_due(&bad, start + Duration::from_secs(600)));
        assert_eq!((retries.failures(&bad), retries.failures(&good)), (40, 0));
        // Forgotten once it no longer waits.
        retries.keep_only(&[good]);
        assert_eq!(retries.failures(&bad), 0);
    }
}
