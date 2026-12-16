//! Author feedback on delivered replies (trust scoring, reports) and passage
//! comments.
//!
//! Refusals never confirm ids to strangers: a user with no relation to the
//! letter (neither its author nor a responder who replied to it) gets
//! `NotFound`, exactly as for an unknown id. `Forbidden` is reserved for
//! related users who may see the target but not act on it.

use chrono::{DateTime, Utc};
use hz_core::lease::ClaimError;
use hz_core::moderation::{FeedbackSignals, action, next_responder_trust_score, troubling_reason};
use hz_core::routing::should_mask_letter_content;
use hz_core::{
    LetterComment, MaskState, ModerationTargetType, OriginTargetType, ReplyStatus,
    SealedCopyTargetType, UserKind, new_id,
};

use super::disclosure::comment_hold_ids;
use super::lease::may_answer_peers;
use super::letters::seal_and_store_copy;
use super::origins::{
    escalate_origin_to_troubling_tx, insert_origin, recipients_text,
    supersede_automatic_reply_reason_tx, whole_seconds,
};
use super::raw_seal::validate_raw_seal;
use super::{Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, clean_reason, insert_event, ms};
use crate::engine::{
    FeedbackOutcome, NewComment, SealCopyFn, SealedCopyComment, SealedCopyInput, SubmitFeedback,
};
use crate::error::{StorageError, StorageResult};

impl SqlStorage {
    pub(super) async fn submit_feedback_impl(
        &self,
        input: SubmitFeedback,
        now: DateTime<Utc>,
    ) -> StorageResult<FeedbackOutcome> {
        let mut w = self.begin_write("submit_feedback").await?;
        let result = feedback_tx(w.conn(), self.dialect, &input, now).await;
        w.finish(result).await
    }

    pub(super) async fn submit_satisfaction_impl(
        &self,
        reply_id: &str,
        from_user_id: &str,
        score: u8,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        if !(1..=5).contains(&score) {
            return Err(StorageError::validation("score", "range_1_5"));
        }
        let mut w = self.begin_write("submit_satisfaction").await?;
        let result =
            satisfaction_tx(w.conn(), self.dialect, reply_id, from_user_id, score, now).await;
        w.finish(result).await
    }

    pub(super) async fn add_comment_impl(
        &self,
        input: NewComment,
        now: DateTime<Utc>,
    ) -> StorageResult<LetterComment> {
        if input.mask_state == MaskState::Full && input.content.trim().is_empty() {
            return Err(StorageError::validation("content", "required"));
        }
        if input.mask_state == MaskState::Pending && input.pending_text.is_none() {
            return Err(StorageError::validation("pendingText", "required"));
        }
        let mut w = self.begin_write("add_comment").await?;
        let result = add_comment_tx(w.conn(), self.dialect, &input, now).await;
        w.finish(result).await
    }

