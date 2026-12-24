//! Requests from authorities (compliance plan P9): preservation requests,
//! provisions on a court-involved paper and the disclosure register.
//!
//! | route | what it does |
//! |---|---|
//! | `GET /api/v1/admin/requests` | the requests, the provisions, the chain check of the register, the live settings and the seal keys |
//! | `POST /api/v1/admin/requests/holds` | records a preservation request: opens nothing, stops the scheduled deletion of what it names |
//! | `POST /api/v1/admin/requests/holds/{id}/extend` | its one extension (`preservationExtensionDays`) |
//! | `POST /api/v1/admin/requests/holds/{id}/release` | ends it now |
//! | `POST /api/v1/admin/requests/provisions` | makes a provision: a bundle of sealed values with a signed manifest, and its register entry in the same transaction |
//! | `POST /api/v1/admin/requests/own-records` | the same for a person who asked for their own sealed records, named by the numbers "my records" shows them |
//! | `GET /api/v1/admin/requests/provisions/{id}` | one provision with its items |
//! | `POST /api/v1/admin/requests/provisions/{id}/receipt` | files the completion receipt (the second entry of the provision) |
//! | `PUT /api/v1/admin/requests/provisions/{id}/notice` | from when the person may see the provision, and the secrecy flag |
//! | `GET /api/v1/admin/requests/register` | the register entries, with the chain check |
//! | `GET /api/v1/admin/requests/report` | counts for the half-yearly report |
//!
//! **Guard**: every route takes [`Representative`] first: only the one ADMIN
//! account the server console marked (`hz-server staff representative
//! <loginId>`) passes; a MODERATOR and every other ADMIN get `403 FORBIDDEN`,
//! nobody signed in `401`. Storage checks the same again inside every write
//! transaction, so a mark taken away between the two refuses the write.
//!
//! **Nothing is opened here.** A provision carries the sealed origin records
//! and sealed copies exactly as the database holds them, and the text of a
//! named letter, reply or comment sealed for that bundle
//! ([`crate::origin::build_bundle_fn`]). The representative opens the bundle
//! offline in the key-PC app, with `hz-unseal open --bundle`. An
//! emergency request (Personal Information Protection Act, Art. 18(2)3) may
//! carry the text too: a rescue may need what a letter says. Only what the
//! request body names is read at all.
//!
//! **Nothing about a request reaches a user.** No user route reads these
//! tables, except "my records", which lists the provisions that are visible
//! to the person (`noticeFrom` reached, no secrecy flag). An emergency
//! provision is visible at once; putting that off needs a reason, which the
//! register keeps ([`hz_storage::DisclosureNotice`]).
//!
//! **A person's own records** (Art. 35 of the same act) leave in the same
//! sealed bundle: only the representative can open them, offline, and answers
//! the person from there. The person sees the provision at once.
//!
//! The scan of a paper is never uploaded: the representative files it offline
//! and gives its SHA-256. The bundle is not stored either; the answer to the
//! export is the only copy the server ever hands out (`Cache-Control:
//! no-store`), and the register keeps its SHA-256.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use hz_core::compliance::{
    DISCLOSURE_MAX_TARGETS, DISCLOSURE_NOTE_MAX, DISCLOSURE_TEXT_MAX, is_sha256_hex,
};
use hz_core::settings::FieldError;
use hz_core::{
    DisclosureGround, DisclosureItemKind, ErrorCode, HoldEnd, HoldTargetType, OriginTargetType,
    RegisterEntryKind,
};
use hz_storage::{
    DisclosureExport, DisclosureNotice, DisclosureTarget, HoldItem, NewDisclosure,
    NewPreservationHold, OwnRecordsRequest, StorageError,
};
use serde_json::Value;
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::common::ErrorBody;
use crate::api::requests::{
    CreatePreservationHoldRequest, CreateProvisionRequest, DisclosureCaseDto, DisclosureItemDto,
    HoldTargetDto, HoldTargetInput, PreservationHoldDto, ProvideOwnRecordsRequest,
    ProvisionDetailResponse, ProvisionResponse, ProvisionTargetDto, RecordReceiptRequest,
    RegisterEntryDto, RegisterItemDto, RegisterListResponse, RegisterPayloadDto, RegisterQuery,
    RegisterVerificationDto, RequestsLimits, RequestsOverviewResponse, RequestsReportQuery,
    RequestsReportResponse, RequestsSealKeys, RequestsSettings, UpdateNoticeRequest,
};
use crate::auth::Representative;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody, query_pairs};
use crate::routes::letters::query_u32;
use crate::state::AppState;

/// Requests and provisions listed by `GET /admin/requests` (newest first).
const OVERVIEW_LIMIT: u32 = 200;
/// Register entries per page: default and most.
const REGISTER_PAGE_DEFAULT: u32 = 200;
const REGISTER_PAGE_MAX: u32 = 1000;
/// Longest period one report covers (days): a little more than a year.
const REPORT_MAX_DAYS: i64 = 400;

