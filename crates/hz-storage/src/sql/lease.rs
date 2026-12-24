//! Pillar B — the peer pool and the exclusive reply lease (blueprint §3.3.1).
//!
//! Every eligibility rule lives in [`evaluate`] so claim, submit and the
//! composer snapshot can never disagree. Inside write transactions the letter
//! row is locked first (`FOR NO KEY UPDATE` / the embedded writer lock).
//!
//! An `OFFERED` lease whose window elapsed is ignored by every eligibility
//! check here (pool, claim, submit). It turns `EXPIRED` either in
//! [`expire_tx`] (Daemon 2, `expire_stale_claims`) or, when another
//! responder takes the letter over through `claim_letter_retiring_elapsed`,
//! inside that claim's transaction. Both guard the update on
//! `status = 'OFFERED'` and return the rows they changed, so each expiry is
//! reported exactly once and its holder always gets a `lease.updated` event
//! — before the new holder's `OFFERED` one.

use chrono::{DateTime, Utc};
use hz_core::lease::{
    ClaimError, ClaimGrant, is_active_claim, is_claim_expired, is_resonance_full, lease_duration,
    lease_expires_at, remaining_lease_seconds,
};
use hz_core::moderation::match_reason;
use hz_core::routing::is_peer_matchable;
use hz_core::{AgeRange, Letter, LetterPool, MaskState, MatchStatus, UserKind, new_id};

use super::{Conn, Dialect, RowExt, SqlStorage, fetch_letter, limit_or, ms};
use crate::engine::{ClaimOutcome, ExpiredClaim, PoolLetter, ReplyContext};
use crate::error::{StorageError, StorageResult};

const DEFAULT_POOL_SIZE: u32 = 6;
const MAX_POOL_SIZE: u32 = 100;

/// Result of a successful eligibility check.
pub(super) struct Eligibility {
    pub letter: Letter,
    pub active_reply_count: i64,
    /// The responder's own match row, if any.
    pub own_match: Option<(MatchStatus, DateTime<Utc>)>,
}

