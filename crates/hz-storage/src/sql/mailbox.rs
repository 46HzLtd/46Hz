//! Deleting a whole mailbox: the person, everything they wrote and the row
//! that identifies them.
//!
//! Every letter goes the way its author deletes it (`letters::delete_letter_tx`),
//! so the sealed copies of troubling and held letters are made by one rule.
//! What the person wrote on other people's letters goes too. A counselor's
//! `users` row is not a mailbox and is never touched here.

use chrono::{DateTime, Utc};
use hz_core::moderation::{action, reason, troubling_reason};
use hz_core::{
    LetterPool, LetterStatus, MatchStatus, ModerationTargetType, OriginTier, SealedCopyTargetType,
    new_id,
};

use super::disclosure::{held_comments, held_replies, writer_hold_cover};
use super::letters::{
    DELETED, DeleteBy, delete_letter_tx, earliest_troubling_origin_for_letter, seal_and_store_copy,
};
use super::origins::whole_seconds;
use super::users::{ACTIVE, SUSPENDED};
use super::{Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, insert_event};
use crate::engine::{
    DeletedMailbox, MailboxContents, MailboxDeletion, SealCopyFactory, SealedCopyInput,
};
use crate::error::{StorageError, StorageResult};

impl SqlStorage {
    pub(super) async fn mailbox_contents_impl(
        &self,
        user_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<MailboxContents> {
        let mut conn = self.pool.acquire().await?;
        let row = sqlx::query(
            "SELECT \
             (SELECT COUNT(*) FROM letters WHERE author_id = u.id) AS letters, \
             (SELECT COUNT(*) FROM replies WHERE responder_id = u.id) AS replies, \
             (SELECT COUNT(*) FROM letter_comments WHERE author_id = u.id) AS comments \
             FROM users u WHERE u.id = $1 AND u.kind = 'PERSON'",
        )
        .bind(user_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StorageError::NotFound)?;
        let mut contents = MailboxContents {
            letters: row.int("letters")?,
            replies: row.int("replies")?,
            comments: row.int("comments")?,
            ..MailboxContents::default()
        };
        // The rule one letter's own page shows (`letter_retention_info`).
        let letters =
            sqlx::query("SELECT id FROM letters WHERE author_id = $1 AND status <> 'DRAFT'")
                .bind(user_id)
                .fetch_all(&mut *conn)
                .await?;
        for letter in &letters {
            let letter_id = letter.text("id")?;
            let Some(origin) = earliest_troubling_origin_for_letter(&mut conn, &letter_id).await?
            else {
                continue;
            };
            contents.retained_letters += 1;
            let until = OriginTier::Troubling.retention_until(
                origin.collected_at,
                Some(origin.troubling_since),
                0,
                troubling_retention_months,
            );
            contents.retained_until = contents.retained_until.max(until);
        }
        Ok(contents)
    }

    pub(super) async fn delete_mailbox_impl(
        &self,
        user_id: &str,
        by: MailboxDeletion<'_>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
    ) -> StorageResult<DeletedMailbox> {
        let mut w = self.begin_write("delete_mailbox").await?;
        let result =
            delete_mailbox_tx(w.conn(), self.dialect, user_id, by, now, seal_copy.as_ref()).await;
        w.finish(result).await
    }
}

async fn delete_mailbox_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    by: MailboxDeletion<'_>,
    now: DateTime<Utc>,
    seal_copy: Option<&SealCopyFactory>,
) -> StorageResult<DeletedMailbox> {
    // `FOR UPDATE`, not the weaker lock other writes take: an insert that
    // names the person (a letter, a reply, a session) waits for this
    // transaction and then fails on its foreign key, so nothing slips in
    // between the listing below and the last statement.
    let lock = match d {
        Dialect::Sqlite => "",
        Dialect::Postgres => " FOR UPDATE",
    };
    let suspended = sqlx::query(&format!(
        "SELECT suspended_at FROM users WHERE id = $1 AND kind = 'PERSON'{lock}"
    ))
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::NotFound)?
    .opt_ts("suspended_at")?
    .is_some();

    let mut done = DeletedMailbox::default();
    delete_drafts(conn, user_id).await?;
    let letters = sqlx::query(
        "SELECT id, status, pool FROM letters WHERE author_id = $1 ORDER BY created_at, id",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    for letter in &letters {
        let letter_id = letter.text("id")?;
        delete_letter_tx(
            conn,
            d,
            user_id,
            &letter_id,
            now,
            seal_copy.and_then(|make| make()),
            DeleteBy::Mailbox,
        )
        .await?;
        if letter.wire::<LetterStatus>("status")? == LetterStatus::Approved
            && letter.wire::<LetterPool>("pool")? == LetterPool::Peer
        {
            done.pool_letters.push(letter_id);
        }
    }

    // Only what stands under other people's letters is left.
    keep_held_writings(conn, user_id, now, seal_copy).await?;
    delete_replies(conn, user_id, now).await?;
    done.released_letters =
        sqlx::query("SELECT letter_id FROM matches WHERE responder_id = $1 AND status = $2")
            .bind(user_id)
            .bind(MatchStatus::Offered.as_str())
            .fetch_all(&mut *conn)
            .await?
            .iter()
            .map(|row| row.text("letter_id"))
            .collect::<StorageResult<_>>()?;

    // Comments, leases, feedback and sessions go with the row (cascade).
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    let (actor, audit_reason) = match by {
        MailboxDeletion::Owner => (AuditActor::System, reason::MAILBOX_DELETED_BY_OWNER),
        MailboxDeletion::Staff { actor, reason } => (AuditActor::Staff(actor), reason),
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::User,
            target_id: user_id,
            actor,
            action: action::MAILBOX_DELETED,
            reason: Some(audit_reason),
            previous_status: Some(if suspended { SUSPENDED } else { ACTIVE }),
            new_status: Some(DELETED),
        },
        now,
    )
    .await?;
    Ok(done)
}

