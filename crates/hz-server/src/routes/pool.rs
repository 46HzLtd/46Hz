//! The peer reply pool and the exclusive reply lease (spec-api §7.10–§7.12).
//! Every route needs an active user. Someone who said they are 14 to 17 sees
//! no peer letter and may not claim one or read its composer snapshot (`403
//! MINOR_PEER_REPLY`): counselors answer their letters.
//!
//! | route | notes |
//! |---|---|
//! | `GET /api/v1/reply-pool` | eligible peer letters (oldest first) + AI resonance ranking raced against 1200 ms; for someone aged 14 to 17 no letter and `counselorOnly: true` |
//! | `POST /api/v1/letters/{id}/claim` | acquire or refresh the lease (live `leaseDurationMinutes`), `lease.updated`; `claim:<userId>` limit and `claim_client:<ip>` limit (`claimMaxPerClient` per lease window, refreshes included), at most `claimMaxActivePerResponder` leases on other letters (`409 CONFLICT` `claim/too_many_active`) |
//! | `POST /api/v1/letters/{id}/release` | give the lease back (`204` always), `lease.updated` |
//! | `GET /api/v1/letters/{id}/reply-context` | composer snapshot without touching the lease |
//!
//! Elapsed leases are ignored by every read and claim; the scheduler's expiry
//! daemon is the one that marks them `EXPIRED` and announces it.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_core::ai::{ResonanceCandidate, ResonanceMatchInput};
use hz_core::events::{HzEvent, LeaseUpdated};
use hz_core::{AgeRange, EditableSystemSettings, ErrorCode, MatchStatus};
use utoipa::OpenApi;

use crate::api::common::ErrorBody;
use crate::api::pool::{
    ClaimLetter, ClaimResponse, LeaseState, PoolLetterDto, PoolQuery, PoolResponse,
    ReplyContextResponse,
};
use crate::auth::{AuthUser, ConsentedUser, MaybeStaff, UserContext};
use crate::client_ip::ClientIp;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, query_pairs};
use crate::locale::resolve_request_locale;
use crate::rate_limit::{RateRule, keys};
use crate::routes::letters::{is_admin, query_language, query_u32};
use crate::state::AppState;

/// The AI ranking never delays the pool by more than this.
pub const AI_MATCH_TIMEOUT: Duration = Duration::from_millis(1200);
const POOL_DEFAULT: u32 = 8;
const POOL_MAX: u32 = 20;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/reply-pool", get(reply_pool))
        .route("/api/v1/letters/{id}/claim", post(claim))
        .route("/api/v1/letters/{id}/release", post(release))
        .route("/api/v1/letters/{id}/reply-context", get(reply_context))
}

/// Whether the caller said they are 14 to 17 at onboarding (`UNDER_18`):
/// counselors answer their letters, and the peer pool is not theirs.
pub(crate) fn is_minor(ctx: &UserContext) -> bool {
    ctx.user.age_range == AgeRange::Under18
}

/// `403 MINOR_PEER_REPLY` for someone aged 14 to 17, with its localized
/// `message` (an app older than the code cannot render it). Checked before
/// anything is read or called.
pub(crate) fn refuse_minor(
    ctx: &UserContext,
    headers: &HeaderMap,
    settings: &EditableSystemSettings,
) -> ApiResult<()> {
    if is_minor(ctx) {
        return Err(minor_refusal(ctx, headers, settings));
    }
    Ok(())
}

/// The `403 MINOR_PEER_REPLY` of [`refuse_minor`], for a refusal the storage
/// decides (a comment on a peer letter answered before migration 0016).
pub(crate) fn minor_refusal(
    ctx: &UserContext,
    headers: &HeaderMap,
    settings: &EditableSystemSettings,
) -> ApiError {
    let locale = resolve_request_locale(
        Some(ctx.user.language.as_str()),
        headers,
        false,
        &settings.default_locale,
    );
    ApiError::localized(ErrorCode::MinorPeerReply, &locale)
}

/// Whether the caller's internal safety trust score is below the configured
/// reply-pool restriction threshold. Never affects own letter writing, inbox,
/// or EXIT support access.
pub(crate) fn is_trust_restricted(ctx: &UserContext, settings: &EditableSystemSettings) -> bool {
    let threshold = i32::try_from(settings.trust_reply_block_threshold).unwrap_or(0);
    ctx.user.trust_score < threshold
}

/// `403 TRUST_RESTRICTED` with a localized `message` when the caller's trust
/// score is below `trustReplyBlockThreshold`.
pub(crate) fn refuse_trust_restricted(
    ctx: &UserContext,
    headers: &HeaderMap,
    settings: &EditableSystemSettings,
) -> ApiResult<()> {
    if is_trust_restricted(ctx, settings) {
        let locale = resolve_request_locale(
            Some(ctx.user.language.as_str()),
            headers,
            false,
            &settings.default_locale,
        );
        return Err(ApiError::localized(ErrorCode::TrustRestricted, &locale));
    }
    Ok(())
}