impl Eligibility {
    pub fn own_active_lease(
        &self,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> Option<DateTime<Utc>> {
        self.own_match
            .filter(|(status, created)| is_active_claim(*status, *created, now, lease_minutes))
            .map(|(_, created)| created)
    }
}

pub(super) fn grant(
    letter_id: &str,
    started: DateTime<Utc>,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> ClaimGrant {
    ClaimGrant {
        letter_id: letter_id.to_owned(),
        lease_started_at: started,
        lease_expires_at: lease_expires_at(started, lease_minutes),
        remaining_seconds: remaining_lease_seconds(started, now, lease_minutes),
    }
}

/// Whether `responder_id` may answer peer letters at all: a person who did
/// not say they are 14 to 17 (`UNDER_18` people and counselors' rows may
/// not). An unknown id may read the pool (a probe that writes nothing); any
/// write for it fails on its foreign key.
pub(super) async fn may_answer_peers(conn: &mut Conn, responder_id: &str) -> StorageResult<bool> {
    let Some(row) = sqlx::query("SELECT age_range, kind FROM users WHERE id = $1")
        .bind(responder_id)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(true);
    };
    let age: AgeRange = row.wire("age_range")?;
    let kind: UserKind = row.wire("kind")?;
    Ok(age != AgeRange::Under18 && kind == UserKind::Person)
}

/// The shared rule set, in v0.2.2 order: exists → not own → a peer letter,
/// APPROVED + NORMAL and delivered (`available_at <= now`) → a responder who
/// may answer peers → not already replied (any status), nor replied and
/// deleted that reply → below the harmonic cap → no foreign active lease.
/// Someone who already holds the lease keeps their place at the cap: only a
/// blocked reply that a moderator restored meanwhile can have filled it.
pub(super) async fn evaluate(
    conn: &mut Conn,
    d: Dialect,
    letter_id: &str,
    responder_id: &str,
    now: DateTime<Utc>,
    lease_minutes: u32,
    lock: bool,
) -> StorageResult<Eligibility> {
    let letter = fetch_letter(conn, d, letter_id, lock)
        .await?
        .ok_or(StorageError::Claim(ClaimError::NotFound))?;
    if letter.author_id == responder_id {
        return Err(ClaimError::CannotReplyOwnLetter.into());
    }
    if letter.pool != LetterPool::Peer
        || letter.mask_state != MaskState::Full
        || !is_peer_matchable(letter.status, letter.risk_level)
        || letter.available_at > now
    {
        return Err(ClaimError::IneligibleLetter.into());
    }
    if !may_answer_peers(conn, responder_id).await? {
        return Err(ClaimError::MinorResponder.into());
    }
    let counts = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM replies WHERE letter_id = $1 AND responder_id = $2) AS mine, \
         (SELECT COUNT(*) FROM replies WHERE letter_id = $1 AND status <> 'REJECTED') AS active",
    )
    .bind(letter_id)
    .bind(responder_id)
    .fetch_one(&mut *conn)
    .await?;
    if counts.int("mine")? > 0 {
        return Err(ClaimError::AlreadyReplied.into());
    }
    let active_reply_count = counts.int("active")?;

    let rows =
        sqlx::query("SELECT responder_id, status, created_at FROM matches WHERE letter_id = $1")
            .bind(letter_id)
            .fetch_all(&mut *conn)
            .await?;
    let mut own_match = None;
    let mut locked = false;
    for row in &rows {
        let status: MatchStatus = row.wire("status")?;
        let created = row.ts("created_at")?;
        if row.text("responder_id")? == responder_id {
            own_match = Some((status, created));
        } else if status == MatchStatus::Offered && !is_claim_expired(created, now, lease_minutes) {
            // An elapsed foreign lease no longer locks the letter; it stays
            // OFFERED until the expiry daemon reports and expires it.
            locked = true;
        }
    }
    let holds_lease = matches!(own_match, Some((MatchStatus::Offered, created))
        if !is_claim_expired(created, now, lease_minutes));
    if !holds_lease && is_resonance_full(active_reply_count, letter.max_replies) {
        return Err(ClaimError::ResonanceLimitReached.into());
    }
    // Answered before, and that reply is gone: its writer deleted it. One
    // person answers a letter once.
    if matches!(own_match, Some((MatchStatus::Responded, _))) {
        return Err(ClaimError::IneligibleLetter.into());
    }
    if locked {
        return Err(ClaimError::LockedByAnother.into());
    }
    Ok(Eligibility {
        letter,
        active_reply_count,
        own_match,
    })
}

impl SqlStorage {
    pub(super) async fn find_available_reply_letters_impl(
        &self,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        limit: u32,
    ) -> StorageResult<Vec<PoolLetter>> {
        // Read-only: no writer lock, no lease writes (see the module docs).
        let mut conn = self.pool.acquire().await?;
        // Someone aged 14 to 17 sees no peer letter (counselors answer theirs).
        if !may_answer_peers(&mut conn, responder_id).await? {
            return Ok(Vec::new());
        }
        pool_query(&mut conn, responder_id, now, lease_minutes, limit).await
    }

    /// `retire`: also expire (and return) elapsed foreign leases on the
    /// letter. `max_active`: refuse when the responder already holds that
    /// many active leases on other letters.
    pub(super) async fn claim_letter_impl(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        retire: bool,
        max_active: Option<u32>,
    ) -> StorageResult<ClaimOutcome> {
        let mut w = self.begin_write("claim_letter_for_reply").await?;
        let result = claim_tx(
            w.conn(),
            self.dialect,
            ClaimRequest {
                letter_id,
                responder_id,
                now,
                lease_minutes,
                retire,
                max_active,
            },
        )
        .await;
        w.finish(result).await
    }

