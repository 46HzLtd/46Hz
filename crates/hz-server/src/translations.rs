//! Cache-first AI translation helpers shared by auto-translation hooks and
//! on-demand translation routes.
//!
//! Privacy invariants:
//! - Only Stage-1+Stage-2 masked text (`MaskState::Full`) is ever translated.
//! - When `HZ_AI_PII_REQUIRED=true` while local PII is disabled, zero calls go
//!   to external AI providers.
//! - Every LLM translation output is re-scrubbed through [`crate::pii::scrub_ai_output`]
//!   using the target's `MaskKind` (preserving crisis hotlines on replies).
//! - Translations are persisted in `content_translations` keyed by
//!   `(target_type, target_id, target_locale)` with a SHA-256 `source_hash` so
//!   edits invalidate stale cache entries automatically.

use hz_ai::pii_local::MaskKind;
use hz_core::ai::TranslateTextInput;
use hz_core::crypto::sha256_hex;
use hz_core::text::{detect_text_locale, needs_translation};
use hz_core::{
    ContentTranslation, ErrorCode, MaskState, TranslationTargetType, is_supported_locale,
};
use hz_storage::NewContentTranslation;

use crate::api::translations::{ContentTranslationView, TranslateContentResponse};
use crate::error::{ApiError, ApiResult};
use crate::pii;
use crate::state::AppState;

/// True when a stored row is eligible to be sent to an external AI translator:
/// its Stage-1 local masking completed (`MaskState::Full`) and the process is
/// not configured with `HZ_AI_PII_REQUIRED=true` while local PII is disabled.
pub fn external_ai_allowed_for_stored(state: &AppState, mask_state: MaskState) -> bool {
    mask_state == MaskState::Full && !(state.config.local_pii.required && state.local_pii.is_none())
}

/// Converts a stored translation row into a wire view only when its `source_hash`
/// still matches `source_text`.
pub fn view_if_fresh(
    row: &ContentTranslation,
    source_text: &str,
) -> Option<ContentTranslationView> {
    if row.source_hash == sha256_hex(source_text) {
        Some(ContentTranslationView::from_record(row))
    } else {
        None
    }
}

/// Reads a single cached translation from DB if its `source_hash` still matches.
pub async fn load_cached_view(
    state: &AppState,
    target_type: TranslationTargetType,
    target_id: &str,
    target_locale: &str,
    source_text: &str,
    mask_state: MaskState,
) -> Option<ContentTranslationView> {
    if mask_state != MaskState::Full || source_text.trim().is_empty() {
        return None;
    }
    match state
        .storage
        .get_translation(target_type, target_id, target_locale)
        .await
    {
        Ok(Some(row)) => view_if_fresh(&row, source_text),
        Ok(None) => None,
        Err(err) => {
            tracing::warn!(
                target: "hz_server::translations",
                error = %err,
                "failed to read cached translation"
            );
            None
        }
    }
}

