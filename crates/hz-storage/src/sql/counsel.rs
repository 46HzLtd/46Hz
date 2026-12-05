//! The counselor pool: the letters of people who said they are 14 to 17
//! (`letters.pool = 'COUNSELOR'`), answered by counselors from the staff
//! console and never by peers.
//!
//! The queue holds the counselor-pool letters that are PENDING, APPROVED or
//! ROUTED_TO_SUPPORT (a HIGH letter is in it, listed first, so a counselor can
//! answer a young person in crisis); a DRAFT or a REJECTED one never is.
//! Counselors read the processed (masked) text only, never the raw text or
//! anything about the author.
//!
//! A counselor's reply is written by the `users` row linked to the staff
//! account (`staff_accounts.counselor_user_id`, `users.kind = 'COUNSELOR'`),
//! created in the transaction of the counselor's first reply: replies need a
//! responder, and that row keeps the reply out of the peer rules (no lease,
//! no trust score, no mailbox expiry).

use chrono::{DateTime, Utc};
use hz_core::lease::ClaimError;
use hz_core::moderation::{TRUST_DEFAULT, action, reason, status_risk_label};
use hz_core::{
    AgeRange, LetterPool, LetterStatus, MaskState, ModerationTargetType, OriginTargetType, Reply,
    ReplyStatus, ReplyType, StaffAccountStatus, StaffRole, UserKind,
};
use sqlx::any::AnyRow;

use super::origins::{insert_origin, recipients_text};
use super::raw_seal::validate_raw_seal;
use super::{
    Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, fetch_letter, insert_event, limit_or, ms,
};
use crate::engine::{
    CounselLetterDetail, CounselLetterRow, CounselQuery, CounselReplyRow, CounselState,
    SubmitCounselorReply, SubmittedCounselorReply, delivery_delay,
};
use crate::error::{StorageError, StorageResult};

const DEFAULT_QUEUE: u32 = 100;
const MAX_QUEUE: u32 = 500;

/// The statuses of a letter in the counselor queue.
pub(super) const QUEUE_STATUSES: &str = "('PENDING', 'APPROVED', 'ROUTED_TO_SUPPORT')";

/// Whether a letter in `status` is in the counselor queue.
pub(super) fn in_queue(status: LetterStatus) -> bool {
    matches!(
        status,
        LetterStatus::Pending | LetterStatus::Approved | LetterStatus::RoutedToSupport
    )
}

/// `EXISTS` over the replies counselors wrote to the letter `l` (rejected
/// ones do not answer it).
pub(super) const ANSWERED: &str = "EXISTS (SELECT 1 FROM replies ra JOIN users ua ON ua.id = ra.responder_id \
     WHERE ra.letter_id = l.id AND ua.kind = 'COUNSELOR' AND ra.status <> 'REJECTED')";

const ROW_COLS: &str = "l.id, l.processed_text, l.risk_level, l.status, l.language, l.desired_reply_type, l.created_at, \
     (SELECT COUNT(*) FROM replies rc JOIN users uc ON uc.id = rc.responder_id \
      WHERE rc.letter_id = l.id AND uc.kind = 'COUNSELOR' AND rc.status <> 'REJECTED') AS counselor_reply_count, \
     (SELECT COUNT(*) FROM replies rm JOIN staff_accounts sm ON sm.counselor_user_id = rm.responder_id \
      WHERE rm.letter_id = l.id AND sm.id = $1) AS mine";

fn row_from(row: &AnyRow) -> StorageResult<CounselLetterRow> {
    Ok(CounselLetterRow {
        id: row.text("id")?,
        processed_text: row.text("processed_text")?,
        risk_level: row.wire("risk_level")?,
        status: row.wire("status")?,
        language: row.text("language")?,
        desired_reply_type: row.wire("desired_reply_type")?,
        created_at: row.ts("created_at")?,
        counselor_reply_count: row.int("counselor_reply_count")?,
        answered_by_me: row.int("mine")? > 0,
    })
}

