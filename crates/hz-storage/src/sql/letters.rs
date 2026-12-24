//! Author-side letter lifecycle: drafts, routing on confirm, deletion,
//! harmonic expansion, desired reply type, and the author read models.

use chrono::{DateTime, Utc};
use hz_core::lease::ClaimError;
use hz_core::moderation::{action, reason, troubling_reason};
use hz_core::routing::{letter_routing, should_mask_letter_content};
use hz_core::{
    AgeRange, HoldTargetType, Letter, LetterPool, LetterRetentionInfo, LetterStatus, MaskState,
    ModerationTargetType, OriginTargetType, OriginTier, ReplyType, RiskLevel, SealedCopyTargetType,
    UserKind, new_id,
};
use sqlx::Row;
use sqlx::any::AnyRow;

use super::disclosure::{attach_copy_to_holds, held_comments, held_replies, letter_hold_cover};
use super::origins::{
    escalate_origin_to_troubling_tx, insert_origin, recipients_text, whole_seconds,
};
use super::raw_seal::validate_raw_seal;
use super::sessions::hold_sessions_steady;
use super::{
    Audit, AuditActor, COMMENT_COLS, Conn, Dialect, LETTER_COLS, RowExt, SqlStorage,
    comment_from_row, fetch_letter, insert_event, letter_from_row, limit_or, ms, tags_json,
};
use crate::engine::{
    ConfirmDraft, DeleteLetterOutcome, DetailComment, DetailReply, ExpandOutcome,
    ExpiredMailboxDeletion, ExpiredMailboxLetter, LetterDetail, LetterPreview, NewDraft,
    ReceivedReply, SealCopyFactory, SealCopyFn, SealedCopyInput, SealedCopyReportReason, SentReply,
};
use crate::error::{StorageError, StorageResult};

const DEFAULT_SENT_REPLIES: u32 = 10;
const MAX_SENT_REPLIES: u32 = 200;
const DEFAULT_RECEIVED_REPLIES: u32 = 50;
const MAX_RECEIVED_REPLIES: u32 = 500;
pub(super) const DELETED: &str = "DELETED";

/// Preview projection (never `raw_text` / `author_id`).
pub(super) const PREVIEW_COLS: &str = "l.id, l.processed_text, l.emotion_tags, l.situation_tags, l.desired_reply_type, \
     l.risk_level, l.status, l.max_replies, l.language, l.pool, l.mask_state, l.available_at, l.created_at";

/// Replies currently consuming harmonic capacity (`status != REJECTED`).
pub(super) const ACTIVE_COUNT: &str = "(SELECT COUNT(*) FROM replies rc WHERE rc.letter_id = l.id AND rc.status <> 'REJECTED') AS active_reply_count";

/// APPROVED replies whose Schumann delay has elapsed at `$param`.
pub(super) fn delivered_count(param: usize) -> String {
    format!(
        "(SELECT COUNT(*) FROM replies rd WHERE rd.letter_id = l.id AND rd.status = 'APPROVED' \
         AND rd.mask_state = 'FULL' AND rd.delivered_at IS NOT NULL AND rd.delivered_at <= ${param}) AS delivered_reply_count"
    )
}

pub(super) fn preview_from_row(row: &AnyRow) -> StorageResult<LetterPreview> {
    Ok(LetterPreview {
        id: row.text("id")?,
        processed_text: row.text("processed_text")?,
        emotion_tags: row.tags("emotion_tags")?,
        situation_tags: row.tags("situation_tags")?,
        desired_reply_type: row.wire("desired_reply_type")?,
        risk_level: row.wire("risk_level")?,
        status: row.wire("status")?,
        max_replies: row.int32("max_replies")?,
        language: row.text("language")?,
        pool: row.wire("pool")?,
        mask_state: row.wire("mask_state")?,
        available_at: row.ts("available_at")?,
        created_at: row.ts("created_at")?,
        delivered_reply_count: row.int("delivered_reply_count")?,
        active_reply_count: row.int("active_reply_count")?,
    })
}

impl SqlStorage {
    pub(super) async fn create_draft_impl(
        &self,
        draft: NewDraft,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        if draft.max_replies < 1 {
            return Err(StorageError::validation("maxReplies", "min_1"));
        }
        let mut w = self.begin_write("create_draft").await?;
        let result = create_draft_tx(w.conn(), &draft, now).await;
        w.finish(result).await
    }

    pub(super) async fn get_draft_impl(
        &self,
        author_id: &str,
        letter_id: &str,
    ) -> StorageResult<Option<Letter>> {
        let sql = format!(
            "SELECT {LETTER_COLS} FROM letters l WHERE l.id = $1 AND l.author_id = $2 AND l.status = 'DRAFT'"
        );
        let row = sqlx::query(&sql)
            .bind(letter_id)
            .bind(author_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(letter_from_row).transpose()
    }

    pub(super) async fn get_draft_pending_text_impl(
        &self,
        author_id: &str,
        letter_id: &str,
    ) -> StorageResult<Option<String>> {
        let row = sqlx::query(
            "SELECT pending_text FROM letters WHERE id = $1 AND author_id = $2 AND status = 'DRAFT'",
        )
        .bind(letter_id)
        .bind(author_id)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => row.opt_text("pending_text"),
            None => Ok(None),
        }
    }

    pub(super) async fn confirm_draft_impl(
        &self,
        input: ConfirmDraft,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        let mut w = self.begin_write("confirm_draft").await?;
        let result = confirm_draft_tx(w.conn(), self.dialect, &input, now).await;
        w.finish(result).await
    }

    pub(super) async fn purge_unsent_drafts_impl(
        &self,
        created_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        const BATCH: i64 = 500;
        let mut total = 0u64;
        loop {
            let mut w = self.begin_write("purge_unsent_drafts").await?;
            // The drafts are locked before their translations go, as every
            // deletion does it (`translations::hold_target`). One its writer
            // is sending or deleting right now is left to them.
            let stale = format!(
                "SELECT l.id FROM letters l WHERE l.status = 'DRAFT' AND l.created_at < $1 \
                 ORDER BY l.created_at ASC, l.id ASC LIMIT $2{}",
                self.dialect.skip_locked_of("l")
            );
            let result = async {
                let ids = sqlx::query(&stale)
                    .bind(ms(created_before))
                    .bind(BATCH)
                    .fetch_all(w.conn())
                    .await?
                    .iter()
                    .map(|row| row.text("id"))
                    .collect::<StorageResult<Vec<_>>>()?;
                for id in &ids {
                    delete_draft(w.conn(), id).await?;
                }
                Ok(ids.len() as u64)
            }
            .await;
            let removed = w.finish(result).await?;
            total += removed;
            if removed < BATCH.unsigned_abs() {
                return Ok(total);
            }
        }
    }

