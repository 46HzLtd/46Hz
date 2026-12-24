//! Requests from authorities (plan P9, migration 0011): preservation
//! requests, provisions and the disclosure register.
//!
//! - A **preservation request** (`preservation_holds`, `hold_items`) opens
//!   nothing. While it is active (`released_at IS NULL`) the purges skip what
//!   it names ([`ORIGIN_HELD`], [`SEALED_ITEM_HELD`]), and deleting a letter,
//!   reply or comment it covers keeps a sealed copy silently (`held.rs`).
//! - A **provision** (`disclosure_cases`, `disclosure_items`) is one bundle
//!   that left the server. Storage reads exactly the named rows inside the
//!   write transaction, a callback seals the texts and builds the signed
//!   bundle, and storage checks the bundle carries those items and nothing
//!   else before it records anything. Storage never opens a sealed value: it
//!   copies them.
//! - The **register** (`disclosure_register`) is append-only and
//!   hash-chained. Every operation here appends its entry in its own
//!   transaction; triggers refuse changing or deleting an entry, and
//!   `verify_disclosure_register` walks the chain.
//!
//! Every write checks, inside its transaction, that the acting account is
//! the representative's. No client address is stored by anything here, and
//! nothing here is read by a user-facing query except
//! `user_disclosures`, which returns only provisions marked visible.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Utc};
use hz_core::compliance::{
    DISCLOSURE_MAX_TARGETS, DISCLOSURE_NOTE_MAX, DISCLOSURE_TEXT_MAX, DisclosureBundle,
    REGISTER_GENESIS_HASH, RegisterHead, RegisterItem, RegisterLink, RegisterPayload,
    SUBJECT_REQUEST_AGENCY, check_register_link, hold_expiry, is_sha256_hex, iso_secs,
    register_entry_hash,
};
use hz_core::crypto::sha256_hex;
use hz_core::{
    DisclosureGround, DisclosureItemKind, HoldEnd, HoldTargetType, LetterStatus, OriginTargetType,
    RegisterEntryKind, SealState, StaffAccountStatus, StaffRole, new_id,
};
use sqlx::any::AnyRow;

use super::origins::{recipients_from, recipients_text, whole_seconds};
use super::{Conn, Dialect, RowExt, SqlStorage, limit_or, ms};
use crate::engine::{
    BuildBundleFn, BundleDraft, BundleStoredItem, BundleTextInput, DisclosureCase,
    DisclosureCaseDetail, DisclosureExport, DisclosureItem, DisclosureNotice, DisclosureReport,
    DisclosureTarget, HoldItem, NewDisclosure, NewPreservationHold, OwnRecordsRequest,
    PreservationHold, RegisterActor, RegisterEntry, RegisterVerification, UserDisclosure,
    UserDisclosureItem,
};
use crate::error::{StorageError, StorageResult};
use crate::migrate::{RETIRED_REGISTER_KINDS, SealResetPlan};

const DEFAULT_LIST: u32 = 100;
const MAX_LIST: u32 = 500;
const DEFAULT_REGISTER_PAGE: u32 = 200;
const MAX_REGISTER_PAGE: u32 = 1000;
/// Entries read per step when the chain is verified.
const VERIFY_PAGE: i64 = 1000;
/// Most provisions "my records" lists (item rows read).
const MAX_USER_DISCLOSURE_ROWS: i64 = 2000;
/// Longest preservation period or extension storage accepts (days); the
/// live settings keep the real values far below.
const MAX_HOLD_DAYS: u32 = 366;
/// Serializes register writers on Postgres (`pg_advisory_xact_lock`); the
/// embedded engine has a single writer.
const PG_REGISTER_LOCK_KEY: i64 = 46_046_047;

/// `EXISTS` predicate: an active preservation request covers the origin
/// record aliased `o` (its letter, reply or comment is named, or everything
/// its user wrote).
pub(crate) const ORIGIN_HELD: &str = "EXISTS (SELECT 1 FROM hold_items hi \
     JOIN preservation_holds ph ON ph.id = hi.hold_id WHERE ph.released_at IS NULL \
     AND ((hi.target_type = o.target_type AND hi.target_id = o.target_id) \
     OR (hi.target_type = 'USER' AND hi.target_id = o.user_id)))";

/// `EXISTS` predicate: an active preservation request covers the sealed copy
/// aliased `s` (the copy itself, the letter, reply or comment it is the copy
/// of, or everything its user wrote). The copy of a reply or comment has that
/// writing's id; the letter it stood under does not cover it.
pub(crate) const SEALED_ITEM_HELD: &str = "EXISTS (SELECT 1 FROM hold_items hi \
     JOIN preservation_holds ph ON ph.id = hi.hold_id WHERE ph.released_at IS NULL \
     AND ((hi.target_type = 'SEALED_COPY' AND hi.target_id = s.id) \
     OR (hi.target_type = 'LETTER' AND hi.target_id = s.letter_id AND s.troubling_reason \
         NOT IN ('PRESERVATION_HOLD_REPLY', 'PRESERVATION_HOLD_COMMENT')) \
     OR (hi.target_type = 'REPLY' AND hi.target_id = s.id) \
     OR (hi.target_type = 'COMMENT' AND hi.target_id = s.id) \
     OR (hi.target_type = 'USER' AND hi.target_id = s.user_id)))";

const HOLD_COLS: &str = "h.id, h.agency, h.document_number, h.request_sha256, h.note, h.received_at, \
     h.expires_at, h.extended_at, h.released_at, h.end_kind, h.staff_id, h.staff_login, h.created_at";

const CASE_COLS: &str = "c.id, c.ground, c.agency, c.document_number, c.request_sha256, c.period_from, \
     c.period_to, c.note, c.bundle_sha256, c.bundle_bytes, c.signer, c.recipients, c.item_count, \
     c.staff_id, c.staff_login, c.created_at, c.notice_from, c.secrecy, c.receipt_sha256, c.receipt_at";

const ITEM_COLS: &str = "i.id, i.case_id, i.ordinal, i.kind, i.target_type, i.target_id, i.user_id, \
     i.record_id, i.sealed_sha256";

const REGISTER_COLS: &str = "r.seq, r.id, r.kind, r.case_id, r.hold_id, r.created_at, r.staff_id, \
     r.staff_login, r.payload, r.prev_hash, r.entry_hash";

// ───────────────────────────── row decoders ─────────────────────────────

fn hold_from_row(row: &AnyRow, items: Vec<HoldItem>) -> StorageResult<PreservationHold> {
    Ok(PreservationHold {
        id: row.text("id")?,
        agency: row.text("agency")?,
        document_number: row.text("document_number")?,
        request_sha256: row.opt_text("request_sha256")?,
        note: row.opt_text("note")?,
        received_at: row.ts("received_at")?,
        expires_at: row.ts("expires_at")?,
        extended_at: row.opt_ts("extended_at")?,
        released_at: row.opt_ts("released_at")?,
        end: row.opt_wire("end_kind")?,
        staff_id: row.text("staff_id")?,
        staff_login: row.text("staff_login")?,
        created_at: row.ts("created_at")?,
        items,
    })
}

fn case_from_row(row: &AnyRow) -> StorageResult<DisclosureCase> {
    Ok(DisclosureCase {
        id: row.text("id")?,
        ground: row.wire("ground")?,
        agency: row.text("agency")?,
        document_number: row.text("document_number")?,
        request_sha256: row.opt_text("request_sha256")?,
        period_from: row.opt_ts("period_from")?,
        period_to: row.opt_ts("period_to")?,
        note: row.opt_text("note")?,
        bundle_sha256: row.text("bundle_sha256")?,
        bundle_bytes: row.int("bundle_bytes")?,
        signer: row.opt_text("signer")?,
        recipients: recipients_from(row.opt_text("recipients")?),
        item_count: row.int("item_count")?,
        staff_id: row.text("staff_id")?,
        staff_login: row.text("staff_login")?,
        created_at: row.ts("created_at")?,
        notice_from: row.opt_ts("notice_from")?,
        secrecy: row.flag("secrecy")?,
        receipt_sha256: row.opt_text("receipt_sha256")?,
        receipt_at: row.opt_ts("receipt_at")?,
    })
}

fn item_from_row(row: &AnyRow) -> StorageResult<DisclosureItem> {
    Ok(DisclosureItem {
        id: row.text("id")?,
        case_id: row.text("case_id")?,
        ordinal: row.int("ordinal")?,
        kind: row.wire("kind")?,
        target_type: row.wire("target_type")?,
        target_id: row.text("target_id")?,
        user_id: row.text("user_id")?,
        record_id: row.text("record_id")?,
        sealed_sha256: row.text("sealed_sha256")?,
    })
}

fn entry_from_row(row: &AnyRow) -> StorageResult<RegisterEntry> {
    Ok(RegisterEntry {
        seq: row.int("seq")?,
        id: row.text("id")?,
        kind: row.wire("kind")?,
        case_id: row.opt_text("case_id")?,
        hold_id: row.opt_text("hold_id")?,
        created_at: row.ts("created_at")?,
        staff_id: row.opt_text("staff_id")?,
        staff_login: row.opt_text("staff_login")?,
        payload: row.text("payload")?,
        prev_hash: row.text("prev_hash")?,
        entry_hash: row.text("entry_hash")?,
    })
}

// ───────────────────────────── input checks ─────────────────────────────