    /// `active`: `Some((now, lease_minutes))` releases only a lease whose
    /// window has not elapsed; `None` releases any `OFFERED` row.
    pub(super) async fn release_letter_claim_impl(
        &self,
        letter_id: &str,
        responder_id: &str,
        active: Option<(DateTime<Utc>, u32)>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("release_letter_claim").await?;
        let query = match active {
            Some((now, lease_minutes)) => sqlx::query(
                "UPDATE matches SET status = 'SKIPPED' WHERE letter_id = $1 AND responder_id = $2 \
                 AND status = 'OFFERED' AND created_at > $3",
            )
            .bind(letter_id)
            .bind(responder_id)
            .bind(cutoff(now, lease_minutes)),
            None => sqlx::query(
                "UPDATE matches SET status = 'SKIPPED' WHERE letter_id = $1 AND responder_id = $2 AND status = 'OFFERED'",
            )
            .bind(letter_id)
            .bind(responder_id),
        };
        let result = query
            .execute(w.conn())
            .await
            .map(|done| done.rows_affected() > 0)
            .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn reply_context_impl(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ReplyContext> {
        let mut conn = self.pool.acquire().await?;
        let e = evaluate(
            &mut conn,
            self.dialect,
            letter_id,
            responder_id,
            now,
            lease_minutes,
            false,
        )
        .await?;
        let my_lease = e
            .own_active_lease(now, lease_minutes)
            .map(|started| grant(letter_id, started, now, lease_minutes));
        Ok(ReplyContext {
            letter_id: e.letter.id,
            processed_text: e.letter.processed_text,
            emotion_tags: e.letter.emotion_tags,
            situation_tags: e.letter.situation_tags,
            desired_reply_type: e.letter.desired_reply_type,
            language: e.letter.language,
            max_replies: e.letter.max_replies,
            active_reply_count: e.active_reply_count,
            my_lease,
        })
    }

    pub(super) async fn expire_stale_claims_impl(
        &self,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Vec<ExpiredClaim>> {
        let mut w = self.begin_write("expire_stale_claims").await?;
        let result = expire_tx(w.conn(), self.dialect, now, lease_minutes).await;
        let expired = w.finish(result).await?;
        tracing::debug!(count = expired.len(), "stale reply leases expired");
        Ok(expired)
    }
}

/// `now - lease`: an OFFERED lease created at or before this instant is expired.
fn cutoff(now: DateTime<Utc>, lease_minutes: u32) -> i64 {
    ms(now - lease_duration(lease_minutes))
}

/// Leases count as active only while `created_at > cutoff`, so elapsed ones
/// neither hide a letter from others nor mark it `held_by_me`.
async fn pool_query(
    conn: &mut Conn,
    responder_id: &str,
    now: DateTime<Utc>,
    lease_minutes: u32,
    limit: u32,
) -> StorageResult<Vec<PoolLetter>> {
    let cutoff = cutoff(now, lease_minutes);
    let rows = sqlx::query(
        "SELECT l.id, l.processed_text, l.emotion_tags, l.situation_tags, l.desired_reply_type, l.language, \
         l.max_replies, l.available_at, l.created_at, \
         (SELECT COUNT(*) FROM replies r WHERE r.letter_id = l.id AND r.status <> 'REJECTED') AS active_reply_count, \
         (SELECT COUNT(*) FROM matches m WHERE m.letter_id = l.id AND m.responder_id = $1 AND m.status = 'OFFERED' \
          AND m.created_at > $3) AS held_by_me \
         FROM letters l \
         WHERE l.status = 'APPROVED' AND l.risk_level = 'NORMAL' AND l.pool = 'PEER' AND l.mask_state = 'FULL' AND l.available_at <= $2 \
         AND l.author_id <> $1 \
         AND NOT EXISTS (SELECT 1 FROM replies r WHERE r.letter_id = l.id AND r.responder_id = $1) \
         AND NOT EXISTS (SELECT 1 FROM matches m WHERE m.letter_id = l.id AND m.responder_id = $1 \
             AND m.status = 'RESPONDED') \
         AND NOT EXISTS (SELECT 1 FROM matches m WHERE m.letter_id = l.id AND m.responder_id <> $1 \
             AND m.status = 'OFFERED' AND m.created_at > $3) \
         AND (SELECT COUNT(*) FROM replies r WHERE r.letter_id = l.id AND r.status <> 'REJECTED') < l.max_replies \
         ORDER BY l.created_at ASC, l.id ASC LIMIT $4",
    )
    .bind(responder_id)
    .bind(ms(now))
    .bind(cutoff)
    .bind(limit_or(limit, DEFAULT_POOL_SIZE, MAX_POOL_SIZE))
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(PoolLetter {
                id: row.text("id")?,
                processed_text: row.text("processed_text")?,
                emotion_tags: row.tags("emotion_tags")?,
                situation_tags: row.tags("situation_tags")?,
                desired_reply_type: row.wire("desired_reply_type")?,
                language: row.text("language")?,
                max_replies: row.int32("max_replies")?,
                active_reply_count: row.int("active_reply_count")?,
                available_at: row.ts("available_at")?,
                created_at: row.ts("created_at")?,
                held_by_me: row.int("held_by_me")? > 0,
            })
        })
        .collect()
}

struct ClaimRequest<'a> {
    letter_id: &'a str,
    responder_id: &'a str,
    now: DateTime<Utc>,
    lease_minutes: u32,
    retire: bool,
    max_active: Option<u32>,
}

