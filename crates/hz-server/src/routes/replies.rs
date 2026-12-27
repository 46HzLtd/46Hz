//! Reply coaching, submission (spec-api §7.13–§7.14) and deletion. Active user
//! required; someone who said they are 14 to 17 gets `403 MINOR_PEER_REPLY`
//! before anything else (counselors answer their letters), except when they
//! delete a reply they once wrote.
//!
//! | route | notes |
//! |---|---|
//! | `POST /api/v1/replies/coach` | `coach_reply:<userId>` limit, eligibility snapshot, AI coaching of the draft masked offline first (like the delivered text: a crisis hotline number is kept), no writes |
//! | `POST /api/v1/replies` | `submit_reply:<userId>` limit; requires the caller's active lease (`409 LEASE_REQUIRED`, checked before any AI call); screened (offline lexicon without hotline names on the raw and coached text; the delivered text is masked offline first, crisis hotline numbers kept, and only that masked text goes to the AI classification, fail-safe SENSITIVE); `reply_routing`: HIGH/BLOCKED answer `routedToSupport` and publish `moderation.alert`; `lease.updated RESPONDED`; one sealed origin record ([`crate::origin`]) in the same transaction |
//! | `DELETE /api/v1/replies/{id}` | its writer deletes it, with their passage comments on that letter; `404` for anybody else, the letter's author included; nobody is told, and the place under the letter is free again (not for the writer: one answer per letter) |

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, post};
use axum::{Json, Router};
use hz_ai::offline::screen_reply_risk_level;
use hz_ai::pii_local::MaskKind;
use hz_core::ai::{CoachReplyInput, RiskClassificationInput};
use hz_core::events::{HzEvent, ModerationAlert};
use hz_core::moderation::action;
use hz_core::routing::reply_routing;
use hz_core::{
    ErrorCode, MaskState, MatchStatus, ModerationTargetType, OriginTargetType, RiskLevel, new_id,
};
use hz_storage::SubmitReply;
use utoipa::OpenApi;
use zeroize::Zeroize;

use crate::client_ip::ClientIp;
use crate::origin::{self, OriginTarget};
use crate::pending_drain::{self, PendingReplyPayload};
use crate::pii;

use crate::api::common::ErrorBody;
use crate::api::replies::{
    CoachRequest, CoachResponse, SubmitReplyRequest, SubmitReplyResponse, SubmittedReply,
};
use crate::api::{limits, rfc3339};
use crate::auth::{AuthUser, ConsentedUser, MaybeStaff};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::rate_limit::{RateRule, keys};
use crate::routes::letters::{ID_MAX, is_admin, opt_language};
use crate::routes::pool::{publish_lease, refuse_minor, refuse_trust_restricted};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/replies/coach", post(coach))
        .route("/api/v1/replies", post(submit))
        .route("/api/v1/replies/{id}", delete(delete_reply))
}

