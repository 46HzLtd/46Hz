//! The sealed copies an active preservation request makes a deletion keep.
//!
//! Every writing it covers gets a copy of its own, attached to the requests
//! that cover it and to no other. A provision or a second request that names
//! the writing finds the copy, and one that names only the letter it stood
//! under does not. A letter's own copy is made by `letters::delete_letter_tx`;
//! here are the replies and passage comments that go with it, with their
//! writer's mailbox, or alone. Nothing a caller gets back shows whether a copy
//! was made, except to the purge daemon, which must not delete without one.

use chrono::{DateTime, Utc};
use hz_core::moderation::troubling_reason;
use hz_core::{HoldTargetType, SealedCopyTargetType};

use super::letters::{SEALED_COPY_REQUIRED, seal_and_store_copy};
use super::origins::whole_seconds;
use super::{Conn, Dialect, RowExt};
use crate::engine::{SealCopyFn, SealedCopyComment, SealedCopyInput, SealedCopyReply};
use crate::error::{StorageError, StorageResult};

/// What people write under a letter.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Writing {
    Reply,
    Comment,
}

/// Which replies or comments are about to be deleted.
#[derive(Clone, Copy)]
pub(super) enum Going<'a> {
    /// This one alone.
    One(&'a str),
    /// Those under this letter.
    WithLetter(&'a str),
    /// Those this person wrote.
    WithWriter(&'a str),
}

/// The active requests that cover one letter, reply or passage comment: it is
/// named, or everything its writer wrote is.
pub(super) async fn writing_hold_ids(
    conn: &mut Conn,
    kind: HoldTargetType,
    id: &str,
    writer_id: &str,
) -> StorageResult<Vec<String>> {
    let rows = sqlx::query(
        "SELECT DISTINCT hi.hold_id FROM hold_items hi \
         JOIN preservation_holds ph ON ph.id = hi.hold_id WHERE ph.released_at IS NULL AND ( \
             (hi.target_type = $3 AND hi.target_id = $1) \
             OR (hi.target_type = 'USER' AND hi.target_id = $2)) ORDER BY hi.hold_id",
    )
    .bind(id)
    .bind(writer_id)
    .bind(kind.as_str())
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|row| row.text("hold_id")).collect()
}

/// Seals a copy of every reply or passage comment in `going` that an active
/// request covers. The caller deletes them afterwards in the same transaction. With `required` (the purge daemon)
/// a copy that cannot be stored is an error, so that the caller rolls back;
/// otherwise it is logged and the deletion goes on.
///
/// The copy's id is the writing's own and its reason says which kind it is
/// (`disclosure::kept_copies`). `troubling_since` carries when it was written,
/// so that the period a paper names can still be checked; a copy made only for
/// a request is never purged by age.
pub(super) async fn keep_held_writings(
    conn: &mut Conn,
    d: Dialect,
    writing: Writing,
    going: Going<'_>,
    now: DateTime<Utc>,
    seal_copy: Option<&SealCopyFn>,
    required: bool,
) -> StorageResult<()> {
    let (kind, table, writer, first, second) = match writing {
        Writing::Reply => (
            HoldTargetType::Reply,
            "replies",
            "responder_id",
            "raw_text",
            "coached_text",
        ),
        Writing::Comment => (
            HoldTargetType::Comment,
            "letter_comments",
            "author_id",
            "selected_text",
            "content",
        ),
    };
    let (column, value) = match going {
        Going::One(id) => ("id", id),
        Going::WithLetter(id) => ("letter_id", id),
        Going::WithWriter(id) => (writer, id),
    };
    // Locked: somebody else may be deleting one of them right now.
    let held = sqlx::query(&format!(
        "SELECT w.id, w.letter_id, w.{writer} AS writer_id, w.{first} AS first_text, \
         w.{second} AS second_text, w.raw_sealed, w.created_at FROM {table} w \
         WHERE w.{column} = $1 AND EXISTS (SELECT 1 FROM hold_items hi \
             JOIN preservation_holds ph ON ph.id = hi.hold_id WHERE ph.released_at IS NULL \
             AND ((hi.target_type = $2 AND hi.target_id = w.id) \
             OR (hi.target_type = 'USER' AND hi.target_id = w.{writer}))) \
         ORDER BY w.id{}",
        d.lock_of("w")
    ))
    .bind(value)
    .bind(kind.as_str())
    .fetch_all(&mut *conn)
    .await?;
    for row in &held {
        let id = row.text("id")?;
        let writer_id = row.text("writer_id")?;
        let written_at = whole_seconds(row.ts("created_at")?);
        let hold_ids = writing_hold_ids(conn, kind, &id, &writer_id).await?;
        let (first, second) = (row.text("first_text")?, row.text("second_text")?);
        let raw_sealed = row.opt_text("raw_sealed")?;
        let (mut replies, mut comments) = (Vec::new(), Vec::new());
        let reason = match writing {
            Writing::Reply => {
                replies.push(SealedCopyReply {
                    reply_id: id.clone(),
                    raw_text: first,
                    coached_text: second,
                    created_at: written_at,
                    raw_sealed,
                });
                troubling_reason::PRESERVATION_HOLD_REPLY
            }
            Writing::Comment => {
                comments.push(SealedCopyComment {
                    comment_id: id.clone(),
                    selected_text: first,
                    content: second,
                    created_at: written_at,
                    raw_sealed,
                });
                troubling_reason::PRESERVATION_HOLD_COMMENT
            }
        };
        // Nothing of the letter is in it: that is somebody else's writing, or
        // has a copy of its own.
        let input = SealedCopyInput {
            item_id: id,
            target_type: SealedCopyTargetType::Letter,
            letter_id: row.text("letter_id")?,
            user_id: writer_id,
            troubling_since: written_at,
            troubling_reason: reason.to_owned(),
            raw_text: String::new(),
            processed_text: None,
            report_reasons: Vec::new(),
            replies,
            comments,
            raw_sealed: None,
            edit_sealed: None,
        };
        let stored =
            seal_and_store_copy(conn, input, true, &hold_ids, seal_copy, now, required).await?;
        if !stored && required {
            return Err(StorageError::Conflict(SEALED_COPY_REQUIRED.to_owned()));
        }
    }
    Ok(())
}
