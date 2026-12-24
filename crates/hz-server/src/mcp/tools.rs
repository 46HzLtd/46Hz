//! MCP tools and resources (spec-api §8.5–§8.6).
//!
//! Every tool result is `{content:[{type:"text", text:<pretty JSON>}]}`;
//! `verify_data_contract` adds `isError: !ok`, and a failing tool returns its
//! message with `isError: true`. Tools never expose letter raw / processed
//! text from the database, the words of a report, author ids, credential
//! digests, IPs or the AI key.

use std::time::Instant;

use hz_core::ai::{AiMode, AnonymizationResult, ProcessLetterInput, RiskClassificationResult};
use hz_core::moderation::action;
use hz_core::{LetterPool as Pool, LetterStatus, ReplyType, RiskLevel};
use hz_storage::{AdminLetterQuery, AdminListOrder, ModerationLogQuery, StorageError};
use serde::Serialize;
use serde_json::{Value, json};

use crate::api::admin::ModerationEventDto;
use crate::api::rfc3339;
use crate::state::AppState;

pub const TOOL_GET_RUNTIME_SETTINGS: &str = "get_runtime_settings";
pub const TOOL_QUERY_RESONANCE_STATUS: &str = "query_resonance_status";
pub const TOOL_INSPECT_MODERATION_QUEUE: &str = "inspect_moderation_queue";
pub const TOOL_DIAGNOSE_LETTER_PIPELINE: &str = "diagnose_letter_pipeline";
pub const TOOL_VERIFY_DATA_CONTRACT: &str = "verify_data_contract";

pub const RESOURCE_SETTINGS: &str = "46hz://system/settings";
pub const RESOURCE_CONTRACT: &str = "46hz://system/contract";
pub const RESOURCE_RESONANCE: &str = "46hz://system/resonance";

/// Schumann resonance fundamental and its 7th harmonic (the 46Hz namesake).
pub const BASE_FREQUENCY_HZ: f64 = 7.83;
pub const SEVENTH_HARMONIC_HZ: f64 = 45.9;

/// Synthetic responder id for pool probes (real ids are cuid2: no dashes).
const PROBE_RESPONDER: &str = "mcp-diagnostics-probe";
/// The storage pool query returns at most this many letters.
const POOL_PROBE_MAX: u32 = 100;
const SCAN_PAGE_SIZE: u32 = 500;
const SCAN_MAX_PAGES: u32 = 20;

/// The `tools/list` catalogue (input schemas verbatim from v0.2.2).
pub fn tool_definitions() -> Vec<Value> {
    let empty = json!({"type": "object", "properties": {}, "additionalProperties": false});
    vec![
        json!({
            "name": TOOL_GET_RUNTIME_SETTINGS,
            "description": "Inspect current unified 46Hz system settings from settings.toml and the runtime override.",
            "inputSchema": empty,
        }),
        json!({
            "name": TOOL_QUERY_RESONANCE_STATUS,
            "description": "Check Schumann resonance harmonic slots, active letter claiming leases, and capacity health.",
            "inputSchema": empty,
        }),
        json!({
            "name": TOOL_INSPECT_MODERATION_QUEUE,
            "description": "Audit letters in the moderation queue (both pools; each letter names its pool), review flags, and recent moderation action events.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": {"type": "number", "description": "Max items to return (default 10, max 50)"}
                },
                "additionalProperties": false
            },
        }),
        json!({
            "name": TOOL_DIAGNOSE_LETTER_PIPELINE,
            "description": "Run an input letter text through the 46Hz AI safety sentinel and anonymization scrubber pipeline.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "Letter content to analyze"},
                    "language": {"type": "string", "description": "Language code (ko_KR, en_US, zh_CN)", "default": "ko_KR"},
                    "preferredReplyType": {
                        "type": "string",
                        "enum": ["COMFORT", "ADVICE", "SIMILAR_EXPERIENCES", "JUST_BEING_HEARD"],
                        "description": "Preferred reply type category"
                    }
                },
                "required": ["text"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": TOOL_VERIFY_DATA_CONTRACT,
            "description": "Verify integrity and parity between the storage schema and hz-core enums.",
            "inputSchema": empty,
        }),
    ]
}