/// Cache-first on-demand translation. `on_cache_miss` is invoked ONLY when no
/// fresh cached row exists and the text genuinely needs AI translation (so
/// rate limits never penalize DB cache hits).
#[allow(clippy::too_many_arguments)]
pub async fn translate_cached_or_live<F>(
    state: &AppState,
    target_type: TranslationTargetType,
    target_id: &str,
    source_text: &str,
    source_locale_hint: Option<&str>,
    target_locale: &str,
    mask_kind: MaskKind,
    external_ai_allowed: bool,
    on_cache_miss: F,
) -> ApiResult<TranslateContentResponse>
where
    F: FnOnce() -> ApiResult<()>,
{
    if !is_supported_locale(target_locale) {
        return Err(ApiError::field("targetLocale", "enum"));
    }
    let trimmed = source_text.trim();
    if trimmed.is_empty() {
        return Err(ApiError::not_found());
    }
    let source_hash = sha256_hex(source_text);

    // 1. Persistent DB cache hit (0 AI calls, never rate-limited).
    if let Some(existing) = state
        .storage
        .get_translation(target_type, target_id, target_locale)
        .await?
        && existing.source_hash == source_hash
    {
        return Ok(TranslateContentResponse {
            target_type,
            target_id: target_id.to_owned(),
            translation: ContentTranslationView::from_record(&existing),
            cached: true,
        });
    }

    // 2. Source is already in the target language (or has no translatable letters).
    if !needs_translation(source_text, target_locale) {
        return Ok(TranslateContentResponse {
            target_type,
            target_id: target_id.to_owned(),
            translation: ContentTranslationView {
                translated_text: source_text.to_owned(),
                target_locale: target_locale.to_owned(),
                source_locale: detect_text_locale(source_text)
                    .map(str::to_owned)
                    .or_else(|| Some(target_locale.to_owned())),
            },
            cached: true,
        });
    }

    // 3. Enforce caller rate limit only on a genuine AI cache miss.
    on_cache_miss()?;

    let settings = state.settings();
    if !external_ai_allowed || !settings.enable_ai || !settings.enable_ai_translation {
        return Err(ApiError::new(ErrorCode::AiUnavailable));
    }

    let result = state
        .ai
        .translate_text(TranslateTextInput {
            text: source_text.to_owned(),
            target_locale: target_locale.to_owned(),
            source_locale: source_locale_hint
                .map(str::to_owned)
                .or_else(|| detect_text_locale(source_text).map(str::to_owned)),
        })
        .await;

    let Some(raw_translated) = result
        .translated_text
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
    else {
        return Err(ApiError::new(ErrorCode::AiUnavailable));
    };

    let scrubbed = pii::scrub_ai_output(&raw_translated, target_locale, mask_kind);
    let stored = state
        .storage
        .upsert_translation(
            NewContentTranslation {
                target_type,
                target_id: target_id.to_owned(),
                target_locale: target_locale.to_owned(),
                source_locale: result
                    .detected_locale
                    .or_else(|| detect_text_locale(source_text).map(str::to_owned)),
                source_hash,
                translated_text: scrubbed,
                model: result.model.unwrap_or_else(|| settings.ai_model.clone()),
            },
            state.now(),
        )
        .await?;

    Ok(TranslateContentResponse {
        target_type,
        target_id: target_id.to_owned(),
        translation: ContentTranslationView::from_record(&stored),
        cached: false,
    })
}

/// Fail-safe auto-translation for:
/// 1. Non-Korean letters on preview/confirm (to `ko_KR`), and
/// 2. Approved/counselor replies to a letter (to the letter author's language).
///
/// Never fails the caller's request: returns `None` if already in the target
/// language, if AI translation is disabled/unconfigured/gated, or on error.
#[allow(clippy::too_many_arguments)]
pub async fn auto_translate_best_effort(
    state: &AppState,
    target_type: TranslationTargetType,
    target_id: &str,
    source_text: &str,
    source_locale_hint: Option<&str>,
    target_locale: &str,
    mask_kind: MaskKind,
    external_ai_allowed: bool,
) -> Option<ContentTranslationView> {
    if !external_ai_allowed || !needs_translation(source_text, target_locale) {
        return None;
    }
    let settings = state.settings();
    if !settings.enable_ai || !settings.enable_ai_translation {
        return None;
    }
    match translate_cached_or_live(
        state,
        target_type,
        target_id,
        source_text,
        source_locale_hint,
        target_locale,
        mask_kind,
        external_ai_allowed,
        || Ok(()),
    )
    .await
    {
        Ok(response) => Some(response.translation),
        Err(err) => {
            tracing::warn!(
                target: "hz_server::translations",
                target_type = target_type.as_str(),
                target_id,
                target_locale,
                code = err.code.as_str(),
                "best-effort auto-translation skipped"
            );
            None
        }
    }
}
