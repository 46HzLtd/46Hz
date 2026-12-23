//! Staff moderation (spec-api §7.25, spec-domain §9.5/§9.6/§10.8). Staff
//! (ADMIN | MODERATOR); the audit row names the acting account
//! (`moderation_events.actor_id`) and the action keeps its role (`ADMIN_*`
//! vs `MODERATOR_*`).
//!
//! | route | body |
//! |---|---|
//! | `POST /api/v1/admin/moderate` | `{targetType: LETTER, targetId, action?: MODERATE, status, riskLevel?, reason?}` · `{targetType: LETTER, targetId, action: RISK_OVERRIDE, riskLevel, reason?}` · `{targetType: REPLY, targetId, status, riskLevel?, reason?}` (a reply the screen found HIGH is approved only with `riskLevel` NORMAL or SENSITIVE: `422 VALIDATION_FAILED riskLevel: required`; a reply's `riskLevel` is only NORMAL or SENSITIVE, anything else `riskLevel: invalid`; a REJECTED decision keeps the stored risk) |
//! | `POST /api/v1/admin/letters/{id}/risk` | `{riskLevel, reason?}` (same as RISK_OVERRIDE) |
//!
//! Transitions follow `hz_core::moderation` (same status = risk-only edit);
//! anything else is `409 INVALID_TRANSITION` with `fields[{status,
//! invalid_transition}]`. Approval — and an APPROVED letter's risk cleared
//! back to NORMAL (variants A and B) — stamps the Schumann delay from the
//! live `deliveryDelaySeconds`; the scheduler alone announces matured
//! letters and replies. The server publishes `lease.updated` (`EXPIRED`) when a letter
//! leaves the peer pool and `moderation.alert` when its risk is escalated
//! to HIGH / BLOCKED.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use hz_ai::pii_local::MaskKind;
use hz_core::events::{HzEvent, LeaseUpdated, ModerationAlert};
use hz_core::settings::FieldError;
use hz_core::{
    ErrorCode, Letter, LetterPool, LetterStatus, MaskState, MatchStatus, ModerationTargetType,
    ReplyStatus, RiskLevel, TranslationTargetType,
};
use hz_storage::{
    ModerateLetter, ModerateReply, OverrideLetterRisk, RestoreBlockedLetter, StorageError,
};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    ModerateRequest, ModerateResponse, ModerationEventDto, RiskOverrideRequest,
};
use crate::api::common::ErrorBody;
use crate::api::limits::STAFF_REASON_MAX;
use crate::api::{rfc3339, rfc3339_opt};
use crate::auth::{Moderator, StaffSession};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody};
use crate::routes::admin::{latest_event, opt_reason};
use crate::routes::letters::ID_MAX;
use crate::state::AppState;

pub const ACTION_MODERATE: &str = "MODERATE";
pub const ACTION_RISK_OVERRIDE: &str = "RISK_OVERRIDE";
pub const ACTION_RESTORE_FALSE_POSITIVE: &str = "RESTORE_FALSE_POSITIVE";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/moderate", post(moderate))
        .route("/api/v1/admin/letters/{id}/risk", post(override_risk))
}

/// Storage refusals with the transition field marked.
fn moderation_error(err: StorageError) -> ApiError {
    match err {
        StorageError::InvalidTransition { .. } => ApiError::with_fields(
            ErrorCode::InvalidTransition,
            vec![FieldError::new("status", "invalid_transition")],
        ),
        other => other.into(),
    }
}

fn peer_visible(status: LetterStatus, risk: RiskLevel) -> bool {
    status == LetterStatus::Approved && risk == RiskLevel::Normal
}

