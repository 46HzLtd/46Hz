//! On-demand content translation for signed-in users (`POST /api/v1/translations`).
//!
//! Other people's letters and replies are never auto-translated: translation
//! starts only when the viewer requests it here, and every completed
//! translation is cached in `content_translations` so later viewers hit the DB
//! with zero extra AI calls and zero rate-limit penalty.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use hz_ai::pii_local::MaskKind;
use hz_core::routing::should_mask_letter_content;
use hz_core::{
    LetterPool, LetterStatus, MaskState, RiskLevel, TranslationTargetType, is_supported_locale,
};
use utoipa::OpenApi;

use crate::api::common::ErrorBody;
use crate::api::letters::ReplyView;
use crate::api::translations::{
    ContentTranslationView, TranslateContentRequest, TranslateContentResponse,
};
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::rate_limit::{RateRule, keys};
use crate::routes::letters::ID_MAX;
use crate::routes::pool::{is_minor, is_trust_restricted};
use crate::state::AppState;
use crate::translations::{external_ai_allowed_for_stored, translate_cached_or_live};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/translations", post(translate_content))
}

#[utoipa::path(
    post,
    path = "/api/v1/translations",
    tag = "translations",
    operation_id = "translateContent",
    request_body = TranslateContentRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Translated text (served from DB cache when available, otherwise generated once and persisted)", body = TranslateContentResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown, masked, pending local PII masking, or not visible to the caller)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`targetType` / `targetLocale` enum, `targetId` length_1_128)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (cache misses only)", body = ErrorBody),
        (status = 503, description = "AI_UNAVAILABLE (translation disabled, unconfigured, or provider error)", body = ErrorBody)
    )
)]
pub async fn translate_content(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<TranslateContentResponse>> {
    let settings = state.settings();
    let mut f = Fields::new(&body);
    let target_type = f.enum_value("targetType", |v| {
        TranslationTargetType::parse(&v.to_ascii_uppercase())
    });
    let target_id = f.string_len("targetId", 1, ID_MAX);
    let requested_locale = f.opt_enum("targetLocale", |v| {
        is_supported_locale(v).then(|| v.to_owned())
    });
    f.finish()?;
    let (Some(target_type), Some(target_id)) = (target_type, target_id) else {
        return Err(ApiError::field("*", "type"));
    };

    let target_locale = match requested_locale {
        Some(loc) => loc,
        None => {
            let fallback = if is_supported_locale(&ctx.user.language) {
                ctx.user.language.as_str()
            } else {
                settings.default_locale.as_str()
            };
            resolve_request_locale(None, &headers, false, fallback)
        }
    };

    let now = state.now();
    let (source_text, source_hint, mask_kind, mask_state) = match target_type {
        TranslationTargetType::Letter => {
            let letter = state
                .storage
                .get_letter(&target_id)
                .await?
                .ok_or_else(ApiError::not_found)?;
            if letter.mask_state != MaskState::Full {
                return Err(ApiError::not_found());
            }
            let readable = if letter.author_id == ctx.user_id() {
                letter.status == LetterStatus::Draft
                    || !should_mask_letter_content(letter.status, letter.risk_level)
            } else if !is_minor(&ctx)
                && !is_trust_restricted(&ctx, &settings)
                && letter.status == LetterStatus::Approved
                && letter.risk_level == RiskLevel::Normal
                && letter.pool == LetterPool::Peer
                && letter.available_at <= now
            {
                true
            } else if let Some(detail) = state
                .storage
                .letter_detail(&target_id, ctx.user_id(), now)
                .await?
            {
                !should_mask_letter_content(detail.letter.status, detail.letter.risk_level)
            } else {
                false
            };
            if !readable {
                return Err(ApiError::not_found());
            }
            (
                letter.processed_text,
                Some(letter.language),
                MaskKind::Letter,
                letter.mask_state,
            )
        }
        TranslationTargetType::Reply => {
            let reply = state
                .storage
                .get_reply(&target_id)
                .await?
                .ok_or_else(ApiError::not_found)?;
            if reply.mask_state != MaskState::Full {
                return Err(ApiError::not_found());
            }
            let detail = state
                .storage
                .letter_detail(&reply.letter_id, ctx.user_id(), now)
                .await?
                .ok_or_else(ApiError::not_found)?;
            let masked = should_mask_letter_content(detail.letter.status, detail.letter.risk_level);
            let visible = ReplyView::visible(
                &detail.replies,
                masked,
                detail.letter.pool,
                detail.viewer_is_author,
            );
            if !visible.iter().any(|r| r.id == reply.id) {
                return Err(ApiError::not_found());
            }
            (reply.coached_text, None, MaskKind::Reply, reply.mask_state)
        }
    };

    let response = translate_cached_or_live(
        &state,
        target_type,
        &target_id,
        &source_text,
        source_hint.as_deref(),
        &target_locale,
        mask_kind,
        external_ai_allowed_for_stored(&state, mask_state),
        || {
            state
                .rate_limiter
                .enforce(
                    &keys::translate(ctx.user_id()),
                    RateRule::CoachReply,
                    &settings,
                )
                .map(|_| ())
        },
    )
    .await?;

    Ok(Json(response))
}

#[derive(OpenApi)]
#[openapi(
    paths(translate_content),
    components(schemas(
        ContentTranslationView,
        TranslateContentRequest,
        TranslateContentResponse
    )),
    tags((name = "translations", description = "On-demand AI translation with persistent DB caching"))
)]
pub struct TranslationsApi;