    pub(super) async fn delete_comment_impl(
        &self,
        comment_id: &str,
        user_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()> {
        let mut w = self.begin_write("delete_comment").await?;
        let result = delete_comment_tx(w.conn(), comment_id, user_id, now, seal_copy).await;
        w.finish(result).await
    }
}

async fn feedback_tx(
    conn: &mut Conn,
    d: Dialect,
    input: &SubmitFeedback,
    now: DateTime<Utc>,
) -> StorageResult<FeedbackOutcome> {
    let sql = format!(
        "SELECT r.id, r.letter_id, r.status, r.mask_state, r.delivered_at, r.responder_id, l.author_id \
         FROM replies r JOIN letters l ON l.id = r.letter_id WHERE r.id = $1{}",
        d.lock_of("r")
    );
    let row = sqlx::query(&sql)
        .bind(input.reply_id.as_str())
        .fetch_optional(&mut *conn)
        .await?;
    let row = row.ok_or(StorageError::NotFound)?;
    if row.text("author_id")? != input.from_user_id {
        return Err(refusal(conn, &row.text("letter_id")?, &input.from_user_id).await?);
    }
    let status: ReplyStatus = row.wire("status")?;
    let mask_state: MaskState = row.wire("mask_state")?;
    let delivered = row.opt_ts("delivered_at")?.is_some_and(|at| at <= now);
    if status != ReplyStatus::Approved || mask_state != MaskState::Full || !delivered {
        return Err(StorageError::Forbidden);
    }
    let existing =
        sqlx::query("SELECT COUNT(*) AS n FROM feedback WHERE reply_id = $1 AND from_user_id = $2")
            .bind(input.reply_id.as_str())
            .bind(input.from_user_id.as_str())
            .fetch_one(&mut *conn)
            .await?
            .int("n")?;
    if existing > 0 {
        return Err(StorageError::FeedbackExists);
    }

    let report_reason = clean_reason(input.report_reason.clone());
    let feedback_id = new_id();
    let inserted = sqlx::query(
        "INSERT INTO feedback (id, reply_id, from_user_id, felt_understood, helpful, too_judgmental, too_much_advice, \
         report_reason, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(feedback_id.as_str())
    .bind(input.reply_id.as_str())
    .bind(input.from_user_id.as_str())
    .bind(input.felt_understood)
    .bind(input.helpful)
    .bind(input.too_judgmental)
    .bind(input.too_much_advice)
    .bind(report_reason.as_deref())
    .bind(ms(now))
    .execute(&mut *conn)
    .await;
    match inserted.map_err(StorageError::from) {
        Ok(_) => {}
        Err(StorageError::Conflict(_)) => return Err(StorageError::FeedbackExists),
        Err(other) => return Err(other),
    }

    // Trust is read and written inside the transaction (row-locked on Postgres).
    let responder_id = row.text("responder_id")?;
    let responder = sqlx::query(&format!(
        "SELECT trust_score, kind FROM users WHERE id = $1{}",
        d.lock()
    ))
    .bind(responder_id.as_str())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::NotFound)?;
    let current = responder.int32("trust_score")?;
    let signals = FeedbackSignals {
        felt_understood: input.felt_understood,
        helpful: input.helpful,
        too_judgmental: input.too_judgmental,
        too_much_advice: input.too_much_advice,
        reported: report_reason.is_some(),
    };
    // A counselor's row keeps no trust score: feedback on a counselor's
    // reply is recorded (and a report still escalates) but scores nothing.
    let next = if responder.wire::<UserKind>("kind")? == UserKind::Counselor {
        current
    } else {
        let next = next_responder_trust_score(current, signals);
        sqlx::query("UPDATE users SET trust_score = $1 WHERE id = $2")
            .bind(i64::from(next))
            .bind(responder_id.as_str())
            .execute(&mut *conn)
            .await?;
        next
    };

    if let Some(report) = report_reason.as_deref() {
        insert_event(
            conn,
            Audit {
                target_type: ModerationTargetType::Reply,
                target_id: &input.reply_id,
                actor: AuditActor::System,
                action: action::REPORTED,
                reason: Some(report),
                previous_status: Some(status.as_str()),
                new_status: Some(status.as_str()),
            },
            now,
        )
        .await?;
        escalate_origin_to_troubling_tx(
            conn,
            OriginTargetType::Reply,
            &input.reply_id,
            now,
            troubling_reason::REPLY_REPORTED,
        )
        .await?;
        // The author's report counts for the letter even when the screen had
        // already escalated the reply on its own.
        supersede_automatic_reply_reason_tx(
            conn,
            &input.reply_id,
            troubling_reason::REPLY_REPORTED,
        )
        .await?;
    }
    Ok(FeedbackOutcome {
        feedback_id,
        responder_trust_score: next,
    })
}

async fn satisfaction_tx(
    conn: &mut Conn,
    d: Dialect,
    reply_id: &str,
    from_user_id: &str,
    score: u8,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    let sql = format!(
        "SELECT r.id, r.letter_id, r.status, r.mask_state, r.delivered_at, l.author_id \
         FROM replies r JOIN letters l ON l.id = r.letter_id WHERE r.id = $1{}",
        d.lock_of("r")
    );
    let row = sqlx::query(&sql)
        .bind(reply_id)
        .fetch_optional(&mut *conn)
        .await?;
    let row = row.ok_or(StorageError::NotFound)?;
    if row.text("author_id")? != from_user_id {
        return Err(refusal(conn, &row.text("letter_id")?, from_user_id).await?);
    }
    let status: ReplyStatus = row.wire("status")?;
    let mask_state: MaskState = row.wire("mask_state")?;
    let delivered = row.opt_ts("delivered_at")?.is_some_and(|at| at <= now);
    if status != ReplyStatus::Approved || mask_state != MaskState::Full || !delivered {
        return Err(StorageError::Forbidden);
    }

    let existing =
        sqlx::query("SELECT COUNT(*) AS n FROM satisfaction_receipts WHERE reply_id = $1")
            .bind(reply_id)
            .fetch_one(&mut *conn)
            .await?
            .int("n")?;
    if existing > 0 {
        return Err(StorageError::FeedbackExists);
    }

    let inserted = sqlx::query("INSERT INTO satisfaction_receipts (reply_id) VALUES ($1)")
        .bind(reply_id)
        .execute(&mut *conn)
        .await;
    match inserted.map_err(StorageError::from) {
        Ok(_) => {}
        Err(StorageError::Conflict(_)) => return Err(StorageError::FeedbackExists),
        Err(other) => return Err(other),
    }

    // Decoupled UTC-day bucket: zero link to user_id, letter_id, or reply_id.
    let bucket_date = now.format("%Y-%m-%d").to_string();
    sqlx::query(
        "INSERT INTO anonymous_satisfaction_buckets (bucket_date, score, response_count) \
         VALUES ($1, $2, 1) \
         ON CONFLICT (bucket_date, score) DO UPDATE SET response_count = anonymous_satisfaction_buckets.response_count + 1",
    )
    .bind(bucket_date.as_str())
    .bind(i64::from(score))
    .execute(&mut *conn)
    .await?;

    Ok(())
}

async fn add_comment_tx(
    conn: &mut Conn,
    d: Dialect,
    input: &NewComment,
    now: DateTime<Utc>,
) -> StorageResult<LetterComment> {
    // Open to the author and to responders who replied (any status); strangers
    // get `NotFound` so letter ids are not confirmed to them. A responder's
    // comments reach other viewers only once their reply is APPROVED and
    // delivered (filtered in `letter_detail`), so a pending or rejected
    // responder cannot bypass moderation or the Schumann delay through them.
    // A masked letter shows no passage to comment on, so it takes no comments
    // (`LetterMasked`), checked after the relation so strangers learn nothing.
    // A counselor-pool letter is its author's alone: a peer who answered it
    // before migration 0016 moved it there is a stranger to it now.
    // The letter row is locked (Postgres; SQLite writers are serialized) so
    // two comments from one person arriving together cannot both pass the cap.
    let sql = format!(
        "SELECT l.status, l.risk_level, l.mask_state, l.author_id FROM letters l WHERE l.id = $1 AND (l.author_id = $2 \
         OR (l.pool = 'PEER' AND EXISTS \
         (SELECT 1 FROM replies r WHERE r.letter_id = l.id AND r.responder_id = $2))){}",
        d.lock_of("l")
    );
    let letter = sqlx::query(&sql)
        .bind(input.letter_id.as_str())
        .bind(input.author_id.as_str())
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StorageError::NotFound)?;
    // Someone aged 14 to 17 who answered a peer letter before that upgrade
    // keeps no channel to its writer: no comment either.
    if letter.text("author_id")? != input.author_id
        && !may_answer_peers(conn, &input.author_id).await?
    {
        return Err(ClaimError::MinorResponder.into());
    }
    if letter.wire::<MaskState>("mask_state")? != MaskState::Full
        || should_mask_letter_content(letter.wire("status")?, letter.wire("risk_level")?)
    {
        return Err(StorageError::LetterMasked);
    }
    // The cap is per person: comments others cannot see yet (a pending or
    // rejected responder's) use up only their writer's room, never the letter's.
    let held = sqlx::query(
        "SELECT COUNT(*) AS n FROM letter_comments WHERE letter_id = $1 AND author_id = $2",
    )
    .bind(input.letter_id.as_str())
    .bind(input.author_id.as_str())
    .fetch_one(&mut *conn)
    .await?
    .int("n")?;
    if held >= i64::from(input.max_per_user) {
        return Err(StorageError::CommentLimitReached);
    }
    if input.comment_id.is_empty() {
        return Err(StorageError::validation("commentId", "required"));
    }
    // The origin belongs to the comment's author.
    if input.origin.user_id != input.author_id {
        return Err(StorageError::validation("origin.userId", "mismatch"));
    }
    validate_raw_seal(&input.raw_seal)?;
    let id = input.comment_id.clone();
    let raw_recipients = recipients_text(&input.raw_seal.recipients);
    sqlx::query(
        "INSERT INTO letter_comments (id, letter_id, author_id, selected_text, content, created_at, \
         updated_at, raw_sealed, raw_seal_state, raw_seal_signer, raw_seal_recipients, mask_state, \
         pending_text) \
         VALUES ($1, $2, $3, $4, $5, $6, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id.as_str())
    .bind(input.letter_id.as_str())
    .bind(input.author_id.as_str())
    .bind(input.selected_text.as_str())
    .bind(input.content.as_str())
    .bind(ms(now))
    .bind(input.raw_seal.sealed.as_deref())
    .bind(input.raw_seal.state.as_str())
    .bind(input.raw_seal.signer.as_deref())
    .bind(raw_recipients.as_deref())
    .bind(input.mask_state.as_str())
    .bind(input.pending_text.as_deref())
    .execute(&mut *conn)
    .await?;
    // One origin record per comment, in the comment's own transaction: a
    // comment that is not stored leaves no record, and the other way round.
    insert_origin(conn, OriginTargetType::Comment, &id, &input.origin).await?;
    Ok(LetterComment {
        id,
        letter_id: input.letter_id.clone(),
        author_id: input.author_id.clone(),
        selected_text: input.selected_text.clone(),
        content: input.content.clone(),
        mask_state: input.mask_state,
        created_at: now,
        updated_at: now,
    })
}

/// The error for a non-author acting on a letter's reply / comment:
/// `Forbidden` for its responders, `NotFound` for strangers.
async fn refusal(conn: &mut Conn, letter_id: &str, user_id: &str) -> StorageResult<StorageError> {
    let replied =
        sqlx::query("SELECT COUNT(*) AS n FROM replies WHERE letter_id = $1 AND responder_id = $2")
            .bind(letter_id)
            .bind(user_id)
            .fetch_one(&mut *conn)
            .await?
            .int("n")?;
    Ok(if replied > 0 {
        StorageError::Forbidden
    } else {
        StorageError::NotFound
    })
}

async fn delete_comment_tx(
    conn: &mut Conn,
    comment_id: &str,
    user_id: &str,
    now: DateTime<Utc>,
    seal_copy: Option<SealCopyFn>,
) -> StorageResult<()> {
    let row = sqlx::query(
        "SELECT c.letter_id, c.author_id AS comment_author, l.author_id AS letter_author, \
         c.selected_text, c.content, c.raw_sealed, c.created_at \
         FROM letter_comments c JOIN letters l ON l.id = c.letter_id WHERE c.id = $1",
    )
    .bind(comment_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::NotFound)?;
    let letter_id = row.text("letter_id")?;
    let comment_author = row.text("comment_author")?;
    if comment_author != user_id && row.text("letter_author")? != user_id {
        return Err(refusal(conn, &letter_id, user_id).await?);
    }
    // An active preservation request that names the comment, or everything
    // its author wrote, keeps a sealed copy of it. Nothing the caller gets
    // back shows whether that happened.
    let hold_ids = comment_hold_ids(conn, comment_id, &comment_author).await?;
    if !hold_ids.is_empty() {
        let input = SealedCopyInput {
            item_id: new_id(),
            target_type: SealedCopyTargetType::Letter,
            letter_id,
            user_id: comment_author,
            troubling_since: whole_seconds(now),
            troubling_reason: troubling_reason::PRESERVATION_HOLD.to_owned(),
            // The letter stays where it is: only the comment is kept.
            raw_text: String::new(),
            processed_text: None,
            report_reasons: Vec::new(),
            replies: Vec::new(),
            comments: vec![SealedCopyComment {
                comment_id: comment_id.to_owned(),
                selected_text: row.text("selected_text")?,
                content: row.text("content")?,
                created_at: whole_seconds(row.ts("created_at")?),
                raw_sealed: row.opt_text("raw_sealed")?,
            }],
            raw_sealed: None,
            edit_sealed: None,
        };
        seal_and_store_copy(conn, input, true, &hold_ids, seal_copy, now, false).await?;
    }
    sqlx::query("DELETE FROM letter_comments WHERE id = $1")
        .bind(comment_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}
