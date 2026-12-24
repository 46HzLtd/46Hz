//! Staff moderation of letters and replies, including the Schumann delay stamp.
//!
//! Dispatch re-arming: the dispatcher hands out matured APPROVED letters of
//! any risk once and the scheduler announces only peer-visible (NORMAL) ones.
//! Whenever an APPROVED letter (re-)enters the peer pool — it becomes APPROVED,
//! or its risk goes back to NORMAL — `dispatched_at` is cleared so the next
//! tick hands it out again and `letter.available` is published, and the
//! Schumann buffer restarts (`available_at = now + delay`, spec-api §7.25):
//! a letter cleared hours after its approval is still buffered like a new one.

use chrono::{DateTime, Utc};
use hz_core::moderation::{
    TRUST_DELTA_FALSE_POSITIVE_RESTORED, TRUST_DELTA_MOD_REJECTED, TRUST_DELTA_SPAM_REJECTED,
    TRUST_MAX, TRUST_MIN, action, apply_trust_delta, can_restore_blocked_letter,
    can_restore_blocked_reply, can_transition_letter, can_transition_reply, reason,
    recover_trust_on_approval, status_risk_label, troubling_reason,
};
use hz_core::routing::{letter_approval_needs_normal_risk, reply_approval_needs_lower_risk};
use hz_core::{
    ActorRole, Letter, LetterStatus, MaskState, ModerationTargetType, OriginTargetType, Reply,
    ReplyStatus, RiskLevel, StaffActor, StaffRole, UserKind,
};

use super::origins::{escalate_origin_to_troubling_tx, supersede_automatic_reply_reason_tx};
use super::{
    Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, clean_reason, fetch_letter, fetch_reply,
    insert_event, ms,
};
use crate::engine::{
    CorrectTrustScore, CorrectedTrustScore, ModerateLetter, ModerateReply, OverrideLetterRisk,
    RestoreBlockedLetter, RestoreBlockedReply, delivery_delay,
};
use crate::error::{StorageError, StorageResult};

/// The audit action of a moderation.
const fn moderated_action(actor: &StaffActor) -> &'static str {
    match actor.role {
        StaffRole::Admin => action::ADMIN_MODERATED,
        StaffRole::Moderator => action::MODERATOR_MODERATED,
    }
}

const fn risk_override_action(actor: &StaffActor) -> &'static str {
    match actor.role {
        StaffRole::Admin => action::RISK_OVERRIDDEN,
        StaffRole::Moderator => action::MODERATOR_RISK_OVERRIDDEN,
    }
}

/// Only ADMIN and MODERATOR moderate.
fn may_moderate(actor: &StaffActor) -> StorageResult<()> {
    if actor.role.can_moderate() {
        Ok(())
    } else {
        Err(StorageError::Forbidden)
    }
}

/// An APPROVED letter whose risk changes from non-NORMAL to NORMAL re-enters
/// the peer pool and must be announced again.
fn reenters_pool(status: LetterStatus, previous: RiskLevel, next: RiskLevel) -> bool {
    status == LetterStatus::Approved && previous != RiskLevel::Normal && next == RiskLevel::Normal
}