/// `staff_access_log.target_kind` of the routes here.
const TARGET_HOLD: &str = "PRESERVATION_HOLD";
const TARGET_CASE: &str = "DISCLOSURE_CASE";
const TARGET_REGISTER: &str = "DISCLOSURE_REGISTER";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/requests", get(overview))
        .route("/api/v1/admin/requests/holds", post(create_hold))
        .route(
            "/api/v1/admin/requests/holds/{id}/extend",
            post(extend_hold),
        )
        .route(
            "/api/v1/admin/requests/holds/{id}/release",
            post(release_hold),
        )
        .route("/api/v1/admin/requests/provisions", post(create_provision))
        .route(
            "/api/v1/admin/requests/own-records",
            post(provide_own_records),
        )
        .route("/api/v1/admin/requests/provisions/{id}", get(provision))
        .route(
            "/api/v1/admin/requests/provisions/{id}/receipt",
            post(record_receipt),
        )
        .route(
            "/api/v1/admin/requests/provisions/{id}/notice",
            put(update_notice),
        )
        .route("/api/v1/admin/requests/register", get(register))
        .route("/api/v1/admin/requests/report", get(report))
}

// ───────────────────────────── helpers ─────────────────────────────

/// A storage refusal as the API answers it. A second extension, a request
/// that already ended and a second receipt are `409 CONFLICT` with a field
/// that says which (`hold`: `already_extended` | `ended`; `receipt`:
/// `exists`), so the screen can say it in words.
fn request_error(error: StorageError) -> ApiError {
    let reason = match &error {
        StorageError::Conflict(what) => match what.as_str() {
            "preservation_holds.extended_at" => Some(("hold", "already_extended")),
            "preservation_holds.released_at" => Some(("hold", "ended")),
            "disclosure_cases.receipt_sha256" => Some(("receipt", "exists")),
            _ => None,
        },
        _ => None,
    };
    match reason {
        Some((field, code)) => {
            ApiError::with_fields(ErrorCode::Conflict, vec![FieldError::new(field, code)])
        }
        None => error.into(),
    }
}

/// Optional RFC 3339 time; blank means none, anything else is `datetime`.
fn opt_datetime(f: &mut Fields<'_>, key: &str) -> Option<DateTime<Utc>> {
    let raw = f.opt_string(key)?;
    if raw.is_empty() {
        return None;
    }
    match DateTime::parse_from_rfc3339(&raw) {
        Ok(at) => Some(at.with_timezone(&Utc)),
        Err(_) => {
            f.push(key, "datetime");
            None
        }
    }
}

/// A SHA-256 as 64 hexadecimal digits (returned lowercase). Missing when
/// `required` is `required`; anything that is not a digest is `sha256`.
fn sha256_field(f: &mut Fields<'_>, key: &str, required: bool) -> Option<String> {
    let raw = f.opt_string(key).unwrap_or_default();
    if f.raw(key).is_some_and(|value| !value.is_string()) {
        // `opt_string` already said `type`.
        return None;
    }
    if raw.is_empty() {
        if required {
            f.push(key, "required");
        }
        return None;
    }
    let digest = raw.to_ascii_lowercase();
    if is_sha256_hex(&digest) {
        Some(digest)
    } else {
        f.push(key, "sha256");
        None
    }
}

/// One line as a paper states it: required, at most
/// [`DISCLOSURE_TEXT_MAX`] (storage checks the rest).
fn line_field(f: &mut Fields<'_>, key: &str) -> Option<String> {
    f.string_len(key, 1, DISCLOSURE_TEXT_MAX)
}

fn note_field(f: &mut Fields<'_>, key: &str) -> Option<String> {
    f.opt_string_len(key, 0, DISCLOSURE_NOTE_MAX)
        .filter(|note| !note.is_empty())
}

/// The entries of `targets` as JSON objects, with their field prefix
/// (`targets[<n>]`). Missing or empty is `required`, a non-array `type`, more
/// than [`DISCLOSURE_MAX_TARGETS`] `too_many`.
fn target_objects<'a>(f: &mut Fields<'a>) -> Vec<(String, &'a serde_json::Map<String, Value>)> {
    let Some(value) = f.raw("targets") else {
        f.push("targets", "required");
        return Vec::new();
    };
    let Some(list) = value.as_array() else {
        f.push("targets", "type");
        return Vec::new();
    };
    if list.is_empty() {
        f.push("targets", "required");
        return Vec::new();
    }
    if list.len() > DISCLOSURE_MAX_TARGETS {
        f.push("targets", "too_many");
        return Vec::new();
    }
    let mut objects = Vec::with_capacity(list.len());
    for (index, entry) in list.iter().enumerate() {
        let field = format!("targets[{index}]");
        match entry.as_object() {
            Some(object) => objects.push((field, object)),
            None => f.push(&field, "type"),
        }
    }
    objects
}