impl SqlStorage {
    pub(super) async fn counselor_user_id_impl(
        &self,
        account_id: &str,
    ) -> StorageResult<Option<String>> {
        let row = sqlx::query("SELECT counselor_user_id FROM staff_accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(row) => row.opt_text("counselor_user_id")?,
            None => None,
        })
    }

    pub(super) async fn list_counsel_letters_impl(
        &self,
        query: CounselQuery,
    ) -> StorageResult<Vec<CounselLetterRow>> {
        // Unanswered: HIGH (a young person in crisis) first, then the one
        // waiting longest. Answered and all: newest first, so a capped list
        // drops the oldest and a counselor finds what they just answered.
        const WAITING_ORDER: &str =
            "CASE WHEN l.risk_level = 'HIGH' THEN 0 ELSE 1 END ASC, l.created_at ASC, l.id ASC";
        const NEWEST_ORDER: &str = "l.created_at DESC, l.id DESC";
        let (state, order) = match query.state {
            CounselState::Unanswered => (format!(" AND NOT {ANSWERED}"), WAITING_ORDER),
            CounselState::Answered => (format!(" AND {ANSWERED}"), NEWEST_ORDER),
            CounselState::All => (String::new(), NEWEST_ORDER),
        };
        let sql = format!(
            "SELECT {ROW_COLS} FROM letters l \
             WHERE l.pool = 'COUNSELOR' AND l.mask_state = 'FULL' AND l.status IN {QUEUE_STATUSES}{state} \
             ORDER BY {order} LIMIT $2"
        );
        let rows = sqlx::query(&sql)
            .bind(query.account_id.as_str())
            .bind(limit_or(query.limit, DEFAULT_QUEUE, MAX_QUEUE))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(row_from).collect()
    }

    pub(super) async fn counsel_letter_detail_impl(
        &self,
        letter_id: &str,
        account_id: &str,
    ) -> StorageResult<Option<CounselLetterDetail>> {
        let mut conn = self.pool.acquire().await?;
        // `author_id` names the data subject in the staff access log only.
        let sql = format!(
            "SELECT {ROW_COLS}, l.author_id FROM letters l \
             WHERE l.id = $2 AND l.pool = 'COUNSELOR' AND l.mask_state = 'FULL' AND l.status IN {QUEUE_STATUSES}"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(account_id)
            .bind(letter_id)
            .fetch_optional(&mut *conn)
            .await?
        else {
            return Ok(None);
        };
        let letter = row_from(&row)?;
        let author_id = row.text("author_id")?;
        let mine = sqlx::query("SELECT counselor_user_id FROM staff_accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(&mut *conn)
            .await?
            .map(|row| row.opt_text("counselor_user_id"))
            .transpose()?
            .flatten();
        let rows = sqlx::query(
            "SELECT r.id, r.responder_id, r.coached_text, r.status, r.created_at, r.delivered_at \
             FROM replies r JOIN users u ON u.id = r.responder_id \
             WHERE r.letter_id = $1 AND u.kind = 'COUNSELOR' ORDER BY r.created_at ASC, r.id ASC",
        )
        .bind(letter_id)
        .fetch_all(&mut *conn)
        .await?;
        let replies = rows
            .iter()
            .map(|row| {
                let responder = row.text("responder_id")?;
                Ok(CounselReplyRow {
                    id: row.text("id")?,
                    text: row.text("coached_text")?,
                    status: row.wire("status")?,
                    created_at: row.ts("created_at")?,
                    delivered_at: row.opt_ts("delivered_at")?,
                    mine: mine.as_deref() == Some(responder.as_str()),
                })
            })
            .collect::<StorageResult<Vec<_>>>()?;
        Ok(Some(CounselLetterDetail {
            letter,
            replies,
            author_id,
        }))
    }

    pub(super) async fn submit_counselor_reply_impl(
        &self,
        input: SubmitCounselorReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<SubmittedCounselorReply> {
        let mut w = self.begin_write("submit_counselor_reply").await?;
        let result = submit_tx(w.conn(), self.dialect, &input, now, delivery_delay_seconds).await;
        w.finish(result).await
    }
}

/// Makes sure the account's counselor row is `user_id`: links a new row
/// created now, or checks the one already linked. The account row is locked
/// after the letter row (the crate-wide lock order).
async fn link_counselor_user(
    conn: &mut Conn,
    d: Dialect,
    input: &SubmitCounselorReply,
    language: &str,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    let row = sqlx::query(&format!(
        "SELECT role, status, counselor_user_id FROM staff_accounts WHERE id = $1{}",
        d.lock()
    ))
    .bind(input.actor.account_id.as_str())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::Forbidden)?;
    let role: StaffRole = row.wire("role")?;
    let status: StaffAccountStatus = row.wire("status")?;
    if !role.can_counsel() || status != StaffAccountStatus::Active {
        return Err(StorageError::Forbidden);
    }
    match row.opt_text("counselor_user_id")? {
        Some(linked) if linked == input.counselor_user_id => Ok(()),
        // Another first reply of this account linked a row meanwhile: the
        // caller reads the link again and retries.
        Some(_) => Err(StorageError::Conflict(
            "staff_accounts.counselor_user_id".into(),
        )),
        None => {
            // No session, no migration code, no consent: nobody signs in as
            // this row. Its age band and reply type only fill required
            // columns (a counselor is staff, not a minor).
            sqlx::query(
                "INSERT INTO users (id, anonymous_handle, migration_code_hash, session_token_hash, language, \
                 theme_preference, age_range, preferred_reply_type, trust_score, suspended_at, created_at, kind) \
                 VALUES ($1, $2, NULL, NULL, $3, 'system', $4, $5, $6, NULL, $7, $8)",
            )
            .bind(input.counselor_user_id.as_str())
            .bind(format!("Counselor {}", input.counselor_user_id))
            .bind(language)
            .bind(AgeRange::Adult.as_str())
            .bind(ReplyType::Comfort.as_str())
            .bind(i64::from(TRUST_DEFAULT))
            .bind(ms(now))
            .bind(UserKind::Counselor.as_str())
            .execute(&mut *conn)
            .await?;
            sqlx::query("UPDATE staff_accounts SET counselor_user_id = $1 WHERE id = $2")
                .bind(input.counselor_user_id.as_str())
                .bind(input.actor.account_id.as_str())
                .execute(&mut *conn)
                .await?;
            Ok(())
        }
    }
}

async fn submit_tx(
    conn: &mut Conn,
    d: Dialect,
    input: &SubmitCounselorReply,
    now: DateTime<Utc>,
    delivery_delay_seconds: u32,
) -> StorageResult<SubmittedCounselorReply> {
    if input.reply_id.is_empty() {
        return Err(StorageError::validation("replyId", "required"));
    }
    if input.counselor_user_id.is_empty() {
        return Err(StorageError::validation("counselorUserId", "required"));
    }
    // The origin belongs to the counselor's row, the reply's responder.
    if input.origin.user_id != input.counselor_user_id {
        return Err(StorageError::validation("origin.userId", "mismatch"));
    }
    validate_raw_seal(&input.raw_seal)?;
    let letter = fetch_letter(conn, d, &input.letter_id, true)
        .await?
        .filter(|l| {
            l.pool == LetterPool::Counselor && l.mask_state == MaskState::Full && in_queue(l.status)
        })
        .ok_or(StorageError::NotFound)?;
    link_counselor_user(conn, d, input, &letter.language, now).await?;

    let delivered_at = now + delivery_delay(delivery_delay_seconds);
    let raw_recipients = recipients_text(&input.raw_seal.recipients);
    let inserted = sqlx::query(
        "INSERT INTO replies (id, letter_id, responder_id, raw_text, coached_text, status, risk_level, \
         delivered_at, dispatched_at, created_at, updated_at, raw_sealed, raw_seal_state, \
         raw_seal_signer, raw_seal_recipients, mask_state, pending_text) \
         VALUES ($1, $2, $3, $4, $4, $5, NULL, $6, NULL, $7, $7, $8, $9, $10, $11, 'FULL', NULL)",
    )
    .bind(input.reply_id.as_str())
    .bind(letter.id.as_str())
    .bind(input.counselor_user_id.as_str())
    .bind(input.text.as_str())
    .bind(ReplyStatus::Approved.as_str())
    .bind(ms(delivered_at))
    .bind(ms(now))
    .bind(input.raw_seal.sealed.as_deref())
    .bind(input.raw_seal.state.as_str())
    .bind(input.raw_seal.signer.as_deref())
    .bind(raw_recipients.as_deref())
    .execute(&mut *conn)
    .await;
    match inserted.map_err(StorageError::from) {
        Ok(_) => {}
        // One reply per counselor per letter (unique letter_id, responder_id).
        Err(StorageError::Conflict(_)) => return Err(ClaimError::AlreadyReplied.into()),
        Err(other) => return Err(other),
    }
    insert_origin(
        conn,
        OriginTargetType::Reply,
        &input.reply_id,
        &input.origin,
    )
    .await?;
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Reply,
            target_id: &input.reply_id,
            actor: AuditActor::Staff(&input.actor),
            action: action::COUNSELOR_REPLIED,
            reason: Some(reason::COUNSELOR_REPLIED),
            previous_status: None,
            new_status: Some(ReplyStatus::Approved.as_str()),
        },
        now,
    )
    .await?;
    if letter.status == LetterStatus::Pending {
        sqlx::query("UPDATE letters SET status = $1, updated_at = $2 WHERE id = $3")
            .bind(LetterStatus::Approved.as_str())
            .bind(ms(now))
            .bind(letter.id.as_str())
            .execute(&mut *conn)
            .await?;
        let previous = status_risk_label(LetterStatus::Pending, letter.risk_level);
        let next = status_risk_label(LetterStatus::Approved, letter.risk_level);
        insert_event(
            conn,
            Audit {
                target_type: ModerationTargetType::Letter,
                target_id: &letter.id,
                actor: AuditActor::Staff(&input.actor),
                action: action::COUNSELOR_REPLIED,
                reason: Some(reason::COUNSELOR_APPROVED_LETTER),
                previous_status: Some(&previous),
                new_status: Some(&next),
            },
            now,
        )
        .await?;
    }
    Ok(SubmittedCounselorReply {
        reply: Reply {
            id: input.reply_id.clone(),
            letter_id: letter.id,
            responder_id: input.counselor_user_id.clone(),
            raw_text: input.text.clone(),
            coached_text: input.text.clone(),
            status: ReplyStatus::Approved,
            risk_level: None,
            mask_state: MaskState::Full,
            delivered_at: Some(delivered_at),
            dispatched_at: None,
            created_at: now,
            updated_at: now,
        },
        letter_author_id: letter.author_id,
    })
}