/// The `resources/list` catalogue.
pub fn resource_definitions() -> Vec<Value> {
    vec![
        json!({
            "uri": RESOURCE_SETTINGS,
            "name": "46Hz Unified System Settings",
            "description": "Current live configuration values for 46Hz",
            "mimeType": "application/json",
        }),
        json!({
            "uri": RESOURCE_CONTRACT,
            "name": "Storage Contract Summary",
            "description": "Summary of the storage data contract roots and schema version",
            "mimeType": "application/json",
        }),
        json!({
            "uri": RESOURCE_RESONANCE,
            "name": "Schumann Resonance Capacity",
            "description": "Harmonic parameters and claiming lease durations",
            "mimeType": "application/json",
        }),
    ]
}

fn pretty<T: Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_owned())
}

/// A storage failure as a tool message (no driver details).
fn storage_message(err: &StorageError) -> String {
    format!("Storage error: {}", err.code().as_str())
}

/// `{content:[{type:"text", text}]}` (+ `isError`).
pub fn tool_result(text: String, is_error: Option<bool>) -> Value {
    let mut result = json!({"content": [{"type": "text", "text": text}]});
    if let Some(flag) = is_error {
        result["isError"] = Value::Bool(flag);
    }
    result
}

/// Runs a tool. `Err` is a tool failure (rendered as an `isError` result).
pub async fn call_tool(state: &AppState, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        TOOL_GET_RUNTIME_SETTINGS => {
            Ok(tool_result(pretty(&state.settings_store.redacted()), None))
        }
        TOOL_QUERY_RESONANCE_STATUS => {
            let status = resonance_status(state).await?;
            Ok(tool_result(pretty(&status), None))
        }
        TOOL_INSPECT_MODERATION_QUEUE => {
            let queue = moderation_queue(state, queue_limit(args.get("limit"))).await?;
            Ok(tool_result(pretty(&queue), None))
        }
        TOOL_DIAGNOSE_LETTER_PIPELINE => {
            let diagnosis = diagnose(state, args).await?;
            Ok(tool_result(pretty(&diagnosis), None))
        }
        TOOL_VERIFY_DATA_CONTRACT => {
            let report = state
                .storage
                .verify_data_contract()
                .await
                .map_err(|e| storage_message(&e))?;
            Ok(tool_result(pretty(&report), Some(!report.ok)))
        }
        other => Err(format!("Unknown tool: {other}")),
    }
}