/// `targetType` (through `parse`) and `targetId` of one target object.
fn target_identity<T>(
    f: &mut Fields<'_>,
    field: &str,
    object: &serde_json::Map<String, Value>,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<(T, String)> {
    let type_field = format!("{field}.targetType");
    let target_type = match object.get("targetType") {
        Some(Value::String(raw)) => {
            let parsed = parse(raw.trim());
            if parsed.is_none() {
                f.push(&type_field, "enum");
            }
            parsed
        }
        _ => {
            f.push(&type_field, "type");
            None
        }
    };
    let id_field = format!("{field}.targetId");
    let target_id = match object.get("targetId") {
        Some(Value::String(raw)) if !raw.trim().is_empty() => Some(raw.trim().to_owned()),
        Some(Value::String(_)) => {
            f.push(&id_field, "required");
            None
        }
        _ => {
            f.push(&id_field, "type");
            None
        }
    };
    Some((target_type?, target_id?))
}

/// An optional boolean of a target object (absent or `null`: `false`).
fn target_flag(
    f: &mut Fields<'_>,
    field: &str,
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> bool {
    match object.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => {
            f.push(&format!("{field}.{key}"), "type");
            false
        }
    }
}

/// Walks the whole register and checks its chain (reads only).
async fn verification_dto(state: &AppState) -> ApiResult<RegisterVerificationDto> {
    let verification = state.storage.verify_disclosure_register().await?;
    if !verification.ok() {
        // No content of the entry: its position and what is wrong only.
        tracing::error!(
            fault_seq = verification.fault_seq.unwrap_or_default(),
            fault = verification.fault.as_deref().unwrap_or("-"),
            "the disclosure register does not verify"
        );
    }
    Ok(RegisterVerificationDto::from_verification(&verification))
}

// ───────────────────────────── overview ─────────────────────────────

#[utoipa::path(
    get,
    path = "/api/v1/admin/requests",
    tag = "admin",
    operation_id = "getRequestsOverview",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Preservation requests and provisions (newest first), the chain check of the register, the live settings and the seal keys. No sealed value and no text of any letter", body = RequestsOverviewResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's: a MODERATOR and every other ADMIN)", body = ErrorBody)
    )
)]
pub async fn overview(
    Representative(_representative): Representative,
    State(state): State<AppState>,
) -> ApiResult<Json<RequestsOverviewResponse>> {
    let now = state.now();
    let settings = state.settings();
    let (holds, cases) = tokio::try_join!(
        state.storage.list_preservation_holds(OVERVIEW_LIMIT),
        state.storage.list_disclosure_cases(OVERVIEW_LIMIT),
    )?;
    let register = verification_dto(&state).await?;
    Ok(Json(RequestsOverviewResponse {
        holds: holds.iter().map(PreservationHoldDto::from_hold).collect(),
        provisions: cases
            .iter()
            .map(|case| DisclosureCaseDto::from_case(case, now))
            .collect(),
        register,
        settings: RequestsSettings {
            preservation_hold_days: settings.preservation_hold_days,
            preservation_extension_days: settings.preservation_extension_days,
        },
        limits: RequestsLimits::default(),
        seal: state.seal.as_ref().map(|seal| RequestsSealKeys {
            signer_fingerprint: seal.signer_fingerprint().to_owned(),
            recipient_fingerprints: seal.recipient_fingerprints(),
        }),
    }))
}

// ───────────────────────────── preservation requests ─────────────────────────────