/// One line of text as the paper states it: trimmed, not empty, no control
/// characters, at most `max` characters.
fn clean_line(field: &str, value: &str, max: usize) -> StorageResult<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(StorageError::validation(field, "required"));
    }
    if value.chars().any(char::is_control) {
        return Err(StorageError::validation(field, "control_characters"));
    }
    if value.chars().count() > max {
        return Err(StorageError::validation(field, "too_long"));
    }
    Ok(value.to_owned())
}

/// An optional note: trimmed, blank becomes `None`, line breaks allowed.
fn clean_note(field: &str, note: Option<&str>) -> StorageResult<Option<String>> {
    let Some(note) = note.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if note
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
    {
        return Err(StorageError::validation(field, "control_characters"));
    }
    if note.chars().count() > DISCLOSURE_NOTE_MAX {
        return Err(StorageError::validation(field, "too_long"));
    }
    Ok(Some(note.to_owned()))
}

/// The notice state to store, by the rule of [`DisclosureNotice`].
fn clean_notice(
    ground: DisclosureGround,
    notice: &DisclosureNotice,
    now: DateTime<Utc>,
) -> StorageResult<DisclosureNotice> {
    let reason = clean_note("noticeReason", notice.reason.as_deref())?;
    let mut from = notice.from.map(super::trunc);
    if ground.is_subject_request() {
        // The person asked for it: there is nothing to tell them later, and
        // nothing to hide.
        if from.is_some() || notice.secrecy || reason.is_some() {
            return Err(StorageError::validation("noticeFrom", "not_applicable"));
        }
        from = Some(now);
    }
    if ground == DisclosureGround::Emergency {
        if from.is_none() && !notice.secrecy && reason.is_none() {
            from = Some(now);
        }
        let put_off = notice.secrecy || from.is_none_or(|from| from > now);
        if put_off && reason.is_none() {
            return Err(StorageError::validation("noticeReason", "required"));
        }
    }
    Ok(DisclosureNotice {
        from,
        secrecy: notice.secrecy,
        reason,
    })
}

/// A SHA-256 as 64 hexadecimal digits (stored lowercase).
fn clean_digest(field: &str, value: &str) -> StorageResult<String> {
    let value = value.trim().to_ascii_lowercase();
    if is_sha256_hex(&value) {
        Ok(value)
    } else {
        Err(StorageError::validation(field, "sha256"))
    }
}

fn clean_opt_digest(field: &str, value: Option<&str>) -> StorageResult<Option<String>> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| clean_digest(field, v))
        .transpose()
}

/// An id as this system makes them: 1 to 64 of `[A-Za-z0-9_-]`.
fn clean_id(field: &str, value: &str) -> StorageResult<String> {
    let value = value.trim();
    let ok = !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(value.to_owned())
    } else {
        Err(StorageError::validation(field, "invalid_id"))
    }
}

fn clean_days(field: &str, days: u32) -> StorageResult<u32> {
    if (1..=MAX_HOLD_DAYS).contains(&days) {
        Ok(days)
    } else {
        Err(StorageError::validation(field, "range"))
    }
}

fn in_period(at: DateTime<Utc>, from: Option<DateTime<Utc>>, to: Option<DateTime<Utc>>) -> bool {
    from.is_none_or(|from| at >= from) && to.is_none_or(|to| at <= to)
}

/// `Forbidden` unless `actor` is the representative's account right now: an
/// ACTIVE ADMIN marked `is_representative`.
async fn ensure_representative(conn: &mut Conn, actor: &RegisterActor) -> StorageResult<()> {
    let row = sqlx::query(
        "SELECT a.role, a.status, a.is_representative FROM staff_accounts a WHERE a.id = $1",
    )
    .bind(actor.account_id.as_str())
    .fetch_optional(&mut *conn)
    .await?;
    let allowed = match &row {
        Some(row) => {
            row.flag("is_representative")?
                && row.wire::<StaffRole>("role")? == StaffRole::Admin
                && row.wire::<StaffAccountStatus>("status")? == StaffAccountStatus::Active
        }
        None => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(StorageError::Forbidden)
    }
}

// ───────────────────────────── the register ─────────────────────────────

struct NewEntry<'a> {
    kind: RegisterEntryKind,
    case_id: Option<&'a str>,
    hold_id: Option<&'a str>,
    /// `None`: written by the system.
    actor: Option<&'a RegisterActor>,
    payload: &'a RegisterPayload,
}

/// The last entry of the register (the empty head before the first).
async fn register_head(conn: &mut Conn) -> StorageResult<RegisterHead> {
    let row = sqlx::query(
        "SELECT r.seq, r.entry_hash FROM disclosure_register r ORDER BY r.seq DESC LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(match &row {
        Some(row) => RegisterHead {
            seq: row.int("seq")?,
            entry_hash: row.text("entry_hash")?,
        },
        None => RegisterHead::empty(),
    })
}

/// Appends one entry at the end of the chain, inside the caller's write
/// transaction (so the entry exists exactly when what it records does).
async fn append_entry(
    conn: &mut Conn,
    d: Dialect,
    entry: NewEntry<'_>,
    now: DateTime<Utc>,
) -> StorageResult<RegisterEntry> {
    if d == Dialect::Postgres {
        // One register writer at a time: the next statement then reads the
        // head the previous writer committed (READ COMMITTED).
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PG_REGISTER_LOCK_KEY)
            .execute(&mut *conn)
            .await?;
    }
    let head = register_head(conn).await?;
    let id = new_id();
    let seq = head.seq + 1;
    let payload = entry.payload.to_json();
    let created_at_ms = ms(now);
    let staff_id = entry.actor.map(|a| a.account_id.as_str());
    let staff_login = entry.actor.map(|a| a.login_id.as_str());
    let entry_hash = register_entry_hash(&RegisterLink {
        seq,
        id: &id,
        kind: entry.kind,
        case_id: entry.case_id,
        hold_id: entry.hold_id,
        created_at_ms,
        staff_id,
        staff_login,
        payload: &payload,
        prev_hash: &head.entry_hash,
    });
    sqlx::query(
        "INSERT INTO disclosure_register (seq, id, kind, case_id, hold_id, created_at, staff_id, \
         staff_login, payload, prev_hash, entry_hash) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(seq)
    .bind(id.as_str())
    .bind(entry.kind.as_str())
    .bind(entry.case_id)
    .bind(entry.hold_id)
    .bind(created_at_ms)
    .bind(staff_id)
    .bind(staff_login)
    .bind(payload.as_str())
    .bind(head.entry_hash.as_str())
    .bind(entry_hash.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(RegisterEntry {
        seq,
        id,
        kind: entry.kind,
        case_id: entry.case_id.map(str::to_owned),
        hold_id: entry.hold_id.map(str::to_owned),
        created_at: now,
        staff_id: staff_id.map(str::to_owned),
        staff_login: staff_login.map(str::to_owned),
        payload,
        prev_hash: head.entry_hash,
        entry_hash,
    })
}

// ───────────────────────── preservation requests ─────────────────────────

async fn hold_items(conn: &mut Conn, hold_id: &str) -> StorageResult<Vec<HoldItem>> {
    let rows = sqlx::query(
        "SELECT hi.target_type, hi.target_id FROM hold_items hi WHERE hi.hold_id = $1 \
         ORDER BY hi.target_type, hi.target_id",
    )
    .bind(hold_id)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(HoldItem {
                target_type: row.wire("target_type")?,
                target_id: row.text("target_id")?,
            })
        })
        .collect()
}

async fn fetch_hold(
    conn: &mut Conn,
    d: Dialect,
    hold_id: &str,
    lock: bool,
) -> StorageResult<Option<PreservationHold>> {
    let sql = format!(
        "SELECT {HOLD_COLS} FROM preservation_holds h WHERE h.id = $1{}",
        if lock { d.lock() } else { "" }
    );
    let Some(row) = sqlx::query(&sql)
        .bind(hold_id)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(None);
    };
    let items = hold_items(conn, hold_id).await?;
    hold_from_row(&row, items).map(Some)
}

/// Whether something a preservation request names exists: the letter, reply
/// or comment itself, an origin record written for it, a sealed copy of it,
/// the user or something of theirs, or the sealed copy. It accepts exactly
/// what [`ORIGIN_HELD`] and [`SEALED_ITEM_HELD`] then keep. A letter never sent (a `DRAFT`) is
/// never provided, so no request keeps one.
async fn hold_target_exists(conn: &mut Conn, item: &HoldItem) -> StorageResult<bool> {
    let sql = match item.target_type {
        HoldTargetType::Letter => {
            "SELECT 1 AS found WHERE EXISTS (SELECT 1 FROM letters WHERE id = $1 AND status <> 'DRAFT') \
             OR EXISTS (SELECT 1 FROM origin_records WHERE target_type = 'LETTER' AND target_id = $1) \
             OR EXISTS (SELECT 1 FROM sealed_items WHERE letter_id = $1 AND troubling_reason \
                 NOT IN ('PRESERVATION_HOLD_REPLY', 'PRESERVATION_HOLD_COMMENT'))"
        }
        HoldTargetType::Reply => {
            "SELECT 1 AS found WHERE EXISTS (SELECT 1 FROM replies WHERE id = $1) \
             OR EXISTS (SELECT 1 FROM origin_records WHERE target_type = 'REPLY' AND target_id = $1) \
             OR EXISTS (SELECT 1 FROM sealed_items WHERE id = $1 AND troubling_reason = 'PRESERVATION_HOLD_REPLY')"
        }
        HoldTargetType::Comment => {
            "SELECT 1 AS found WHERE EXISTS (SELECT 1 FROM letter_comments WHERE id = $1) \
             OR EXISTS (SELECT 1 FROM origin_records WHERE target_type = 'COMMENT' AND target_id = $1) \
             OR EXISTS (SELECT 1 FROM sealed_items WHERE id = $1 AND troubling_reason = 'PRESERVATION_HOLD_COMMENT')"
        }
        HoldTargetType::User => {
            "SELECT 1 AS found WHERE EXISTS (SELECT 1 FROM users WHERE id = $1) \
             OR EXISTS (SELECT 1 FROM origin_records WHERE user_id = $1) \
             OR EXISTS (SELECT 1 FROM sealed_items WHERE user_id = $1)"
        }
        HoldTargetType::SealedCopy => {
            "SELECT 1 AS found WHERE EXISTS (SELECT 1 FROM sealed_items WHERE id = $1)"
        }
    };
    Ok(sqlx::query(sql)
        .bind(item.target_id.as_str())
        .fetch_optional(&mut *conn)
        .await?
        .is_some())
}