/// Serializes the claims of one responder (capped claims, refreshes
/// included) and returns the clock to decide them with.
///
/// Takes the letter row, then the responder's `users` row (the crate-wide
/// lock order), so two concurrent claims by one responder — on different
/// letters, or a refresh and a new claim — run one after the other on
/// Postgres; the embedded writer lock already serializes them. The caller's
/// `now` was read before the transaction, so commit order can differ from
/// clock order: the clock is therefore never earlier than the newest active
/// lease the responder was granted (`max(now, newest OFFERED created_at)`).
/// A refresh read at `E - 1 ms` that commits after a claim read at `E`
/// (which counted the lease as elapsed) is then decided at `E`: the lease it
/// would refresh is elapsed, it counts as a new claim and meets the cap.
async fn lock_responder(
    conn: &mut Conn,
    d: Dialect,
    letter_id: &str,
    responder_id: &str,
    now: DateTime<Utc>,
) -> StorageResult<DateTime<Utc>> {
    sqlx::query(&format!("SELECT id FROM letters WHERE id = $1{}", d.lock()))
        .bind(letter_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StorageError::Claim(ClaimError::NotFound))?;
    sqlx::query(&format!("SELECT id FROM users WHERE id = $1{}", d.lock()))
        .bind(responder_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StorageError::NotFound)?;
    let newest = sqlx::query(
        "SELECT MAX(created_at) AS newest FROM matches WHERE responder_id = $1 AND status = 'OFFERED'",
    )
    .bind(responder_id)
    .fetch_one(&mut *conn)
    .await?
    .opt_ts("newest")?;
    Ok(newest.map_or(now, |newest| newest.max(now)))
}

/// Active (`OFFERED`, window open) leases the responder holds on letters
/// other than `letter_id` that are still in the peer pool (`PEER`,
/// `APPROVED` + `NORMAL`:
/// a lease on a letter moderation took out of the pool cannot be used and is
/// not counted). The caller holds [`lock_responder`]'s locks.
async fn other_active_leases(
    conn: &mut Conn,
    letter_id: &str,
    responder_id: &str,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> StorageResult<i64> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS n FROM matches m JOIN letters l ON l.id = m.letter_id \
         WHERE m.responder_id = $1 AND m.letter_id <> $2 AND m.status = 'OFFERED' \
         AND m.created_at > $3 AND l.status = 'APPROVED' AND l.risk_level = 'NORMAL' AND l.pool = 'PEER' AND l.mask_state = 'FULL'",
    )
    .bind(responder_id)
    .bind(letter_id)
    .bind(cutoff(now, lease_minutes))
    .fetch_one(&mut *conn)
    .await?;
    row.int("n")
}