/// Unsent letters are their writer's alone: they go without an audit event,
/// as a cancelled draft does.
async fn delete_drafts(conn: &mut Conn, user_id: &str) -> StorageResult<()> {
    sqlx::query(
        "DELETE FROM content_translations WHERE target_type = 'LETTER' AND target_id IN \
         (SELECT id FROM letters WHERE author_id = $1 AND status = 'DRAFT')",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM letters WHERE author_id = $1 AND status = 'DRAFT'")
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Seals one copy per letter of the replies and comments of `user_id` that an
/// active preservation request covers, before they are deleted. Nothing the
/// caller gets back shows whether that happened.
async fn keep_held_writings(
    conn: &mut Conn,
    user_id: &str,
    now: DateTime<Utc>,
    seal_copy: Option<&SealCopyFactory>,
) -> StorageResult<()> {
    let letters = sqlx::query(
        "SELECT letter_id FROM replies WHERE responder_id = $1 \
         UNION SELECT letter_id FROM letter_comments WHERE author_id = $1 ORDER BY letter_id",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    for row in &letters {
        let letter_id = row.text("letter_id")?;
        let Some(cover) = writer_hold_cover(conn, &letter_id, user_id).await? else {
            continue;
        };
        let input = SealedCopyInput {
            item_id: new_id(),
            target_type: SealedCopyTargetType::Letter,
            replies: held_replies(conn, &letter_id, &cover).await?,
            comments: held_comments(conn, &letter_id, &cover).await?,
            letter_id,
            user_id: user_id.to_owned(),
            troubling_since: whole_seconds(now),
            troubling_reason: troubling_reason::PRESERVATION_HOLD.to_owned(),
            // The letter stays where it is: only what this person wrote is kept.
            raw_text: String::new(),
            processed_text: None,
            report_reasons: Vec::new(),
            raw_sealed: None,
            edit_sealed: None,
        };
        seal_and_store_copy(
            conn,
            input,
            true,
            &cover.hold_ids,
            seal_copy.and_then(|make| make()),
            now,
            false,
        )
        .await?;
    }
    Ok(())
}

/// The replies of `user_id` with what hangs on them outside the cascade: their
/// translations and the free-text reasons of reports about them. The letter
/// stays, so each deleted reply is audited.
async fn delete_replies(conn: &mut Conn, user_id: &str, now: DateTime<Utc>) -> StorageResult<()> {
    let replies = sqlx::query(
        "SELECT id, status FROM replies WHERE responder_id = $1 ORDER BY created_at, id",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE moderation_events SET reason = NULL WHERE target_type = $1 AND action = $2 \
         AND target_id IN (SELECT id FROM replies WHERE responder_id = $3)",
    )
    .bind(ModerationTargetType::Reply.as_str())
    .bind(action::REPORTED)
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "DELETE FROM content_translations WHERE target_type = 'REPLY' AND target_id IN \
         (SELECT id FROM replies WHERE responder_id = $1)",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM replies WHERE responder_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    for reply in &replies {
        insert_event(
            conn,
            Audit {
                target_type: ModerationTargetType::Reply,
                target_id: &reply.text("id")?,
                actor: AuditActor::System,
                action: action::DELETED_WITH_MAILBOX,
                reason: Some(reason::DELETED_WITH_MAILBOX),
                previous_status: Some(&reply.text("status")?),
                new_status: Some(DELETED),
            },
            now,
        )
        .await?;
    }
    Ok(())
}
