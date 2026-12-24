//! Cached AI translations (`content_translations`).

use chrono::{DateTime, Utc};
use hz_core::{ContentTranslation, TranslationTargetType, is_supported_locale, new_id};
use sqlx::any::AnyRow;

use super::{Conn, Dialect, RowExt, SqlStorage, ms};
use crate::engine::NewContentTranslation;
use crate::error::{StorageError, StorageResult};

const TRANSLATION_COLS: &str = "id, target_type, target_id, target_locale, source_locale, \
     source_hash, translated_text, model, created_at";

const BATCH_CHUNK_SIZE: usize = 200;

fn translation_from_row(row: &AnyRow) -> StorageResult<ContentTranslation> {
    Ok(ContentTranslation {
        id: row.text("id")?,
        target_type: row.wire("target_type")?,
        target_id: row.text("target_id")?,
        target_locale: row.text("target_locale")?,
        source_locale: row.opt_text("source_locale")?,
        source_hash: row.text("source_hash")?,
        translated_text: row.text("translated_text")?,
        model: row.text("model")?,
        created_at: row.ts("created_at")?,
    })
}

/// Keeps the letter or reply a translation belongs to from being deleted until
/// the caller's transaction ends; `NotFound` when it is gone. The AI answers
/// seconds after it was asked, the text may have been deleted meanwhile, and
/// nothing would ever delete a translation stored after that.
///
/// `FOR SHARE` waits for a deletion in progress, which locks what it deletes
/// before it deletes the translations. A reply goes with its letter, or on its
/// own when its writer's mailbox is deleted, so both rows are locked, the
/// letter first like everywhere else.
async fn hold_target(
    conn: &mut Conn,
    d: Dialect,
    target_type: TranslationTargetType,
    target_id: &str,
) -> StorageResult<()> {
    let lock = match d {
        Dialect::Sqlite => "",
        Dialect::Postgres => " FOR SHARE",
    };
    let steps: &[&str] = match target_type {
        TranslationTargetType::Letter => &["SELECT id FROM letters WHERE id = $1"],
        TranslationTargetType::Reply => &[
            "SELECT id FROM letters WHERE id = (SELECT letter_id FROM replies WHERE id = $1)",
            "SELECT id FROM replies WHERE id = $1",
        ],
    };
    for sql in steps {
        sqlx::query(&format!("{sql}{lock}"))
            .bind(target_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(StorageError::NotFound)?;
    }
    Ok(())
}
impl SqlStorage {
    pub(super) async fn get_translation_impl(
        &self,
        target_type: TranslationTargetType,
        target_id: &str,
        target_locale: &str,
    ) -> StorageResult<Option<ContentTranslation>> {
        let sql = format!(
            "SELECT {TRANSLATION_COLS} FROM content_translations \
             WHERE target_type = $1 AND target_id = $2 AND target_locale = $3"
        );
        let row = sqlx::query(&sql)
            .bind(target_type.as_str())
            .bind(target_id)
            .bind(target_locale)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(translation_from_row).transpose()
    }

    pub(super) async fn list_translations_impl(
        &self,
        target_type: TranslationTargetType,
        target_ids: &[String],
        target_locale: Option<&str>,
    ) -> StorageResult<Vec<ContentTranslation>> {
        if target_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for chunk in target_ids.chunks(BATCH_CHUNK_SIZE) {
            let start = if target_locale.is_some() { 3 } else { 2 };
            let placeholders: Vec<String> = (0..chunk.len())
                .map(|i| format!("${}", start + i))
                .collect();
            let sql = if target_locale.is_some() {
                format!(
                    "SELECT {TRANSLATION_COLS} FROM content_translations \
                     WHERE target_type = $1 AND target_locale = $2 \
                       AND target_id IN ({}) \
                     ORDER BY target_id ASC, target_locale ASC",
                    placeholders.join(", ")
                )
            } else {
                format!(
                    "SELECT {TRANSLATION_COLS} FROM content_translations \
                     WHERE target_type = $1 AND target_id IN ({}) \
                     ORDER BY target_id ASC, target_locale ASC",
                    placeholders.join(", ")
                )
            };
            let mut q = sqlx::query(&sql).bind(target_type.as_str());
            if let Some(locale) = target_locale {
                q = q.bind(locale);
            }
            for id in chunk {
                q = q.bind(id.as_str());
            }
            let rows = q.fetch_all(&self.pool).await?;
            for row in &rows {
                out.push(translation_from_row(row)?);
            }
        }
        Ok(out)
    }

    pub(super) async fn upsert_translation_impl(
        &self,
        input: NewContentTranslation,
        now: DateTime<Utc>,
    ) -> StorageResult<ContentTranslation> {
        if !is_supported_locale(&input.target_locale) {
            return Err(StorageError::validation("targetLocale", "enum"));
        }
        let mut w = self.begin_write("upsert_translation").await?;
        let id = new_id();
        let dialect = self.dialect;
        let result = async {
            hold_target(w.conn(), dialect, input.target_type, &input.target_id).await?;
            sqlx::query(
                "INSERT INTO content_translations \
                 (id, target_type, target_id, target_locale, source_locale, source_hash, \
                  translated_text, model, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
                 ON CONFLICT (target_type, target_id, target_locale) DO UPDATE SET \
                     source_locale = excluded.source_locale, \
                     source_hash = excluded.source_hash, \
                     translated_text = excluded.translated_text, \
                     model = excluded.model, \
                     created_at = excluded.created_at",
            )
            .bind(id.as_str())
            .bind(input.target_type.as_str())
            .bind(input.target_id.as_str())
            .bind(input.target_locale.as_str())
            .bind(input.source_locale.as_deref())
            .bind(input.source_hash.as_str())
            .bind(input.translated_text.as_str())
            .bind(input.model.as_str())
            .bind(ms(now))
            .execute(w.conn())
            .await?;

            let select_sql = format!(
                "SELECT {TRANSLATION_COLS} FROM content_translations \
                 WHERE target_type = $1 AND target_id = $2 AND target_locale = $3"
            );
            let row = sqlx::query(&select_sql)
                .bind(input.target_type.as_str())
                .bind(input.target_id.as_str())
                .bind(input.target_locale.as_str())
                .fetch_one(w.conn())
                .await?;
            translation_from_row(&row)
        }
        .await;
        w.finish(result).await
    }
}