#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/holds",
    tag = "admin",
    operation_id = "createPreservationHold",
    request_body = CreatePreservationHoldRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "The preservation request, recorded with its register entry. It opens nothing: until it ends (after the live `preservationHoldDays` from `receivedAt`, or released), the scheduled deletion skips what it names and a letter, reply or comment deleted meanwhile leaves a sealed copy", body = PreservationHoldDto),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`agency`, `documentNumber`: `type`, `length_1_200`, `control_characters`; `requestSha256`: `required`, `sha256`; `note`: `length_0_1000`, `control_characters`; `receivedAt`: `datetime`, `future`; `targets`: `required`, `type`, `too_many`; `targets[n]`: `type`, `invalid_id`, `duplicate`, `not_found`; `targets[n].targetType`: `type`, `enum`; `targets[n].targetId`: `type`, `required`)", body = ErrorBody)
    )
)]
pub async fn create_hold(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<(StatusCode, Json<PreservationHoldDto>)> {
    let JsonBody(body) = body?;
    let now = state.now();
    let mut f = Fields::new(&body);
    let agency = line_field(&mut f, "agency");
    let document_number = line_field(&mut f, "documentNumber");
    let request_sha256 = sha256_field(&mut f, "requestSha256", true);
    let note = note_field(&mut f, "note");
    let received_at = opt_datetime(&mut f, "receivedAt");
    if received_at.is_some_and(|at| at > now) {
        f.push("receivedAt", "future");
    }
    let mut targets = Vec::new();
    for (field, object) in target_objects(&mut f) {
        if let Some((target_type, target_id)) =
            target_identity(&mut f, &field, object, HoldTargetType::parse)
        {
            targets.push(HoldItem::new(target_type, target_id));
        }
    }
    f.finish()?;
    let (Some(agency), Some(document_number)) = (agency, document_number) else {
        return Err(ApiError::bad_request());
    };
    let hold = state
        .storage
        .create_preservation_hold(
            NewPreservationHold {
                agency,
                document_number,
                request_sha256,
                note,
                received_at: received_at.unwrap_or(now),
                hold_days: state.settings().preservation_hold_days,
                targets,
                actor: representative.register_actor(),
            },
            now,
        )
        .await
        .map_err(request_error)?;
    tracked.set_target(TARGET_HOLD, Some(&hold.id), None);
    tracing::info!(
        hold = %hold.id,
        targets = hold.items.len(),
        by = %representative.account_id,
        "preservation request recorded"
    );
    Ok((
        StatusCode::CREATED,
        Json(PreservationHoldDto::from_hold(&hold)),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/holds/{id}/extend",
    tag = "admin",
    operation_id = "extendPreservationHold",
    params(("id" = String, Path, description = "Preservation request id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The request after its one extension: `expiresAt` moved the live `preservationExtensionDays` later, with a register entry", body = PreservationHoldDto),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (`hold`: `already_extended`, a request is extended once only; `ended`, it already ended)", body = ErrorBody)
    )
)]
pub async fn extend_hold(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<PreservationHoldDto>> {
    tracked.set_target(TARGET_HOLD, Some(&id), None);
    let hold = state
        .storage
        .extend_preservation_hold(
            &id,
            state.settings().preservation_extension_days,
            &representative.register_actor(),
            state.now(),
        )
        .await
        .map_err(request_error)?;
    tracing::info!(hold = %hold.id, by = %representative.account_id, "preservation request extended");
    Ok(Json(PreservationHoldDto::from_hold(&hold)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/holds/{id}/release",
    tag = "admin",
    operation_id = "releasePreservationHold",
    params(("id" = String, Path, description = "Preservation request id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The request, ended now (`end`: `RELEASED`) with a register entry. The sealed copies kept only because of it are deleted unless another active request names them; everything else it named follows its ordinary retention again", body = PreservationHoldDto),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (`hold`: `ended`, it already ended)", body = ErrorBody)
    )
)]
pub async fn release_hold(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<PreservationHoldDto>> {
    tracked.set_target(TARGET_HOLD, Some(&id), None);
    let hold = state
        .storage
        .release_preservation_hold(&id, &representative.register_actor(), state.now())
        .await
        .map_err(request_error)?;
    tracing::info!(hold = %hold.id, by = %representative.account_id, "preservation request released");
    Ok(Json(PreservationHoldDto::from_hold(&hold)))
}

// ───────────────────────────── provisions ─────────────────────────────

#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/provisions",
    tag = "admin",
    operation_id = "createProvision",
    request_body = CreateProvisionRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "The provision, its items, its register entry (written in the same transaction as the bundle) and the bundle file, this once (`Cache-Control: no-store`). The bundle holds sealed values and a manifest the server signed; nothing in it was opened and the server keeps no copy", body = ProvisionResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 409, description = "CONFLICT (`seal`: `not_configured`, this server has no seal keys, so nothing is sealed and nothing can be provided)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`ground`: `type`, `enum`, `no_export` for `PRESERVATION`; `agency`, `documentNumber`: `type`, `length_1_200`, `control_characters`; `requestSha256`: `required` unless the ground is `EMERGENCY`, `sha256`; `periodFrom`, `periodTo`, `noticeFrom`: `datetime`; `period`: `inverted`; `note`: `length_0_1000`, `control_characters`; `noticeReason`: `length_0_1000`, `control_characters`, `required` when an `EMERGENCY` provision is not to be visible at once; `secrecy`: `type`; `targets`: `required`, `type`, `too_many`; `targets[n]`: `type`, `invalid_id`, `duplicate`, `nothing_selected`, `origin_unavailable` (no sealed origin record), `text_unavailable` (neither the text nor a sealed copy exists), `outside_period`; `targets[n].targetType`: `type`, `enum`; `targets[n].targetId`: `type`, `required`; `targets[n].origin`, `targets[n].text`: `type`; `bundle`: `build_failed`, `invalid`). Nothing is exported and nothing is recorded", body = ErrorBody)
    )
)]
pub async fn create_provision(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<impl IntoResponse> {
    let JsonBody(body) = body?;
    let now = state.now();
    let mut f = Fields::new(&body);
    let ground = f.enum_value("ground", DisclosureGround::parse);
    if ground.is_some_and(|ground| !ground.allows_export() || ground.is_subject_request()) {
        // A preservation request opens nothing and exports nothing; a
        // person's own records are named by their numbers, not by targets.
        f.push("ground", "no_export");
    }
    let emergency = ground == Some(DisclosureGround::Emergency);
    let agency = line_field(&mut f, "agency");
    let document_number = line_field(&mut f, "documentNumber");
    // An emergency request may come by telephone first; every other ground
    // is a paper, whose scan the representative files.
    let request_sha256 = sha256_field(&mut f, "requestSha256", ground.is_some() && !emergency);
    let period_from = opt_datetime(&mut f, "periodFrom");
    let period_to = opt_datetime(&mut f, "periodTo");
    if let (Some(from), Some(to)) = (period_from, period_to)
        && to < from
    {
        f.push("period", "inverted");
    }
    let note = note_field(&mut f, "note");
    let notice_from = opt_datetime(&mut f, "noticeFrom");
    let notice_reason = note_field(&mut f, "noticeReason");
    let secrecy = f.opt_bool("secrecy").unwrap_or(false);
    let mut targets = Vec::new();
    for (field, object) in target_objects(&mut f) {
        let identity = target_identity(&mut f, &field, object, OriginTargetType::parse);
        let origin = target_flag(&mut f, &field, object, "origin");
        let text = target_flag(&mut f, &field, object, "text");
        if let Some((target_type, target_id)) = identity {
            if !origin && !text {
                f.push(&field, "nothing_selected");
            }
            targets.push(DisclosureTarget {
                target_type,
                target_id,
                origin,
                text,
            });
        }
    }
    f.finish()?;
    let (Some(ground), Some(agency), Some(document_number)) = (ground, agency, document_number)
    else {
        return Err(ApiError::bad_request());
    };
    seal_configured(&state)?;
    let export = state
        .storage
        .export_disclosure(
            NewDisclosure {
                ground,
                agency,
                document_number,
                request_sha256,
                period_from,
                period_to,
                note,
                targets,
                notice: DisclosureNotice {
                    from: notice_from,
                    secrecy,
                    reason: notice_reason,
                },
                actor: representative.register_actor(),
            },
            crate::origin::build_bundle_fn(state.seal.clone()),
            now,
        )
        .await
        .map_err(request_error)?;
    Ok(provision_response(
        &export,
        &tracked,
        &representative.account_id,
        now,
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/own-records",
    tag = "admin",
    operation_id = "provideOwnRecords",
    request_body = ProvideOwnRecordsRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "The provision (`ground`: `SUBJECT_REQUEST`, `agency`: `SELF`), its items, its register entry and the bundle file, this once (`Cache-Control: no-store`), exactly as for a provision to an authority. The person sees it in \"my records\" at once", body = ProvisionResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 409, description = "CONFLICT (`seal`: `not_configured`)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`records`: `required`, `type`, `too_many`; `records[n]`: `type`, `invalid_id`, `not_found`, `other_person` (it is not the record of the person the first number belongs to), `origin_unavailable`; `includeText`: `type`; `documentNumber`: `type`, `length_1_200`, `control_characters`; `requestSha256`: `required`, `sha256`; `note`: `length_0_1000`, `control_characters`; `bundle`: `build_failed`, `invalid`). Nothing is exported and nothing is recorded", body = ErrorBody)
    )
)]
pub async fn provide_own_records(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<impl IntoResponse> {
    let JsonBody(body) = body?;
    let now = state.now();
    let mut f = Fields::new(&body);
    let record_ids = record_numbers(&mut f);
    let include_text = f.opt_bool("includeText").unwrap_or(false);
    let document_number = line_field(&mut f, "documentNumber");
    let request_sha256 = sha256_field(&mut f, "requestSha256", true);
    let note = note_field(&mut f, "note");
    f.finish()?;
    let (Some(document_number), Some(request_sha256)) = (document_number, request_sha256) else {
        return Err(ApiError::bad_request());
    };
    seal_configured(&state)?;
    let export = state
        .storage
        .export_own_records(
            OwnRecordsRequest {
                record_ids,
                include_text,
                document_number,
                request_sha256,
                note,
                actor: representative.register_actor(),
            },
            crate::origin::build_bundle_fn(state.seal.clone()),
            now,
        )
        .await
        .map_err(request_error)?;
    Ok(provision_response(
        &export,
        &tracked,
        &representative.account_id,
        now,
    ))
}

/// Development only: without keys no origin was ever sealed and no text can
/// be, so there is nothing a bundle could carry.
fn seal_configured(state: &AppState) -> ApiResult<()> {
    if state.seal.is_none() {
        return Err(ApiError::with_fields(
            ErrorCode::Conflict,
            vec![FieldError::new("seal", "not_configured")],
        ));
    }
    Ok(())
}

/// `records` as strings. Missing or empty is `required`, a non-array `type`,
/// more than [`DISCLOSURE_MAX_TARGETS`] `too_many`.
fn record_numbers(f: &mut Fields<'_>) -> Vec<String> {
    let Some(value) = f.raw("records") else {
        f.push("records", "required");
        return Vec::new();
    };
    let Some(list) = value.as_array() else {
        f.push("records", "type");
        return Vec::new();
    };
    if list.is_empty() || list.len() > DISCLOSURE_MAX_TARGETS {
        let code = if list.is_empty() {
            "required"
        } else {
            "too_many"
        };
        f.push("records", code);
        return Vec::new();
    }
    let mut numbers = Vec::with_capacity(list.len());
    for (index, entry) in list.iter().enumerate() {
        match entry.as_str().map(str::trim) {
            Some(number) => numbers.push(number.to_owned()),
            None => f.push(&format!("records[{index}]"), "type"),
        }
    }
    numbers
}

/// The answer to an export: what was recorded and the bundle, this once.
fn provision_response(
    export: &DisclosureExport,
    tracked: &TrackedAccess,
    account_id: &str,
    now: DateTime<Utc>,
) -> axum::response::Response {
    tracked.set_target(TARGET_CASE, Some(&export.case.id), None);
    // Ids, counts and the ground only: never the agency's text or a digest
    // that would tie a log line to a person.
    tracing::info!(
        case = %export.case.id,
        ground = export.case.ground.as_str(),
        items = export.items.len(),
        register_seq = export.entry.seq,
        by = %account_id,
        "provision made: a sealed bundle left the server"
    );
    let response = ProvisionResponse {
        provision: DisclosureCaseDto::from_case(&export.case, now),
        items: export
            .items
            .iter()
            .map(DisclosureItemDto::from_item)
            .collect(),
        entry: RegisterEntryDto::from_entry(&export.entry),
        bundle_file_name: format!("46hz-bundle-{}.json", export.case.id),
        bundle_base64: base64::engine::general_purpose::STANDARD.encode(&export.bundle),
    };
    let mut response = (
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(response),
    )
        .into_response();
    // Committed and registered: this answer is the only copy of the bundle,
    // so a failing access-log write must not swallow it.
    response
        .extensions_mut()
        .insert(crate::access_log::CommittedRecord);
    response
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/requests/provisions/{id}",
    tag = "admin",
    operation_id = "getProvision",
    params(("id" = String, Path, description = "Provision id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "One provision and its items (which sealed values left; never a value, and never the bundle again)", body = ProvisionDetailResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody)
    )
)]
pub async fn provision(
    Representative(_representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ProvisionDetailResponse>> {
    tracked.set_target(TARGET_CASE, Some(&id), None);
    let detail = state
        .storage
        .get_disclosure_case(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(ProvisionDetailResponse {
        provision: DisclosureCaseDto::from_case(&detail.case, state.now()),
        items: detail
            .items
            .iter()
            .map(DisclosureItemDto::from_item)
            .collect(),
        notice_reason: detail.notice_reason,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/provisions/{id}/receipt",
    tag = "admin",
    operation_id = "recordProvisionReceipt",
    params(("id" = String, Path, description = "Provision id")),
    request_body = RecordReceiptRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The provision with its completion receipt filed (the SHA-256 of the scan; the scan stays offline): the second register entry of the provision", body = DisclosureCaseDto),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (`receipt`: `exists`, a receipt was already filed)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`receiptSha256`: `type`, `required`, `sha256`)", body = ErrorBody)
    )
)]
pub async fn record_receipt(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<DisclosureCaseDto>> {
    tracked.set_target(TARGET_CASE, Some(&id), None);
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let receipt_sha256 = sha256_field(&mut f, "receiptSha256", true);
    f.finish()?;
    let Some(receipt_sha256) = receipt_sha256 else {
        return Err(ApiError::bad_request());
    };
    let now = state.now();
    let case = state
        .storage
        .record_disclosure_receipt(&id, &receipt_sha256, &representative.register_actor(), now)
        .await
        .map_err(request_error)?;
    tracing::info!(case = %case.id, by = %representative.account_id, "completion receipt filed");
    Ok(Json(DisclosureCaseDto::from_case(&case, now)))
}

#[utoipa::path(
    put,
    path = "/api/v1/admin/requests/provisions/{id}/notice",
    tag = "admin",
    operation_id = "updateProvisionNotice",
    params(("id" = String, Path, description = "Provision id")),
    request_body = UpdateNoticeRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The provision with its new notice state (from when the person sees it in \"my records\"; hidden while `secrecy` is set or no date is; an `EMERGENCY` provision without a date, secrecy and a reason is visible from now on), with a register entry", body = DisclosureCaseDto),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`noticeFrom`: `type`, `datetime`; `noticeReason`: `type`, `length_0_1000`, `control_characters`, `required` to hide an `EMERGENCY` provision; `secrecy`: `type`, also when it is missing)", body = ErrorBody)
    )
)]
pub async fn update_notice(
    Representative(representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
    body: Result<JsonBody, ApiError>,
) -> ApiResult<Json<DisclosureCaseDto>> {
    tracked.set_target(TARGET_CASE, Some(&id), None);
    let JsonBody(body) = body?;
    let mut f = Fields::new(&body);
    let notice_from = opt_datetime(&mut f, "noticeFrom");
    let reason = note_field(&mut f, "noticeReason");
    // The whole notice state is sent: a missing flag is not read as "no
    // secrecy", which would show a provision by accident.
    if !f.has("secrecy") {
        f.push("secrecy", "type");
    }
    let secrecy = f.opt_bool("secrecy");
    f.finish()?;
    let Some(secrecy) = secrecy else {
        return Err(ApiError::bad_request());
    };
    let now = state.now();
    let case = state
        .storage
        .update_disclosure_notice(
            &id,
            DisclosureNotice {
                from: notice_from,
                secrecy,
                reason,
            },
            &representative.register_actor(),
            now,
        )
        .await
        .map_err(request_error)?;
    tracing::info!(case = %case.id, by = %representative.account_id, "provision notice changed");
    Ok(Json(DisclosureCaseDto::from_case(&case, now)))
}

// ───────────────────────────── the register ─────────────────────────────

#[utoipa::path(
    get,
    path = "/api/v1/admin/requests/register",
    tag = "admin",
    operation_id = "listRegisterEntries",
    params(RegisterQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Register entries after `afterSeq`, oldest first, and the chain check of the whole register made for this answer", body = RegisterListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`afterSeq`: `type`, `range`; `limit`: `type`, `range_1_1000`)", body = ErrorBody)
    )
)]
pub async fn register(
    Representative(_representative): Representative,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    uri: Uri,
) -> ApiResult<Json<RegisterListResponse>> {
    tracked.set_target(TARGET_REGISTER, None, None);
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let after_seq = after_seq_param(&pairs, &mut errors);
    let limit = query_u32(
        &pairs,
        "limit",
        REGISTER_PAGE_DEFAULT,
        (1, REGISTER_PAGE_MAX),
        &mut errors,
    );
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let entries = state
        .storage
        .list_register_entries(after_seq, limit)
        .await?;
    let verification = verification_dto(&state).await?;
    // A full page may have more behind it; the last page answers `null`.
    let next_after_seq = entries
        .last()
        .filter(|_| u32::try_from(entries.len()).is_ok_and(|n| n >= limit))
        .map(|entry| entry.seq);
    Ok(Json(RegisterListResponse {
        items: entries.iter().map(RegisterEntryDto::from_entry).collect(),
        next_after_seq,
        verification,
    }))
}