/// `resources/read` payload text; `Err` for unknown URIs and failures.
pub async fn read_resource(state: &AppState, uri: &str) -> Result<String, String> {
    match uri {
        RESOURCE_SETTINGS => Ok(pretty(&state.settings_store.redacted())),
        RESOURCE_CONTRACT => state
            .storage
            .verify_data_contract()
            .await
            .map(|r| pretty(&r))
            .map_err(|e| storage_message(&e)),
        RESOURCE_RESONANCE => {
            let s = state.settings();
            Ok(pretty(&ResonanceResource {
                base_frequency_hz: BASE_FREQUENCY_HZ,
                seventh_harmonic_hz: SEVENTH_HARMONIC_HZ,
                default_max_replies: s.default_max_replies,
                expanded_max_replies: s.expanded_max_replies,
                lease_duration_minutes: s.lease_duration_minutes,
                delivery_delay_seconds: s.delivery_delay_seconds,
            }))
        }
        other => Err(format!("Resource not found: {other}")),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResonanceResource {
    base_frequency_hz: f64,
    seventh_harmonic_hz: f64,
    default_max_replies: i32,
    expanded_max_replies: i32,
    lease_duration_minutes: u32,
    delivery_delay_seconds: u32,
}

// ───────────────────────────── query_resonance_status ─────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResonanceStatus {
    schumann_harmonics: Harmonics,
    claiming_lease: ClaimingLease,
    letter_pool: LetterPool,
    delivery: Delivery,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Harmonics {
    base_frequency_hz: f64,
    seventh_harmonic_hz: f64,
    default_max_replies: i32,
    expanded_max_replies: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaimingLease {
    lease_duration_minutes: u32,
    /// Active leases held on letters that are currently claimable (`null`
    /// when the pool is too large to count in one probe).
    active_claims: Option<i64>,
    /// Not exposed by the storage contract (`null`).
    expired_or_skipped_matches: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LetterPool {
    total_approved_letters: i64,
    /// APPROVED ∧ NORMAL ∧ `availableAt <= now`.
    available_now_letters: i64,
    /// Available and below their harmonic cap.
    claimable_now_letters: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    delivery_delay_seconds: u32,
}

async fn resonance_status(state: &AppState) -> Result<ResonanceStatus, String> {
    let settings = state.settings();
    let now = state.now();
    let storage = state.storage.as_ref();
    let err = |e: StorageError| storage_message(&e);
    let counts = storage
        .admin_list_letters(AdminLetterQuery {
            page_size: 1,
            ..AdminLetterQuery::default()
        })
        .await
        .map_err(err)?;
    let total_approved = counts
        .status_counts
        .get(LetterStatus::Approved.as_str())
        .copied()
        .unwrap_or(0);

    let (mut available, mut claimable, mut seen, mut complete) = (0_i64, 0_i64, 0_i64, false);
    for page in 0..SCAN_MAX_PAGES {
        let rows = storage
            .admin_list_letters(AdminLetterQuery {
                status: Some(LetterStatus::Approved),
                risk_level: Some(RiskLevel::Normal),
                order: AdminListOrder::OldestFirst,
                page,
                page_size: SCAN_PAGE_SIZE,
                ..AdminLetterQuery::default()
            })
            .await
            .map_err(err)?;
        for row in &rows.rows {
            if row.letter.available_at <= now {
                available += 1;
                if row.letter.active_reply_count < i64::from(row.letter.max_replies) {
                    claimable += 1;
                }
            }
        }
        seen += i64::try_from(rows.rows.len()).unwrap_or(i64::MAX);
        if seen >= rows.total_filtered || rows.rows.is_empty() {
            complete = true;
            break;
        }
    }
    let pool = storage
        .find_available_reply_letters(
            PROBE_RESPONDER,
            now,
            settings.lease_duration_minutes,
            POOL_PROBE_MAX,
        )
        .await
        .map_err(err)?;
    let pool_len = i64::try_from(pool.len()).unwrap_or(i64::MAX);
    let active_claims =
        (complete && pool.len() < POOL_PROBE_MAX as usize).then(|| (claimable - pool_len).max(0));
    Ok(ResonanceStatus {
        schumann_harmonics: Harmonics {
            base_frequency_hz: BASE_FREQUENCY_HZ,
            seventh_harmonic_hz: SEVENTH_HARMONIC_HZ,
            default_max_replies: settings.default_max_replies,
            expanded_max_replies: settings.expanded_max_replies,
        },
        claiming_lease: ClaimingLease {
            lease_duration_minutes: settings.lease_duration_minutes,
            active_claims,
            expired_or_skipped_matches: None,
        },
        letter_pool: LetterPool {
            total_approved_letters: total_approved,
            available_now_letters: available,
            claimable_now_letters: claimable,
        },
        delivery: Delivery {
            delivery_delay_seconds: settings.delivery_delay_seconds,
        },
    })
}

// ───────────────────────────── inspect_moderation_queue ─────────────────────────────

/// JavaScript `Number(v)` for the JSON values a client can send.
fn js_number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Some(_) => f64::NAN,
    }
}

/// `clamp(floor(Number(limit)) || 10, 1, 50)`.
pub fn queue_limit(value: Option<&Value>) -> u32 {
    let n = js_number(value).floor();
    let n = if n.is_nan() || n == 0.0 { 10.0 } else { n };
    // Clamped to 1..=50, so the cast is exact.
    n.clamp(1.0, 50.0) as u32
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ModerationQueue {
    /// Items returned (not a total), v0.2.2 parity.
    pending_queue_count: usize,
    pending_letters: Vec<QueueLetter>,
    recent_moderation_events: Vec<ModerationEventDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueLetter {
    id: String,
    status: LetterStatus,
    risk_level: RiskLevel,
    created_at: String,
    desired_reply_type: ReplyType,
    /// `PEER` or `COUNSELOR` (the letter of someone aged 14 to 17, answered
    /// by counselors): the queue lists both pools.
    pool: Pool,
    #[serde(rename = "_count")]
    count: QueueCount,
}

#[derive(Debug, Serialize)]
struct QueueCount {
    replies: i64,
}

async fn moderation_queue(state: &AppState, limit: u32) -> Result<ModerationQueue, String> {
    let storage = state.storage.as_ref();
    // `status = PENDING OR risk IN (HIGH, BLOCKED, SENSITIVE)` in both pools
    // (an ADMIN-only tool: the HIGH letter of someone aged 14 to 17 is listed
    // too, marked with its pool), newest first: the newest `limit` of the
    // union are among the newest `limit` of each part.
    let parts = [
        (Some(LetterStatus::Pending), None),
        (None, Some(RiskLevel::High)),
        (None, Some(RiskLevel::Blocked)),
        (None, Some(RiskLevel::Sensitive)),
    ];
    let mut rows = Vec::new();
    for pool in [Pool::Peer, Pool::Counselor] {
        for (status, risk_level) in parts {
            let page = storage
                .admin_list_letters(AdminLetterQuery {
                    pool: Some(pool),
                    status,
                    risk_level,
                    page_size: limit,
                    ..AdminLetterQuery::default()
                })
                .await
                .map_err(|e| storage_message(&e))?;
            rows.extend(page.rows);
        }
    }
    rows.sort_by(|a, b| {
        b.letter
            .created_at
            .cmp(&a.letter.created_at)
            .then_with(|| b.letter.id.cmp(&a.letter.id))
    });
    rows.dedup_by(|a, b| a.letter.id == b.letter.id);
    rows.truncate(limit as usize);
    let pending_letters: Vec<QueueLetter> = rows
        .iter()
        .map(|row| QueueLetter {
            id: row.letter.id.clone(),
            status: row.letter.status,
            risk_level: row.letter.risk_level,
            created_at: rfc3339(row.letter.created_at),
            desired_reply_type: row.letter.desired_reply_type,
            pool: row.letter.pool,
            count: QueueCount {
                replies: row.total_reply_count,
            },
        })
        .collect();
    let events = storage
        .list_moderation_events(ModerationLogQuery {
            limit,
            ..ModerationLogQuery::default()
        })
        .await
        .map_err(|e| storage_message(&e))?;
    let recent_moderation_events = events
        .iter()
        .map(|event| {
            let mut dto = ModerationEventDto::from_event(event);
            if event.action == action::REPORTED {
                // The words of the person who reported, stored unmasked: staff
                // read them on the console, an AI agent on this endpoint not.
                dto.reason = None;
            }
            dto
        })
        .collect();
    Ok(ModerationQueue {
        pending_queue_count: pending_letters.len(),
        pending_letters,
        recent_moderation_events,
    })
}

// ───────────────────────────── diagnose_letter_pipeline ─────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Diagnosis {
    duration_ms: u64,
    processed_text: String,
    risk: RiskClassificationResult,
    anonymization: AnonymizationResult,
    emotion_tags: Vec<String>,
    situation_tags: Vec<String>,
    desired_reply_type: ReplyType,
    ai_mode: AiMode,
}

/// JavaScript `String(v || "")` for scalars.
fn js_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) if n.as_f64() != Some(0.0) => n.to_string(),
        Some(Value::Bool(true)) => "true".to_owned(),
        _ => String::new(),
    }
}