    pub(super) async fn cancel_draft_impl(
        &self,
        author_id: &str,
        letter_id: &str,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("cancel_draft").await?;
        let result = async {
            let deleted = sqlx::query(
                "DELETE FROM letters WHERE id = $1 AND author_id = $2 AND status = 'DRAFT'",
            )
            .bind(letter_id)
            .bind(author_id)
            .execute(w.conn())
            .await?
            .rows_affected()
                > 0;
            if deleted {
                sqlx::query(
                    "DELETE FROM content_translations WHERE target_type = 'LETTER' AND target_id = $1",
                )
                .bind(letter_id)
                .execute(w.conn())
                .await?;
            }
            Ok(deleted)
        }
        .await;
        w.finish(result).await
    }

    pub(super) async fn delete_letter_impl(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.delete_letter_with_seal_impl(author_id, letter_id, now, None)
            .await
            .map(|_| ())
    }

    pub(super) async fn delete_letter_with_seal_impl(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<DeleteLetterOutcome> {
        let mut w = self.begin_write("delete_letter").await?;
        let result = delete_letter_tx(
            w.conn(),
            self.dialect,
            author_id,
            letter_id,
            now,
            seal_copy,
            DeleteBy::Author,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn delete_expired_mailbox_letters_impl(
        &self,
        expired_before: DateTime<Utc>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
        limit: u32,
    ) -> StorageResult<ExpiredMailboxDeletion> {
        let limit = limit.clamp(1, 1000) as usize;
        // Letters looked at per run: a kept letter (no sealed copy yet) never
        // stops the ones behind it, yet one run stays short.
        let scan_cap = limit.saturating_mul(5);
        let mut run = ExpiredMailboxDeletion::default();
        let mut scanned = 0usize;
        // Keyset of the last letter looked at: (stamp, created_at, id).
        let mut after: Option<(i64, i64, String)> = None;
        'pages: loop {
            let page = match self
                .expired_mailbox_page(expired_before, after.as_ref(), limit)
                .await
            {
                Ok(page) => page,
                Err(error) => return finish_expired_run(run, error),
            };
            if page.is_empty() {
                break;
            }
            for candidate in page {
                scanned += 1;
                after = Some((
                    candidate.stamp,
                    candidate.created_at,
                    candidate.letter_id.clone(),
                ));
                match self
                    .delete_one_expired(&candidate, expired_before, now, seal_copy.as_ref())
                    .await
                {
                    Ok(Some(deleted)) => run.deleted.push(deleted),
                    Ok(None) => {}
                    Err(StorageError::Conflict(message)) if message == SEALED_COPY_REQUIRED => {
                        run.kept_for_seal += 1;
                    }
                    // Deleted by its author in the meantime.
                    Err(StorageError::NotFound) => {}
                    Err(error) => return finish_expired_run(run, error),
                }
                if run.deleted.len() >= limit || scanned >= scan_cap {
                    break 'pages;
                }
            }
        }
        Ok(run)
    }

    /// One page of letters of expired mailboxes, oldest stamp first (so a
    /// backlog drains in the order mailboxes expired), after `after`.
    async fn expired_mailbox_page(
        &self,
        expired_before: DateTime<Utc>,
        after: Option<&(i64, i64, String)>,
        limit: usize,
    ) -> StorageResult<Vec<ExpiredCandidate>> {
        const BASE: &str = "SELECT l.id, l.author_id, l.status, l.pool, l.created_at, u.sessions_expired_at \
             FROM letters l JOIN users u ON u.id = l.author_id \
             WHERE u.sessions_expired_at IS NOT NULL AND u.sessions_expired_at <= $1 \
             AND NOT EXISTS (SELECT 1 FROM user_sessions s WHERE s.user_id = u.id)";
        const ORDER: &str = " ORDER BY u.sessions_expired_at ASC, l.created_at ASC, l.id ASC";
        let page = i64::try_from(limit).unwrap_or(1000);
        let rows = match after {
            None => {
                sqlx::query(&format!("{BASE}{ORDER} LIMIT $2"))
                    .bind(ms(expired_before))
                    .bind(page)
                    .fetch_all(&self.pool)
                    .await?
            }
            Some((stamp, created_at, id)) => {
                sqlx::query(&format!(
                    "{BASE} AND (u.sessions_expired_at > $2 OR (u.sessions_expired_at = $2 \
                     AND (l.created_at > $3 OR (l.created_at = $3 AND l.id > $4)))){ORDER} LIMIT $5"
                ))
                .bind(ms(expired_before))
                .bind(*stamp)
                .bind(*created_at)
                .bind(id.as_str())
                .bind(page)
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter()
            .map(|row| {
                Ok(ExpiredCandidate {
                    letter_id: row.text("id")?,
                    author_id: row.text("author_id")?,
                    // Only an APPROVED letter of the peer pool was ever in a
                    // peer's pool: a counselor-pool letter is never announced.
                    was_in_peer_pool: row.text("status")? == LetterStatus::Approved.as_str()
                        && row.wire::<LetterPool>("pool")? == LetterPool::Peer,
                    created_at: row
                        .try_get::<i64, _>("created_at")
                        .map_err(StorageError::from)?,
                    stamp: row
                        .try_get::<i64, _>("sessions_expired_at")
                        .map_err(StorageError::from)?,
                })
            })
            .collect()
    }

    /// Deletes one letter of an expired mailbox in its own write transaction,
    /// after checking again that the mailbox is still without a session.
    async fn delete_one_expired(
        &self,
        candidate: &ExpiredCandidate,
        expired_before: DateTime<Utc>,
        now: DateTime<Utc>,
        seal_copy: Option<&SealCopyFactory>,
    ) -> StorageResult<Option<ExpiredMailboxLetter>> {
        let mut w = self.begin_write("delete_expired_mailbox_letter").await?;
        let result = delete_expired_letter_tx(
            w.conn(),
            self.dialect,
            candidate,
            expired_before,
            now,
            seal_copy.and_then(|make| make()),
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn letter_retention_info_impl(
        &self,
        letter_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<LetterRetentionInfo> {
        let mut conn = self.pool.acquire().await?;
        let Some(troubling) = earliest_troubling_origin_for_letter(&mut conn, letter_id).await?
        else {
            return Ok(LetterRetentionInfo {
                retained_on_delete: false,
                troubling_since: None,
                troubling_reason: None,
                retained_until: None,
            });
        };
        let retained_until = OriginTier::Troubling.retention_until(
            troubling.collected_at,
            Some(troubling.troubling_since),
            0,
            troubling_retention_months,
        );
        Ok(LetterRetentionInfo {
            retained_on_delete: true,
            troubling_since: Some(troubling.troubling_since),
            troubling_reason: Some(troubling.troubling_reason),
            retained_until,
        })
    }

    pub(super) async fn expand_resonance_impl(
        &self,
        author_id: &str,
        letter_id: &str,
        expanded_max_replies: i32,
        now: DateTime<Utc>,
    ) -> StorageResult<ExpandOutcome> {
        let mut w = self.begin_write("expand_resonance").await?;
        let result = expand_tx(
            w.conn(),
            self.dialect,
            author_id,
            letter_id,
            expanded_max_replies,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn update_desired_reply_type_impl(
        &self,
        author_id: &str,
        letter_id: &str,
        reply_type: ReplyType,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        let mut w = self.begin_write("update_desired_reply_type").await?;
        let result = reply_type_tx(
            w.conn(),
            self.dialect,
            author_id,
            letter_id,
            reply_type,
            now,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn list_author_letters_impl(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<LetterPreview>> {
        // An unsent DRAFT (a preview the author never confirmed) is not a
        // letter yet: it lives only behind `GET /letters/{id}/draft`.
        let sql = format!(
            "SELECT {PREVIEW_COLS}, {}, {ACTIVE_COUNT} FROM letters l WHERE l.author_id = $1 \
             AND l.status <> 'DRAFT' ORDER BY l.created_at DESC, l.id DESC",
            delivered_count(2)
        );
        let rows = sqlx::query(&sql)
            .bind(author_id)
            .bind(ms(now))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(preview_from_row).collect()
    }

    pub(super) async fn list_sent_replies_impl(
        &self,
        responder_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<SentReply>> {
        let rows = sqlx::query(
            "SELECT r.id, r.letter_id, r.status, r.coached_text, r.mask_state, r.created_at, r.delivered_at, \
             l.desired_reply_type AS letter_desired_reply_type \
             FROM replies r JOIN letters l ON l.id = r.letter_id \
             WHERE r.responder_id = $1 ORDER BY r.created_at DESC, r.id DESC LIMIT $2",
        )
        .bind(responder_id)
        .bind(limit_or(limit, DEFAULT_SENT_REPLIES, MAX_SENT_REPLIES))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(SentReply {
                    id: row.text("id")?,
                    letter_id: row.text("letter_id")?,
                    status: row.wire("status")?,
                    coached_text: row.text("coached_text")?,
                    mask_state: row.wire("mask_state")?,
                    created_at: row.ts("created_at")?,
                    delivered_at: row.opt_ts("delivered_at")?,
                    letter_desired_reply_type: row.wire("letter_desired_reply_type")?,
                })
            })
            .collect()
    }

    pub(super) async fn list_received_replies_impl(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReceivedReply>> {
        let rows = sqlx::query(
            "SELECT r.id, r.letter_id, r.coached_text, r.created_at, r.delivered_at, ru.kind AS responder_kind, \
             (SELECT COUNT(*) FROM feedback f WHERE f.reply_id = r.id AND f.from_user_id = $1) AS feedback_count \
             FROM replies r JOIN letters l ON l.id = r.letter_id JOIN users ru ON ru.id = r.responder_id \
             WHERE l.author_id = $1 AND r.status = 'APPROVED' AND r.mask_state = 'FULL' \
             AND r.delivered_at IS NOT NULL AND r.delivered_at <= $2 \
             ORDER BY r.delivered_at DESC, r.id DESC LIMIT $3",
        )
        .bind(author_id)
        .bind(ms(now))
        .bind(limit_or(limit, DEFAULT_RECEIVED_REPLIES, MAX_RECEIVED_REPLIES))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(ReceivedReply {
                    id: row.text("id")?,
                    letter_id: row.text("letter_id")?,
                    coached_text: row.text("coached_text")?,
                    created_at: row.ts("created_at")?,
                    delivered_at: row.ts("delivered_at")?,
                    feedback_given: row.int("feedback_count")? > 0,
                    from_counselor: row.wire::<UserKind>("responder_kind")? == UserKind::Counselor,
                })
            })
            .collect()
    }

    pub(super) async fn letter_detail_impl(
        &self,
        letter_id: &str,
        viewer_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<LetterDetail>> {
        let mut conn = self.pool.acquire().await?;
        let Some(letter) = fetch_letter(&mut conn, self.dialect, letter_id, false).await? else {
            return Ok(None);
        };
        let viewer_is_author = letter.author_id == viewer_id;
        if !viewer_is_author {
            // A counselor-pool letter or a letter still waiting for local PII
            // masking is its author's alone.
            if letter.pool != LetterPool::Peer || letter.mask_state != MaskState::Full {
                return Ok(None);
            }
            let replied = sqlx::query(
                "SELECT COUNT(*) AS n FROM replies WHERE letter_id = $1 AND responder_id = $2",
            )
            .bind(letter_id)
            .bind(viewer_id)
            .fetch_one(&mut *conn)
            .await?
            .int("n")?;
            if replied == 0 {
                return Ok(None);
            }
        }

        // Delivered APPROVED replies (fully masked), plus the viewer's own reply
        // in any status (an author never has a reply of their own on their letter).
        let reply_rows = sqlx::query(
            "SELECT r.id, r.responder_id, r.coached_text, r.status, r.mask_state, r.created_at, r.delivered_at, \
             ru.kind AS responder_kind, \
             (SELECT COUNT(*) FROM feedback f WHERE f.reply_id = r.id AND f.from_user_id = $2) AS feedback_count, \
             (SELECT COUNT(*) FROM satisfaction_receipts sr WHERE sr.reply_id = r.id) AS satisfaction_count \
             FROM replies r JOIN users ru ON ru.id = r.responder_id WHERE r.letter_id = $1 \
             AND ((r.status = 'APPROVED' AND r.mask_state = 'FULL' AND r.delivered_at IS NOT NULL AND r.delivered_at <= $3) OR r.responder_id = $2) \
             ORDER BY r.created_at DESC, r.id DESC",
        )
        .bind(letter_id)
        .bind(viewer_id)
        .bind(ms(now))
        .fetch_all(&mut *conn)
        .await?;
        let replies = reply_rows
            .iter()
            .map(|row| {
                Ok(DetailReply {
                    id: row.text("id")?,
                    coached_text: row.text("coached_text")?,
                    status: row.wire("status")?,
                    mask_state: row.wire("mask_state")?,
                    created_at: row.ts("created_at")?,
                    delivered_at: row.opt_ts("delivered_at")?,
                    is_mine: row.text("responder_id")? == viewer_id,
                    feedback_given: row.int("feedback_count")? > 0,
                    satisfaction_given: viewer_is_author && row.int("satisfaction_count")? > 0,
                    from_counselor: row.wire::<UserKind>("responder_kind")? == UserKind::Counselor,
                })
            })
            .collect::<StorageResult<Vec<_>>>()?;

        // Comments follow the reply rules: the viewer's own are always shown;
        // others' only once fully masked (and for responders, once their reply
        // is APPROVED, fully masked, and delivered).
        let comments_sql = format!(
            "SELECT {COMMENT_COLS} FROM letter_comments c WHERE c.letter_id = $1 \
             AND (c.author_id = $2 OR (c.mask_state = 'FULL' AND (c.author_id = $3 OR EXISTS (SELECT 1 FROM replies rv \
             WHERE rv.letter_id = c.letter_id AND rv.responder_id = c.author_id AND rv.status = 'APPROVED' \
             AND rv.mask_state = 'FULL' AND rv.delivered_at IS NOT NULL AND rv.delivered_at <= $4)))) \
             ORDER BY c.created_at ASC, c.id ASC"
        );
        let comment_rows = sqlx::query(&comments_sql)
            .bind(letter_id)
            .bind(viewer_id)
            .bind(letter.author_id.as_str())
            .bind(ms(now))
            .fetch_all(&mut *conn)
            .await?;
        let comments = comment_rows
            .iter()
            .map(|row| {
                let comment = comment_from_row(row)?;
                let is_mine = comment.author_id == viewer_id;
                Ok(DetailComment {
                    id: comment.id,
                    selected_text: comment.selected_text,
                    content: comment.content,
                    mask_state: comment.mask_state,
                    created_at: comment.created_at,
                    is_mine,
                    can_delete: is_mine || viewer_is_author,
                })
            })
            .collect::<StorageResult<Vec<_>>>()?;

        let counts = sqlx::query(
            "SELECT \
             (SELECT COUNT(*) FROM replies WHERE letter_id = $1 AND status <> 'REJECTED') AS active_reply_count, \
             (SELECT COUNT(*) FROM replies WHERE letter_id = $1 AND status = 'APPROVED' \
              AND mask_state = 'FULL' AND delivered_at IS NOT NULL AND delivered_at <= $2) AS delivered_reply_count",
        )
        .bind(letter_id)
        .bind(ms(now))
        .fetch_one(&mut *conn)
        .await?;

        Ok(Some(LetterDetail {
            letter,
            viewer_is_author,
            replies,
            comments,
            active_reply_count: counts.int("active_reply_count")?,
            delivered_reply_count: counts.int("delivered_reply_count")?,
        }))
    }
}

async fn create_draft_tx(
    conn: &mut Conn,
    draft: &NewDraft,
    now: DateTime<Utc>,
) -> StorageResult<Letter> {
    validate_raw_seal(&draft.raw_seal)?;
    let id = match draft.letter_id.as_deref() {
        Some("") => return Err(StorageError::validation("letterId", "required")),
        Some(id) => id.to_owned(),
        None => new_id(),
    };
    let emotion_json = tags_json(&draft.emotion_tags);
    let situation_json = tags_json(&draft.situation_tags);
    let pool = author_pool(conn, &draft.author_id).await?;
    let raw_recipients = recipients_text(&draft.raw_seal.recipients);
    sqlx::query(
        "INSERT INTO letters (id, author_id, raw_text, processed_text, emotion_tags, situation_tags, \
         desired_reply_type, risk_level, language, status, max_replies, pool, available_at, dispatched_at, \
         created_at, updated_at, raw_sealed, raw_seal_state, raw_seal_signer, raw_seal_recipients, \
         mask_state, pending_text) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'DRAFT', $10, $12, $11, NULL, $11, $11, \
                 $13, $14, $15, $16, $17, $18)",
    )
    .bind(id.as_str())
    .bind(draft.author_id.as_str())
    .bind(draft.raw_text.as_str())
    .bind(draft.processed_text.as_str())
    .bind(emotion_json.as_str())
    .bind(situation_json.as_str())
    .bind(draft.desired_reply_type.as_str())
    .bind(draft.risk_level.as_str())
    .bind(draft.language.as_str())
    .bind(i64::from(draft.max_replies))
    .bind(ms(now))
    .bind(pool.as_str())
    .bind(draft.raw_seal.sealed.as_deref())
    .bind(draft.raw_seal.state.as_str())
    .bind(draft.raw_seal.signer.as_deref())
    .bind(raw_recipients.as_deref())
    .bind(draft.mask_state.as_str())
    .bind(draft.pending_text.as_deref())
    .execute(&mut *conn)
    .await?;
    Ok(Letter {
        id,
        author_id: draft.author_id.clone(),
        raw_text: draft.raw_text.clone(),
        processed_text: draft.processed_text.clone(),
        emotion_tags: super::parse_tags(Some(&emotion_json)),
        situation_tags: super::parse_tags(Some(&situation_json)),
        desired_reply_type: draft.desired_reply_type,
        risk_level: draft.risk_level,
        language: draft.language.clone(),
        status: LetterStatus::Draft,
        max_replies: draft.max_replies,
        pool,
        mask_state: draft.mask_state,
        available_at: now,
        dispatched_at: None,
        created_at: now,
        updated_at: now,
    })
}

async fn confirm_draft_tx(
    conn: &mut Conn,
    d: Dialect,
    input: &ConfirmDraft,
    now: DateTime<Utc>,
) -> StorageResult<Letter> {
    let sql = format!(
        "SELECT {LETTER_COLS} FROM letters l WHERE l.id = $1 AND l.author_id = $2 AND l.status = 'DRAFT'{}",
        d.lock()
    );
    let row = sqlx::query(&sql)
        .bind(input.letter_id.as_str())
        .bind(input.author_id.as_str())
        .fetch_optional(&mut *conn)
        .await?;
    let mut letter = row
        .as_ref()
        .map(letter_from_row)
        .transpose()?
        .ok_or(StorageError::DraftNotFound)?;
    // The origin belongs to the letter's author.
    if input.origin.user_id != input.author_id {
        return Err(StorageError::validation("origin.userId", "mismatch"));
    }
    insert_origin(conn, OriginTargetType::Letter, &letter.id, &input.origin).await?;

    // A re-screen may only escalate a letter, never downgrade it, and nothing
    // automatic rejects one: HIGH is the most it gets here, also for a draft
    // stored as BLOCKED before 2026-12.
    let risk = letter.risk_level.combine_for_letter(input.risk_level);
    let routing = letter_routing(risk);
    if risk == RiskLevel::High {
        escalate_origin_to_troubling_tx(
            conn,
            OriginTargetType::Letter,
            &letter.id,
            now,
            troubling_reason::LETTER_CONFIRMED_HIGH_RISK,
        )
        .await?;
    }
    // The pool follows the author's age band as stored now (it cannot
    // change after onboarding; read again in this transaction anyway).
    let pool = author_pool(conn, &letter.author_id).await?;
    match input.mask_state {
        Some(mask_state) => {
            sqlx::query(
                "UPDATE letters SET raw_text = COALESCE($1, raw_text), processed_text = $2, \
                 risk_level = $3, status = $4, pool = $5, updated_at = $6, \
                 edit_sealed = COALESCE($7, edit_sealed), mask_state = $8, \
                 pending_text = $9 WHERE id = $10",
            )
            .bind(input.raw_text.as_deref())
            .bind(input.processed_text.as_str())
            .bind(risk.as_str())
            .bind(routing.submit_status.as_str())
            .bind(pool.as_str())
            .bind(ms(now))
            .bind(input.edit_sealed.as_deref())
            .bind(mask_state.as_str())
            .bind(input.pending_text.as_deref())
            .bind(letter.id.as_str())
            .execute(&mut *conn)
            .await?;
            letter.mask_state = mask_state;
        }
        None => {
            sqlx::query(
                "UPDATE letters SET raw_text = COALESCE($1, raw_text), processed_text = $2, \
                 risk_level = $3, status = $4, pool = $5, updated_at = $6, \
                 edit_sealed = COALESCE($7, edit_sealed) WHERE id = $8",
            )
            .bind(input.raw_text.as_deref())
            .bind(input.processed_text.as_str())
            .bind(risk.as_str())
            .bind(routing.submit_status.as_str())
            .bind(pool.as_str())
            .bind(ms(now))
            .bind(input.edit_sealed.as_deref())
            .bind(letter.id.as_str())
            .execute(&mut *conn)
            .await?;
        }
    }
    let (act, why) = if routing.show_support_resources {
        (action::SAFETY_ROUTED, reason::LETTER_SAFETY_ROUTED)
    } else {
        (action::SUBMITTED, reason::LETTER_SUBMITTED)
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: &letter.id,
            actor: AuditActor::System,
            action: act,
            reason: Some(why),
            previous_status: Some(LetterStatus::Draft.as_str()),
            new_status: Some(routing.submit_status.as_str()),
        },
        now,
    )
    .await?;
    if let Some(raw_text) = &input.raw_text {
        letter.raw_text = raw_text.clone();
    }
    letter.processed_text = input.processed_text.clone();
    letter.risk_level = risk;
    letter.status = routing.submit_status;
    letter.pool = pool;
    letter.updated_at = now;
    Ok(letter)
}

/// The pool of a letter `author_id` writes: from their stored age band
/// ([`LetterPool::for_author`]). `NotFound` for an unknown author.
async fn author_pool(conn: &mut Conn, author_id: &str) -> StorageResult<LetterPool> {
    let age: AgeRange = sqlx::query("SELECT age_range FROM users WHERE id = $1")
        .bind(author_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StorageError::NotFound)?
        .wire("age_range")?;
    Ok(LetterPool::for_author(age))
}

/// The author's letter (locked), else `NotFound`.
async fn own_letter(
    conn: &mut Conn,
    d: Dialect,
    author_id: &str,
    letter_id: &str,
) -> StorageResult<Letter> {
    let letter = fetch_letter(conn, d, letter_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if letter.author_id != author_id {
        return Err(StorageError::NotFound);
    }
    Ok(letter)
}

pub(super) struct LetterTroublingOrigin {
    pub collected_at: DateTime<Utc>,
    pub troubling_since: DateTime<Utc>,
    troubling_reason: String,
}

/// The earliest troubling origin that makes deleting `letter_id` keep a sealed
/// copy: the letter's own origin, its passage comments' and its replies'. A
/// reply origin counts only for a human decision or report (`REPLY_REJECTED`,
/// `REPLY_REPORTED`, a suspension): the reply screen's own escalation at
/// submission ([`troubling_reason::AUTOMATIC_REPLY_REASONS`]) is a third
/// party's text screened by a machine, and never lengthens the letter
/// author's retention.
pub(super) async fn earliest_troubling_origin_for_letter(
    conn: &mut Conn,
    letter_id: &str,
) -> StorageResult<Option<LetterTroublingOrigin>> {
    let row = sqlx::query(
        "SELECT o.collected_at, o.troubling_since, o.troubling_reason \
         FROM origin_records o \
         WHERE o.tier = $1 AND ( \
             (o.target_type = $2 AND o.target_id = $3) \
             OR (o.target_type = $4 AND o.target_id IN (SELECT id FROM replies WHERE letter_id = $3) \
                 AND COALESCE(o.troubling_reason, '') NOT IN ($6, $7)) \
             OR (o.target_type = $5 AND o.target_id IN (SELECT id FROM letter_comments WHERE letter_id = $3)) \
         ) \
         ORDER BY COALESCE(o.troubling_since, o.collected_at) ASC, o.collected_at ASC, o.id ASC \
         LIMIT 1",
    )
    .bind(OriginTier::Troubling.as_str())
    .bind(OriginTargetType::Letter.as_str())
    .bind(letter_id)
    .bind(OriginTargetType::Reply.as_str())
    .bind(OriginTargetType::Comment.as_str())
    .bind(troubling_reason::AUTOMATIC_REPLY_REASONS[0])
    .bind(troubling_reason::AUTOMATIC_REPLY_REASONS[1])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|r| {
        let collected_at = r.ts("collected_at")?;
        let troubling_since = r.opt_ts("troubling_since")?.unwrap_or(collected_at);
        let troubling_reason = r
            .opt_text("troubling_reason")?
            .map(|s| {
                s.trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(128)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "TROUBLING".to_owned());
        Ok(LetterTroublingOrigin {
            collected_at,
            troubling_since,
            troubling_reason,
        })
    })
    .transpose()
}

/// Runs the seal callback on `input` and stores the copy it returns in
/// `sealed_items`, named in each of `hold_ids` (the active preservation
/// requests that cover what is being deleted). Returns whether a copy was
/// stored. A missing callback, missing keys and a failed seal store nothing
/// and are logged. For an author they never stop the deletion; with
/// `keep_on_failure` (the purge daemon) the caller rolls the deletion back and
/// keeps the letter, and only that is logged here (the daemon logs how many).
pub(super) async fn seal_and_store_copy(
    conn: &mut Conn,
    input: SealedCopyInput,
    hold_only: bool,
    hold_ids: &[String],
    seal_copy: Option<SealCopyFn>,
    now: DateTime<Utc>,
    keep_on_failure: bool,
) -> StorageResult<bool> {
    let item_id = input.item_id.clone();
    let letter_id = input.letter_id.clone();
    let user_id = input.user_id.clone();
    let troubling_since = input.troubling_since;
    let troubling_reason = input.troubling_reason.clone();
    // An author's deletion goes on and says so; the purge daemon keeps the
    // letter (its caller rolls back) and logs the count itself.
    let not_stored = |author_message: &'static str| {
        if keep_on_failure {
            tracing::debug!(
                letter_id = letter_id.as_str(),
                why = author_message,
                "no sealed copy could be made; the letter is kept for a later pass"
            );
        } else {
            tracing::warn!(
                letter_id = letter_id.as_str(),
                item_id = item_id.as_str(),
                reason = troubling_reason.as_str(),
                "{author_message}"
            );
        }
    };
    let Some(seal) = seal_copy else {
        not_stored("deleted without a seal callback; no sealed copy stored");
        return Ok(false);
    };
    let payload = match seal(input) {
        Ok(Some(payload)) if payload.sealed.trim().is_empty() => {
            not_stored("seal callback returned empty ciphertext; deleting without copy");
            return Ok(false);
        }
        Ok(Some(payload)) => payload,
        Ok(None) => {
            not_stored("seal recipient keys absent; no sealed copy stored");
            return Ok(false);
        }
        Err(err) => {
            if keep_on_failure {
                not_stored("sealing failed");
            } else {
                tracing::warn!(
                    letter_id = letter_id.as_str(),
                    item_id = item_id.as_str(),
                    reason = troubling_reason.as_str(),
                    error = %err,
                    "failed to seal the copy; deleting without copy"
                );
            }
            return Ok(false);
        }
    };
    let recipients = recipients_text(&payload.seal_recipients);
    sqlx::query(
        "INSERT INTO sealed_items \
         (id, target_type, letter_id, user_id, troubling_since, troubling_reason, \
          sealed, seal_signer, seal_recipients, content_sha256, created_at, hold_only, raw_sealed) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(item_id.as_str())
    .bind(SealedCopyTargetType::Letter.as_str())
    .bind(letter_id.as_str())
    .bind(user_id.as_str())
    .bind(ms(troubling_since))
    .bind(troubling_reason.as_str())
    .bind(payload.sealed.as_str())
    .bind(payload.seal_signer.as_deref())
    .bind(recipients.as_deref())
    .bind(payload.content_sha256.as_str())
    .bind(ms(now))
    .bind(hold_only)
    .bind(payload.raw_sealed.as_deref())
    .execute(&mut *conn)
    .await?;
    attach_copy_to_holds(conn, hold_ids, &item_id).await?;
    Ok(true)
}

/// The copy of one reply or passage comment that is deleted on its own while an
/// active preservation request covers it; the letter stays where it is, so
/// nothing of it is kept. The copy's id is the writing's own and its reason
/// says which kind it is: that is how a provision that names the writing finds
/// it, and how one that names the letter does not (`disclosure::kept_copies`).
/// `troubling_since` carries when it was written, so that the period a paper
/// names can still be checked; such a copy is never purged by age. The caller
/// adds the writing.
pub(super) fn held_writing_copy(
    kind: HoldTargetType,
    writing_id: &str,
    letter_id: String,
    writer_id: String,
    written_at: DateTime<Utc>,
) -> SealedCopyInput {
    let reason = if kind == HoldTargetType::Reply {
        troubling_reason::PRESERVATION_HOLD_REPLY
    } else {
        troubling_reason::PRESERVATION_HOLD_COMMENT
    };
    SealedCopyInput {
        item_id: writing_id.to_owned(),
        target_type: SealedCopyTargetType::Letter,
        letter_id,
        user_id: writer_id,
        troubling_since: whole_seconds(written_at),
        troubling_reason: reason.to_owned(),
        raw_text: String::new(),
        processed_text: None,
        report_reasons: Vec::new(),
        replies: Vec::new(),
        comments: Vec::new(),
        raw_sealed: None,
        edit_sealed: None,
    }
}

/// An unsent letter is its writer's alone: it goes without an audit event.
/// The caller has locked it.
pub(super) async fn delete_draft(conn: &mut Conn, letter_id: &str) -> StorageResult<()> {
    for sql in [
        "DELETE FROM content_translations WHERE target_type = 'LETTER' AND target_id = $1",
        "DELETE FROM letters WHERE id = $1 AND status = 'DRAFT'",
    ] {
        sqlx::query(sql).bind(letter_id).execute(&mut *conn).await?;
    }
    Ok(())
}

/// A letter of an expired mailbox, as one page of the daemon's run lists it.
struct ExpiredCandidate {
    letter_id: String,
    author_id: String,
    was_in_peer_pool: bool,
    created_at: i64,
    stamp: i64,
}

/// One letter of an expired mailbox inside the caller's write transaction:
/// the mailbox is checked again (a session opened meanwhile keeps it), then
/// the letter is deleted as its author would.
async fn delete_expired_letter_tx(
    conn: &mut Conn,
    d: Dialect,
    candidate: &ExpiredCandidate,
    expired_before: DateTime<Utc>,
    now: DateTime<Utc>,
    seal_copy: Option<SealCopyFn>,
) -> StorageResult<Option<ExpiredMailboxLetter>> {
    // A session created meanwhile waits for this transaction, and one
    // committed before it is seen by the check below.
    hold_sessions_steady(conn, d).await?;
    let still_expired = sqlx::query(
        "SELECT 1 FROM users u WHERE u.id = $1 AND u.sessions_expired_at IS NOT NULL \
         AND u.sessions_expired_at <= $2 \
         AND NOT EXISTS (SELECT 1 FROM user_sessions s WHERE s.user_id = u.id)",
    )
    .bind(candidate.author_id.as_str())
    .bind(ms(expired_before))
    .fetch_optional(&mut *conn)
    .await?
    .is_some();
    if !still_expired {
        return Ok(None);
    }
    let outcome = delete_letter_tx(
        conn,
        d,
        &candidate.author_id,
        &candidate.letter_id,
        now,
        seal_copy,
        DeleteBy::MailboxExpired,
    )
    .await?;
    Ok(Some(ExpiredMailboxLetter {
        letter_id: candidate.letter_id.clone(),
        was_in_peer_pool: candidate.was_in_peer_pool,
        troubling_copy_kept: matches!(outcome, DeleteLetterOutcome::TroublingSealed { .. }),
    }))
}

/// A storage error part-way through a run: what was already deleted and
/// committed is still reported (the scheduler announces it and logs the
/// count); the next pass goes on from there.
fn finish_expired_run(
    run: ExpiredMailboxDeletion,
    error: StorageError,
) -> StorageResult<ExpiredMailboxDeletion> {
    if run.deleted.is_empty() && run.kept_for_seal == 0 {
        return Err(error);
    }
    tracing::warn!(
        %error,
        deleted = run.deleted.len(),
        kept_for_seal = run.kept_for_seal,
        "deleting the letters of expired mailboxes stopped early; the next pass continues"
    );
    Ok(run)
}

/// Who deletes a letter in [`delete_letter_tx`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DeleteBy {
    /// Its author: a copy that cannot be sealed is logged and skipped.
    Author,
    /// Its author's whole mailbox is being deleted (`mailbox.rs`): the same
    /// rules as [`Self::Author`].
    Mailbox,
    /// The purge daemon, for a mailbox without a session: a copy that is
    /// needed but cannot be sealed rolls the deletion back
    /// ([`SEALED_COPY_REQUIRED`]), so the letter stays for a later run.
    MailboxExpired,
}

/// `StorageError::Conflict` message of a daemon deletion that needed a sealed
/// copy it could not store.
const SEALED_COPY_REQUIRED: &str = "a sealed copy is required and could not be stored";

pub(super) async fn delete_letter_tx(
    conn: &mut Conn,
    d: Dialect,
    author_id: &str,
    letter_id: &str,
    now: DateTime<Utc>,
    seal_copy: Option<SealCopyFn>,
    by: DeleteBy,
) -> StorageResult<DeleteLetterOutcome> {
    let letter = own_letter(conn, d, author_id, letter_id).await?;
    let troubling = earliest_troubling_origin_for_letter(conn, letter_id).await?;
    // An active preservation request that covers the letter, one of its
    // replies or comments, or someone who wrote one of them. The outcome
    // below never reflects it: the author sees the same answer either way.
    let cover = letter_hold_cover(conn, letter_id, &letter.author_id).await?;
    let outcome = if troubling.is_none() && cover.is_none() {
        DeleteLetterOutcome::Ordinary
    } else {
        let mut report_reasons = Vec::new();
        if troubling.is_some() {
            let report_rows = sqlx::query(
                "SELECT f.reply_id, f.report_reason, f.created_at \
                 FROM feedback f JOIN replies r ON r.id = f.reply_id \
                 WHERE r.letter_id = $1 AND f.report_reason IS NOT NULL \
                 ORDER BY f.created_at ASC, f.id ASC",
            )
            .bind(letter_id)
            .fetch_all(&mut *conn)
            .await?;
            for r in &report_rows {
                if let Some(reason) = r
                    .opt_text("report_reason")?
                    .filter(|s| !s.trim().is_empty())
                {
                    report_reasons.push(SealedCopyReportReason {
                        reply_id: r.text("reply_id")?,
                        reason,
                        reported_at: whole_seconds(r.ts("created_at")?),
                    });
                }
            }
        }
        let (replies, comments, hold_ids) = match &cover {
            Some(cover) => (
                held_replies(conn, letter_id, cover).await?,
                held_comments(conn, letter_id, cover).await?,
                cover.hold_ids.clone(),
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        // The letter's own text is kept when the letter is troubling or a
        // request covers the letter itself; a request that covers only a
        // reply or comment keeps only that.
        let keep_letter_text = troubling.is_some() || cover.as_ref().is_some_and(|c| c.letter);
        let (troubling_since, troubling_reason, hold_only) = match &troubling {
            Some(t) => (
                whole_seconds(t.troubling_since),
                t.troubling_reason.clone(),
                false,
            ),
            None => (
                whole_seconds(now),
                troubling_reason::PRESERVATION_HOLD.to_owned(),
                true,
            ),
        };
        let (letter_raw_sealed, letter_edit_sealed) = if keep_letter_text {
            let seal_row = sqlx::query("SELECT raw_sealed, edit_sealed FROM letters WHERE id = $1")
                .bind(letter_id)
                .fetch_optional(&mut *conn)
                .await?;
            match seal_row {
                Some(row) => (row.opt_text("raw_sealed")?, row.opt_text("edit_sealed")?),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let item_id = new_id();
        let input = SealedCopyInput {
            item_id: item_id.clone(),
            target_type: SealedCopyTargetType::Letter,
            letter_id: letter.id.clone(),
            user_id: letter.author_id.clone(),
            troubling_since,
            troubling_reason,
            raw_text: if keep_letter_text {
                letter.raw_text.clone()
            } else {
                String::new()
            },
            processed_text: (keep_letter_text && !letter.processed_text.trim().is_empty())
                .then(|| letter.processed_text.clone()),
            report_reasons,
            replies,
            comments,
            raw_sealed: letter_raw_sealed,
            edit_sealed: letter_edit_sealed,
        };
        let stored = seal_and_store_copy(
            conn,
            input,
            hold_only,
            &hold_ids,
            seal_copy,
            now,
            by == DeleteBy::MailboxExpired,
        )
        .await?;
        if !stored && by == DeleteBy::MailboxExpired {
            return Err(StorageError::Conflict(SEALED_COPY_REQUIRED.to_owned()));
        }
        match (troubling.is_some(), stored) {
            (true, true) => DeleteLetterOutcome::TroublingSealed { item_id },
            (true, false) => DeleteLetterOutcome::TroublingNotSealed,
            // Kept (or not) for a preservation request only: an ordinary
            // deletion as far as anyone but the representative can tell.
            (false, _) => DeleteLetterOutcome::Ordinary,
        }
    };
    // `moderation_events` has no FK and outlives the cascade. Keep the audit
    // rows, but drop the author's free-text report reasons on the replies
    // being deleted (the report itself lives in `feedback`, which cascades).
    sqlx::query(
        "UPDATE moderation_events SET reason = NULL WHERE target_type = $1 AND action = $2 \
         AND target_id IN (SELECT id FROM replies WHERE letter_id = $3)",
    )
    .bind(ModerationTargetType::Reply.as_str())
    .bind(action::REPORTED)
    .bind(letter_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "DELETE FROM content_translations \
         WHERE (target_type = 'LETTER' AND target_id = $1) \
            OR (target_type = 'REPLY' AND target_id IN (SELECT id FROM replies WHERE letter_id = $1))",
    )
    .bind(letter_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM letters WHERE id = $1")
        .bind(letter_id)
        .execute(&mut *conn)
        .await?;
    let (audit_action, audit_reason) = match by {
        DeleteBy::Author => (action::DELETED_BY_AUTHOR, reason::LETTER_DELETED_BY_AUTHOR),
        DeleteBy::Mailbox => (action::DELETED_WITH_MAILBOX, reason::DELETED_WITH_MAILBOX),
        DeleteBy::MailboxExpired => (
            action::DELETED_MAILBOX_EXPIRED,
            reason::LETTER_DELETED_MAILBOX_EXPIRED,
        ),
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: letter_id,
            actor: AuditActor::System,
            action: audit_action,
            reason: Some(audit_reason),
            previous_status: Some(letter.status.as_str()),
            new_status: Some(DELETED),
        },
        now,
    )
    .await?;
    Ok(outcome)
}

async fn expand_tx(
    conn: &mut Conn,
    d: Dialect,
    author_id: &str,
    letter_id: &str,
    expanded_max_replies: i32,
    now: DateTime<Utc>,
) -> StorageResult<ExpandOutcome> {
    let mut letter = own_letter(conn, d, author_id, letter_id).await?;
    // A masked letter shows no resonance meter, so its harmonic stays put.
    if should_mask_letter_content(letter.status, letter.risk_level) {
        return Err(StorageError::LetterMasked);
    }
    // Counselors answer a counselor-pool letter: there is no peer harmonic
    // to expand.
    if letter.pool == LetterPool::Counselor {
        return Err(ClaimError::IneligibleLetter.into());
    }
    if !hz_core::lease::can_expand_resonance(
        &letter.author_id,
        author_id,
        letter.max_replies,
        expanded_max_replies,
    ) {
        return Ok(ExpandOutcome {
            letter,
            changed: false,
        });
    }
    sqlx::query("UPDATE letters SET max_replies = $1, updated_at = $2 WHERE id = $3")
        .bind(i64::from(expanded_max_replies))
        .bind(ms(now))
        .bind(letter_id)
        .execute(&mut *conn)
        .await?;
    let why = reason::resonance_expanded(expanded_max_replies);
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: letter_id,
            actor: AuditActor::System,
            action: action::RESONANCE_EXPANDED,
            reason: Some(&why),
            previous_status: Some(letter.status.as_str()),
            new_status: Some(letter.status.as_str()),
        },
        now,
    )
    .await?;
    letter.max_replies = expanded_max_replies;
    letter.updated_at = now;
    Ok(ExpandOutcome {
        letter,
        changed: true,
    })
}

async fn reply_type_tx(
    conn: &mut Conn,
    d: Dialect,
    author_id: &str,
    letter_id: &str,
    reply_type: ReplyType,
    now: DateTime<Utc>,
) -> StorageResult<Letter> {
    let mut letter = own_letter(conn, d, author_id, letter_id).await?;
    sqlx::query("UPDATE letters SET desired_reply_type = $1, updated_at = $2 WHERE id = $3")
        .bind(reply_type.as_str())
        .bind(ms(now))
        .bind(letter_id)
        .execute(&mut *conn)
        .await?;
    let why =
        reason::desired_reply_type_updated(letter.desired_reply_type.as_str(), reply_type.as_str());
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: letter_id,
            actor: AuditActor::System,
            action: action::DESIRED_REPLY_TYPE_UPDATED,
            reason: Some(&why),
            previous_status: Some(letter.status.as_str()),
            new_status: Some(letter.status.as_str()),
        },
        now,
    )
    .await?;
    letter.desired_reply_type = reply_type;
    letter.updated_at = now;
    Ok(letter)
}
