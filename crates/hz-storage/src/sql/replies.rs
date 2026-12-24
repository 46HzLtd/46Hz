//! Reply submission under the responder's own active lease, and the deletion
//! of a reply by the person who wrote it.
//!
//! The caller screened the reply; this stores its risk and applies
//! `hz_core::routing::reply_routing`: NORMAL, SENSITIVE and HIGH wait for a
//! moderator (`PENDING`), BLOCKED is stored `REJECTED`, and HIGH or BLOCKED
//! escalate the reply's origin to troubling and write `SAFETY_ROUTED`.

use chrono::{DateTime, Utc};
use hz_core::lease::ClaimError;
use hz_core::moderation::{action, reason, troubling_reason};
use hz_core::routing::reply_routing;
use hz_core::{Match, ModerationTargetType, OriginTargetType, Reply, RiskLevel};

use super::held::{Going, Writing, keep_held_writings};
use super::lease::evaluate;
use super::letters::DELETED;
use super::origins::{escalate_origin_to_troubling_tx, insert_origin, recipients_text};
use super::raw_seal::validate_raw_seal;
use super::{
    Audit, AuditActor, Conn, Dialect, MATCH_COLS, RowExt, SqlStorage, insert_event, match_from_row,
    ms,
};
use crate::engine::{SealCopyFn, SubmitReply};
use crate::error::{StorageError, StorageResult};

