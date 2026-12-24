//! Deleting a whole mailbox: the person, everything they wrote and the row
//! that identifies them.
//!
//! Every letter goes the way its author deletes it (`letters::delete_letter_tx`),
//! so the sealed copies of troubling and held letters are made by one rule.
//! What the person wrote on other people's letters goes too. A counselor's
//! `users` row is not a mailbox and is never touched here.

use chrono::{DateTime, Utc};
use hz_core::moderation::{action, reason};
use hz_core::{LetterPool, LetterStatus, MatchStatus, ModerationTargetType, OriginTier};

use super::held::{Going, Writing, keep_held_writings};
use super::letters::{
    DELETED, DeleteBy, delete_draft, delete_letter_tx, earliest_troubling_origin_for_letter,
};
use super::users::{ACTIVE, SUSPENDED};
use super::{Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, insert_event, ms};
use crate::engine::{
    DeletedMailbox, MailboxContents, MailboxDeletion, SealCopyFactory, SealCopyFn,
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
        let seal = seal_copy.and_then(|make| make());
        let result =
            delete_mailbox_tx(w.conn(), self.dialect, user_id, by, now, seal.as_ref()).await;
        w.finish(result).await
    }

    pub(super) async fn delete_unused_mailboxes_impl(
        &self,
        unused_before: DateTime<Utc>,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<u64> {
        let candidates = sqlx::query(&format!(
            "SELECT u.id FROM users u WHERE {UNUSED} ORDER BY u.sessions_expired_at, u.id LIMIT $2"
        ))
        .bind(ms(unused_before))
        .bind(i64::from(limit.clamp(1, 1000)))
        .fetch_all(&self.pool)
        .await?;
        let mut deleted = 0;
        for candidate in &candidates {
            let user_id = candidate.text("id")?;
            let mut w = self.begin_write("delete_unused_mailbox").await?;
            let result =
                delete_unused_tx(w.conn(), self.dialect, &user_id, unused_before, now).await;
            deleted += u64::from(w.finish(result).await?);
        }
        Ok(deleted)
    }
}

/// A mailbox `u` left without a device session since before `$1`, with nothing
/// in it that the person wrote, whom no active preservation request names. A
/// provision of their records is shown in "my records" alone, so the mailbox
/// also waits until each one has been shown there since before `$1`.
const UNUSED: &str = "u.kind = 'PERSON' \
     AND u.sessions_expired_at IS NOT NULL AND u.sessions_expired_at <= $1 \
     AND NOT EXISTS (SELECT 1 FROM user_sessions s WHERE s.user_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM letters l WHERE l.author_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM replies r WHERE r.responder_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM letter_comments c WHERE c.author_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM hold_items hi JOIN preservation_holds ph ON ph.id = hi.hold_id \
         WHERE ph.released_at IS NULL AND hi.target_type = 'USER' AND hi.target_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM disclosure_items i JOIN disclosure_cases c ON c.id = i.case_id \
         WHERE i.user_id = u.id \
         AND (c.secrecy = TRUE OR c.notice_from IS NULL OR c.notice_from > $1))";

/// Deletes the mailbox if it is still unused once its row is locked. `false`:
/// it was opened again, or is gone.
async fn delete_unused_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    unused_before: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    lock_mailbox(conn, d, user_id).await?;
    // Asked after the lock, in a statement of its own: a session that was
    // being opened has either committed, and is seen, or waits for this
    // transaction and then finds nobody.
    let unused = sqlx::query(&format!(
        "SELECT u.id FROM users u WHERE {UNUSED} AND u.id = $2"
    ))
    .bind(ms(unused_before))
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .is_some();
    if unused {
        delete_mailbox_tx(conn, d, user_id, MailboxDeletion::Unused, now, None).await?;
    }
    Ok(unused)
}

