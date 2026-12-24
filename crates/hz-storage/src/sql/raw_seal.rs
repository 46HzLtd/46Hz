//! Receipt-time `46hz-raw-v1` sealed raw text helpers and the existing-row
//! upgrade path (`hz-server seal-existing`).

use chrono::{DateTime, Utc};
use hz_core::moderation::{action, reason, troubling_reason};
use hz_core::routing::{letter_routing, reply_routing};
use hz_core::{
    Letter, LetterStatus, MaskState, ModerationTargetType, OriginTargetType, RawSealState, Reply,
    RiskLevel, UserKind,
};

use super::origins::{escalate_origin_to_troubling_tx, recipients_text};
use super::{
    Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, fetch_letter, fetch_reply, insert_event,
    limit_or, ms,
};
use crate::engine::{
    ApplySealedRawComment, ApplySealedRawLetter, ApplySealedRawReply, CompletePendingComment,
    CompletePendingLetter, CompletePendingReply, PendingMaskingComment, PendingMaskingCounts,
    PendingMaskingItem, PendingMaskingKind, PendingMaskingLetter, PendingMaskingReply, RawSealData,
    UnsealedRawComment, UnsealedRawCounts, UnsealedRawLetter, UnsealedRawReply,
};
use crate::error::{StorageError, StorageResult};

const DEFAULT_BATCH: u32 = 100;
const MAX_BATCH: u32 = 1000;

/// Checks that `raw_sealed` is present iff `raw_seal_state == SEALED`.
pub(crate) fn validate_raw_seal(seal: &RawSealData) -> StorageResult<()> {
    if (seal.state == RawSealState::Sealed) != seal.sealed.is_some() {
        return Err(StorageError::validation("rawSeal.sealed", "mismatch"));
    }
    Ok(())
}