impl SqlStorage {
    pub(super) async fn submit_reply_impl(
        &self,
        input: SubmitReply,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Reply> {
        let mut w = self.begin_write("submit_reply").await?;
        let result = submit_tx(w.conn(), self.dialect, &input, now, lease_minutes).await;
        w.finish(result).await
    }

    pub(super) async fn delete_reply_impl(
        &self,
        reply_id: &str,
        writer_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()> {
        let mut w = self.begin_write("delete_reply").await?;
        let seal = seal_copy.as_ref();
        let result = delete_reply_tx(w.conn(), self.dialect, reply_id, writer_id, now, seal).await;
        w.finish(result).await
    }

    pub(super) async fn get_match_impl(
        &self,
        letter_id: &str,
        responder_id: &str,
    ) -> StorageResult<Option<Match>> {
        let sql = format!(
            "SELECT {MATCH_COLS} FROM matches m WHERE m.letter_id = $1 AND m.responder_id = $2"
        );
        let row = sqlx::query(&sql)
            .bind(letter_id)
            .bind(responder_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(match_from_row).transpose()
    }
}

/// One write transaction, in the lock order of every other write: the letter,
/// the reply, then what hangs on it.
async fn delete_reply_tx(
    conn: &mut Conn,
    d: Dialect,
    reply_id: &str,
    writer_id: &str,
    now: DateTime<Utc>,
    seal_copy: Option<&SealCopyFn>,
) -> StorageResult<()> {
    let letter_id = sqlx::query(&format!(
        "SELECT l.id FROM letters l JOIN replies r ON r.letter_id = l.id \
         JOIN users u ON u.id = r.responder_id \
         WHERE r.id = $1 AND r.responder_id = $2 AND u.kind = 'PERSON'{}",
        d.lock_of("l")
    ))
    .bind(reply_id)
    .bind(writer_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::NotFound)?
    .text("id")?;
    // Read under the letter's lock: a second tap, or the letter's own deletion,
    // may have taken it meanwhile.
    let status = sqlx::query(&format!(
        "SELECT r.status FROM replies r WHERE r.id = $1{}",
        d.lock_of("r")
    ))
    .bind(reply_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::NotFound)?
    .text("status")?;

    keep_held_writings(
        conn,
        d,
        Writing::Reply,
        Going::One(reply_id),
        now,
        seal_copy,
        false,
    )
    .await?;
    let comments = sqlx::query(
        "SELECT id FROM letter_comments WHERE letter_id = $1 AND author_id = $2 ORDER BY id",
    )
    .bind(letter_id.as_str())
    .bind(writer_id)
    .fetch_all(&mut *conn)
    .await?;
    for comment in &comments {
        let id = comment.text("id")?;
        let going = Going::One(&id);
        keep_held_writings(conn, d, Writing::Comment, going, now, seal_copy, false).await?;
    }
    sqlx::query("DELETE FROM letter_comments WHERE letter_id = $1 AND author_id = $2")
        .bind(letter_id.as_str())
        .bind(writer_id)
        .execute(&mut *conn)
        .await?;
    // The reports page reads the feedback, which goes with the reply. The
    // writer stays, so staff learn whose reply had been reported, and nothing
    // of what it said.
    let reported = sqlx::query(
        "SELECT 1 AS one FROM feedback WHERE reply_id = $1 AND report_reason IS NOT NULL LIMIT 1",
    )
    .bind(reply_id)
    .fetch_optional(&mut *conn)
    .await?
    .is_some();
    // `moderation_events` outlives the reply: the row of a report stays, the
    // words of the person who reported go.
    sqlx::query(
        "UPDATE moderation_events SET reason = NULL \
         WHERE target_type = $1 AND action = $2 AND target_id = $3",
    )
    .bind(ModerationTargetType::Reply.as_str())
    .bind(action::REPORTED)
    .bind(reply_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM content_translations WHERE target_type = 'REPLY' AND target_id = $1")
        .bind(reply_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM replies WHERE id = $1")
        .bind(reply_id)
        .execute(&mut *conn)
        .await?;
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Reply,
            target_id: reply_id,
            actor: AuditActor::System,
            action: action::DELETED_BY_AUTHOR,
            reason: Some(reason::REPLY_DELETED_BY_WRITER),
            previous_status: Some(&status),
            new_status: Some(DELETED),
        },
        now,
    )
    .await?;
    if reported {
        insert_event(
            conn,
            Audit {
                target_type: ModerationTargetType::User,
                target_id: writer_id,
                actor: AuditActor::System,
                action: action::REPORTED_REPLY_DELETED,
                reason: Some(reason::REPORTED_REPLY_DELETED),
                previous_status: None,
                new_status: None,
            },
            now,
        )
        .await?;
    }
    Ok(())
}

async fn submit_tx(
    conn: &mut Conn,
    d: Dialect,
    input: &SubmitReply,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> StorageResult<Reply> {
    // Every eligibility rule is re-checked under the letter lock.
    let e = evaluate(
        conn,
        d,
        &input.letter_id,
        &input.responder_id,
        now,
        lease_minutes,
        true,
    )
    .await?;
    if e.own_active_lease(now, lease_minutes).is_none() {
        return Err(StorageError::LeaseRequired);
    }
    if input.reply_id.is_empty() {
        return Err(StorageError::validation("replyId", "required"));
    }
    // The origin belongs to the reply's responder.
    if input.origin.user_id != input.responder_id {
        return Err(StorageError::validation("origin.userId", "mismatch"));
    }
    validate_raw_seal(&input.raw_seal)?;
    let id = input.reply_id.clone();
    let routing = reply_routing(input.risk_level);
    let raw_recipients = recipients_text(&input.raw_seal.recipients);
    let inserted = sqlx::query(
        "INSERT INTO replies (id, letter_id, responder_id, raw_text, coached_text, status, risk_level, \
         delivered_at, dispatched_at, created_at, updated_at, raw_sealed, raw_seal_state, \
         raw_seal_signer, raw_seal_recipients, mask_state, pending_text) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, NULL, $8, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id.as_str())
    .bind(input.letter_id.as_str())
    .bind(input.responder_id.as_str())
    .bind(input.raw_text.as_str())
    .bind(input.coached_text.as_str())
    .bind(routing.submit_status.as_str())
    .bind(input.risk_level.as_str())
    .bind(ms(now))
    .bind(input.raw_seal.sealed.as_deref())
    .bind(input.raw_seal.state.as_str())
    .bind(input.raw_seal.signer.as_deref())
    .bind(raw_recipients.as_deref())
    .bind(input.mask_state.as_str())
    .bind(input.pending_text.as_deref())
    .execute(&mut *conn)
    .await;
    match inserted.map_err(StorageError::from) {
        Ok(_) => {}
        // The unique (letter_id, responder_id) index is the last line of defence.
        Err(StorageError::Conflict(_)) => return Err(ClaimError::AlreadyReplied.into()),
        Err(other) => return Err(other),
    }
    insert_origin(conn, OriginTargetType::Reply, &id, &input.origin).await?;
    if let Some(troubling) = match input.risk_level {
        RiskLevel::High => Some(troubling_reason::REPLY_SUBMITTED_HIGH_RISK),
        RiskLevel::Blocked => Some(troubling_reason::REPLY_SUBMITTED_BLOCKED),
        RiskLevel::Normal | RiskLevel::Sensitive => None,
    } {
        escalate_origin_to_troubling_tx(conn, OriginTargetType::Reply, &id, now, troubling).await?;
    }
    if input.risk_level == RiskLevel::Blocked {
        super::moderation::adjust_user_trust_tx(
            conn,
            d,
            &input.responder_id,
            hz_core::moderation::TRUST_DELTA_BLOCKED_CONTENT,
        )
        .await?;
    }
    // The lease is used up either way: a held or blocked reply still counts
    // as this responder's one reply to the letter.
    sqlx::query(
        "UPDATE matches SET status = 'RESPONDED' WHERE letter_id = $1 AND responder_id = $2",
    )
    .bind(input.letter_id.as_str())
    .bind(input.responder_id.as_str())
    .execute(&mut *conn)
    .await?;
    let (act, why) = if routing.alert {
        (action::SAFETY_ROUTED, reason::REPLY_SAFETY_ROUTED)
    } else {
        (action::SUBMITTED, reason::REPLY_SUBMITTED)
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Reply,
            target_id: &id,
            actor: AuditActor::System,
            action: act,
            reason: Some(why),
            previous_status: None,
            new_status: Some(routing.submit_status.as_str()),
        },
        now,
    )
    .await?;
    Ok(Reply {
        id,
        letter_id: input.letter_id.clone(),
        responder_id: input.responder_id.clone(),
        raw_text: input.raw_text.clone(),
        coached_text: input.coached_text.clone(),
        status: routing.submit_status,
        risk_level: Some(input.risk_level),
        mask_state: input.mask_state,
        delivered_at: None,
        dispatched_at: None,
        created_at: now,
        updated_at: now,
    })
}