/// `afterSeq`: absent or blank is 0; a non-integer is `type`, a negative one
/// `range`.
fn after_seq_param(pairs: &BTreeMap<String, String>, errors: &mut Vec<FieldError>) -> i64 {
    let Some(raw) = pairs
        .get("afterSeq")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        return 0;
    };
    match raw.parse::<i64>() {
        Ok(seq) if seq >= 0 => seq,
        Ok(_) => {
            errors.push(FieldError::new("afterSeq", "range"));
            0
        }
        Err(_) => {
            errors.push(FieldError::new("afterSeq", "type"));
            0
        }
    }
}

// ───────────────────────────── report ─────────────────────────────

#[utoipa::path(
    get,
    path = "/api/v1/admin/requests/report",
    tag = "admin",
    operation_id = "getRequestsReport",
    params(RequestsReportQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Counts over `[from, to)` for the half-yearly report: register entries per kind, provisions per ground, items per kind, how many people, preservation requests. No id and no content of any request", body = RequestsReportResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (every account but the representative's)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`from`, `to`: `required`, `datetime`; `period`: `inverted`, `too_long` for more than 400 days)", body = ErrorBody)
    )
)]
pub async fn report(
    Representative(_representative): Representative,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<RequestsReportResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let from = report_time(&pairs, "from", &mut errors);
    let to = report_time(&pairs, "to", &mut errors);
    if let (Some(from), Some(to)) = (from, to) {
        if to <= from {
            errors.push(FieldError::new("period", "inverted"));
        } else if (to - from).num_days() > REPORT_MAX_DAYS {
            errors.push(FieldError::new("period", "too_long"));
        }
    }
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let (Some(from), Some(to)) = (from, to) else {
        return Err(ApiError::bad_request());
    };
    let report = state.storage.disclosure_report(from, to).await?;
    Ok(Json(RequestsReportResponse::from_report(&report)))
}