impl SqlStorage {
    pub(super) async fn count_unsealed_raw_impl(&self) -> StorageResult<UnsealedRawCounts> {
        let row = sqlx::query(
            "SELECT \
             (SELECT COUNT(*) FROM letters WHERE raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL) AS letters, \
             (SELECT COUNT(*) FROM replies WHERE raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL) AS replies, \
             (SELECT COUNT(*) FROM letter_comments WHERE raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL) AS comments",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(UnsealedRawCounts {
            letters: row.int("letters")?,
            replies: row.int("replies")?,
            comments: row.int("comments")?,
        })
    }

    pub(super) async fn list_unsealed_raw_letters_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<UnsealedRawLetter>> {
        let rows = sqlx::query(
            "SELECT l.id, l.language, l.raw_text, l.processed_text \
             FROM letters l \
             WHERE l.raw_seal_state = 'NO_KEY' AND l.raw_sealed IS NULL \
             ORDER BY l.created_at ASC, l.id ASC LIMIT $1",
        )
        .bind(limit_or(limit, DEFAULT_BATCH, MAX_BATCH))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(UnsealedRawLetter {
                    id: row.text("id")?,
                    language: row.text("language")?,
                    raw_text: row.text("raw_text")?,
                    processed_text: row.text("processed_text")?,
                })
            })
            .collect()
    }

    pub(super) async fn list_unsealed_raw_replies_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<UnsealedRawReply>> {
        let rows = sqlx::query(
            "SELECT r.id, l.language AS letter_language, r.raw_text, r.coached_text, u.kind AS responder_kind \
             FROM replies r \
             JOIN letters l ON l.id = r.letter_id \
             JOIN users u ON u.id = r.responder_id \
             WHERE r.raw_seal_state = 'NO_KEY' AND r.raw_sealed IS NULL \
             ORDER BY r.created_at ASC, r.id ASC LIMIT $1",
        )
        .bind(limit_or(limit, DEFAULT_BATCH, MAX_BATCH))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(UnsealedRawReply {
                    id: row.text("id")?,
                    letter_language: row.text("letter_language")?,
                    raw_text: row.text("raw_text")?,
                    coached_text: row.text("coached_text")?,
                    from_counselor: row.wire::<UserKind>("responder_kind")? == UserKind::Counselor,
                })
            })
            .collect()
    }

    pub(super) async fn list_unsealed_raw_comments_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<UnsealedRawComment>> {
        let rows = sqlx::query(
            "SELECT c.id, l.language AS letter_language, c.selected_text, c.content \
             FROM letter_comments c \
             JOIN letters l ON l.id = c.letter_id \
             WHERE c.raw_seal_state = 'NO_KEY' AND c.raw_sealed IS NULL \
             ORDER BY c.created_at ASC, c.id ASC LIMIT $1",
        )
        .bind(limit_or(limit, DEFAULT_BATCH, MAX_BATCH))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(UnsealedRawComment {
                    id: row.text("id")?,
                    letter_language: row.text("letter_language")?,
                    selected_text: row.text("selected_text")?,
                    content: row.text("content")?,
                })
            })
            .collect()
    }

    pub(super) async fn apply_sealed_raw_letter_impl(
        &self,
        update: ApplySealedRawLetter,
    ) -> StorageResult<bool> {
        validate_raw_seal(&update.raw_seal)?;
        let recipients = recipients_text(&update.raw_seal.recipients);
        let mut w = self.begin_write("apply_sealed_raw_letter").await?;
        let result = sqlx::query(
            "UPDATE letters \
             SET raw_text = $1, processed_text = $2, raw_sealed = $3, raw_seal_state = $4, \
                 raw_seal_signer = $5, raw_seal_recipients = $6, mask_state = $7, pending_text = $8 \
             WHERE id = $9 AND raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL",
        )
        .bind(update.raw_text.as_str())
        .bind(update.processed_text.as_str())
        .bind(update.raw_seal.sealed.as_deref())
        .bind(update.raw_seal.state.as_str())
        .bind(update.raw_seal.signer.as_deref())
        .bind(recipients.as_deref())
        .bind(update.mask_state.as_str())
        .bind(update.pending_text.as_deref())
        .bind(update.id.as_str())
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn apply_sealed_raw_reply_impl(
        &self,
        update: ApplySealedRawReply,
    ) -> StorageResult<bool> {
        validate_raw_seal(&update.raw_seal)?;
        let recipients = recipients_text(&update.raw_seal.recipients);
        let mut w = self.begin_write("apply_sealed_raw_reply").await?;
        let result = sqlx::query(
            "UPDATE replies \
             SET raw_text = $1, coached_text = $2, raw_sealed = $3, raw_seal_state = $4, \
                 raw_seal_signer = $5, raw_seal_recipients = $6, mask_state = $7, pending_text = $8 \
             WHERE id = $9 AND raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL",
        )
        .bind(update.raw_text.as_str())
        .bind(update.coached_text.as_str())
        .bind(update.raw_seal.sealed.as_deref())
        .bind(update.raw_seal.state.as_str())
        .bind(update.raw_seal.signer.as_deref())
        .bind(recipients.as_deref())
        .bind(update.mask_state.as_str())
        .bind(update.pending_text.as_deref())
        .bind(update.id.as_str())
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn apply_sealed_raw_comment_impl(
        &self,
        update: ApplySealedRawComment,
    ) -> StorageResult<bool> {
        validate_raw_seal(&update.raw_seal)?;
        let recipients = recipients_text(&update.raw_seal.recipients);
        let mut w = self.begin_write("apply_sealed_raw_comment").await?;
        let result = sqlx::query(
            "UPDATE letter_comments \
             SET selected_text = $1, content = $2, raw_sealed = $3, raw_seal_state = $4, \
                 raw_seal_signer = $5, raw_seal_recipients = $6, mask_state = $7, pending_text = $8 \
             WHERE id = $9 AND raw_seal_state = 'NO_KEY' AND raw_sealed IS NULL",
        )
        .bind(update.selected_text.as_str())
        .bind(update.content.as_str())
        .bind(update.raw_seal.sealed.as_deref())
        .bind(update.raw_seal.state.as_str())
        .bind(update.raw_seal.signer.as_deref())
        .bind(recipients.as_deref())
        .bind(update.mask_state.as_str())
        .bind(update.pending_text.as_deref())
        .bind(update.id.as_str())
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn vacuum_raw_tables_impl(&self) -> StorageResult<()> {
        match self.dialect {
            Dialect::Sqlite => {
                let _guard = self.writer.lock().await;
                sqlx::raw_sql("VACUUM").execute(&self.pool).await?;
            }
            Dialect::Postgres => {
                for sql in [
                    "VACUUM FULL letters",
                    "VACUUM FULL replies",
                    "VACUUM FULL letter_comments",
                ] {
                    sqlx::raw_sql(sql).execute(&self.pool).await?;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn count_pending_masking_impl(&self) -> StorageResult<PendingMaskingCounts> {
        let row = sqlx::query(
            "SELECT \
             (SELECT COUNT(*) FROM letters WHERE mask_state = 'PENDING') AS letters, \
             (SELECT COUNT(*) FROM replies WHERE mask_state = 'PENDING') AS replies, \
             (SELECT COUNT(*) FROM letter_comments WHERE mask_state = 'PENDING') AS comments",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(PendingMaskingCounts {
            letters: row.int("letters")?,
            replies: row.int("replies")?,
            comments: row.int("comments")?,
        })
    }

    pub(super) async fn pending_masking_queue_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<PendingMaskingItem>> {
        let rows = sqlx::query(
            "SELECT kind, id, place, updated_at FROM ( \
               SELECT 'LETTER' AS kind, id, created_at, updated_at, \
                      CASE WHEN status = 'DRAFT' THEN 2 WHEN risk_level IN ('HIGH', 'BLOCKED') THEN 0 ELSE 1 END AS place \
               FROM letters WHERE mask_state = 'PENDING' \
               UNION ALL \
               SELECT 'REPLY', id, created_at, updated_at, \
                      CASE WHEN risk_level IN ('HIGH', 'BLOCKED') THEN 0 ELSE 1 END \
               FROM replies WHERE mask_state = 'PENDING' \
               UNION ALL \
               SELECT 'COMMENT', id, created_at, updated_at, 1 \
               FROM letter_comments WHERE mask_state = 'PENDING' \
             ) waiting ORDER BY place ASC, created_at ASC, id ASC LIMIT $1",
        )
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(PendingMaskingItem {
                    kind: match row.text("kind")?.as_str() {
                        "LETTER" => PendingMaskingKind::Letter,
                        "REPLY" => PendingMaskingKind::Reply,
                        _ => PendingMaskingKind::Comment,
                    },
                    id: row.text("id")?,
                    crisis: row.int("place")? == 0,
                    updated_at: row.ts("updated_at")?,
                })
            })
            .collect()
    }

    pub(super) async fn pending_masking_letter_impl(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingLetter>> {
        sqlx::query(
            "SELECT l.id, l.author_id, l.status, l.pool, l.risk_level, l.language, l.pending_text \
             FROM letters l WHERE l.id = $1 AND l.mask_state = 'PENDING'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|row| {
            Ok(PendingMaskingLetter {
                id: row.text("id")?,
                author_id: row.text("author_id")?,
                status: row.wire("status")?,
                pool: row.wire("pool")?,
                risk_level: row.wire("risk_level")?,
                language: row.text("language")?,
                pending_text: row.opt_text("pending_text")?,
            })
        })
        .transpose()
    }

    pub(super) async fn pending_masking_reply_impl(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingReply>> {
        sqlx::query(
            "SELECT r.id, r.letter_id, r.responder_id, r.status, r.risk_level, \
             l.language AS letter_language, r.pending_text \
             FROM replies r JOIN letters l ON l.id = r.letter_id \
             WHERE r.id = $1 AND r.mask_state = 'PENDING'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|row| {
            Ok(PendingMaskingReply {
                id: row.text("id")?,
                letter_id: row.text("letter_id")?,
                responder_id: row.text("responder_id")?,
                status: row.wire("status")?,
                risk_level: row.opt_wire("risk_level")?,
                letter_language: row.text("letter_language")?,
                pending_text: row.opt_text("pending_text")?,
            })
        })
        .transpose()
    }

    pub(super) async fn pending_masking_comment_impl(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingComment>> {
        sqlx::query(
            "SELECT c.id, c.letter_id, l.language AS letter_language, c.pending_text \
             FROM letter_comments c JOIN letters l ON l.id = c.letter_id \
             WHERE c.id = $1 AND c.mask_state = 'PENDING'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|row| {
            Ok(PendingMaskingComment {
                id: row.text("id")?,
                letter_id: row.text("letter_id")?,
                letter_language: row.text("letter_language")?,
                pending_text: row.opt_text("pending_text")?,
            })
        })
        .transpose()
    }

    pub(super) async fn complete_pending_letter_masking_impl(
        &self,
        update: CompletePendingLetter,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Letter>> {
        let mut w = self.begin_write("complete_pending_letter_masking").await?;
        let result = complete_pending_letter_tx(w.conn(), self.dialect, &update, now).await;
        w.finish(result).await
    }

    pub(super) async fn complete_pending_reply_masking_impl(
        &self,
        update: CompletePendingReply,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Reply>> {
        let mut w = self.begin_write("complete_pending_reply_masking").await?;
        let result = complete_pending_reply_tx(w.conn(), self.dialect, &update, now).await;
        w.finish(result).await
    }

    pub(super) async fn complete_pending_comment_masking_impl(
        &self,
        update: CompletePendingComment,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("complete_pending_comment_masking").await?;
        let result = sqlx::query(
            "UPDATE letter_comments \
             SET selected_text = $1, content = $2, mask_state = 'FULL', pending_text = NULL, updated_at = $3 \
             WHERE id = $4 AND mask_state = 'PENDING'",
        )
        .bind(update.selected_text.as_str())
        .bind(update.content.as_str())
        .bind(ms(now))
        .bind(update.id.as_str())
        .execute(w.conn())
        .await
        .map(|done| done.rows_affected() > 0)
        .map_err(StorageError::from);
        w.finish(result).await
    }
}

async fn complete_pending_letter_tx(
    conn: &mut Conn,
    d: Dialect,
    update: &CompletePendingLetter,
    now: DateTime<Utc>,
) -> StorageResult<Option<Letter>> {
    let Some(mut letter) = fetch_letter(conn, d, &update.id, true).await? else {
        return Ok(None);
    };
    if letter.mask_state != MaskState::Pending {
        return Ok(None);
    }
    let old_risk = letter.risk_level;
    let old_status = letter.status;
    let new_risk = old_risk.combine_for_letter(update.risk_level);
    // Never BLOCKED (`combine_for_letter`): only a person rejects a letter.
    let escalated = new_risk != old_risk && new_risk == RiskLevel::High;
    let new_status = if old_status == LetterStatus::Draft {
        LetterStatus::Draft
    } else if escalated {
        letter_routing(new_risk).submit_status
    } else {
        old_status
    };

    let done = sqlx::query(
        "UPDATE letters \
         SET raw_text = $1, processed_text = $2, risk_level = $3, status = $4, \
             mask_state = 'FULL', pending_text = NULL, updated_at = $5 \
         WHERE id = $6 AND mask_state = 'PENDING' AND pending_text = $7",
    )
    .bind(update.raw_text.as_str())
    .bind(update.processed_text.as_str())
    .bind(new_risk.as_str())
    .bind(new_status.as_str())
    .bind(ms(now))
    .bind(letter.id.as_str())
    .bind(update.masked_from.as_str())
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Ok(None);
    }

    if old_status != LetterStatus::Draft && escalated {
        escalate_origin_to_troubling_tx(
            conn,
            OriginTargetType::Letter,
            &letter.id,
            now,
            troubling_reason::LETTER_CONFIRMED_HIGH_RISK,
        )
        .await?;
        insert_event(
            conn,
            Audit {
                target_type: ModerationTargetType::Letter,
                target_id: &letter.id,
                actor: AuditActor::System,
                action: action::SAFETY_ROUTED,
                reason: Some(reason::LETTER_SAFETY_ROUTED),
                previous_status: Some(old_status.as_str()),
                new_status: Some(new_status.as_str()),
            },
            now,
        )
        .await?;
    }

    letter.raw_text = update.raw_text.clone();
    letter.processed_text = update.processed_text.clone();
    letter.risk_level = new_risk;
    letter.status = new_status;
    letter.mask_state = MaskState::Full;
    letter.updated_at = now;
    Ok(Some(letter))
}

async fn complete_pending_reply_tx(
    conn: &mut Conn,
    d: Dialect,
    update: &CompletePendingReply,
    now: DateTime<Utc>,
) -> StorageResult<Option<Reply>> {
    let Some(mut reply) = fetch_reply(conn, d, &update.id, true).await? else {
        return Ok(None);
    };
    if reply.mask_state != MaskState::Pending {
        return Ok(None);
    }
    let old_risk = reply.risk_level;
    let old_status = reply.status;
    let new_risk = old_risk.map_or(update.risk_level, |r| r.max(update.risk_level));
    let escalated = old_risk.is_none_or(|r| new_risk != r)
        && matches!(new_risk, RiskLevel::High | RiskLevel::Blocked);
    let new_status = if escalated {
        reply_routing(new_risk).submit_status
    } else {
        old_status
    };

    sqlx::query(
        "UPDATE replies \
         SET raw_text = $1, coached_text = $2, risk_level = $3, status = $4, \
             mask_state = 'FULL', pending_text = NULL, updated_at = $5 \
         WHERE id = $6 AND mask_state = 'PENDING'",
    )
    .bind(update.raw_text.as_str())
    .bind(update.coached_text.as_str())
    .bind(new_risk.as_str())
    .bind(new_status.as_str())
    .bind(ms(now))
    .bind(reply.id.as_str())
    .execute(&mut *conn)
    .await?;

    if escalated {
        let troubling = match new_risk {
            RiskLevel::High => troubling_reason::REPLY_SUBMITTED_HIGH_RISK,
            RiskLevel::Blocked => troubling_reason::REPLY_SUBMITTED_BLOCKED,
            RiskLevel::Normal | RiskLevel::Sensitive => unreachable!(),
        };
        escalate_origin_to_troubling_tx(conn, OriginTargetType::Reply, &reply.id, now, troubling)
            .await?;
        insert_event(
            conn,
            Audit {
                target_type: ModerationTargetType::Reply,
                target_id: &reply.id,
                actor: AuditActor::System,
                action: action::SAFETY_ROUTED,
                reason: Some(reason::REPLY_SAFETY_ROUTED),
                previous_status: Some(old_status.as_str()),
                new_status: Some(new_status.as_str()),
            },
            now,
        )
        .await?;
    }

    reply.raw_text = update.raw_text.clone();
    reply.coached_text = update.coached_text.clone();
    reply.risk_level = Some(new_risk);
    reply.status = new_status;
    reply.mask_state = MaskState::Full;
    reply.updated_at = now;
    Ok(Some(reply))
}
