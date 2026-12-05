//! Receipt-time `46hz-raw-v1` sealed raw text helpers and the existing-row
//! upgrade path (`hz-server seal-existing`).

use hz_core::{RawSealState, UserKind};

use super::origins::recipients_text;
use super::{Dialect, RowExt, SqlStorage, limit_or};
use crate::engine::{
    ApplySealedRawComment, ApplySealedRawLetter, ApplySealedRawReply, RawSealData,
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
}
