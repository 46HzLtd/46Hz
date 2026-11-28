//! Law-enforcement compliance (spec-api §7.28, spec-domain §15).
//!
//! | route | guard |
//! |---|---|
//! | `GET /api/v1/admin/compliance?limit=` (default 10, 1..50) | staff; origin summaries only (when, client, OS family, seal state), live origin retention |
//! | `POST /api/v1/admin/compliance-packet` | **disabled**: 403 `FORBIDDEN` for every caller, ADMIN included |
//!
//! Every confirmed letter, submitted reply and passage comment has an origin
//! record whose network origin is sealed to a key the representative holds offline
//! ([`crate::origin`]); this server cannot open it. The old packet export
//! (flagged text in clear) stays switched off for good. What leaves the
//! server on a court-involved paper (or a written rescue request when a life
//! is in imminent danger) is a bundle of sealed values, made by the
//! representative's account only and recorded in the disclosure register:
//! [`super::requests`]. An ADMIN account alone never takes anything out of
//! the server. The packet route and its schemas stay in the contract so
//! generated clients keep building.

use axum::extract::State;
use axum::http::Uri;
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_core::compliance::{
    ComplianceIncidentPacket, Incident, IncidentTargetType, PacketHeader, TrailEntry,
};
use hz_core::{ErrorCode, OriginTargetType, OriginTier, RiskLevel};
use utoipa::OpenApi;

use crate::api::admin::{
    ComplianceOverviewResponse, CompliancePacketRequest, FlaggedLetter, FlaggedReply, LimitQuery,
    OriginSummary, TroublingOriginItem,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::auth::{Admin, Moderator};
use crate::error::{ApiError, ApiResult};
use crate::extract::query_pairs;
use crate::routes::letters::query_u32;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/compliance", get(overview))
        .route("/api/v1/admin/compliance-packet", post(packet))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/compliance",
    tag = "admin",
    operation_id = "getComplianceOverview",
    params(LimitQuery),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Flagged letters, and rejected replies and replies the screen found HIGH or BLOCKED, with their origin summaries (never the origin itself), and the live origin retention", body = ComplianceOverviewResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`limit` range_1_50)", body = ErrorBody)
    )
)]
pub async fn overview(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<ComplianceOverviewResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let limit = query_u32(&pairs, "limit", 10, (1, 50), &mut errors);
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let settings = state.settings();
    let (candidates, troubling) = tokio::try_join!(
        state.storage.compliance_candidates(limit),
        state.storage.list_troubling_origin_records(limit),
    )?;
    let mut flagged_letters = Vec::new();
    let mut flagged_replies = Vec::new();
    for c in &candidates {
        let origin = c.origin.as_ref().map(|o| {
            OriginSummary::from_storage_with_retention(
                o,
                settings.origin_retention_months,
                settings.troubling_retention_months,
            )
        });
        match c.target_type {
            IncidentTargetType::Letter => {
                // Rows deleted since the candidate scan are skipped.
                let Some(letter) = state.storage.get_letter(&c.id).await? else {
                    continue;
                };
                flagged_letters.push(FlaggedLetter {
                    id: c.id.clone(),
                    raw_text: c.raw_text.clone(),
                    risk_level: RiskLevel::parse(&c.classification).unwrap_or(letter.risk_level),
                    status: letter.status,
                    created_at: rfc3339(c.created_at),
                    author_handle: c.author_handle.clone(),
                    origin,
                });
            }
            IncidentTargetType::Reply => {
                let Some(reply) = state.storage.get_reply(&c.id).await? else {
                    continue;
                };
                flagged_replies.push(FlaggedReply {
                    id: c.id.clone(),
                    raw_text: c.raw_text.clone(),
                    status: reply.status,
                    risk_level: reply.risk_level,
                    created_at: rfc3339(c.created_at),
                    letter_id: reply.letter_id,
                    responder_handle: c.author_handle.clone(),
                    origin,
                });
            }
        }
    }
    let troubling_records = troubling
        .iter()
        .map(|r| {
            TroublingOriginItem::from_record(
                r,
                settings.origin_retention_months,
                settings.troubling_retention_months,
            )
        })
        .collect();
    Ok(Json(ComplianceOverviewResponse {
        disabled: true,
        flagged_letters,
        flagged_replies,
        origin_retention_months: settings.origin_retention_months,
        troubling_retention_months: Some(settings.troubling_retention_months),
        troubling_records: Some(troubling_records),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/compliance-packet",
    tag = "admin",
    operation_id = "exportCompliancePacket",
    request_body = CompliancePacketRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "A `46HZ-LE-PACKET-V1` incident packet (never returned while the export is disabled)", body = ComplianceIncidentPacket),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN: this export is disabled for every caller, the representative included (provisions are made as sealed bundles through `/admin/requests/provisions`)", body = ErrorBody)
    )
)]
pub async fn packet(Admin(admin): Admin) -> ApiResult<Json<ComplianceIncidentPacket>> {
    // Refused before the body or the database is read: nothing about the
    // target, not even whether it exists, leaves the server.
    tracing::warn!(
        account = %admin.account_id,
        role = admin.role.as_str(),
        "compliance packet export refused: the export is disabled"
    );
    Err(ApiError::new(ErrorCode::Forbidden))
}

#[derive(OpenApi)]
#[openapi(
    paths(overview, packet),
    components(schemas(
        ComplianceOverviewResponse,
        FlaggedLetter,
        FlaggedReply,
        OriginSummary,
        TroublingOriginItem,
        OriginTier,
        OriginTargetType,
        CompliancePacketRequest,
        ComplianceIncidentPacket,
        PacketHeader,
        Incident,
        TrailEntry,
        IncidentTargetType
    ))
)]
pub struct ComplianceApi;
