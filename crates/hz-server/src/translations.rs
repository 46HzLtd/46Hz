//! Cache-first AI translation helpers shared by auto-translation hooks and
//! on-demand translation routes.
//!
//! Privacy invariants:
//! - Only locally masked text is ever sent to a provider. `MaskState::Full` in
//!   the database does not prove that by itself: a counselor's reply is stored
//!   as written, and older rows were masked by rules alone. So whatever was not
//!   masked in the same request is masked again here ([`SourceMasking`]). The
//!   stored text, its hash and what people read stay as they are.
//! - When the local PII model fails, or `HZ_AI_PII_REQUIRED=true` while it is
//!   disabled, nothing goes to external AI providers.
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
use crate::rate_limit::keys;
use crate::state::AppState;

/// Where a text that is about to be translated was masked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMasking {
    /// By [`pii::mask_text`] in this very request.
    InThisRequest,
    /// Read from the database: masked once more before it is sent. Callers
    /// still refuse a row that is not `MaskState::Full`.
    Unknown,
}

/// `HZ_AI_PII_REQUIRED=true` while the local PII model is disabled: nothing may
/// go to an external provider.
fn external_ai_blocked(state: &AppState) -> bool {
    state.config.local_pii.required && state.local_pii.is_none()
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
    masking: SourceMasking,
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

    let settings = state.ai_settings();
    if external_ai_blocked(state) || !settings.enable_ai || !settings.enable_ai_translation {
        return Err(ApiError::new(ErrorCode::AiUnavailable));
    }

    // 4. Nothing but masked text leaves the server.
    let detected = detect_text_locale(source_text);
    let text = match masking {
        SourceMasking::InThisRequest => source_text.to_owned(),
        SourceMasking::Unknown => {
            let masked = pii::mask_text(
                state.local_pii.as_deref(),
                state.config.local_pii.required,
                source_text,
                detected.or(source_locale_hint).unwrap_or("ko_KR"),
                mask_kind,
            )
            .await;
            if !masked.external_ai_allowed {
                return Err(ApiError::new(ErrorCode::AiUnavailable));
            }
            masked.text
        }
    };

    let result = state
        .ai
        .translate_text(TranslateTextInput {
            text,
            target_locale: target_locale.to_owned(),
            source_locale: source_locale_hint.or(detected).map(str::to_owned),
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
                    .or_else(|| detected.map(str::to_owned)),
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

/// Takes a live translation from the daily AI allowance of a person; beyond it
/// there is none, as with the AI off.
pub fn take_translation(state: &AppState, user_id: &str) -> ApiResult<()> {
    if state.take_ai_allowance(&keys::ai_day(user_id)) {
        Ok(())
    } else {
        Err(ApiError::new(ErrorCode::AiUnavailable))
    }
}

/// Fail-safe auto-translation for:
/// 1. Non-Korean letters on preview/confirm (to `ko_KR`), and
/// 2. Approved/counselor replies to a letter (to the letter author's language).
///
/// Never fails the caller's request: returns `None` if already in the target
/// language, if AI translation is disabled/unconfigured/gated, or on error. A
/// live call for what a person just wrote comes out of their daily AI
/// allowance (`person`, a user id); `None` when staff caused it.
#[allow(clippy::too_many_arguments)]
pub async fn auto_translate_best_effort(
    state: &AppState,
    target_type: TranslationTargetType,
    target_id: &str,
    source_text: &str,
    source_locale_hint: Option<&str>,
    target_locale: &str,
    mask_kind: MaskKind,
    masking: SourceMasking,
    person: Option<&str>,
) -> Option<ContentTranslationView> {
    if external_ai_blocked(state) || !needs_translation(source_text, target_locale) {
        return None;
    }
    let settings = state.ai_settings();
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
        masking,
        || match person {
            Some(id) => take_translation(state, id),
            None => Ok(()),
        },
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
