//! AI helpers for signed-in users (spec-api §7.17). Results come from the
//! injected `AiMiddleware`, which reads the live AI toggles itself: disabled
//! or failing AI yields empty sparks / unchanged text, never invented content.
//!
//! | route | limit |
//! |---|---|
//! | `POST /api/v1/ai/writing-sparks` | `writing_sparks:<userId>` (writeLetter limits) |
//! | `POST /api/v1/ai/anonymize` | `ai_anonymize:<userId>` (writeLetter limits) |

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use hz_ai::pii_local::MaskKind;
use hz_core::ai::{AiMode, WritingSparksInput};
use utoipa::OpenApi;
use zeroize::Zeroize;

use crate::api::ai::{
    AnonymizeRequest, AnonymizeResponse, WritingSparksRequest, WritingSparksResponse,
};
use crate::api::common::ErrorBody;
use crate::auth::{ConsentedUser, MaybeStaff};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::pii;
use crate::rate_limit::{RateRule, keys};
use crate::routes::letters::{is_admin, opt_language};
use crate::state::AppState;

/// v0.2.2 `writingSparksSchema` bounds (UTF-16 units after trimming).
pub const SPARK_MOOD_MAX: usize = 100;
pub const SPARK_SEED_MAX: usize = 1000;
/// Privacy-preview input bound.
pub const ANONYMIZE_MAX: usize = 5000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/ai/writing-sparks", post(writing_sparks))
        .route("/api/v1/ai/anonymize", post(anonymize))
}

#[utoipa::path(
    post,
    path = "/api/v1/ai/writing-sparks",
    tag = "ai",
    operation_id = "writingSparks",
    request_body = WritingSparksRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Gentle writing prompts (empty when AI is off or failing)", body = WritingSparksResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`mood` length_0_100, `seedText` length_0_1000, `language` enum)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED", body = ErrorBody)
    )
)]
pub async fn writing_sparks(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<WritingSparksResponse>> {
    let settings = state.settings();
    state.rate_limiter.enforce(
        &keys::writing_sparks(ctx.user_id()),
        RateRule::WriteLetter,
        &settings,
    )?;
    let admin = is_admin(staff.as_ref());
    let mut f = Fields::new(&body);
    let mut mood = f
        .opt_string_len("mood", 0, SPARK_MOOD_MAX)
        .filter(|m| !m.is_empty());
    let mut seed_text = f
        .opt_string_len("seedText", 0, SPARK_SEED_MAX)
        .filter(|s| !s.is_empty());
    let language = opt_language(&mut f, admin);
    f.finish()?;
    let locale = resolve_request_locale(
        language.as_deref(),
        &headers,
        admin,
        &settings.default_locale,
    );
    let mut external_allowed = !(state.config.local_pii.required && state.local_pii.is_none());
    let masked_mood = if let Some(mut raw) = mood.take() {
        let out = pii::mask_text(
            state.local_pii.as_deref(),
            state.config.local_pii.required,
            &raw,
            &locale,
            MaskKind::Letter,
        )
        .await;
        raw.zeroize();
        external_allowed &= out.external_ai_allowed;
        Some(out.text)
    } else {
        None
    };
    let masked_seed = if let Some(mut raw) = seed_text.take() {
        let out = pii::mask_text(
            state.local_pii.as_deref(),
            state.config.local_pii.required,
            &raw,
            &locale,
            MaskKind::Letter,
        )
        .await;
        raw.zeroize();
        external_allowed &= out.external_ai_allowed;
        Some(out.text)
    } else {
        None
    };
    if !external_allowed || !state.take_ai_allowance(&keys::ai_day(ctx.user_id())) {
        return Ok(Json(WritingSparksResponse {
            sparks: Vec::new(),
            suggested_emotion_tags: Vec::new(),
            ai_mode: AiMode::OfflineFallback,
        }));
    }
    let result = state
        .ai
        .generate_writing_sparks(WritingSparksInput {
            mood: masked_mood,
            seed_text: masked_seed,
            language: locale,
        })
        .await;
    Ok(Json(WritingSparksResponse {
        sparks: result.sparks,
        suggested_emotion_tags: result.suggested_emotion_tags,
        ai_mode: result.ai_mode,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/ai/anonymize",
    tag = "ai",
    operation_id = "anonymizeText",
    request_body = AnonymizeRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Text with personal details replaced (nothing is stored)", body = AnonymizeResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`text` length_1_5000, `language` enum)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED", body = ErrorBody)
    )
)]
pub async fn anonymize(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<AnonymizeResponse>> {
    let settings = state.settings();
    state.rate_limiter.enforce(
        &keys::ai_anonymize(ctx.user_id()),
        RateRule::WriteLetter,
        &settings,
    )?;
    let admin = is_admin(staff.as_ref());
    let mut f = Fields::new(&body);
    let text = f.string_len("text", 1, ANONYMIZE_MAX);
    let language = opt_language(&mut f, admin);
    f.finish()?;
    let Some(mut text) = text else {
        return Err(ApiError::field("text", "type"));
    };
    let locale = resolve_request_locale(
        language.as_deref(),
        &headers,
        admin,
        &settings.default_locale,
    );
    // Always runs locally (deterministic rules + optional local PII model),
    // never calls an external AI provider.
    let masked = pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &text,
        &locale,
        MaskKind::Letter,
    )
    .await;
    text.zeroize();
    Ok(Json(AnonymizeResponse {
        text: masked.text,
        flagged_terms: masked.flagged_terms,
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(writing_sparks, anonymize),
    components(schemas(
        WritingSparksRequest,
        WritingSparksResponse,
        AnonymizeRequest,
        AnonymizeResponse
    )),
    tags((name = "ai", description = "AI writing helpers (never stored)"))
)]
pub struct AiApi;