/// Publishes a lease change (payloads carry no responder identity).
pub(crate) fn publish_lease(
    state: &AppState,
    letter_id: &str,
    responder_id: &str,
    status: MatchStatus,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
) {
    state.bus.publish(HzEvent::LeaseUpdated(LeaseUpdated {
        letter_id: letter_id.to_owned(),
        status,
        expires_at,
        responder_id: responder_id.to_owned(),
    }));
}

#[utoipa::path(
    get,
    path = "/api/v1/reply-pool",
    tag = "pool",
    operation_id = "getReplyPool",
    params(PoolQuery),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Letters the caller may reply to (peer letters: APPROVED, NORMAL, delivered, not leased by others, below the harmonic cap); none, with `counselorOnly: true`, for someone aged 14 to 17", body = PoolResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`limit` range_1_20, `language` enum)", body = ErrorBody)
    )
)]
pub async fn reply_pool(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Json<PoolResponse>> {
    let settings = state.settings();
    let admin = is_admin(staff.as_ref());
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let limit = query_u32(&pairs, "limit", POOL_DEFAULT, (1, POOL_MAX), &mut errors);
    let language = query_language(&pairs, admin, &mut errors);
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let lease_minutes = settings.lease_duration_minutes;
    // Someone aged 14 to 17 is shown no peer letter: counselors answer theirs.
    if is_minor(&ctx) {
        return Ok(Json(PoolResponse {
            letters: Vec::new(),
            recommended_ids: Vec::new(),
            match_reasons: BTreeMap::new(),
            ai_ranked: false,
            lease_duration_minutes: lease_minutes,
            counselor_only: true,
            trust_restricted: false,
        }));
    }
    if is_trust_restricted(&ctx, &settings) {
        return Ok(Json(PoolResponse {
            letters: Vec::new(),
            recommended_ids: Vec::new(),
            match_reasons: BTreeMap::new(),
            ai_ranked: false,
            lease_duration_minutes: lease_minutes,
            counselor_only: false,
            trust_restricted: true,
        }));
    }
    let pool = state
        .storage
        .find_available_reply_letters(ctx.user_id(), state.now(), lease_minutes, limit)
        .await?;

    let mut ranked = None;
    let ai = state.ai_settings();
    if !pool.is_empty()
        && ai.enable_ai
        && ai.enable_ai_resonance_match
        && state.take_ai_allowance(&keys::ai_match_day(ctx.user_id()))
    {
        let locale = resolve_request_locale(
            language.as_deref(),
            &headers,
            admin,
            &settings.default_locale,
        );
        let input = ResonanceMatchInput {
            responder_preference: ctx.user.preferred_reply_type,
            language: Some(locale),
            available_letters: pool
                .iter()
                .map(|p| ResonanceCandidate {
                    id: p.id.clone(),
                    emotion_tags: p.emotion_tags.clone(),
                    situation_tags: p.situation_tags.clone(),
                    desired_reply_type: p.desired_reply_type,
                })
                .collect(),
        };
        // A slow or failing ranking simply leaves the pool in FIFO order.
        if let Ok(result) =
            tokio::time::timeout(AI_MATCH_TIMEOUT, state.ai.match_resonant_letters(input)).await
            && result.ai_ranked
        {
            ranked = Some(result);
        }
    }

    let ai_ranked = ranked.is_some();
    let (recommended_ids, match_reasons) = match ranked {
        None => (Vec::new(), BTreeMap::new()),
        Some(result) => {
            // Only ids that are really in this pool (never hallucinated ones).
            let present: HashSet<&str> = pool.iter().map(|p| p.id.as_str()).collect();
            let mut ids: Vec<String> = Vec::new();
            for id in result.recommended_letter_ids {
                if present.contains(id.as_str()) && !ids.contains(&id) {
                    ids.push(id);
                }
            }
            let reasons: BTreeMap<String, String> = result
                .match_reasons
                .into_iter()
                .filter(|(id, _)| ids.contains(id))
                .collect();
            (ids, reasons)
        }
    };
    let mut letters: Vec<PoolLetterDto> = pool
        .iter()
        .map(|p| {
            PoolLetterDto::from_pool(
                p,
                recommended_ids.contains(&p.id),
                match_reasons.get(&p.id).cloned(),
            )
        })
        .collect();
    // Stable: recommended first, otherwise the storage (FIFO) order.
    letters.sort_by_key(|l| !l.recommended);
    Ok(Json(PoolResponse {
        letters,
        recommended_ids,
        match_reasons,
        ai_ranked,
        lease_duration_minutes: lease_minutes,
        counselor_only: false,
        trust_restricted: false,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/letters/{id}/claim",
    tag = "pool",
    operation_id = "claimLetter",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Lease acquired or refreshed", body = ClaimResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CANNOT_REPLY_OWN_LETTER | MINOR_PEER_REPLY (the caller said they are 14 to 17; with a localized `message`) | TRUST_RESTRICTED (reply pool paused due to low internal trust score; with a localized `message`) | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "INELIGIBLE_LETTER (also a counselor-pool letter, and one whose reply the caller deleted) | ALREADY_REPLIED | RESONANCE_LIMIT_REACHED | CONFLICT with field `claim` / `too_many_active` (already holding `claimMaxActivePerResponder` leases on other letters)", body = ErrorBody),
        (status = 423, description = "LOCKED_BY_ANOTHER", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (claim, `claimMaxRequests` per `claimWindowSeconds` for the account, `claimMaxPerClient` per lease window for the client address)", body = ErrorBody)
    )
)]
pub async fn claim(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    client: ClientIp,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ClaimResponse>> {
    let settings = state.settings();
    refuse_minor(&ctx, &headers, &settings)?;
    refuse_trust_restricted(&ctx, &headers, &settings)?;
    let me = ctx.user_id();
    state
        .rate_limiter
        .enforce(&keys::claim(me), RateRule::Claim, &settings)?;
    // One address cannot hold more leases than it may claim or refresh per
    // lease window, however many accounts sit behind it.
    state.rate_limiter.enforce_client(
        keys::claim_client,
        &client,
        RateRule::ClaimClient,
        &settings,
    )?;
    let lease_minutes = settings.lease_duration_minutes;
    let refreshed = state.storage.get_match(&id, me).await?.is_some();
    // The active-lease cap is counted inside the claim's own transaction.
    // Accounts below `trustCautionThreshold` are gently narrowed to 1 active lease.
    let caution_threshold = i32::try_from(settings.trust_caution_threshold).unwrap_or(0);
    let max_active = if ctx.user.trust_score < caution_threshold {
        settings.claim_max_active_per_responder.min(1)
    } else {
        settings.claim_max_active_per_responder
    };
    let outcome = state
        .storage
        .claim_letter_capped(&id, me, state.now(), lease_minutes, max_active)
        .await?;
    // Hand-over: the previous holders' elapsed leases end first, so the only
    // OFFERED update left for the letter is the new holder's.
    for retired in &outcome.retired {
        publish_lease(
            &state,
            &retired.letter_id,
            &retired.responder_id,
            MatchStatus::Expired,
            None,
        );
    }
    let grant = outcome.grant;
    publish_lease(
        &state,
        &grant.letter_id,
        me,
        MatchStatus::Offered,
        Some(grant.lease_expires_at),
    );
    let letter = state
        .storage
        .get_letter(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(ClaimResponse {
        lease: LeaseState::from_grant(&grant, lease_minutes, refreshed),
        letter: ClaimLetter::from_letter(&letter),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/letters/{id}/release",
    tag = "pool",
    operation_id = "releaseLetter",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "The caller holds no lease on the letter any more (idempotent)"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody)
    )
)]
pub async fn release(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<StatusCode> {
    // Only a still-active lease: a late release (the lease elapsed, perhaps
    // the letter has a new holder) must not announce a lease end for it.
    let lease_minutes = state.settings().lease_duration_minutes;
    if state
        .storage
        .release_active_letter_claim(&id, ctx.user_id(), state.now(), lease_minutes)
        .await?
    {
        publish_lease(&state, &id, ctx.user_id(), MatchStatus::Skipped, None);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/api/v1/letters/{id}/reply-context",
    tag = "pool",
    operation_id = "getReplyContext",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Composer snapshot; `lease` is the caller's active lease or null", body = ReplyContextResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CANNOT_REPLY_OWN_LETTER | MINOR_PEER_REPLY (the caller said they are 14 to 17; with a localized `message`) | TRUST_RESTRICTED (reply pool paused due to low internal trust score; with a localized `message`)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "INELIGIBLE_LETTER (also after the caller deleted their reply to it) | ALREADY_REPLIED | RESONANCE_LIMIT_REACHED", body = ErrorBody),
        (status = 423, description = "LOCKED_BY_ANOTHER", body = ErrorBody)
    )
)]
pub async fn reply_context(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ReplyContextResponse>> {
    let settings = state.settings();
    refuse_minor(&ctx, &headers, &settings)?;
    refuse_trust_restricted(&ctx, &headers, &settings)?;
    let lease_minutes = settings.lease_duration_minutes;
    let context = state
        .storage
        .reply_context(&id, ctx.user_id(), state.now(), lease_minutes)
        .await?;
    Ok(Json(ReplyContextResponse::from_context(
        &context,
        lease_minutes,
    )))
}

#[derive(OpenApi)]
#[openapi(
    paths(reply_pool, claim, release, reply_context),
    components(schemas(
        PoolLetterDto,
        PoolResponse,
        LeaseState,
        ClaimLetter,
        ClaimResponse,
        ReplyContextResponse
    )),
    tags((name = "pool", description = "The peer reply pool and the exclusive reply lease"))
)]
pub struct PoolApi;