#[utoipa::path(
    post,
    path = "/api/v1/replies/coach",
    tag = "replies",
    operation_id = "coachReply",
    request_body = CoachRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "AI coaching of a reply draft (nothing is stored)", body = CoachResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CANNOT_REPLY_OWN_LETTER | MINOR_PEER_REPLY (the caller said they are 14 to 17; with a localized `message`) | TRUST_RESTRICTED (reply pool paused due to low internal trust score; with a localized `message`) | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "INELIGIBLE_LETTER (also after the caller deleted their reply to it) | ALREADY_REPLIED | RESONANCE_LIMIT_REACHED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`replyText` length_20_3000)", body = ErrorBody),
        (status = 423, description = "LOCKED_BY_ANOTHER", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (coach_reply)", body = ErrorBody)
    )
)]
pub async fn coach(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<CoachResponse>> {
    let settings = state.settings();
    refuse_minor(&ctx, &headers, &settings)?;
    refuse_trust_restricted(&ctx, &headers, &settings)?;
    state.rate_limiter.enforce(
        &keys::coach_reply(ctx.user_id()),
        RateRule::CoachReply,
        &settings,
    )?;
    let admin = is_admin(staff.as_ref());
    let mut f = Fields::new(&body);
    let letter_id = f.string_len("letterId", 1, ID_MAX);
    let reply_text = f.string_len("replyText", limits::REPLY_MIN, limits::REPLY_MAX);
    let language = opt_language(&mut f, admin);
    f.finish()?;
    let (Some(letter_id), Some(reply_text)) = (letter_id, reply_text) else {
        return Err(ApiError::field("*", "type"));
    };
    let context = state
        .storage
        .reply_context(
            &letter_id,
            ctx.user_id(),
            state.now(),
            settings.lease_duration_minutes,
        )
        .await?;
    let locale = resolve_request_locale(
        language.as_deref(),
        &headers,
        admin,
        &settings.default_locale,
    );
    // A reply goes to the AI only after Stage 1 local masking (AGENTS.md):
    // personal details are masked before anything leaves for an external
    // provider while crisis hotline numbers stay intact. If local masking
    // fails or is required-but-off, external AI is skipped cleanly. `rawText`
    // is unsaved and returned only to the writer's own composer.
    let masked = pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &reply_text,
        &context.language,
        MaskKind::Reply,
    )
    .await;
    let ai_day = keys::ai_day(ctx.user_id());
    let result = if masked.external_ai_allowed && state.take_ai_allowance(&ai_day) {
        let mut coached = state
            .ai
            .coach_reply(CoachReplyInput {
                letter_text: context.processed_text.clone(),
                reply_text: masked.text,
                desired_reply_type: context.desired_reply_type,
                language: locale,
            })
            .await;
        coached.coached_text =
            pii::scrub_ai_output(&coached.coached_text, &context.language, MaskKind::Reply);
        coached
    } else {
        pii::offline_coach_fallback(masked.text)
    };
    Ok(Json(CoachResponse {
        letter_id: context.letter_id,
        raw_text: reply_text,
        coached_text: result.coached_text,
        flags: result.flags,
        suggestions: result.suggestions,
        reframings: result.reframings,
        metrics: result.metrics,
        ai_mode: result.ai_mode,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/replies",
    tag = "replies",
    operation_id = "submitReply",
    request_body = SubmitReplyRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Reply screened and stored; the lease becomes RESPONDED. NORMAL, SENSITIVE and HIGH replies are `PENDING` (a moderator reviews every reply; a HIGH one is approved only with a lower risk), a BLOCKED one is `REJECTED`. HIGH and BLOCKED answer `routedToSupport: true` (show the writer the support resources) and alert staff; no error code is used for routing", body = SubmitReplyResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CANNOT_REPLY_OWN_LETTER | MINOR_PEER_REPLY (the caller said they are 14 to 17; with a localized `message`) | TRUST_RESTRICTED (reply pool paused due to low internal trust score; with a localized `message`) | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "LEASE_REQUIRED (claim first; checked before any AI call) | INELIGIBLE_LETTER | ALREADY_REPLIED | RESONANCE_LIMIT_REACHED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`rawText` / `coachedText` length_20_3000)", body = ErrorBody),
        (status = 423, description = "LOCKED_BY_ANOTHER", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (submit_reply, writeLetter limits)", body = ErrorBody)
    )
)]
pub async fn submit(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    client: ClientIp,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<SubmitReplyResponse>)> {
    let settings = state.settings();
    refuse_minor(&ctx, &headers, &settings)?;
    refuse_trust_restricted(&ctx, &headers, &settings)?;
    state.rate_limiter.enforce(
        &keys::submit_reply(ctx.user_id()),
        RateRule::WriteLetter,
        &settings,
    )?;
    let mut f = Fields::new(&body);
    let letter_id = f.string_len("letterId", 1, ID_MAX);
    let raw_text = f.string_len("rawText", limits::REPLY_MIN, limits::REPLY_MAX);
    let coached_text = f.string_len("coachedText", limits::REPLY_MIN, limits::REPLY_MAX);
    f.finish()?;
    let (Some(letter_id), Some(mut raw_text), Some(mut coached_text)) =
        (letter_id, raw_text, coached_text)
    else {
        return Err(ApiError::field("*", "type"));
    };
    let lease_minutes = settings.lease_duration_minutes;
    // Eligibility and the caller's own lease are checked before any AI call:
    // without a lease nothing is classified (storage checks both again under
    // the letter lock when it writes).
    let context = state
        .storage
        .reply_context(&letter_id, ctx.user_id(), state.now(), lease_minutes)
        .await?;
    if context.my_lease.is_none() {
        return Err(ApiError::new(ErrorCode::LeaseRequired));
    }
    let language = context.language;

    // 1. Offline crisis screen on unmasked original texts (hotlines preserved).
    let raw_offline = [
        screen_reply_risk_level(&raw_text),
        screen_reply_risk_level(&coached_text),
    ]
    .into_iter()
    .flatten()
    .reduce(RiskLevel::max);

    let now = state.now();
    // 2. Seal BOTH unmasked texts into one `46hz-raw-v1` envelope before masking.
    let reply_id = new_id();
    let raw_seal = origin::seal_raw_text(
        state.seal.as_deref(),
        OriginTargetType::Reply,
        &reply_id,
        &raw_text,
        Some(&coached_text),
        None,
        now,
    );

    // 3–4. Stage 1 local PII masking on BOTH texts (crisis hotlines kept).
    let masked_raw = pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &raw_text,
        &language,
        MaskKind::Reply,
    )
    .await;
    let masked_coached = pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &coached_text,
        &language,
        MaskKind::Reply,
    )
    .await;
    // 8. Wipe unmasked texts from memory.
    raw_text.zeroize();
    coached_text.zeroize();

    let masked_offline = [
        screen_reply_risk_level(&masked_raw.text),
        screen_reply_risk_level(&masked_coached.text),
    ]
    .into_iter()
    .flatten()
    .reduce(RiskLevel::max);

    // 6. External AI classification only on masked coached text (0 calls when gated).
    let classified_level = if masked_raw.external_ai_allowed
        && masked_coached.external_ai_allowed
        && state.take_ai_allowance(&keys::ai_day(ctx.user_id()))
    {
        state
            .ai
            .classify_reply_risk(RiskClassificationInput {
                text: masked_coached.text.clone(),
                language: language.clone(),
            })
            .await
            .level
    } else {
        RiskLevel::Sensitive
    };

    // 7. Take the highest risk across raw screen, masked screen, local hints and AI.
    let mut risk_level = classified_level
        .max(masked_raw.risk_hint.minimum_risk_level())
        .max(masked_coached.risk_hint.minimum_risk_level());
    if let Some(level) = raw_offline {
        risk_level = risk_level.max(level);
    }
    if let Some(level) = masked_offline {
        risk_level = risk_level.max(level);
    }

    let pending_masking = masked_raw.pending_masking || masked_coached.pending_masking;
    // Sealed before the write transaction (see `letters::confirm`). The content
    // hash is over the stored (masked) delivered text.
    let origin = origin::collect(
        state.seal.as_deref(),
        &client,
        &headers,
        OriginTarget {
            kind: OriginTargetType::Reply,
            id: &reply_id,
            user_id: ctx.user_id(),
            client: origin::submission_client(ctx.session.client, &headers),
            text: &masked_coached.text,
        },
        now,
    );
    let (db_raw, db_coached, mask_state, pending_text) = if pending_masking {
        let mut payload = PendingReplyPayload {
            raw_text: masked_raw.text,
            coached_text: masked_coached.text,
            language,
        };
        let encrypted = pending_drain::encrypt_reply(&state.pending_cipher, &reply_id, &payload);
        payload.zeroize();
        (
            String::new(),
            String::new(),
            MaskState::Pending,
            Some(encrypted),
        )
    } else {
        (masked_raw.text, masked_coached.text, MaskState::Full, None)
    };
    let reply = state
        .storage
        .submit_reply(
            SubmitReply {
                reply_id,
                letter_id,
                responder_id: ctx.user.id.clone(),
                raw_text: db_raw,
                coached_text: db_coached,
                risk_level,
                origin,
                raw_seal,
                mask_state,
                pending_text,
            },
            now,
            lease_minutes,
        )
        .await?;
    publish_lease(
        &state,
        &reply.letter_id,
        ctx.user_id(),
        MatchStatus::Responded,
        None,
    );
    let routing = reply_routing(risk_level);
    if routing.alert {
        state.bus.publish(HzEvent::ModerationAlert(ModerationAlert {
            target_type: ModerationTargetType::Reply.as_str().to_owned(),
            target_id: reply.id.clone(),
            risk_level,
            action: action::SAFETY_ROUTED.to_owned(),
            at: now,
            masking_pending: (reply.mask_state == MaskState::Pending).then_some(true),
        }));
    }
    Ok((
        StatusCode::CREATED,
        Json(SubmitReplyResponse {
            reply: SubmittedReply {
                id: reply.id,
                letter_id: reply.letter_id,
                status: reply.status,
                coached_text: reply.coached_text,
                created_at: rfc3339(reply.created_at),
                risk_level: reply.risk_level,
                mask_state: Some(reply.mask_state),
            },
            routed_to_support: routing.show_support_resources,
        }),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/replies/{id}",
    tag = "replies",
    operation_id = "deleteReply",
    params(("id" = String, Path, description = "Reply id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "The reply is deleted for good, whatever its status, with the passage comments its writer left on that letter, its translations and the feedback on it. Its place under the letter is free again, but the writer cannot answer that letter a second time"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (also for a reply somebody else wrote)", body = ErrorBody)
    )
)]
pub async fn delete_reply(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<StatusCode> {
    // Storage keeps a sealed copy by itself when a preservation request covers
    // the reply. The answer is the same either way.
    state
        .storage
        .delete_reply_with_seal(
            &id,
            ctx.user_id(),
            state.now(),
            origin::build_seal_copy_fn(state.seal.clone()),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(OpenApi)]
#[openapi(
    paths(coach, submit, delete_reply),
    components(schemas(
        CoachRequest,
        CoachResponse,
        SubmitReplyRequest,
        SubmittedReply,
        SubmitReplyResponse
    )),
    tags((name = "replies", description = "Coaching, submitting and giving feedback on replies"))
)]
pub struct RepliesApi;
