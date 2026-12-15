//! On-demand content translation for staff (`POST /api/v1/admin/translations`).
//!
//! Guard: [`Moderator`] (ADMIN | MODERATOR — covers both moderation screens and
//! `/admin/counsel`). Every request passes through `access_log::middleware` and
//! records the target & data subject in `staff_access_log`.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use hz_ai::pii_local::MaskKind;
use hz_core::{MaskState, TranslationTargetType, is_supported_locale};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::common::ErrorBody;
use crate::api::translations::{
    ContentTranslationView, TranslateContentRequest, TranslateContentResponse,
};
use crate::auth::Moderator;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::routes::letters::ID_MAX;
use crate::state::AppState;
use crate::translations::{external_ai_allowed_for_stored, translate_cached_or_live};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/admin/translations", post(translate_admin_content))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/translations",
    tag = "admin",
    operation_id = "translateAdminContent",
    request_body = TranslateContentRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Translated masked letter or reply text for staff review (default targetLocale: ko_KR; DB-cached)", body = TranslateContentResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown or still awaiting local PII masking)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`targetType` / `targetLocale` enum, `targetId` length_1_128)", body = ErrorBody),
        (status = 503, description = "AI_UNAVAILABLE (translation disabled, unconfigured, or provider error)", body = ErrorBody)
    )
)]
pub async fn translate_admin_content(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<TranslateContentResponse>> {
    let mut f = Fields::new(&body);
    let target_type = f.enum_value("targetType", |v| {
        TranslationTargetType::parse(&v.to_ascii_uppercase())
    });
    let target_id = f.string_len("targetId", 1, ID_MAX);
    let target_locale = f
        .opt_enum("targetLocale", |v| {
            is_supported_locale(v).then(|| v.to_owned())
        })
        .unwrap_or_else(|| "ko_KR".to_owned());
    f.finish()?;
    let (Some(target_type), Some(target_id)) = (target_type, target_id) else {
        return Err(ApiError::field("*", "type"));
    };

    let (source_text, source_hint, mask_kind, mask_state) = match target_type {
        TranslationTargetType::Letter => {
            let letter = state
                .storage
                .get_letter(&target_id)
                .await?
                .ok_or_else(ApiError::not_found)?;
            tracked.set_target("LETTER", Some(&letter.id), Some(&letter.author_id));
            if letter.mask_state != MaskState::Full {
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
            tracked.set_target("REPLY", Some(&reply.id), Some(&reply.responder_id));
            if reply.mask_state != MaskState::Full {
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
        || Ok(()),
    )
    .await?;

    Ok(Json(response))
}

#[derive(OpenApi)]
#[openapi(
    paths(translate_admin_content),
    components(schemas(
        ContentTranslationView,
        TranslateContentRequest,
        TranslateContentResponse
    ))
)]
pub struct AdminTranslationsApi;