/// Atomically adjusts a normal user's internal trust score by `delta`,
/// clamped to `[0, 100]`. Counselor rows never hold a trust score.
pub(super) async fn adjust_user_trust_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    delta: i32,
) -> StorageResult<()> {
    let Some(row) = sqlx::query(&format!(
        "SELECT trust_score, kind FROM users WHERE id = $1{}",
        d.lock()
    ))
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(());
    };
    if row.wire::<UserKind>("kind")? == UserKind::Counselor {
        return Ok(());
    }
    let current = row.int32("trust_score")?;
    let next = apply_trust_delta(current, delta);
    if next != current {
        sqlx::query("UPDATE users SET trust_score = $1 WHERE id = $2")
            .bind(i64::from(next))
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Gently recovers a below-baseline trust score (`< 50`) by `+1` on approval.
async fn recover_user_trust_tx(conn: &mut Conn, d: Dialect, user_id: &str) -> StorageResult<()> {
    let Some(row) = sqlx::query(&format!(
        "SELECT trust_score, kind FROM users WHERE id = $1{}",
        d.lock()
    ))
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(());
    };
    if row.wire::<UserKind>("kind")? == UserKind::Counselor {
        return Ok(());
    }
    let current = row.int32("trust_score")?;
    let next = recover_trust_on_approval(current);
    if next != current {
        sqlx::query("UPDATE users SET trust_score = $1 WHERE id = $2")
            .bind(i64::from(next))
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

impl SqlStorage {
    pub(super) async fn moderate_letter_impl(
        &self,
        input: ModerateLetter,
        spam: bool,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        may_moderate(&input.actor)?;
        let mut w = self.begin_write("moderate_letter").await?;
        let result = moderate_letter_tx(
            w.conn(),
            self.dialect,
            input,
            spam,
            now,
            delivery_delay_seconds,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn restore_blocked_letter_impl(
        &self,
        input: RestoreBlockedLetter,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        may_moderate(&input.actor)?;
        let mut w = self.begin_write("restore_blocked_letter").await?;
        let result =
            restore_blocked_letter_tx(w.conn(), self.dialect, input, now, delivery_delay_seconds)
                .await;
        w.finish(result).await
    }

    /// `delay_seconds`: `Some` restarts the Schumann buffer when the letter
    /// re-enters the pool; `None` keeps `available_at` (legacy contract).
    pub(super) async fn override_letter_risk_impl(
        &self,
        input: OverrideLetterRisk,
        now: DateTime<Utc>,
        delay_seconds: Option<u32>,
    ) -> StorageResult<Letter> {
        may_moderate(&input.actor)?;
        let mut w = self.begin_write("override_letter_risk").await?;
        let result = override_tx(w.conn(), self.dialect, input, now, delay_seconds).await;
        w.finish(result).await
    }

    pub(super) async fn moderate_reply_impl(
        &self,
        input: ModerateReply,
        spam: bool,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        may_moderate(&input.actor)?;
        let mut w = self.begin_write("moderate_reply").await?;
        let result = moderate_reply_tx(
            w.conn(),
            self.dialect,
            input,
            spam,
            now,
            delivery_delay_seconds,
        )
        .await;
        w.finish(result).await
    }

    pub(super) async fn restore_blocked_reply_impl(
        &self,
        input: RestoreBlockedReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        may_moderate(&input.actor)?;
        let mut w = self.begin_write("restore_blocked_reply").await?;
        let result =
            restore_blocked_reply_tx(w.conn(), self.dialect, input, now, delivery_delay_seconds)
                .await;
        w.finish(result).await
    }

    pub(super) async fn correct_trust_score_impl(
        &self,
        input: CorrectTrustScore,
        now: DateTime<Utc>,
    ) -> StorageResult<CorrectedTrustScore> {
        may_moderate(&input.actor)?;
        let mut w = self.begin_write("correct_trust_score").await?;
        let result = correct_trust_score_tx(w.conn(), self.dialect, input, now).await;
        w.finish(result).await
    }
}

/// Whether staff may act on the letter: it is masked, and its writer sent it.
/// A `DRAFT` is as unknown to staff as a letter that does not exist.
fn is_for_staff(letter: &Letter) -> bool {
    letter.mask_state == MaskState::Full && letter.status != LetterStatus::Draft
}

async fn moderate_letter_tx(
    conn: &mut Conn,
    d: Dialect,
    input: ModerateLetter,
    spam: bool,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> StorageResult<Letter> {
    let mut letter = fetch_letter(conn, d, &input.letter_id, true)
        .await?
        .filter(is_for_staff)
        .ok_or(StorageError::NotFound)?;
    let (from, to) = (letter.status, input.status);
    // Same status is allowed: a risk-only edit.
    if from != to && !can_transition_letter(from, to) {
        return Err(StorageError::InvalidTransition {
            from: from.as_str().into(),
            to: to.as_str().into(),
        });
    }
    // An approval is the promise that the people who reply will see the letter:
    // refuse one at a risk that would keep it out of their pool.
    if from != to
        && to == LetterStatus::Approved
        && letter_approval_needs_normal_risk(letter.pool, input.risk_level)
    {
        return Err(StorageError::validation("riskLevel", "required"));
    }
    let previous = status_risk_label(from, letter.risk_level);
    let next = status_risk_label(to, input.risk_level);
    if from != LetterStatus::Approved && to == LetterStatus::Approved {
        // Entering APPROVED starts the Schumann buffer; re-arm the dispatcher.
        let available_at = now + delivery_delay(delay_seconds);
        sqlx::query(
            "UPDATE letters SET status = $1, risk_level = $2, available_at = $3, dispatched_at = NULL, \
             updated_at = $4 WHERE id = $5",
        )
        .bind(to.as_str())
        .bind(input.risk_level.as_str())
        .bind(ms(available_at))
        .bind(ms(now))
        .bind(letter.id.as_str())
        .execute(&mut *conn)
        .await?;
        letter.available_at = available_at;
        letter.dispatched_at = None;
    } else if from == to && reenters_pool(to, letter.risk_level, input.risk_level) {
        // Same-status APPROVED edit clearing the risk back to NORMAL: the
        // letter re-enters the pool, so the Schumann buffer restarts and
        // dispatch is re-armed.
        let available_at = now + delivery_delay(delay_seconds);
        sqlx::query(
            "UPDATE letters SET status = $1, risk_level = $2, available_at = $3, dispatched_at = NULL, \
             updated_at = $4 WHERE id = $5",
        )
        .bind(to.as_str())
        .bind(input.risk_level.as_str())
        .bind(ms(available_at))
        .bind(ms(now))
        .bind(letter.id.as_str())
        .execute(&mut *conn)
        .await?;
        letter.available_at = available_at;
        letter.dispatched_at = None;
    } else {
        sqlx::query(
            "UPDATE letters SET status = $1, risk_level = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(to.as_str())
        .bind(input.risk_level.as_str())
        .bind(ms(now))
        .bind(letter.id.as_str())
        .execute(&mut *conn)
        .await?;
    }
    let spam_reject = spam && to == LetterStatus::Rejected;
    if let Some(troubling) = if to == LetterStatus::Rejected && !spam_reject {
        Some(troubling_reason::LETTER_REJECTED)
    } else if matches!(input.risk_level, RiskLevel::High | RiskLevel::Blocked) {
        Some(troubling_reason::LETTER_HIGH_RISK)
    } else {
        None
    } {
        escalate_origin_to_troubling_tx(conn, OriginTargetType::Letter, &letter.id, now, troubling)
            .await?;
    }
    if from != to {
        match to {
            LetterStatus::Rejected => {
                let delta = if spam_reject {
                    TRUST_DELTA_SPAM_REJECTED
                } else {
                    TRUST_DELTA_MOD_REJECTED
                };
                adjust_user_trust_tx(conn, d, &letter.author_id, delta).await?;
            }
            LetterStatus::Approved => {
                recover_user_trust_tx(conn, d, &letter.author_id).await?;
            }
            LetterStatus::Draft | LetterStatus::Pending | LetterStatus::RoutedToSupport => {}
        }
    }
    let why = clean_reason(input.reason)
        .or_else(|| spam_reject.then(|| reason::SPAM_REJECTION_DEFAULT.to_owned()));
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: &letter.id,
            actor: AuditActor::Staff(&input.actor),
            action: moderated_action(&input.actor),
            reason: why.as_deref(),
            previous_status: Some(&previous),
            new_status: Some(&next),
        },
        now,
    )
    .await?;
    letter.status = to;
    letter.risk_level = input.risk_level;
    letter.updated_at = now;
    Ok(letter)
}

async fn restore_blocked_letter_tx(
    conn: &mut Conn,
    d: Dialect,
    input: RestoreBlockedLetter,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> StorageResult<Letter> {
    if !matches!(input.risk_level, RiskLevel::Normal | RiskLevel::Sensitive) {
        return Err(StorageError::validation("riskLevel", "invalid"));
    }
    let mut letter = fetch_letter(conn, d, &input.letter_id, true)
        .await?
        .filter(is_for_staff)
        .ok_or(StorageError::NotFound)?;
    if !can_restore_blocked_letter(
        letter.status,
        letter.risk_level,
        LetterStatus::Approved,
        input.risk_level,
    ) {
        return Err(StorageError::InvalidTransition {
            from: letter.status.as_str().into(),
            to: LetterStatus::Approved.as_str().into(),
        });
    }
    if letter_approval_needs_normal_risk(letter.pool, input.risk_level) {
        return Err(StorageError::validation("riskLevel", "required"));
    }
    let previous = status_risk_label(letter.status, letter.risk_level);
    let next = status_risk_label(LetterStatus::Approved, input.risk_level);
    let available_at = now + delivery_delay(delay_seconds);
    sqlx::query(
        "UPDATE letters SET status = $1, risk_level = $2, available_at = $3, dispatched_at = NULL, \
         updated_at = $4 WHERE id = $5",
    )
    .bind(LetterStatus::Approved.as_str())
    .bind(input.risk_level.as_str())
    .bind(ms(available_at))
    .bind(ms(now))
    .bind(letter.id.as_str())
    .execute(&mut *conn)
    .await?;
    // Give back what the rejection took: servers before 2026-12 rejected a
    // BLOCKED letter on their own (15), now only a person does (5). The event
    // that rejected it counts, not a later one that kept it rejected (staff who
    // mark the letter as reviewed take nothing).
    let rejected_by: Option<String> = sqlx::query(
        "SELECT actor_role FROM moderation_events WHERE target_type = 'LETTER' AND target_id = $1 \
         AND new_status LIKE 'REJECTED%' AND COALESCE(previous_status, '') NOT LIKE 'REJECTED%' \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(letter.id.as_str())
    .fetch_optional(&mut *conn)
    .await?
    .map(|row| row.text("actor_role"))
    .transpose()?;
    let delta = if rejected_by.as_deref() == Some(ActorRole::System.as_str()) {
        TRUST_DELTA_FALSE_POSITIVE_RESTORED
    } else {
        -TRUST_DELTA_MOD_REJECTED
    };
    adjust_user_trust_tx(conn, d, &letter.author_id, delta).await?;
    let why = clean_reason(input.reason)
        .unwrap_or_else(|| reason::FALSE_POSITIVE_RESTORED_DEFAULT.to_owned());
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: &letter.id,
            actor: AuditActor::Staff(&input.actor),
            action: action::FALSE_POSITIVE_RESTORED,
            reason: Some(&why),
            previous_status: Some(&previous),
            new_status: Some(&next),
        },
        now,
    )
    .await?;
    letter.status = LetterStatus::Approved;
    letter.risk_level = input.risk_level;
    letter.available_at = available_at;
    letter.dispatched_at = None;
    letter.updated_at = now;
    Ok(letter)
}

async fn override_tx(
    conn: &mut Conn,
    d: Dialect,
    input: OverrideLetterRisk,
    now: DateTime<Utc>,
    delay_seconds: Option<u32>,
) -> StorageResult<Letter> {
    let mut letter = fetch_letter(conn, d, &input.letter_id, true)
        .await?
        .filter(is_for_staff)
        .ok_or(StorageError::NotFound)?;
    let previous = letter.risk_level;
    let rearm = reenters_pool(letter.status, previous, input.risk_level);
    match (rearm, delay_seconds) {
        (true, Some(delay)) => {
            let available_at = now + delivery_delay(delay);
            sqlx::query(
                "UPDATE letters SET risk_level = $1, available_at = $2, dispatched_at = NULL, \
                 updated_at = $3 WHERE id = $4",
            )
            .bind(input.risk_level.as_str())
            .bind(ms(available_at))
            .bind(ms(now))
            .bind(letter.id.as_str())
            .execute(&mut *conn)
            .await?;
            letter.available_at = available_at;
            letter.dispatched_at = None;
        }
        (true, None) => {
            sqlx::query(
                "UPDATE letters SET risk_level = $1, dispatched_at = NULL, updated_at = $2 WHERE id = $3",
            )
            .bind(input.risk_level.as_str())
            .bind(ms(now))
            .bind(letter.id.as_str())
            .execute(&mut *conn)
            .await?;
            letter.dispatched_at = None;
        }
        (false, _) => {
            sqlx::query("UPDATE letters SET risk_level = $1, updated_at = $2 WHERE id = $3")
                .bind(input.risk_level.as_str())
                .bind(ms(now))
                .bind(letter.id.as_str())
                .execute(&mut *conn)
                .await?;
        }
    }
    if matches!(input.risk_level, RiskLevel::High | RiskLevel::Blocked) {
        escalate_origin_to_troubling_tx(
            conn,
            OriginTargetType::Letter,
            &letter.id,
            now,
            troubling_reason::LETTER_RISK_OVERRIDDEN,
        )
        .await?;
    }
    let why =
        clean_reason(input.reason).unwrap_or_else(|| reason::RISK_OVERRIDE_DEFAULT.to_owned());
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Letter,
            target_id: &letter.id,
            actor: AuditActor::Staff(&input.actor),
            action: risk_override_action(&input.actor),
            reason: Some(&why),
            previous_status: Some(previous.as_str()),
            new_status: Some(input.risk_level.as_str()),
        },
        now,
    )
    .await?;
    letter.risk_level = input.risk_level;
    letter.updated_at = now;
    Ok(letter)
}

async fn moderate_reply_tx(
    conn: &mut Conn,
    d: Dialect,
    input: ModerateReply,
    spam: bool,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> StorageResult<Reply> {
    let mut reply = fetch_reply(conn, d, &input.reply_id, true)
        .await?
        .filter(|r| r.mask_state == MaskState::Full)
        .ok_or(StorageError::NotFound)?;
    let (from, to) = (reply.status, input.status);
    if from != to && !can_transition_reply(from, to) {
        return Err(StorageError::InvalidTransition {
            from: from.as_str().into(),
            to: to.as_str().into(),
        });
    }
    // A moderator names a reply's risk only to lower it (NORMAL or SENSITIVE);
    // raising one is the screen's job, which also escalates and alerts.
    if input
        .risk_level
        .is_some_and(|named| !matches!(named, RiskLevel::Normal | RiskLevel::Sensitive))
    {
        return Err(StorageError::validation("riskLevel", "invalid"));
    }
    // A rejection never relabels the reply: the screen's risk stays on it.
    let named_risk = input.risk_level.filter(|_| to != ReplyStatus::Rejected);
    // A reply the screen found HIGH is delivered only when a moderator names
    // a lower risk; no reply is delivered at HIGH or BLOCKED.
    let risk = named_risk.or(reply.risk_level);
    if to == ReplyStatus::Approved && reply_approval_needs_lower_risk(risk) {
        return Err(StorageError::validation("riskLevel", "required"));
    }
    let risk_text = risk.map(RiskLevel::as_str);
    if from != to && to == ReplyStatus::Approved {
        let delivered_at = now + delivery_delay(delay_seconds);
        sqlx::query(
            "UPDATE replies SET status = $1, risk_level = $2, delivered_at = $3, dispatched_at = NULL, \
             updated_at = $4 WHERE id = $5",
        )
        .bind(to.as_str())
        .bind(risk_text)
        .bind(ms(delivered_at))
        .bind(ms(now))
        .bind(reply.id.as_str())
        .execute(&mut *conn)
        .await?;
        reply.delivered_at = Some(delivered_at);
        reply.dispatched_at = None;
    } else if from != to && to == ReplyStatus::Rejected {
        sqlx::query(
            "UPDATE replies SET status = $1, risk_level = $2, delivered_at = NULL, updated_at = $3 \
             WHERE id = $4",
        )
        .bind(to.as_str())
        .bind(risk_text)
        .bind(ms(now))
        .bind(reply.id.as_str())
        .execute(&mut *conn)
        .await?;
        reply.delivered_at = None;
    } else {
        sqlx::query(
            "UPDATE replies SET status = $1, risk_level = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(to.as_str())
        .bind(risk_text)
        .bind(ms(now))
        .bind(reply.id.as_str())
        .execute(&mut *conn)
        .await?;
    }
    let spam_reject = spam && to == ReplyStatus::Rejected;
    if to == ReplyStatus::Rejected && !spam_reject {
        escalate_origin_to_troubling_tx(
            conn,
            OriginTargetType::Reply,
            &reply.id,
            now,
            troubling_reason::REPLY_REJECTED,
        )
        .await?;
        if from != to {
            // A moderator rejecting a reply the screen held: the decision
            // counts for the letter, as any rejection did before screening.
            supersede_automatic_reply_reason_tx(conn, &reply.id, troubling_reason::REPLY_REJECTED)
                .await?;
        }
    }
    if from != to {
        match to {
            ReplyStatus::Rejected => {
                let delta = if spam_reject {
                    TRUST_DELTA_SPAM_REJECTED
                } else {
                    TRUST_DELTA_MOD_REJECTED
                };
                adjust_user_trust_tx(conn, d, &reply.responder_id, delta).await?;
            }
            ReplyStatus::Approved => {
                recover_user_trust_tx(conn, d, &reply.responder_id).await?;
            }
            ReplyStatus::Pending => {}
        }
    }
    let why = clean_reason(input.reason)
        .or_else(|| spam_reject.then(|| reason::SPAM_REJECTION_DEFAULT.to_owned()));
    // A decision that names a risk records it like a letter's (`STATUS/RISK`);
    // one without keeps the plain status, as before replies were screened.
    let (previous, next) = match named_risk {
        Some(new_risk) => (
            match reply.risk_level {
                Some(old_risk) => format!("{}/{}", from.as_str(), old_risk.as_str()),
                None => from.as_str().to_owned(),
            },
            format!("{}/{}", to.as_str(), new_risk.as_str()),
        ),
        None => (from.as_str().to_owned(), to.as_str().to_owned()),
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Reply,
            target_id: &reply.id,
            actor: AuditActor::Staff(&input.actor),
            action: moderated_action(&input.actor),
            reason: why.as_deref(),
            previous_status: Some(&previous),
            new_status: Some(&next),
        },
        now,
    )
    .await?;
    reply.status = to;
    reply.risk_level = risk;
    reply.updated_at = now;
    Ok(reply)
}

async fn restore_blocked_reply_tx(
    conn: &mut Conn,
    d: Dialect,
    input: RestoreBlockedReply,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> StorageResult<Reply> {
    if !matches!(input.risk_level, RiskLevel::Normal | RiskLevel::Sensitive) {
        return Err(StorageError::validation("riskLevel", "invalid"));
    }
    let why = clean_reason(Some(input.reason))
        .ok_or_else(|| StorageError::validation("reason", "required"))?;
    let mut reply = fetch_reply(conn, d, &input.reply_id, true)
        .await?
        .filter(|r| r.mask_state == MaskState::Full)
        .ok_or(StorageError::NotFound)?;
    if !can_restore_blocked_reply(reply.status, reply.risk_level, input.risk_level) {
        return Err(StorageError::InvalidTransition {
            from: reply.status.as_str().into(),
            to: ReplyStatus::Approved.as_str().into(),
        });
    }
    let delivered_at = now + delivery_delay(delay_seconds);
    sqlx::query(
        "UPDATE replies SET status = $1, risk_level = $2, delivered_at = $3, dispatched_at = NULL, \
         updated_at = $4 WHERE id = $5",
    )
    .bind(ReplyStatus::Approved.as_str())
    .bind(input.risk_level.as_str())
    .bind(ms(delivered_at))
    .bind(ms(now))
    .bind(reply.id.as_str())
    .execute(&mut *conn)
    .await?;
    if blocked_on_submission(conn, &reply.id).await? {
        adjust_user_trust_tx(
            conn,
            d,
            &reply.responder_id,
            TRUST_DELTA_FALSE_POSITIVE_RESTORED,
        )
        .await?;
    }
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::Reply,
            target_id: &reply.id,
            actor: AuditActor::Staff(&input.actor),
            action: action::FALSE_POSITIVE_RESTORED,
            reason: Some(&why),
            previous_status: Some(&format!(
                "{}/{}",
                ReplyStatus::Rejected.as_str(),
                RiskLevel::Blocked.as_str()
            )),
            new_status: Some(&format!(
                "{}/{}",
                ReplyStatus::Approved.as_str(),
                input.risk_level.as_str()
            )),
        },
        now,
    )
    .await?;
    reply.status = ReplyStatus::Approved;
    reply.risk_level = Some(input.risk_level);
    reply.delivered_at = Some(delivered_at);
    reply.dispatched_at = None;
    reply.updated_at = now;
    Ok(reply)
}

/// Whether the screen blocked the reply the moment it was submitted, which
/// takes `TRUST_DELTA_BLOCKED_CONTENT` from its writer. The masking queue
/// blocks a waiting reply (`PENDING` before) without taking any trust.
async fn blocked_on_submission(conn: &mut Conn, reply_id: &str) -> StorageResult<bool> {
    let rejection = sqlx::query(
        "SELECT actor_role, previous_status FROM moderation_events \
         WHERE target_type = 'REPLY' AND target_id = $1 \
         AND new_status LIKE 'REJECTED%' AND COALESCE(previous_status, '') NOT LIKE 'REJECTED%' \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(reply_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = rejection else {
        return Ok(false);
    };
    Ok(row.text("actor_role")? == ActorRole::System.as_str()
        && row.opt_text("previous_status")?.is_none())
}

async fn correct_trust_score_tx(
    conn: &mut Conn,
    d: Dialect,
    input: CorrectTrustScore,
    now: DateTime<Utc>,
) -> StorageResult<CorrectedTrustScore> {
    if !(TRUST_MIN..=TRUST_MAX).contains(&input.trust_score) {
        return Err(StorageError::validation("trustScore", "invalid"));
    }
    let why = clean_reason(Some(input.reason))
        .ok_or_else(|| StorageError::validation("reason", "required"))?;
    let row = sqlx::query(&format!(
        "SELECT trust_score, kind FROM users WHERE id = $1{}",
        d.lock()
    ))
    .bind(input.user_id.as_str())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(StorageError::NotFound)?;
    if row.wire::<UserKind>("kind")? == UserKind::Counselor {
        return Err(StorageError::validation("trustScore", "not_applicable"));
    }
    let previous = row.int32("trust_score")?;
    if previous != input.trust_score {
        sqlx::query("UPDATE users SET trust_score = $1 WHERE id = $2")
            .bind(i64::from(input.trust_score))
            .bind(input.user_id.as_str())
            .execute(&mut *conn)
            .await?;
    }
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::User,
            target_id: &input.user_id,
            actor: AuditActor::Staff(&input.actor),
            action: action::TRUST_SCORE_CORRECTED,
            reason: Some(&why),
            previous_status: Some(&previous.to_string()),
            new_status: Some(&input.trust_score.to_string()),
        },
        now,
    )
    .await?;
    Ok(CorrectedTrustScore {
        previous,
        current: input.trust_score,
    })
}