/// Takes the person's writings and then their row, and says whether they are
/// suspended (`None`: nobody's mailbox).
///
/// `FOR UPDATE`, not the weaker lock other writes take: an insert that names
/// the person (a letter, a reply, a session) waits for this transaction and
/// then fails on its foreign key, so nothing slips in between what is read
/// after it and the last statement.
async fn lock_mailbox(conn: &mut Conn, d: Dialect, user_id: &str) -> StorageResult<Option<bool>> {
    if d == Dialect::Postgres {
        // The table first: the daemon that empties expired mailboxes takes it
        // before a letter (`sessions::hold_sessions_steady`), and the cascade
        // at the end needs it. Other sessions come and go as before.
        sqlx::query("LOCK TABLE user_sessions IN ROW EXCLUSIVE MODE")
            .execute(&mut *conn)
            .await?;
    }
    lock_writings(conn, d, user_id).await?;
    let lock = match d {
        Dialect::Sqlite => "",
        Dialect::Postgres => " FOR UPDATE",
    };
    sqlx::query(&format!(
        "SELECT suspended_at FROM users WHERE id = $1 AND kind = 'PERSON'{lock}"
    ))
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .map(|row| Ok(row.opt_ts("suspended_at")?.is_some()))
    .transpose()
}

async fn delete_mailbox_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    by: MailboxDeletion<'_>,
    now: DateTime<Utc>,
    seal_copy: Option<&SealCopyFn>,
) -> StorageResult<DeletedMailbox> {
    let suspended = lock_mailbox(conn, d, user_id)
        .await?
        .ok_or(StorageError::NotFound)?;

    let mut done = DeletedMailbox::default();
    // Locked again: what was written while the row above was waited for is not
    // among the rows locked first. A letter its author deleted on another
    // device meanwhile is simply not listed.
    let letters = sqlx::query(&format!(
        "SELECT id, status, pool FROM letters WHERE author_id = $1 ORDER BY id{}",
        d.lock()
    ))
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    for letter in &letters {
        let letter_id = letter.text("id")?;
        let status: LetterStatus = letter.wire("status")?;
        if status == LetterStatus::Draft {
            delete_draft(conn, &letter_id).await?;
            continue;
        }
        delete_letter_tx(
            conn,
            d,
            user_id,
            &letter_id,
            now,
            seal_copy,
            DeleteBy::Mailbox,
        )
        .await?;
        if status == LetterStatus::Approved
            && letter.wire::<LetterPool>("pool")? == LetterPool::Peer
        {
            done.pool_letters.push(letter_id);
        }
    }

    // Only what stands under other people's letters is left.
    for writing in [Writing::Reply, Writing::Comment] {
        let going = Going::WithWriter(user_id);
        keep_held_writings(conn, d, writing, going, now, seal_copy, false).await?;
    }
    delete_replies(conn, d, user_id, now).await?;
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
        MailboxDeletion::Unused => (AuditActor::System, reason::MAILBOX_DELETED_UNUSED),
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

/// Takes every letter and reply this deletion touches (the person's own, the
/// replies under their letters, and what they answered, commented on or hold)
/// before their `users` row: moderation, feedback, claims and the deletion of
/// a letter lock in that order, so none of them can wait for this deletion
/// while it waits for them (PostgreSQL; the embedded writer lock already
/// serializes them).
async fn lock_writings(conn: &mut Conn, d: Dialect, user_id: &str) -> StorageResult<()> {
    if d == Dialect::Sqlite {
        return Ok(());
    }
    for sql in [
        "SELECT l.id FROM letters l WHERE l.author_id = $1 \
         OR l.id IN (SELECT m.letter_id FROM matches m WHERE m.responder_id = $1) \
         OR l.id IN (SELECT r.letter_id FROM replies r WHERE r.responder_id = $1) \
         OR l.id IN (SELECT c.letter_id FROM letter_comments c WHERE c.author_id = $1) \
         ORDER BY l.id",
        "SELECT r.id FROM replies r WHERE r.responder_id = $1 \
         OR r.letter_id IN (SELECT l.id FROM letters l WHERE l.author_id = $1) ORDER BY r.id",
    ] {
        sqlx::query(&format!("{sql}{}", d.lock()))
            .bind(user_id)
            .fetch_all(&mut *conn)
            .await?;
    }
    Ok(())
}

/// The replies of `user_id` with what hangs on them outside the cascade: their
/// translations and the free-text reasons of reports about them. The letter
/// stays, so each deleted reply is audited.
async fn delete_replies(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    // Locked before their translations go: one that is being stored right now
    // is either deleted here or refused (`translations::hold_target`).
    let replies = sqlx::query(&format!(
        "SELECT id, status FROM replies WHERE responder_id = $1 ORDER BY id{}",
        d.lock()
    ))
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