async fn claim_tx(
    conn: &mut Conn,
    d: Dialect,
    req: ClaimRequest<'_>,
) -> StorageResult<ClaimOutcome> {
    let ClaimRequest {
        letter_id,
        responder_id,
        now,
        lease_minutes,
        retire,
        max_active,
    } = req;
    // A capped claim is serialized per responder before anything is decided
    // (a refresh included), and decided on a clock that cannot run behind a
    // lease already granted to the responder.
    let now = match max_active {
        Some(_) => lock_responder(conn, d, letter_id, responder_id, now).await?,
        None => now,
    };
    // Under the letter lock: no foreign lease is active past this point.
    let eligibility = evaluate(conn, d, letter_id, responder_id, now, lease_minutes, true).await?;
    // Refreshing a lease the responder already holds adds nothing to hold.
    let refresh = eligibility.own_active_lease(now, lease_minutes).is_some();
    if let Some(max_active) = max_active.filter(|_| !refresh) {
        let held = other_active_leases(conn, letter_id, responder_id, now, lease_minutes).await?;
        if held >= i64::from(max_active) {
            return Err(StorageError::TooManyActiveClaims);
        }
    }
    // Without `retire`, elapsed foreign leases stay OFFERED for the expiry
    // daemon to report.
    let retired = if retire {
        retire_elapsed_tx(conn, letter_id, responder_id, now, lease_minutes).await?
    } else {
        Vec::new()
    };
    sqlx::query(
        "INSERT INTO matches (id, letter_id, responder_id, status, match_reason, created_at) \
         VALUES ($1, $2, $3, 'OFFERED', $4, $5) \
         ON CONFLICT (letter_id, responder_id) DO UPDATE SET status = 'OFFERED', created_at = excluded.created_at, \
         match_reason = $6",
    )
    .bind(new_id())
    .bind(letter_id)
    .bind(responder_id)
    .bind(match_reason::reserved(lease_minutes))
    .bind(ms(now))
    .bind(match_reason::refreshed(lease_minutes))
    .execute(&mut *conn)
    .await?;
    Ok(ClaimOutcome {
        grant: grant(letter_id, now, now, lease_minutes),
        retired,
    })
}

/// Other responders' elapsed `OFFERED` leases on the letter → `EXPIRED`.
/// The guarded update (`status = 'OFFERED'`) makes a concurrent expiry run
/// and this hand-over report each row exactly once between them.
async fn retire_elapsed_tx(
    conn: &mut Conn,
    letter_id: &str,
    responder_id: &str,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> StorageResult<Vec<ExpiredClaim>> {
    let cutoff = cutoff(now, lease_minutes);
    let rows = sqlx::query(
        "SELECT id, responder_id FROM matches WHERE letter_id = $1 AND responder_id <> $2 \
         AND status = 'OFFERED' AND created_at <= $3 ORDER BY created_at ASC, id ASC",
    )
    .bind(letter_id)
    .bind(responder_id)
    .bind(cutoff)
    .fetch_all(&mut *conn)
    .await?;
    let mut retired = Vec::with_capacity(rows.len());
    for row in &rows {
        let match_id = row.text("id")?;
        let done = sqlx::query(
            "UPDATE matches SET status = 'EXPIRED' WHERE id = $1 AND status = 'OFFERED' AND created_at <= $2",
        )
        .bind(match_id.as_str())
        .bind(cutoff)
        .execute(&mut *conn)
        .await?;
        if done.rows_affected() == 1 {
            retired.push(ExpiredClaim {
                match_id,
                letter_id: letter_id.to_owned(),
                responder_id: row.text("responder_id")?,
            });
        }
    }
    Ok(retired)
}

async fn expire_tx(
    conn: &mut Conn,
    d: Dialect,
    now: DateTime<Utc>,
    lease_minutes: u32,
) -> StorageResult<Vec<ExpiredClaim>> {
    let cutoff = cutoff(now, lease_minutes);
    let sql = format!(
        "SELECT m.id, m.letter_id, m.responder_id FROM matches m WHERE m.status = 'OFFERED' AND m.created_at <= $1 \
         ORDER BY m.created_at ASC, m.id ASC{}",
        d.skip_locked_of("m")
    );
    let rows = sqlx::query(&sql).bind(cutoff).fetch_all(&mut *conn).await?;
    let mut expired = Vec::with_capacity(rows.len());
    for row in &rows {
        let match_id = row.text("id")?;
        // The guard re-checks the window: a concurrent refresh must not be expired.
        let done = sqlx::query(
            "UPDATE matches SET status = 'EXPIRED' WHERE id = $1 AND status = 'OFFERED' AND created_at <= $2",
        )
        .bind(match_id.as_str())
        .bind(cutoff)
        .execute(&mut *conn)
        .await?;
        if done.rows_affected() == 1 {
            expired.push(ExpiredClaim {
                match_id,
                letter_id: row.text("letter_id")?,
                responder_id: row.text("responder_id")?,
            });
        }
    }
    Ok(expired)
}