fn report_time(
    pairs: &BTreeMap<String, String>,
    key: &str,
    errors: &mut Vec<FieldError>,
) -> Option<DateTime<Utc>> {
    let Some(raw) = pairs
        .get(key)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        errors.push(FieldError::new(key, "required"));
        return None;
    };
    match DateTime::parse_from_rfc3339(raw) {
        Ok(at) => Some(at.with_timezone(&Utc)),
        Err(_) => {
            errors.push(FieldError::new(key, "datetime"));
            None
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        overview,
        create_hold,
        extend_hold,
        release_hold,
        create_provision,
        provide_own_records,
        provision,
        record_receipt,
        update_notice,
        register,
        report
    ),
    components(schemas(
        RequestsOverviewResponse,
        RequestsSettings,
        RequestsLimits,
        RequestsSealKeys,
        PreservationHoldDto,
        HoldTargetDto,
        HoldTargetInput,
        CreatePreservationHoldRequest,
        CreateProvisionRequest,
        ProvideOwnRecordsRequest,
        ProvisionTargetDto,
        ProvisionResponse,
        ProvisionDetailResponse,
        DisclosureCaseDto,
        DisclosureItemDto,
        RecordReceiptRequest,
        UpdateNoticeRequest,
        RegisterListResponse,
        RegisterEntryDto,
        RegisterPayloadDto,
        RegisterItemDto,
        RegisterVerificationDto,
        RequestsReportResponse,
        DisclosureGround,
        DisclosureItemKind,
        HoldTargetType,
        HoldEnd,
        RegisterEntryKind
    ))
)]
pub struct RequestsApi;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fields_of(error: ApiError) -> Vec<(String, String)> {
        error
            .fields
            .into_iter()
            .map(|field| (field.field, field.code))
            .collect()
    }

    fn pair(field: &str, code: &str) -> (String, String) {
        (field.to_owned(), code.to_owned())
    }

    #[test]
    fn storage_conflicts_say_which_rule_refused() {
        for (what, field, code) in [
            ("preservation_holds.extended_at", "hold", "already_extended"),
            ("preservation_holds.released_at", "hold", "ended"),
            ("disclosure_cases.receipt_sha256", "receipt", "exists"),
        ] {
            let error = request_error(StorageError::Conflict(what.into()));
            assert_eq!(error.code, ErrorCode::Conflict, "{what}");
            assert_eq!(fields_of(error), vec![pair(field, code)], "{what}");
        }
        let other = request_error(StorageError::Conflict("something.else".into()));
        assert_eq!(other.code, ErrorCode::Conflict);
        assert!(other.fields.is_empty());
        assert_eq!(
            request_error(StorageError::Forbidden).code,
            ErrorCode::Forbidden
        );
        assert_eq!(
            fields_of(request_error(StorageError::validation(
                "targets[0]",
                "emergency_no_text"
            ))),
            vec![pair("targets[0]", "emergency_no_text")]
        );
    }

    #[test]
    fn digests_times_and_lines_are_read_with_the_field_vocabulary() {
        let digest = "AB".repeat(32);
        let body = json!({
            "good": format!("  {digest} "),
            "short": "abc",
            "number": 7,
            "blank": "  ",
            "at": "2026-11-16T12:00:00+09:00",
            "notATime": "yesterday",
            "line": "서울중앙지방검찰청",
            "long": "가".repeat(DISCLOSURE_TEXT_MAX + 1),
            "note": "  ",
        });
        let body = body.as_object().unwrap();
        let mut f = Fields::new(body);
        assert_eq!(
            sha256_field(&mut f, "good", true),
            Some(digest.to_ascii_lowercase()),
            "trimmed and lowercased"
        );
        assert_eq!(sha256_field(&mut f, "absent", false), None);
        assert_eq!(sha256_field(&mut f, "blank", false), None);
        assert_eq!(
            opt_datetime(&mut f, "at")
                .map(crate::api::rfc3339)
                .as_deref(),
            Some("2026-11-16T03:00:00.000Z")
        );
        assert_eq!(opt_datetime(&mut f, "absent"), None);
        assert_eq!(opt_datetime(&mut f, "blank"), None);
        assert_eq!(
            line_field(&mut f, "line").as_deref(),
            Some("서울중앙지방검찰청")
        );
        assert_eq!(note_field(&mut f, "note"), None, "a blank note is none");
        assert!(!f.has_errors());

        assert_eq!(sha256_field(&mut f, "short", true), None);
        assert_eq!(sha256_field(&mut f, "number", true), None);
        assert_eq!(sha256_field(&mut f, "absent", true), None);
        assert_eq!(sha256_field(&mut f, "blank", true), None);
        assert_eq!(opt_datetime(&mut f, "notATime"), None);
        assert_eq!(line_field(&mut f, "long"), None);
        assert_eq!(line_field(&mut f, "absent"), None);
        assert_eq!(
            fields_of(f.finish().unwrap_err()),
            vec![
                pair("short", "sha256"),
                pair("number", "type"),
                pair("absent", "required"),
                pair("blank", "required"),
                pair("notATime", "datetime"),
                pair("long", "length_1_200"),
                pair("absent", "type"),
            ]
        );
    }

    #[test]
    fn targets_are_read_one_by_one_with_their_position() {
        let body = json!({
            "targets": [
                {"targetType": "LETTER", "targetId": " letter-1 ", "origin": true},
                {"targetType": "USER", "targetId": "user-1"},
                "letter-2",
                {"targetType": "letter", "targetId": ""},
                {"targetId": 5, "text": "yes"},
            ]
        });
        let body = body.as_object().unwrap();
        let mut f = Fields::new(body);
        let objects = target_objects(&mut f);
        assert_eq!(
            objects
                .iter()
                .map(|(field, _)| field.as_str())
                .collect::<Vec<_>>(),
            ["targets[0]", "targets[1]", "targets[3]", "targets[4]"]
        );
        let (field, first) = &objects[0];
        assert_eq!(
            target_identity(&mut f, field, first, OriginTargetType::parse),
            Some((OriginTargetType::Letter, "letter-1".to_owned()))
        );
        assert!(target_flag(&mut f, field, first, "origin"));
        assert!(
            !target_flag(&mut f, field, first, "text"),
            "absent is false"
        );
        let (field, user) = &objects[1];
        // A preservation request may name a person; a provision may not.
        assert_eq!(
            target_identity(&mut f, field, user, HoldTargetType::parse),
            Some((HoldTargetType::User, "user-1".to_owned()))
        );
        assert_eq!(
            target_identity(&mut f, field, user, OriginTargetType::parse),
            None
        );
        let (field, odd) = &objects[2];
        assert_eq!(
            target_identity(&mut f, field, odd, OriginTargetType::parse),
            None
        );
        let (field, typeless) = &objects[3];
        assert_eq!(
            target_identity(&mut f, field, typeless, OriginTargetType::parse),
            None
        );
        assert!(!target_flag(&mut f, field, typeless, "text"));
        assert_eq!(
            fields_of(f.finish().unwrap_err()),
            vec![
                pair("targets[2]", "type"),
                pair("targets[1].targetType", "enum"),
                pair("targets[3].targetType", "enum"),
                pair("targets[3].targetId", "required"),
                pair("targets[4].targetType", "type"),
                pair("targets[4].targetId", "type"),
                pair("targets[4].text", "type"),
            ]
        );

        for (body, code) in [
            (json!({}), "required"),
            (json!({"targets": []}), "required"),
            (json!({"targets": "letter-1"}), "type"),
            (
                json!({"targets": vec![json!({}); DISCLOSURE_MAX_TARGETS + 1]}),
                "too_many",
            ),
        ] {
            let body = body.as_object().unwrap();
            let mut f = Fields::new(body);
            assert!(target_objects(&mut f).is_empty());
            assert_eq!(
                fields_of(f.finish().unwrap_err()),
                vec![pair("targets", code)]
            );
        }
    }

    #[test]
    fn query_parameters_of_the_register_and_the_report() {
        let pairs = query_pairs(Some("afterSeq=12&from=2026-01-01T00:00:00Z&to=soon"));
        let mut errors = Vec::new();
        assert_eq!(after_seq_param(&pairs, &mut errors), 12);
        assert!(report_time(&pairs, "from", &mut errors).is_some());
        assert!(errors.is_empty());
        assert_eq!(report_time(&pairs, "to", &mut errors), None);
        assert_eq!(report_time(&pairs, "missing", &mut errors), None);
        let none = query_pairs(None);
        assert_eq!(after_seq_param(&none, &mut errors), 0);
        for (query, code) in [("afterSeq=-1", "range"), ("afterSeq=first", "type")] {
            let pairs = query_pairs(Some(query));
            let mut errors = Vec::new();
            assert_eq!(after_seq_param(&pairs, &mut errors), 0);
            assert_eq!(errors, vec![FieldError::new("afterSeq", code)], "{query}");
        }
        assert_eq!(
            errors,
            vec![
                FieldError::new("to", "datetime"),
                FieldError::new("missing", "required"),
            ]
        );
    }
}