/// SSE side effects of a letter change (never `letter.available`: the
/// scheduler announces matured letters).
fn publish_letter_effects(state: &AppState, before: &Letter, after: &Letter, action: &str) {
    // A counselor-pool letter was never in a peer's pool: nothing to drop.
    if after.pool == LetterPool::Peer
        && peer_visible(before.status, before.risk_level)
        && !peer_visible(after.status, after.risk_level)
    {
        // Open pools and composers drop the letter; any lease on it is moot.
        state.bus.publish(HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: after.id.clone(),
            status: MatchStatus::Expired,
            expires_at: None,
            responder_id: String::new(),
        }));
    }
    let escalated = matches!(after.risk_level, RiskLevel::High | RiskLevel::Blocked)
        && after.risk_level.severity() > before.risk_level.severity();
    if escalated {
        state.bus.publish(HzEvent::ModerationAlert(ModerationAlert {
            target_type: ModerationTargetType::Letter.as_str().to_owned(),
            target_id: after.id.clone(),
            risk_level: after.risk_level,
            action: action.to_owned(),
            at: state.now(),
        }));
    }
}

async fn letter_response(state: &AppState, letter: &Letter) -> ApiResult<ModerateResponse> {
    let event = latest_event(state, ModerationTargetType::Letter, &letter.id).await?;
    Ok(ModerateResponse {
        target_type: ModerationTargetType::Letter,
        target_id: letter.id.clone(),
        status: letter.status.as_str().to_owned(),
        risk_level: Some(letter.risk_level),
        available_at: Some(rfc3339(letter.available_at)),
        delivered_at: None,
        event,
    })
}