async fn diagnose(state: &AppState, args: &Value) -> Result<Diagnosis, String> {
    use hz_ai::offline::screen_risk_level;
    use hz_ai::pii_local::MaskKind;
    use hz_core::RiskLevel;
    use zeroize::Zeroize;

    let mut text = js_string(args.get("text")).trim().to_owned();
    if text.is_empty() {
        return Err("Missing required argument 'text'".to_owned());
    }
    let language = Some(js_string(args.get("language")))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "ko_KR".to_owned());
    let preferred_reply_type = args
        .get("preferredReplyType")
        .and_then(Value::as_str)
        .and_then(ReplyType::parse)
        .unwrap_or(ReplyType::Comfort);
    let started = Instant::now();
    // Never persisted, never logged: locally masked before any external AI call.
    let raw_screen = screen_risk_level(&text);
    let masked = crate::pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &text,
        &language,
        MaskKind::Letter,
    )
    .await;
    text.zeroize();
    let masked_screen = screen_risk_level(&masked.text);
    let input = ProcessLetterInput {
        text: masked.text.clone(),
        language: language.clone(),
        preferred_reply_type,
    };
    let mut result = if masked.external_ai_allowed {
        let mut res = state.ai.process_letter(input).await;
        res.processed_text =
            crate::pii::scrub_ai_output(&res.processed_text, &language, MaskKind::Letter);
        res
    } else {
        hz_ai::offline_processed_letter(&input, AiMode::OfflineFallback)
    };
    let mut final_risk = result
        .risk
        .level
        .combine_for_letter(masked.risk_hint.minimum_risk_level());
    for level in [raw_screen, masked_screen].into_iter().flatten() {
        final_risk = final_risk.combine_for_letter(level);
    }
    if final_risk != result.risk.level {
        result.risk.level = final_risk;
        result.risk.peer_safe = final_risk == RiskLevel::Normal;
    }
    result.anonymization.flagged_terms =
        crate::pii::merge_flagged_terms(masked.flagged_terms, result.anonymization.flagged_terms);
    Ok(Diagnosis {
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        processed_text: result.processed_text,
        risk: result.risk,
        anonymization: result.anonymization,
        emotion_tags: result.emotion_tags,
        situation_tags: result.situation_tags,
        desired_reply_type: result.desired_reply_type,
        ai_mode: result.ai_mode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_limit_follows_js_number_semantics() {
        assert_eq!(queue_limit(None), 10);
        assert_eq!(queue_limit(Some(&json!(5))), 5);
        assert_eq!(queue_limit(Some(&json!(5.9))), 5, "floored");
        assert_eq!(queue_limit(Some(&json!("7"))), 7);
        assert_eq!(queue_limit(Some(&json!(0))), 10);
        assert_eq!(queue_limit(Some(&json!(null))), 10);
        assert_eq!(queue_limit(Some(&json!("abc"))), 10);
        assert_eq!(queue_limit(Some(&json!(-3))), 1);
        assert_eq!(queue_limit(Some(&json!(500))), 50);
        assert_eq!(queue_limit(Some(&json!(true))), 1);
    }

    #[test]
    fn js_strings() {
        assert_eq!(js_string(Some(&json!("hi"))), "hi");
        assert_eq!(js_string(Some(&json!(42))), "42");
        assert_eq!(js_string(Some(&json!(0))), "");
        assert_eq!(js_string(Some(&json!(false))), "");
        assert_eq!(js_string(None), "");
    }

    #[test]
    fn catalogues() {
        let names: Vec<_> = tool_definitions()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                TOOL_GET_RUNTIME_SETTINGS,
                TOOL_QUERY_RESONANCE_STATUS,
                TOOL_INSPECT_MODERATION_QUEUE,
                TOOL_DIAGNOSE_LETTER_PIPELINE,
                TOOL_VERIFY_DATA_CONTRACT
            ]
        );
        assert!(
            tool_definitions()
                .iter()
                .all(|t| t["inputSchema"]["type"] == "object")
        );
        assert_eq!(resource_definitions().len(), 3);
        let result = tool_result("{}".into(), Some(true));
        assert_eq!(result["content"][0]["type"], "text");
        assert_eq!(result["isError"], true);
        assert!(tool_result("{}".into(), None).get("isError").is_none());
    }
}