async fn insert_hold_item(conn: &mut Conn, hold_id: &str, item: &HoldItem) -> StorageResult<()> {
    sqlx::query(
        "INSERT INTO hold_items (hold_id, target_type, target_id) VALUES ($1, $2, $3) \
         ON CONFLICT (hold_id, target_type, target_id) DO NOTHING",
    )
    .bind(hold_id)
    .bind(item.target_type.as_str())
    .bind(item.target_id.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn create_hold_tx(
    conn: &mut Conn,
    d: Dialect,
    new: &NewPreservationHold,
    now: DateTime<Utc>,
) -> StorageResult<PreservationHold> {
    ensure_representative(conn, &new.actor).await?;
    let agency = clean_line("agency", &new.agency, DISCLOSURE_TEXT_MAX)?;
    let document_number = clean_line("documentNumber", &new.document_number, DISCLOSURE_TEXT_MAX)?;
    let request_sha256 = clean_opt_digest("requestSha256", new.request_sha256.as_deref())?;
    let note = clean_note("note", new.note.as_deref())?;
    let hold_days = clean_days("holdDays", new.hold_days)?;
    if new.targets.is_empty() {
        return Err(StorageError::validation("targets", "required"));
    }
    if new.targets.len() > DISCLOSURE_MAX_TARGETS {
        return Err(StorageError::validation("targets", "too_many"));
    }
    let mut targets: Vec<HoldItem> = Vec::with_capacity(new.targets.len());
    for (index, target) in new.targets.iter().enumerate() {
        let field = format!("targets[{index}]");
        let item = HoldItem {
            target_type: target.target_type,
            target_id: clean_id(&field, &target.target_id)?,
        };
        if targets.contains(&item) {
            return Err(StorageError::validation(&field, "duplicate"));
        }
        if !hold_target_exists(conn, &item).await? {
            return Err(StorageError::validation(&field, "not_found"));
        }
        targets.push(item);
    }
    let received_at = super::trunc(new.received_at);
    let expires_at = hold_expiry(received_at, hold_days);
    let id = new_id();
    sqlx::query(
        "INSERT INTO preservation_holds (id, agency, document_number, request_sha256, note, \
         received_at, expires_at, staff_id, staff_login, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id.as_str())
    .bind(agency.as_str())
    .bind(document_number.as_str())
    .bind(request_sha256.as_deref())
    .bind(note.as_deref())
    .bind(ms(received_at))
    .bind(ms(expires_at))
    .bind(new.actor.account_id.as_str())
    .bind(new.actor.login_id.as_str())
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    for item in &targets {
        insert_hold_item(conn, &id, item).await?;
    }
    let payload = RegisterPayload {
        agency: Some(agency),
        ground: Some(DisclosureGround::Preservation),
        document_number: Some(document_number),
        request_sha256,
        items: targets
            .iter()
            .map(|item| RegisterItem {
                kind: None,
                target_type: item.target_type,
                target_id: item.target_id.clone(),
            })
            .collect(),
        received_at: Some(iso_secs(received_at)),
        expires_at: Some(iso_secs(expires_at)),
        ..RegisterPayload::default()
    };
    append_entry(
        conn,
        d,
        NewEntry {
            kind: RegisterEntryKind::Preservation,
            case_id: None,
            hold_id: Some(&id),
            actor: Some(&new.actor),
            payload: &payload,
        },
        now,
    )
    .await?;
    fetch_hold(conn, d, &id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn extend_hold_tx(
    conn: &mut Conn,
    d: Dialect,
    hold_id: &str,
    extension_days: u32,
    actor: &RegisterActor,
    now: DateTime<Utc>,
) -> StorageResult<PreservationHold> {
    ensure_representative(conn, actor).await?;
    let days = clean_days("extensionDays", extension_days)?;
    let hold = fetch_hold(conn, d, hold_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if !hold.is_active() {
        return Err(StorageError::Conflict(
            "preservation_holds.released_at".into(),
        ));
    }
    if hold.extended_at.is_some() {
        // One extension only.
        return Err(StorageError::Conflict(
            "preservation_holds.extended_at".into(),
        ));
    }
    let expires_at = hold_expiry(hold.expires_at, days);
    sqlx::query("UPDATE preservation_holds SET expires_at = $1, extended_at = $2 WHERE id = $3")
        .bind(ms(expires_at))
        .bind(ms(now))
        .bind(hold_id)
        .execute(&mut *conn)
        .await?;
    let payload = RegisterPayload {
        agency: Some(hold.agency.clone()),
        document_number: Some(hold.document_number.clone()),
        expires_at: Some(iso_secs(expires_at)),
        ..RegisterPayload::default()
    };
    append_entry(
        conn,
        d,
        NewEntry {
            kind: RegisterEntryKind::PreservationExtended,
            case_id: None,
            hold_id: Some(hold_id),
            actor: Some(actor),
            payload: &payload,
        },
        now,
    )
    .await?;
    fetch_hold(conn, d, hold_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

/// Ends an active request: stamps it, drops the sealed copies that existed
/// only because of a request and that no active request names any more, and
/// appends the register entry. `actor` is `None` when the period ran out.
async fn end_hold(
    conn: &mut Conn,
    d: Dialect,
    hold: &PreservationHold,
    end: HoldEnd,
    actor: Option<&RegisterActor>,
    now: DateTime<Utc>,
) -> StorageResult<PreservationHold> {
    sqlx::query(
        "UPDATE preservation_holds SET released_at = $1, end_kind = $2 \
         WHERE id = $3 AND released_at IS NULL",
    )
    .bind(ms(now))
    .bind(end.as_str())
    .bind(hold.id.as_str())
    .execute(&mut *conn)
    .await?;
    sqlx::query(&format!(
        "DELETE FROM sealed_items WHERE id IN (SELECT s.id FROM sealed_items s \
         WHERE s.hold_only = TRUE AND NOT {SEALED_ITEM_HELD})"
    ))
    .execute(&mut *conn)
    .await?;
    let payload = RegisterPayload {
        agency: Some(hold.agency.clone()),
        document_number: Some(hold.document_number.clone()),
        expires_at: Some(iso_secs(hold.expires_at)),
        ..RegisterPayload::default()
    };
    let kind = match end {
        HoldEnd::Released => RegisterEntryKind::PreservationReleased,
        HoldEnd::Expired => RegisterEntryKind::PreservationExpired,
    };
    append_entry(
        conn,
        d,
        NewEntry {
            kind,
            case_id: None,
            hold_id: Some(&hold.id),
            actor,
            payload: &payload,
        },
        now,
    )
    .await?;
    fetch_hold(conn, d, &hold.id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn release_hold_tx(
    conn: &mut Conn,
    d: Dialect,
    hold_id: &str,
    actor: &RegisterActor,
    now: DateTime<Utc>,
) -> StorageResult<PreservationHold> {
    ensure_representative(conn, actor).await?;
    let hold = fetch_hold(conn, d, hold_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if !hold.is_active() {
        return Err(StorageError::Conflict(
            "preservation_holds.released_at".into(),
        ));
    }
    end_hold(conn, d, &hold, HoldEnd::Released, Some(actor), now).await
}

async fn expire_holds_tx(
    conn: &mut Conn,
    d: Dialect,
    now: DateTime<Utc>,
) -> StorageResult<Vec<PreservationHold>> {
    let sql = format!(
        "SELECT h.id FROM preservation_holds h WHERE h.released_at IS NULL AND h.expires_at <= $1 \
         ORDER BY h.expires_at, h.id{}",
        d.lock()
    );
    let rows = sqlx::query(&sql)
        .bind(ms(now))
        .fetch_all(&mut *conn)
        .await?;
    let ids = rows
        .iter()
        .map(|row| row.text("id"))
        .collect::<StorageResult<Vec<_>>>()?;
    let mut ended = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(hold) = fetch_hold(conn, d, &id, false).await? else {
            continue;
        };
        ended.push(end_hold(conn, d, &hold, HoldEnd::Expired, None, now).await?);
    }
    Ok(ended)
}

// ───────────────────────────── provisions ─────────────────────────────

/// What storage expects the built bundle to carry for one item.
struct ExpectedItem {
    item_id: String,
    kind: DisclosureItemKind,
    target_type: OriginTargetType,
    target_id: String,
    user_id: String,
    record_id: String,
    /// The kind the paper named, when the bundle's entry names another: a
    /// kept reply or comment leaves as a sealed copy, a copy is bound to the
    /// letter it was written under, and its record id is the reply's or
    /// comment's own.
    named: Option<OriginTargetType>,
    /// A stored sealed value: the bundle must carry it byte for byte.
    stored: Option<String>,
    /// A text sealed for the bundle: SHA-256 of the text.
    text_sha256: Option<String>,
    /// Receipt-time `46hz-raw-v1` seal: the bundle must carry it byte for byte.
    raw_sealed: Option<String>,
    /// Confirm-time `46hz-raw-v1` seal of an edited letter: byte for byte.
    edit_sealed: Option<String>,
}

impl ExpectedItem {
    /// What the request named, for the register and the case's own list.
    fn named_target(&self) -> (OriginTargetType, &str) {
        match self.named {
            Some(kind) => (kind, &self.record_id),
            None => (self.target_type, &self.target_id),
        }
    }
}

/// The sealed origin records of one target, oldest first.
async fn sealed_origins(
    conn: &mut Conn,
    target: &DisclosureTarget,
    target_id: &str,
) -> StorageResult<Vec<AnyRow>> {
    Ok(sqlx::query(
        "SELECT o.id, o.user_id, o.collected_at, o.content_sha256, o.sealed FROM origin_records o \
         WHERE o.target_type = $1 AND o.target_id = $2 AND o.seal_state = $3 AND o.sealed IS NOT NULL \
         ORDER BY o.collected_at, o.id",
    )
    .bind(target.target_type.as_str())
    .bind(target_id)
    .bind(SealState::Sealed.as_str())
    .fetch_all(&mut *conn)
    .await?)
}

/// The text of a letter, reply or comment that still exists (a draft was
/// never submitted and is never provided).
async fn live_text(
    conn: &mut Conn,
    target_type: OriginTargetType,
    target_id: &str,
) -> StorageResult<Option<(BundleTextInput, DateTime<Utc>)>> {
    let row = match target_type {
        OriginTargetType::Letter => {
            sqlx::query(
                "SELECT l.author_id AS user_id, l.raw_text AS body, l.processed_text AS processed, \
                 l.raw_sealed, l.edit_sealed, l.created_at FROM letters l WHERE l.id = $1 AND l.status <> $2",
            )
            .bind(target_id)
            .bind(LetterStatus::Draft.as_str())
            .fetch_optional(&mut *conn)
            .await?
        }
        OriginTargetType::Reply => sqlx::query(
            "SELECT r.responder_id AS user_id, r.raw_text AS body, r.coached_text AS processed, \
                 r.raw_sealed, NULL AS edit_sealed, r.created_at FROM replies r WHERE r.id = $1",
        )
        .bind(target_id)
        .fetch_optional(&mut *conn)
        .await?,
        OriginTargetType::Comment => {
            sqlx::query(
                "SELECT c.author_id AS user_id, c.content AS body, c.selected_text AS processed, \
                 c.raw_sealed, NULL AS edit_sealed, c.created_at FROM letter_comments c WHERE c.id = $1",
            )
            .bind(target_id)
            .fetch_optional(&mut *conn)
            .await?
        }
    };
    let Some(row) = row else { return Ok(None) };
    let second = row.opt_text("processed")?.filter(|t| !t.trim().is_empty());
    let (processed_text, selected_text) = match target_type {
        OriginTargetType::Comment => (None, second),
        OriginTargetType::Letter | OriginTargetType::Reply => (second, None),
    };
    let input = BundleTextInput {
        item_id: new_id(),
        ordinal: 0,
        target_type,
        target_id: target_id.to_owned(),
        user_id: row.text("user_id")?,
        text: row.text("body")?,
        processed_text,
        selected_text,
        raw_sealed: row.opt_text("raw_sealed")?,
        edit_sealed: row.opt_text("edit_sealed")?,
    };
    Ok(Some((input, row.ts("created_at")?)))
}

/// The sealed copies a target without a live text left behind, as they are
/// stored, oldest first.
///
/// A letter has the copies made when it was deleted. A reply or comment that
/// went while a request covered it has one copy, whose id is its own and whose
/// reason says which kind it is (`held::keep_held_writings`). Such a copy
/// stands under the letter too, but it is another person's writing: naming the
/// letter never brings it along.
///
/// `for_person` leaves out the copies that only a preservation request keeps
/// (`hold_only`), as "my records" does: an answer to the person must not show
/// that there is one.
async fn kept_copies(
    conn: &mut Conn,
    target_type: OriginTargetType,
    target_id: &str,
    for_person: bool,
) -> StorageResult<Vec<AnyRow>> {
    let which = match target_type {
        OriginTargetType::Letter => {
            "s.letter_id = $1 AND s.troubling_reason NOT IN \
             ('PRESERVATION_HOLD_REPLY', 'PRESERVATION_HOLD_COMMENT')"
        }
        OriginTargetType::Reply => "s.id = $1 AND s.troubling_reason = 'PRESERVATION_HOLD_REPLY'",
        OriginTargetType::Comment => {
            "s.id = $1 AND s.troubling_reason = 'PRESERVATION_HOLD_COMMENT'"
        }
    };
    let visible = if for_person {
        " AND s.hold_only = FALSE"
    } else {
        ""
    };
    Ok(sqlx::query(&format!(
        "SELECT s.id, s.letter_id, s.user_id, s.troubling_since, s.troubling_reason, s.sealed, \
         s.content_sha256, s.raw_sealed FROM sealed_items s WHERE {which}{visible} \
         ORDER BY s.created_at, s.id"
    ))
    .bind(target_id)
    .fetch_all(&mut *conn)
    .await?)
}

/// Checks the bundle the callback built against what was handed to it: the
/// request it names, the same items in the same order, every stored sealed
/// value unchanged and every text item sealed (never in clear).
fn check_built_bundle(
    bundle: &DisclosureBundle,
    draft_case_id: &str,
    ground: DisclosureGround,
    created_at: DateTime<Utc>,
    expected: &[ExpectedItem],
) -> Result<hz_core::compliance::BundleManifest, String> {
    let manifest = bundle.check().map_err(|e| e.to_string())?;
    if manifest.case_id != draft_case_id
        || manifest.ground != ground
        || manifest.created_at != iso_secs(created_at)
    {
        return Err("the manifest does not name this request".to_owned());
    }
    if manifest.items.len() != expected.len() {
        return Err(format!(
            "the manifest lists {} items, {} were named",
            manifest.items.len(),
            expected.len()
        ));
    }
    for (entry, want) in manifest.items.iter().zip(expected) {
        if entry.item_id != want.item_id
            || entry.kind != want.kind
            || entry.target_type != want.target_type
            || entry.target_id != want.target_id
            || entry.record_id != want.record_id
        {
            return Err(format!(
                "item {} is not the item that was named",
                entry.item_id
            ));
        }
        let sealed = bundle.sealed(&entry.item_id).unwrap_or_default();
        if let Some(stored) = &want.stored
            && sealed != stored.as_str()
        {
            return Err(format!(
                "item {} does not carry the stored sealed value",
                entry.item_id
            ));
        }
        if let Some(text_sha256) = &want.text_sha256 {
            if !sealed
                .trim_start()
                .starts_with("-----BEGIN 46HZ SEALED RECORD V4-----")
            {
                return Err(format!("text item {} is not sealed", entry.item_id));
            }
            if &entry.content_sha256 != text_sha256 {
                return Err(format!("text item {} names another text", entry.item_id));
            }
        }
        if bundle.raw_sealed(&entry.item_id) != want.raw_sealed.as_deref() {
            return Err(format!(
                "item {} does not carry the stored raw seal",
                entry.item_id
            ));
        }
        if bundle.edit_sealed(&entry.item_id) != want.edit_sealed.as_deref() {
            return Err(format!(
                "item {} does not carry the stored edit seal",
                entry.item_id
            ));
        }
    }
    Ok(manifest)
}

/// One person's records, found by the numbers "my records" shows them.
struct OwnRecords {
    user_id: String,
    targets: Vec<DisclosureTarget>,
    /// The field each target came from (`records[n]`), for a refusal.
    fields: Vec<String>,
}

/// Turns record numbers into the writings they belong to. A number of nobody
/// and one of what only a preservation request keeps (`hold_only`) get the
/// same answer: nothing here says that such a request exists.
async fn own_records(
    conn: &mut Conn,
    record_ids: &[String],
    include_text: bool,
) -> StorageResult<OwnRecords> {
    if record_ids.is_empty() {
        return Err(StorageError::validation("records", "required"));
    }
    if record_ids.len() > DISCLOSURE_MAX_TARGETS {
        return Err(StorageError::validation("records", "too_many"));
    }
    let mut owner: Option<String> = None;
    let mut targets: Vec<DisclosureTarget> = Vec::new();
    let mut fields: Vec<String> = Vec::new();

    for (index, record_id) in record_ids.iter().enumerate() {
        let field = format!("records[{index}]");
        let record_id = clean_id(&field, record_id)?;
        let origin = sqlx::query(
            "SELECT o.target_type, o.target_id, o.user_id FROM origin_records o \
             WHERE o.id = $1 AND o.hold_only = FALSE",
        )
        .bind(record_id.as_str())
        .fetch_optional(&mut *conn)
        .await?;
        let (target, user_id) = match origin {
            Some(row) => (
                DisclosureTarget {
                    target_type: row.wire("target_type")?,
                    target_id: row.text("target_id")?,
                    origin: true,
                    text: include_text,
                },
                row.text("user_id")?,
            ),
            None => {
                let copy = sqlx::query(
                    "SELECT s.letter_id, s.user_id FROM sealed_items s \
                     WHERE s.id = $1 AND s.hold_only = FALSE",
                )
                .bind(record_id.as_str())
                .fetch_optional(&mut *conn)
                .await?
                .ok_or_else(|| StorageError::validation(&field, "not_found"))?;
                (
                    DisclosureTarget {
                        target_type: OriginTargetType::Letter,
                        target_id: copy.text("letter_id")?,
                        origin: false,
                        text: true,
                    },
                    copy.text("user_id")?,
                )
            }
        };
        if owner.get_or_insert_with(|| user_id.clone()) != &user_id {
            return Err(StorageError::validation(&field, "other_person"));
        }
        // A letter's record and the copy of its text are one target.
        match targets
            .iter_mut()
            .find(|t| t.target_type == target.target_type && t.target_id == target.target_id)
        {
            Some(known) => {
                known.origin |= target.origin;
                known.text |= target.text;
            }
            None => {
                targets.push(target);
                fields.push(field);
            }
        }
    }
    let user_id = owner.ok_or_else(|| StorageError::validation("records", "required"))?;
    Ok(OwnRecords {
        user_id,
        targets,
        fields,
    })
}

/// [`export_tx`] of a person's own records. The person sees it in "my
/// records" at once: if somebody else asked in their name, they learn of it.
async fn export_own_records_tx(
    conn: &mut Conn,
    d: Dialect,
    request: OwnRecordsRequest,
    build: BuildBundleFn,
    now: DateTime<Utc>,
) -> StorageResult<DisclosureExport> {
    ensure_representative(conn, &request.actor).await?;
    let own = own_records(conn, &request.record_ids, request.include_text).await?;
    let new = NewDisclosure {
        ground: DisclosureGround::SubjectRequest,
        agency: SUBJECT_REQUEST_AGENCY.to_owned(),
        document_number: request.document_number,
        request_sha256: Some(request.request_sha256),
        period_from: None,
        period_to: None,
        note: request.note,
        targets: own.targets.clone(),
        notice: DisclosureNotice::default(),
        actor: request.actor,
    };
    export_tx(conn, d, new, Some(&own), build, now).await
}

/// Makes one provision. `own`: the records go to the person they are about,
/// and every item must be theirs.
async fn export_tx(
    conn: &mut Conn,
    d: Dialect,
    new: NewDisclosure,
    own: Option<&OwnRecords>,
    build: BuildBundleFn,
    now: DateTime<Utc>,
) -> StorageResult<DisclosureExport> {
    ensure_representative(conn, &new.actor).await?;
    if !new.ground.allows_export() || new.ground.is_subject_request() != own.is_some() {
        // A preservation request opens nothing and exports nothing, and a
        // person's own records are found by their numbers only.
        return Err(StorageError::validation("ground", "no_export"));
    }
    let agency = clean_line("agency", &new.agency, DISCLOSURE_TEXT_MAX)?;
    let document_number = clean_line("documentNumber", &new.document_number, DISCLOSURE_TEXT_MAX)?;
    let request_sha256 = clean_opt_digest("requestSha256", new.request_sha256.as_deref())?;
    let note = clean_note("note", new.note.as_deref())?;
    let period_from = new.period_from.map(whole_seconds);
    let period_to = new.period_to.map(whole_seconds);
    if let (Some(from), Some(to)) = (period_from, period_to)
        && to < from
    {
        return Err(StorageError::validation("period", "inverted"));
    }
    if new.targets.is_empty() {
        return Err(StorageError::validation("targets", "required"));
    }
    if new.targets.len() > DISCLOSURE_MAX_TARGETS {
        return Err(StorageError::validation("targets", "too_many"));
    }
    let created_at = whole_seconds(now);
    let notice = clean_notice(new.ground, &new.notice, now)?;
    let case_id = new_id();

    let mut stored: Vec<BundleStoredItem> = Vec::new();
    let mut texts: Vec<BundleTextInput> = Vec::new();
    let mut expected: Vec<ExpectedItem> = Vec::new();
    let mut seen: HashSet<(OriginTargetType, String)> = HashSet::new();
    for (index, target) in new.targets.iter().enumerate() {
        let field = own
            .and_then(|own| own.fields.get(index).cloned())
            .unwrap_or_else(|| format!("targets[{index}]"));
        let target_id = clean_id(&field, &target.target_id)?;
        if !seen.insert((target.target_type, target_id.clone())) {
            return Err(StorageError::validation(&field, "duplicate"));
        }
        if !target.origin && !target.text {
            return Err(StorageError::validation(&field, "nothing_selected"));
        }
        let before = expected.len();
        if target.origin {
            let rows = sealed_origins(conn, target, &target_id).await?;
            // A record without a seal (no address, a failed seal) has nothing
            // to open; the person may still ask for the text it was made for.
            if rows.is_empty() && !(own.is_some() && target.text) {
                return Err(StorageError::validation(&field, "origin_unavailable"));
            }
            for row in &rows {
                let collected_at = row.ts("collected_at")?;
                if !in_period(collected_at, period_from, period_to) {
                    return Err(StorageError::validation(&field, "outside_period"));
                }
                let item = BundleStoredItem {
                    item_id: new_id(),
                    ordinal: u32::try_from(expected.len()).unwrap_or(u32::MAX),
                    kind: DisclosureItemKind::Origin,
                    target_type: target.target_type,
                    target_id: target_id.clone(),
                    user_id: row.text("user_id")?,
                    record_id: row.text("id")?,
                    bound_at: whole_seconds(collected_at),
                    content_sha256: row.text("content_sha256")?,
                    reason: None,
                    sealed: row.text("sealed")?,
                    raw_sealed: None,
                    edit_sealed: None,
                };
                expected.push(ExpectedItem {
                    item_id: item.item_id.clone(),
                    kind: item.kind,
                    target_type: item.target_type,
                    target_id: item.target_id.clone(),
                    user_id: item.user_id.clone(),
                    record_id: item.record_id.clone(),
                    named: None,
                    stored: Some(item.sealed.clone()),
                    text_sha256: None,
                    raw_sealed: None,
                    edit_sealed: None,
                });
                stored.push(item);
            }
        }
        if target.text {
            if let Some((mut text, written_at)) =
                live_text(conn, target.target_type, &target_id).await?
            {
                if !in_period(written_at, period_from, period_to) {
                    return Err(StorageError::validation(&field, "outside_period"));
                }
                text.ordinal = u32::try_from(expected.len()).unwrap_or(u32::MAX);
                expected.push(ExpectedItem {
                    item_id: text.item_id.clone(),
                    kind: DisclosureItemKind::Text,
                    target_type: text.target_type,
                    target_id: text.target_id.clone(),
                    user_id: text.user_id.clone(),
                    record_id: text.item_id.clone(),
                    named: None,
                    stored: None,
                    text_sha256: Some(sha256_hex(text.text.as_bytes())),
                    raw_sealed: text.raw_sealed.clone(),
                    edit_sealed: text.edit_sealed.clone(),
                });
                texts.push(text);
            } else {
                // Deleted: what was kept of it is sealed already, and leaves
                // as it is stored.
                let rows = kept_copies(conn, target.target_type, &target_id, own.is_some()).await?;
                if rows.is_empty() {
                    // The person deleted the text and nothing of it is kept:
                    // their record goes without it, if there is one to open.
                    let alone = own.is_some() && target.origin;
                    if alone && expected.len() > before {
                        continue;
                    }
                    let code = if alone {
                        "origin_unavailable"
                    } else {
                        "text_unavailable"
                    };
                    return Err(StorageError::validation(&field, code));
                }
                for row in &rows {
                    let bound_at = row.ts("troubling_since")?;
                    // The copy of one reply or comment carries when it was
                    // written; a letter's carries when it became troubling or
                    // was deleted, which says nothing about the period.
                    if target.target_type != OriginTargetType::Letter
                        && !in_period(bound_at, period_from, period_to)
                    {
                        return Err(StorageError::validation(&field, "outside_period"));
                    }
                    let raw_sealed = row.opt_text("raw_sealed")?;
                    let item = BundleStoredItem {
                        item_id: new_id(),
                        ordinal: u32::try_from(expected.len()).unwrap_or(u32::MAX),
                        kind: DisclosureItemKind::SealedCopy,
                        target_type: OriginTargetType::Letter,
                        target_id: row.text("letter_id")?,
                        user_id: row.text("user_id")?,
                        record_id: row.text("id")?,
                        bound_at: whole_seconds(bound_at),
                        content_sha256: row.text("content_sha256")?,
                        reason: Some(row.text("troubling_reason")?),
                        sealed: row.text("sealed")?,
                        raw_sealed: raw_sealed.clone(),
                        edit_sealed: None,
                    };
                    expected.push(ExpectedItem {
                        item_id: item.item_id.clone(),
                        kind: item.kind,
                        target_type: item.target_type,
                        target_id: item.target_id.clone(),
                        user_id: item.user_id.clone(),
                        record_id: item.record_id.clone(),
                        named: (target.target_type != OriginTargetType::Letter)
                            .then_some(target.target_type),
                        stored: Some(item.sealed.clone()),
                        text_sha256: None,
                        raw_sealed,
                        edit_sealed: None,
                    });
                    stored.push(item);
                }
            }
        }
    }

    if let Some(own) = own
        && expected.iter().any(|item| item.user_id != own.user_id)
    {
        return Err(StorageError::validation("records", "other_person"));
    }

    let draft = BundleDraft {
        case_id: case_id.clone(),
        created_at,
        ground: new.ground,
        agency: agency.clone(),
        document_number: document_number.clone(),
        request_sha256: request_sha256.clone(),
        period_from,
        period_to,
        staff_login: new.actor.login_id.clone(),
        stored,
        texts,
    };
    let bytes = build(draft).map_err(|error| {
        tracing::warn!(case_id = case_id.as_str(), %error, "the bundle was not built; nothing was exported");
        StorageError::validation("bundle", "build_failed")
    })?;
    let manifest = DisclosureBundle::from_bytes(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|bundle| check_built_bundle(&bundle, &case_id, new.ground, created_at, &expected))
        .map_err(|error| {
            tracing::warn!(case_id = case_id.as_str(), %error, "the built bundle was refused; nothing was exported");
            StorageError::validation("bundle", "invalid")
        })?;

    let bundle_sha256 = sha256_hex(&bytes);
    let bundle_bytes = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
    let item_count = i64::try_from(expected.len()).unwrap_or(i64::MAX);
    sqlx::query(
        "INSERT INTO disclosure_cases (id, ground, agency, document_number, request_sha256, \
         period_from, period_to, note, bundle_sha256, bundle_bytes, signer, recipients, item_count, \
         staff_id, staff_login, created_at, notice_from, secrecy) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
    )
    .bind(case_id.as_str())
    .bind(new.ground.as_str())
    .bind(agency.as_str())
    .bind(document_number.as_str())
    .bind(request_sha256.as_deref())
    .bind(period_from.map(ms))
    .bind(period_to.map(ms))
    .bind(note.as_deref())
    .bind(bundle_sha256.as_str())
    .bind(bundle_bytes)
    .bind(manifest.signer.as_deref())
    .bind(recipients_text(&manifest.recipients))
    .bind(item_count)
    .bind(new.actor.account_id.as_str())
    .bind(new.actor.login_id.as_str())
    .bind(ms(created_at))
    .bind(notice.from.map(ms))
    .bind(notice.secrecy)
    .execute(&mut *conn)
    .await?;

    let mut items = Vec::with_capacity(expected.len());
    for (ordinal, (want, entry)) in expected.iter().zip(&manifest.items).enumerate() {
        let ordinal = i64::try_from(ordinal).unwrap_or(i64::MAX);
        let (target_type, target_id) = want.named_target();
        sqlx::query(
            "INSERT INTO disclosure_items (id, case_id, ordinal, kind, target_type, target_id, \
             user_id, record_id, sealed_sha256) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(want.item_id.as_str())
        .bind(case_id.as_str())
        .bind(ordinal)
        .bind(want.kind.as_str())
        .bind(target_type.as_str())
        .bind(target_id)
        .bind(want.user_id.as_str())
        .bind(want.record_id.as_str())
        .bind(entry.sealed_sha256.as_str())
        .execute(&mut *conn)
        .await?;
        items.push(DisclosureItem {
            id: want.item_id.clone(),
            case_id: case_id.clone(),
            ordinal,
            kind: want.kind,
            target_type,
            target_id: target_id.to_owned(),
            user_id: want.user_id.clone(),
            record_id: want.record_id.clone(),
            sealed_sha256: entry.sealed_sha256.clone(),
        });
    }

    let payload = RegisterPayload {
        agency: Some(agency),
        ground: Some(new.ground),
        document_number: Some(document_number),
        request_sha256,
        period_from: period_from.map(iso_secs),
        period_to: period_to.map(iso_secs),
        items: expected
            .iter()
            .map(|item| {
                let (target_type, target_id) = item.named_target();
                RegisterItem {
                    kind: Some(item.kind),
                    target_type: target_type.into(),
                    target_id: target_id.to_owned(),
                }
            })
            .collect(),
        bundle_sha256: Some(bundle_sha256),
        signer: manifest.signer.clone(),
        recipients: manifest.recipients.clone(),
        notice_from: notice.from.map(iso_secs),
        secrecy: Some(notice.secrecy),
        notice_reason: notice.reason,
        ..RegisterPayload::default()
    };
    let entry = append_entry(
        conn,
        d,
        NewEntry {
            kind: RegisterEntryKind::Provision,
            case_id: Some(&case_id),
            hold_id: None,
            actor: Some(&new.actor),
            payload: &payload,
        },
        now,
    )
    .await?;
    let case = fetch_case(conn, d, &case_id, false)
        .await?
        .ok_or(StorageError::NotFound)?;
    Ok(DisclosureExport {
        case,
        items,
        entry,
        bundle: bytes,
    })
}

async fn fetch_case(
    conn: &mut Conn,
    d: Dialect,
    case_id: &str,
    lock: bool,
) -> StorageResult<Option<DisclosureCase>> {
    let sql = format!(
        "SELECT {CASE_COLS} FROM disclosure_cases c WHERE c.id = $1{}",
        if lock { d.lock() } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(case_id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(case_from_row).transpose()
}

async fn receipt_tx(
    conn: &mut Conn,
    d: Dialect,
    case_id: &str,
    receipt_sha256: &str,
    actor: &RegisterActor,
    now: DateTime<Utc>,
) -> StorageResult<DisclosureCase> {
    ensure_representative(conn, actor).await?;
    let receipt_sha256 = clean_digest("receiptSha256", receipt_sha256)?;
    let case = fetch_case(conn, d, case_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    if case.ground.is_subject_request() {
        // No agency signs for it.
        return Err(StorageError::validation("receiptSha256", "not_applicable"));
    }
    if case.receipt_sha256.is_some() {
        return Err(StorageError::Conflict(
            "disclosure_cases.receipt_sha256".into(),
        ));
    }
    sqlx::query("UPDATE disclosure_cases SET receipt_sha256 = $1, receipt_at = $2 WHERE id = $3")
        .bind(receipt_sha256.as_str())
        .bind(ms(now))
        .bind(case_id)
        .execute(&mut *conn)
        .await?;
    let payload = RegisterPayload {
        agency: Some(case.agency.clone()),
        document_number: Some(case.document_number.clone()),
        bundle_sha256: Some(case.bundle_sha256.clone()),
        receipt_sha256: Some(receipt_sha256),
        ..RegisterPayload::default()
    };
    append_entry(
        conn,
        d,
        NewEntry {
            kind: RegisterEntryKind::Receipt,
            case_id: Some(case_id),
            hold_id: None,
            actor: Some(actor),
            payload: &payload,
        },
        now,
    )
    .await?;
    fetch_case(conn, d, case_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn notice_tx(
    conn: &mut Conn,
    d: Dialect,
    case_id: &str,
    notice: &DisclosureNotice,
    actor: &RegisterActor,
    now: DateTime<Utc>,
) -> StorageResult<DisclosureCase> {
    ensure_representative(conn, actor).await?;
    let case = fetch_case(conn, d, case_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    let notice = clean_notice(case.ground, notice, now)?;
    sqlx::query("UPDATE disclosure_cases SET notice_from = $1, secrecy = $2 WHERE id = $3")
        .bind(notice.from.map(ms))
        .bind(notice.secrecy)
        .bind(case_id)
        .execute(&mut *conn)
        .await?;
    let payload = RegisterPayload {
        agency: Some(case.agency.clone()),
        document_number: Some(case.document_number.clone()),
        notice_from: notice.from.map(iso_secs),
        secrecy: Some(notice.secrecy),
        notice_reason: notice.reason,
        ..RegisterPayload::default()
    };
    append_entry(
        conn,
        d,
        NewEntry {
            kind: RegisterEntryKind::NoticeUpdated,
            case_id: Some(case_id),
            hold_id: None,
            actor: Some(actor),
            payload: &payload,
        },
        now,
    )
    .await?;
    fetch_case(conn, d, case_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

// ───────────────────────── the representative's mark ─────────────────────────

async fn representative_tx(
    conn: &mut Conn,
    d: Dialect,
    account_id: &str,
    representative: bool,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    let sql = format!(
        "SELECT a.id, a.role, a.is_representative FROM staff_accounts a \
         WHERE a.id = $1 OR a.is_representative = TRUE ORDER BY a.id{}",
        d.lock()
    );
    let rows = sqlx::query(&sql)
        .bind(account_id)
        .fetch_all(&mut *conn)
        .await?;
    let mut target = None;
    let mut others = Vec::new();
    for row in &rows {
        let id = row.text("id")?;
        let marked = row.flag("is_representative")?;
        if id == account_id {
            target = Some((row.wire::<StaffRole>("role")?, marked));
        } else if marked {
            others.push(id);
        }
    }
    let (role, marked) = target.ok_or(StorageError::NotFound)?;
    if representative && role != StaffRole::Admin {
        return Err(StorageError::validation("role", "not_admin"));
    }
    let mut changes: Vec<(String, bool)> = Vec::new();
    if representative {
        // At most one account carries the mark.
        changes.extend(others.into_iter().map(|id| (id, false)));
    }
    if marked != representative {
        changes.push((account_id.to_owned(), representative));
    }
    for (id, value) in changes {
        sqlx::query(
            "UPDATE staff_accounts SET is_representative = $1, updated_at = $2 WHERE id = $3",
        )
        .bind(value)
        .bind(ms(now))
        .bind(id.as_str())
        .execute(&mut *conn)
        .await?;
        let action = if value {
            hz_core::StaffEventAction::RepresentativeSet
        } else {
            hz_core::StaffEventAction::RepresentativeCleared
        };
        super::staff::insert_staff_event(conn, &id, action, None, None, now).await?;
    }
    Ok(())
}

/// Walks the register's hash chain on `conn` in keyset pages (what
/// `verify_disclosure_register` does on a pooled connection). The engine
/// transfer calls it on the one connection that holds its snapshot of the
/// source, and on its copy transaction of the target before it commits.
pub(crate) async fn verify_register_on(conn: &mut Conn) -> StorageResult<RegisterVerification> {
    let mut head = RegisterHead::empty();
    let mut verified = 0i64;
    let mut last_seq = 0i64;
    let sql = format!(
        "SELECT {REGISTER_COLS} FROM disclosure_register r WHERE r.seq > $1 \
         ORDER BY r.seq ASC LIMIT $2"
    );
    loop {
        let rows = sqlx::query(&sql)
            .bind(last_seq)
            .bind(VERIFY_PAGE)
            .fetch_all(&mut *conn)
            .await?;
        if rows.is_empty() {
            break;
        }
        for row in &rows {
            let fault = match entry_from_row(row) {
                Ok(entry) => {
                    last_seq = entry.seq;
                    let checked = check_register_link(
                        &entry.link(),
                        &entry.entry_hash,
                        head.seq + 1,
                        &head.entry_hash,
                    );
                    match checked {
                        Ok(()) => {
                            head = RegisterHead {
                                seq: entry.seq,
                                entry_hash: entry.entry_hash,
                            };
                            verified += 1;
                            None
                        }
                        Err(fault) => Some((fault.seq(), fault.to_string())),
                    }
                }
                // A row that no longer decodes was changed outside this
                // program: it does not continue the chain.
                Err(_) => Some((
                    head.seq + 1,
                    format!("entry {} cannot be read as a register entry", head.seq + 1),
                )),
            };
            if let Some((seq, message)) = fault {
                return Ok(RegisterVerification {
                    verified,
                    head,
                    fault_seq: Some(seq),
                    fault: Some(message),
                });
            }
        }
    }
    debug_assert!(head.seq != 0 || head.entry_hash == REGISTER_GENESIS_HASH);
    Ok(RegisterVerification {
        verified,
        head,
        fault_seq: None,
        fault: None,
    })
}

// ───────────────────────────── the engine ─────────────────────────────

impl SqlStorage {
    pub(super) async fn set_staff_representative_impl(
        &self,
        account_id: &str,
        representative: bool,
        now: DateTime<Utc>,
    ) -> StorageResult<crate::engine::StaffAccount> {
        let mut w = self.begin_write("set_staff_representative").await?;
        let result =
            representative_tx(w.conn(), self.dialect, account_id, representative, now).await;
        w.finish(result).await?;
        self.find_staff_account_by("id", account_id)
            .await?
            .ok_or(StorageError::NotFound)
    }

    pub(super) async fn create_preservation_hold_impl(
        &self,
        new: NewPreservationHold,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        let mut w = self.begin_write("create_preservation_hold").await?;
        let result = create_hold_tx(w.conn(), self.dialect, &new, now).await;
        w.finish(result).await
    }

    pub(super) async fn extend_preservation_hold_impl(
        &self,
        hold_id: &str,
        extension_days: u32,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        let mut w = self.begin_write("extend_preservation_hold").await?;
        let result =
            extend_hold_tx(w.conn(), self.dialect, hold_id, extension_days, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn release_preservation_hold_impl(
        &self,
        hold_id: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        let mut w = self.begin_write("release_preservation_hold").await?;
        let result = release_hold_tx(w.conn(), self.dialect, hold_id, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn expire_preservation_holds_impl(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<PreservationHold>> {
        // The common case reads only: no request ran out, no write lock.
        let due = sqlx::query(
            "SELECT 1 AS due FROM preservation_holds h \
             WHERE h.released_at IS NULL AND h.expires_at <= $1 LIMIT 1",
        )
        .bind(ms(now))
        .fetch_optional(&self.pool)
        .await?;
        if due.is_none() {
            return Ok(Vec::new());
        }
        let mut w = self.begin_write("expire_preservation_holds").await?;
        let result = expire_holds_tx(w.conn(), self.dialect, now).await;
        w.finish(result).await
    }

    pub(super) async fn get_preservation_hold_impl(
        &self,
        hold_id: &str,
    ) -> StorageResult<Option<PreservationHold>> {
        let mut conn = self.pool.acquire().await?;
        fetch_hold(&mut conn, self.dialect, hold_id, false).await
    }

    pub(super) async fn list_preservation_holds_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<PreservationHold>> {
        let mut conn = self.pool.acquire().await?;
        let rows = sqlx::query(&format!(
            "SELECT {HOLD_COLS} FROM preservation_holds h \
             ORDER BY h.created_at DESC, h.id DESC LIMIT $1"
        ))
        .bind(limit_or(limit, DEFAULT_LIST, MAX_LIST))
        .fetch_all(&mut *conn)
        .await?;
        let mut holds = Vec::with_capacity(rows.len());
        for row in &rows {
            let items = hold_items(&mut conn, &row.text("id")?).await?;
            holds.push(hold_from_row(row, items)?);
        }
        Ok(holds)
    }

    pub(super) async fn export_disclosure_impl(
        &self,
        new: NewDisclosure,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport> {
        let mut w = self.begin_write("export_disclosure").await?;
        let result = export_tx(w.conn(), self.dialect, new, None, build, now).await;
        w.finish(result).await
    }

    pub(super) async fn export_own_records_impl(
        &self,
        request: OwnRecordsRequest,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport> {
        let mut w = self.begin_write("export_own_records").await?;
        let result = export_own_records_tx(w.conn(), self.dialect, request, build, now).await;
        w.finish(result).await
    }

    pub(super) async fn record_disclosure_receipt_impl(
        &self,
        case_id: &str,
        receipt_sha256: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase> {
        let mut w = self.begin_write("record_disclosure_receipt").await?;
        let result = receipt_tx(w.conn(), self.dialect, case_id, receipt_sha256, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn update_disclosure_notice_impl(
        &self,
        case_id: &str,
        notice: DisclosureNotice,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase> {
        let mut w = self.begin_write("update_disclosure_notice").await?;
        let result = notice_tx(w.conn(), self.dialect, case_id, &notice, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn get_disclosure_case_impl(
        &self,
        case_id: &str,
    ) -> StorageResult<Option<DisclosureCaseDetail>> {
        let mut conn = self.pool.acquire().await?;
        let Some(case) = fetch_case(&mut conn, self.dialect, case_id, false).await? else {
            return Ok(None);
        };
        let rows = sqlx::query(&format!(
            "SELECT {ITEM_COLS} FROM disclosure_items i WHERE i.case_id = $1 ORDER BY i.ordinal, i.id"
        ))
        .bind(case_id)
        .fetch_all(&mut *conn)
        .await?;
        let items = rows
            .iter()
            .map(item_from_row)
            .collect::<StorageResult<Vec<_>>>()?;
        // The reason lives in the register only: the newest entry that set the
        // notice state says it.
        let notice_reason = sqlx::query(
            "SELECT r.payload FROM disclosure_register r WHERE r.case_id = $1 \
             AND r.kind IN ('PROVISION', 'NOTICE_UPDATED') ORDER BY r.seq DESC LIMIT 1",
        )
        .bind(case_id)
        .fetch_optional(&mut *conn)
        .await?
        .map(|row| row.text("payload"))
        .transpose()?
        .and_then(|payload| RegisterPayload::from_json(&payload))
        .and_then(|payload| payload.notice_reason);
        Ok(Some(DisclosureCaseDetail {
            case,
            items,
            notice_reason,
        }))
    }

    pub(super) async fn list_disclosure_cases_impl(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<DisclosureCase>> {
        let rows = sqlx::query(&format!(
            "SELECT {CASE_COLS} FROM disclosure_cases c ORDER BY c.created_at DESC, c.id DESC LIMIT $1"
        ))
        .bind(limit_or(limit, DEFAULT_LIST, MAX_LIST))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(case_from_row).collect()
    }

    pub(super) async fn list_register_entries_impl(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> StorageResult<Vec<RegisterEntry>> {
        let rows = sqlx::query(&format!(
            "SELECT {REGISTER_COLS} FROM disclosure_register r WHERE r.seq > $1 \
             ORDER BY r.seq ASC LIMIT $2"
        ))
        .bind(after_seq)
        .bind(limit_or(limit, DEFAULT_REGISTER_PAGE, MAX_REGISTER_PAGE))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(entry_from_row).collect()
    }

    /// What migration 0017 (the seal reset) would delete and keep, counted
    /// with the predicates it uses ([`ORIGIN_HELD`], [`SEALED_ITEM_HELD`]),
    /// and the stored entries of the register kinds it retires. Reads only.
    pub(crate) async fn seal_reset_plan_impl(&self) -> StorageResult<SealResetPlan> {
        let mut conn = self.pool.acquire().await?;
        let mut counted = Vec::with_capacity(4);
        for sql in [
            format!(
                "SELECT COUNT(*) AS n FROM origin_records o WHERE o.seal_state = 'SEALED' AND NOT {ORIGIN_HELD}"
            ),
            format!(
                "SELECT COUNT(*) AS n FROM origin_records o WHERE o.seal_state = 'SEALED' AND {ORIGIN_HELD}"
            ),
            format!("SELECT COUNT(*) AS n FROM sealed_items s WHERE NOT {SEALED_ITEM_HELD}"),
            format!("SELECT COUNT(*) AS n FROM sealed_items s WHERE {SEALED_ITEM_HELD}"),
        ] {
            counted.push(sqlx::query(&sql).fetch_one(&mut *conn).await?.int("n")?);
        }
        let mut retired_register_entries = BTreeMap::new();
        for kind in RETIRED_REGISTER_KINDS {
            let n = sqlx::query("SELECT COUNT(*) AS n FROM disclosure_register WHERE kind = $1")
                .bind(kind)
                .fetch_one(&mut *conn)
                .await?
                .int("n")?;
            retired_register_entries.insert(kind.to_owned(), n);
        }
        Ok(SealResetPlan {
            sealed_origins_deleted: counted[0],
            sealed_origins_held: counted[1],
            sealed_copies_deleted: counted[2],
            sealed_copies_held: counted[3],
            retired_register_entries,
        })
    }

    pub(super) async fn verify_disclosure_register_impl(
        &self,
    ) -> StorageResult<RegisterVerification> {
        let mut conn = self.pool.acquire().await?;
        verify_register_on(&mut conn).await
    }

    pub(super) async fn disclosure_report_impl(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<DisclosureReport> {
        let mut conn = self.pool.acquire().await?;
        let (from_ms, to_ms) = (ms(from), ms(to));
        let mut entries_by_kind: BTreeMap<String, i64> = RegisterEntryKind::ALL
            .iter()
            .map(|kind| (kind.as_str().to_owned(), 0))
            .collect();
        let rows = sqlx::query(
            "SELECT r.kind, COUNT(*) AS n FROM disclosure_register r \
             WHERE r.created_at >= $1 AND r.created_at < $2 GROUP BY r.kind",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_all(&mut *conn)
        .await?;
        for row in &rows {
            entries_by_kind.insert(row.text("kind")?, row.int("n")?);
        }

        let mut provisions_by_ground: BTreeMap<String, i64> = DisclosureGround::ALL
            .iter()
            .filter(|ground| ground.allows_export())
            .map(|ground| (ground.as_str().to_owned(), 0))
            .collect();
        let rows = sqlx::query(
            "SELECT c.ground, COUNT(*) AS n FROM disclosure_cases c \
             WHERE c.created_at >= $1 AND c.created_at < $2 GROUP BY c.ground",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_all(&mut *conn)
        .await?;
        for row in &rows {
            provisions_by_ground.insert(row.text("ground")?, row.int("n")?);
        }

        let mut items_by_kind: BTreeMap<String, i64> = DisclosureItemKind::ALL
            .iter()
            .map(|kind| (kind.as_str().to_owned(), 0))
            .collect();
        let rows = sqlx::query(
            "SELECT i.kind, COUNT(*) AS n FROM disclosure_items i \
             JOIN disclosure_cases c ON c.id = i.case_id \
             WHERE c.created_at >= $1 AND c.created_at < $2 AND c.ground <> 'SUBJECT_REQUEST' \
             GROUP BY i.kind",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_all(&mut *conn)
        .await?;
        for row in &rows {
            items_by_kind.insert(row.text("kind")?, row.int("n")?);
        }

        let people = sqlx::query(
            "SELECT COUNT(DISTINCT i.user_id) AS n FROM disclosure_items i \
             JOIN disclosure_cases c ON c.id = i.case_id \
             WHERE c.created_at >= $1 AND c.created_at < $2 AND c.ground <> 'SUBJECT_REQUEST'",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_one(&mut *conn)
        .await?
        .int("n")?;
        let preservation_requests = sqlx::query(
            "SELECT COUNT(*) AS n FROM preservation_holds h \
             WHERE h.received_at >= $1 AND h.received_at < $2",
        )
        .bind(from_ms)
        .bind(to_ms)
        .fetch_one(&mut *conn)
        .await?
        .int("n")?;
        Ok(DisclosureReport {
            from,
            to,
            entries_by_kind,
            provisions_by_ground,
            items_by_kind,
            people,
            preservation_requests,
        })
    }

    pub(super) async fn user_disclosures_impl(
        &self,
        user_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<UserDisclosure>> {
        // Only the caller's own items of provisions that are visible now. A
        // hidden provision is not selected at all, so it cannot shape the
        // answer.
        let rows = sqlx::query(
            "SELECT c.id AS case_id, c.created_at, c.ground, c.agency, i.kind, i.target_type, \
             i.target_id FROM disclosure_items i JOIN disclosure_cases c ON c.id = i.case_id \
             WHERE i.user_id = $1 AND c.secrecy = FALSE AND c.notice_from IS NOT NULL \
             AND c.notice_from <= $2 \
             ORDER BY c.created_at DESC, c.id DESC, i.ordinal ASC LIMIT $3",
        )
        .bind(user_id)
        .bind(ms(now))
        .bind(MAX_USER_DISCLOSURE_ROWS)
        .fetch_all(&self.pool)
        .await?;
        let mut disclosures: Vec<UserDisclosure> = Vec::new();
        for row in &rows {
            let case_id = row.text("case_id")?;
            let item = UserDisclosureItem {
                kind: row.wire("kind")?,
                target_type: row.wire("target_type")?,
                target_id: row.text("target_id")?,
            };
            let same_case = disclosures
                .last()
                .is_some_and(|last| last.case_id == case_id);
            if same_case {
                if let Some(last) = disclosures.last_mut() {
                    last.items.push(item);
                }
            } else {
                disclosures.push(UserDisclosure {
                    case_id,
                    provided_at: row.ts("created_at")?,
                    ground: row.wire("ground")?,
                    agency: row.text("agency")?,
                    items: vec![item],
                });
            }
        }
        Ok(disclosures)
    }
}

// ─────────────────── deleting what a request covers ───────────────────

/// Names a sealed copy in each of `hold_ids`, so the copy is kept until the
/// last of those requests ends.
pub(crate) async fn attach_copy_to_holds(
    conn: &mut Conn,
    hold_ids: &[String],
    item_id: &str,
) -> StorageResult<()> {
    let item = HoldItem::new(HoldTargetType::SealedCopy, item_id);
    for hold_id in hold_ids {
        insert_hold_item(conn, hold_id, &item).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use hz_core::moderation::troubling_reason;

    use super::*;

    #[test]
    fn the_held_predicates_name_the_wire_values() {
        // The literals in the SQL are the wire values of the enum.
        for (sql, kinds) in [
            (ORIGIN_HELD, vec![HoldTargetType::User]),
            (
                SEALED_ITEM_HELD,
                vec![
                    HoldTargetType::SealedCopy,
                    HoldTargetType::Letter,
                    HoldTargetType::Reply,
                    HoldTargetType::Comment,
                    HoldTargetType::User,
                ],
            ),
        ] {
            for kind in kinds {
                assert!(
                    sql.contains(&format!("hi.target_type = '{}'", kind.as_str())),
                    "{kind} is missing from {sql}"
                );
            }
            assert!(
                sql.contains("ph.released_at IS NULL"),
                "only active requests"
            );
        }
        // The reasons `kept_copies` and `hold_target_exists` tell copies apart by.
        assert_eq!(
            (
                troubling_reason::PRESERVATION_HOLD_REPLY,
                troubling_reason::PRESERVATION_HOLD_COMMENT
            ),
            ("PRESERVATION_HOLD_REPLY", "PRESERVATION_HOLD_COMMENT")
        );
        // An origin record is matched by its own target type, which shares
        // the wire values of the three content kinds.
        for kind in OriginTargetType::ALL {
            assert_eq!(HoldTargetType::from(*kind).as_str(), kind.as_str());
        }
    }

    #[test]
    fn input_checks() {
        assert_eq!(clean_line("agency", "  경찰청  ", 10).unwrap(), "경찰청");
        assert!(clean_line("agency", "   ", 10).is_err());
        assert!(clean_line("agency", "a\nb", 10).is_err());
        assert!(clean_line("agency", "abcdefghijk", 10).is_err());
        assert_eq!(clean_note("note", Some("  ")).unwrap(), None);
        assert_eq!(clean_note("note", None).unwrap(), None);
        assert_eq!(
            clean_note("note", Some(" one\ntwo ")).unwrap().as_deref(),
            Some("one\ntwo")
        );
        assert!(clean_note("note", Some("a\u{0}b")).is_err());
        let digest = "AB".repeat(32);
        assert_eq!(
            clean_digest("x", &digest).unwrap(),
            digest.to_ascii_lowercase()
        );
        assert!(clean_digest("x", "abc").is_err());
        assert_eq!(clean_opt_digest("x", Some(" ")).unwrap(), None);
        assert!(clean_opt_digest("x", Some("zz")).is_err());
        assert_eq!(clean_id("id", " abc_DEF-1 ").unwrap(), "abc_DEF-1");
        let long = "x".repeat(65);
        for bad in ["", "a b", "a'b", long.as_str()] {
            assert!(clean_id("id", bad).is_err(), "{bad:?}");
        }
        assert!(clean_days("d", 0).is_err() && clean_days("d", 367).is_err());
        assert_eq!(clean_days("d", 60).unwrap(), 60);
        let t = |s: i64| DateTime::from_timestamp(s, 0).unwrap();
        assert!(in_period(t(5), None, None));
        assert!(in_period(t(5), Some(t(5)), Some(t(5))));
        assert!(!in_period(t(4), Some(t(5)), None));
        assert!(!in_period(t(6), None, Some(t(5))));
    }
}