#[allow(clippy::too_many_arguments)]
async fn moderate_letter(
    state: &AppState,
    staff: StaffSession,
    tracked: &TrackedAccess,
    id: String,
    status: LetterStatus,
    risk: Option<RiskLevel>,
    reason: Option<String>,
    spam: bool,
) -> ApiResult<ModerateResponse> {
    let before = state
        .storage
        .get_letter(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    tracked.set_target("LETTER", Some(&before.id), Some(&before.author_id));
    let after = state
        .storage
        .moderate_letter_with_spam(
            ModerateLetter {
                letter_id: id,
                status,
                risk_level: risk.unwrap_or(before.risk_level),
                reason,
                actor: staff.actor(),
            },
            spam,
            state.now(),
            state.settings().delivery_delay_seconds,
        )
        .await
        .map_err(moderation_error)?;
    let response = letter_response(state, &after).await?;
    let action = response.event.as_ref().map_or("", |e| e.action.as_str());
    publish_letter_effects(state, &before, &after, action);
    Ok(response)
}

async fn restore_false_positive_letter(
    state: &AppState,
    staff: StaffSession,
    tracked: &TrackedAccess,
    id: String,
    risk: RiskLevel,
    reason: Option<String>,
) -> ApiResult<ModerateResponse> {
    let before = state
        .storage
        .get_letter(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    tracked.set_target("LETTER", Some(&before.id), Some(&before.author_id));
    let after = state
        .storage
        .restore_blocked_letter(
            RestoreBlockedLetter {
                letter_id: id,
                risk_level: risk,
                reason,
                actor: staff.actor(),
            },
            state.now(),
            state.settings().delivery_delay_seconds,
        )
        .await
        .map_err(moderation_error)?;
    let response = letter_response(state, &after).await?;
    let action = response.event.as_ref().map_or("", |e| e.action.as_str());
    publish_letter_effects(state, &before, &after, action);
    Ok(response)
}

async fn override_letter_risk(
    state: &AppState,
    staff: StaffSession,
    tracked: &TrackedAccess,
    id: String,
    risk: RiskLevel,
    reason: Option<String>,
) -> ApiResult<ModerateResponse> {
    let before = state
        .storage
        .get_letter(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    tracked.set_target("LETTER", Some(&before.id), Some(&before.author_id));
    let after = state
        .storage
        .override_letter_risk_with_delay(
            OverrideLetterRisk {
                letter_id: id,
                risk_level: risk,
                reason,
                actor: staff.actor(),
            },
            state.now(),
            state.settings().delivery_delay_seconds,
        )
        .await
        .map_err(moderation_error)?;
    let response = letter_response(state, &after).await?;
    let action = response.event.as_ref().map_or("", |e| e.action.as_str());
    publish_letter_effects(state, &before, &after, action);
    Ok(response)
}

#[allow(clippy::too_many_arguments)]
async fn moderate_reply(
    state: &AppState,
    staff: StaffSession,
    tracked: &TrackedAccess,
    id: String,
    status: ReplyStatus,
    risk: Option<RiskLevel>,
    reason: Option<String>,
    spam: bool,
) -> ApiResult<ModerateResponse> {
    tracked.set_target("REPLY", Some(&id), None);
    let reply = state
        .storage
        .moderate_reply_with_spam(
            ModerateReply {
                reply_id: id,
                status,
                risk_level: risk,
                reason,
                actor: staff.actor(),
            },
            spam,
            state.now(),
            state.settings().delivery_delay_seconds,
        )
        .await
        .map_err(moderation_error)?;
    tracked.set_target("REPLY", Some(&reply.id), Some(&reply.responder_id));
    // Auto-translate an approved peer reply into the letter author's language
    // when the reply is in another language (cached in DB; fail-safe).
    if reply.status == ReplyStatus::Approved
        && reply.mask_state == MaskState::Full
        && let Ok(Some(parent)) = state.storage.get_letter(&reply.letter_id).await
    {
        let target_locale =
            hz_core::text::effective_letter_locale(&parent.processed_text, &parent.language);
        let _ = crate::translations::auto_translate_best_effort(
            state,
            TranslationTargetType::Reply,
            &reply.id,
            &reply.coached_text,
            None,
            &target_locale,
            MaskKind::Reply,
            crate::translations::external_ai_allowed_for_stored(state, reply.mask_state),
        )
        .await;
    }
    let event = latest_event(state, ModerationTargetType::Reply, &reply.id).await?;
    Ok(ModerateResponse {
        target_type: ModerationTargetType::Reply,
        target_id: reply.id.clone(),
        status: reply.status.as_str().to_owned(),
        risk_level: reply.risk_level,
        available_at: None,
        delivered_at: rfc3339_opt(reply.delivered_at),
        event,
    })
}

/// Wire enum parse that also accepts lower case.
fn upper<E>(parse: fn(&str) -> Option<E>) -> impl Fn(&str) -> Option<E> {
    move |v| parse(&v.to_ascii_uppercase())
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/moderate",
    tag = "admin",
    operation_id = "moderate",
    request_body = ModerateRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The new state and the audit row written with it", body = ModerateResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "INVALID_TRANSITION (`status` invalid_transition)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`targetType` / `action` / `status` / `riskLevel` enum, `reason` length_0_800; `riskLevel` required: approving a peer-pool letter needs NORMAL, and approving a reply the screen found HIGH needs NORMAL or SENSITIVE; `riskLevel` invalid: a reply's risk is only ever named as NORMAL or SENSITIVE, and a REJECTED decision keeps the reply's stored risk)", body = ErrorBody)
    )
)]
pub async fn moderate(
    Moderator(staff): Moderator,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<ModerateResponse>> {
    let mut f = Fields::new(&body);
    let target_type = f.enum_value("targetType", |v| {
        match ModerationTargetType::parse(&v.to_ascii_uppercase()) {
            Some(t @ (ModerationTargetType::Letter | ModerationTargetType::Reply)) => Some(t),
            _ => None,
        }
    });
    let target_id = f.string_len("targetId", 1, ID_MAX);
    let action = f
        .opt_enum("action", |v| match v.to_ascii_uppercase().as_str() {
            ACTION_MODERATE => Some(ACTION_MODERATE),
            ACTION_RISK_OVERRIDE => Some(ACTION_RISK_OVERRIDE),
            ACTION_RESTORE_FALSE_POSITIVE => Some(ACTION_RESTORE_FALSE_POSITIVE),
            _ => None,
        })
        .unwrap_or(ACTION_MODERATE);
    let status_key = if !f.has("status") && f.has("newStatus") {
        "newStatus"
    } else {
        "status"
    };
    let spam = f.opt_bool("spam").unwrap_or(false);
    let reason = if action == ACTION_RESTORE_FALSE_POSITIVE
        && target_type == Some(ModerationTargetType::Letter)
    {
        f.string_len("reason", 2, STAFF_REASON_MAX)
    } else {
        opt_reason(&mut f)
    };
    let request = match (target_type, action) {
        (
            Some(ModerationTargetType::Reply),
            ACTION_RISK_OVERRIDE | ACTION_RESTORE_FALSE_POSITIVE,
        ) => {
            f.push("action", "enum");
            None
        }
        (Some(ModerationTargetType::Reply), _) => {
            let status = f.enum_value(status_key, upper(ReplyStatus::parse));
            let risk = f.opt_enum("riskLevel", upper(RiskLevel::parse));
            status.map(|s| Target::Reply(s, risk, spam))
        }
        (Some(_), ACTION_RISK_OVERRIDE) => f
            .enum_value("riskLevel", upper(RiskLevel::parse))
            .map(Target::Risk),
        (Some(_), ACTION_RESTORE_FALSE_POSITIVE) => {
            let risk = f.enum_value("riskLevel", upper(RiskLevel::parse));
            if let Some(r) = risk
                && !matches!(r, RiskLevel::Normal | RiskLevel::Sensitive)
            {
                f.push("riskLevel", "invalid");
            }
            risk.map(Target::RestoreFalsePositive)
        }
        (Some(_), _) => {
            let status = f.enum_value(status_key, upper(LetterStatus::parse));
            let risk = f.opt_enum("riskLevel", upper(RiskLevel::parse));
            status.map(|s| Target::Letter(s, risk, spam))
        }
        (None, _) => None,
    };
    f.finish()?;
    let (Some(id), Some(request)) = (target_id, request) else {
        return Err(ApiError::field("*", "type"));
    };
    let response = match request {
        Target::Letter(status, risk, spam) => {
            moderate_letter(&state, staff, &tracked, id, status, risk, reason, spam).await?
        }
        Target::Risk(risk) => {
            override_letter_risk(&state, staff, &tracked, id, risk, reason).await?
        }
        Target::RestoreFalsePositive(risk) => {
            restore_false_positive_letter(&state, staff, &tracked, id, risk, reason).await?
        }
        Target::Reply(status, risk, spam) => {
            moderate_reply(&state, staff, &tracked, id, status, risk, reason, spam).await?
        }
    };
    Ok(Json(response))
}

enum Target {
    Letter(LetterStatus, Option<RiskLevel>, bool),
    Risk(RiskLevel),
    RestoreFalsePositive(RiskLevel),
    Reply(ReplyStatus, Option<RiskLevel>, bool),
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/letters/{id}/risk",
    tag = "admin",
    operation_id = "overrideLetterRisk",
    params(("id" = String, Path, description = "Letter id")),
    request_body = RiskOverrideRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Risk changed (status untouched); audit `RISK_OVERRIDDEN` / `MODERATOR_RISK_OVERRIDDEN`", body = ModerateResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`riskLevel` enum, `reason` length_0_800)", body = ErrorBody)
    )
)]
pub async fn override_risk(
    Moderator(staff): Moderator,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<ModerateResponse>> {
    let mut f = Fields::new(&body);
    let risk = f.enum_value("riskLevel", upper(RiskLevel::parse));
    let reason = opt_reason(&mut f);
    f.finish()?;
    let Some(risk) = risk else {
        return Err(ApiError::field("riskLevel", "type"));
    };
    Ok(Json(
        override_letter_risk(&state, staff, &tracked, id, risk, reason).await?,
    ))
}

#[derive(OpenApi)]
#[openapi(
    paths(moderate, override_risk),
    components(schemas(
        ModerateRequest,
        RiskOverrideRequest,
        ModerateResponse,
        ModerationEventDto
    ))
)]
pub struct ModerationApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_errors_mark_the_status_field() {
        let err = moderation_error(StorageError::InvalidTransition {
            from: "REJECTED".into(),
            to: "APPROVED".into(),
        });
        assert_eq!(err.code, ErrorCode::InvalidTransition);
        assert_eq!(err.status().as_u16(), 409);
        assert_eq!(
            err.fields,
            vec![FieldError::new("status", "invalid_transition")]
        );
        assert_eq!(
            moderation_error(StorageError::NotFound).code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn peer_visibility() {
        assert!(peer_visible(LetterStatus::Approved, RiskLevel::Normal));
        assert!(!peer_visible(LetterStatus::Approved, RiskLevel::Sensitive));
        assert!(!peer_visible(LetterStatus::Pending, RiskLevel::Normal));
    }
}
