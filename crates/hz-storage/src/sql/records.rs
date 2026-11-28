//! "My records" (P11): what a person may see of the records kept about them.
//!
//! Two reads, both selected by the caller's own user id: their origin records
//! (clear columns only) and the sealed copies of troubling letters they
//! deleted (metadata only). The sealed values, their signers, recipients and
//! digests are never selected here, so they cannot reach a user through this
//! path, and nothing here reads a preservation request or a provision to an
//! authority: the answer is the same with and without one. A sealed copy that
//! exists only because a preservation request covered what was deleted
//! (`hold_only`) is left out for the same reason. (Provisions the person may
//! see are a separate read, `user_disclosures` in `disclosure.rs`.)

use hz_core::OriginTargetType;
use sqlx::any::AnyRow;

use super::{RowExt, SqlStorage, limit_or};
use crate::engine::{UserOriginRecord, UserRecords, UserSealedCopy};
use crate::error::StorageResult;

/// Origin records listed when the caller asks for the default.
const DEFAULT_ORIGINS: u32 = 200;
/// Most origin records one answer carries.
const MAX_ORIGINS: u32 = 1000;
/// Most sealed copies one answer carries (a person rarely has even one).
const MAX_SEALED_COPIES: i64 = 1000;

fn origin_from_row(row: &AnyRow) -> StorageResult<UserOriginRecord> {
    Ok(UserOriginRecord {
        id: row.text("id")?,
        target_type: row.wire("target_type")?,
        target_id: row.text("target_id")?,
        letter_id: row.opt_text("letter_id")?,
        collected_at: row.ts("collected_at")?,
        client: row.wire("client")?,
        os_family: row.opt_wire("os_family")?,
        seal_state: row.wire("seal_state")?,
        tier: row.wire("tier")?,
        troubling_since: row.opt_ts("troubling_since")?,
    })
}

fn sealed_copy_from_row(row: &AnyRow) -> StorageResult<UserSealedCopy> {
    Ok(UserSealedCopy {
        id: row.text("id")?,
        letter_id: row.text("letter_id")?,
        troubling_since: row.ts("troubling_since")?,
        created_at: row.ts("created_at")?,
    })
}

/// The origin records of one user, newest first. `letter_id` is the letter
/// the record's target belongs to while that target still exists (a record
/// has no foreign key and outlives its letter, reply or comment).
fn origins_sql() -> String {
    format!(
        "SELECT o.id, o.target_type, o.target_id, o.collected_at, o.client, o.os_family, \
         o.seal_state, o.tier, o.troubling_since, \
         CASE o.target_type \
             WHEN '{letter}' THEN (SELECT l.id FROM letters l WHERE l.id = o.target_id) \
             WHEN '{reply}' THEN (SELECT r.letter_id FROM replies r WHERE r.id = o.target_id) \
             WHEN '{comment}' THEN (SELECT c.letter_id FROM letter_comments c WHERE c.id = o.target_id) \
         END AS letter_id \
         FROM origin_records o WHERE o.user_id = $1 \
         ORDER BY o.collected_at DESC, o.id DESC LIMIT $2",
        letter = OriginTargetType::Letter.as_str(),
        reply = OriginTargetType::Reply.as_str(),
        comment = OriginTargetType::Comment.as_str(),
    )
}

impl SqlStorage {
    pub(super) async fn user_records_impl(
        &self,
        user_id: &str,
        limit: u32,
    ) -> StorageResult<UserRecords> {
        let limit = limit_or(limit, DEFAULT_ORIGINS, MAX_ORIGINS);
        let mut conn = self.pool.acquire().await?;
        // One row more than asked tells whether the limit cut the list.
        let rows = sqlx::query(&origins_sql())
            .bind(user_id)
            .bind(limit + 1)
            .fetch_all(&mut *conn)
            .await?;
        let shown = usize::try_from(limit).unwrap_or(usize::MAX);
        let origins_truncated = rows.len() > shown;
        let origins = rows
            .iter()
            .take(shown)
            .map(origin_from_row)
            .collect::<StorageResult<Vec<_>>>()?;

        let rows = sqlx::query(
            "SELECT s.id, s.letter_id, s.troubling_since, s.created_at FROM sealed_items s \
             WHERE s.user_id = $1 AND s.hold_only = FALSE \
             ORDER BY s.created_at DESC, s.id DESC LIMIT $2",
        )
        .bind(user_id)
        .bind(MAX_SEALED_COPIES)
        .fetch_all(&mut *conn)
        .await?;
        let sealed_copies = rows
            .iter()
            .map(sealed_copy_from_row)
            .collect::<StorageResult<Vec<_>>>()?;

        Ok(UserRecords {
            origins,
            origins_truncated,
            sealed_copies,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_query_selects_no_sealed_column() {
        let sql = origins_sql();
        for hidden in [
            "o.sealed",
            "seal_signer",
            "seal_recipients",
            "content_sha256",
            "troubling_reason",
            "o.user_id,",
        ] {
            assert!(!sql.contains(hidden), "{hidden} is selected: {sql}");
        }
        // Only the caller's own rows, and every target kind has its branch.
        assert!(sql.contains("WHERE o.user_id = $1"));
        for kind in OriginTargetType::ALL {
            assert!(
                sql.contains(&format!("WHEN '{}' THEN", kind.as_str())),
                "{kind} has no branch"
            );
        }
    }
}
