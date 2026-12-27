//! Author-side letters (spec-api §7.1–§7.9). Every route needs an active
//! user (`401 UNAUTHENTICATED`, `403 SUSPENDED`).
//!
//! | route | notes |
//! |---|---|
//! | `POST /api/v1/letters/preview` | `write_letter:<userId>` limit, AI screening, persists a DRAFT |
//! | `GET /api/v1/letters/{id}/draft` | the author's DRAFT, else `404 DRAFT_NOT_FOUND` |
//! | `DELETE /api/v1/letters/{id}/draft` | idempotent `204` |
//! | `POST /api/v1/letters` | `confirm_letter:<userId>` limit (writeLetter limits); confirm: edited text is re-anonymized + re-screened (risk only escalates), safety routing (HIGH at the most: only a person rejects a letter), `moderation.alert` for HIGH; the pool from the author's age band (14 to 17: `COUNSELOR`, `counsel.letter`); one sealed origin record ([`crate::origin`]) in the same transaction |
//! | `GET /api/v1/letters/inbox` | own confirmed letters (no DRAFT, masked text `null`), sent and delivered replies |
//! | `GET /api/v1/letters/{id}` | author or responder; masking, `isMine` / `canDelete`, resonance meter |
//! | `POST /api/v1/letters/{id}/expand` | harmonic 7 → live `expandedMaxReplies`, `409 ALREADY_EXPANDED`, masked `409 LETTER_MASKED` |
//! | `PATCH /api/v1/letters/{id}/reply-type` | desired reply type |
//! | `DELETE /api/v1/letters/{id}` | hard delete (cascade) + audit |
//!
//! Also home of the small request helpers shared by the other stage-B route
//! modules (language validation, integer query parameters).

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use hz_ai::offline::{screen_risk_level, screen_spam_offline};
use hz_ai::pii_local::MaskKind;
use hz_core::ai::{AiMode, AnonymizationInput, ProcessLetterInput, RiskClassificationInput};
use hz_core::domain::{DEBUG_LOCALE, is_supported_locale};
use hz_core::events::{CounselLetter, HzEvent, LeaseUpdated, ModerationAlert};
use hz_core::moderation::action;
use hz_core::routing::{should_mask_letter_content, should_show_support_resources};
use hz_core::settings::FieldError;
use hz_core::{
    ErrorCode, LetterPool, LetterStatus, MaskState, MatchStatus, ModerationTargetType,
    OriginTargetType, ReplyType, RiskLevel, TranslationTargetType, new_id,
};
use hz_storage::{ConfirmDraft, NewDraft};
use utoipa::OpenApi;
use zeroize::Zeroize;

use crate::client_ip::ClientIp;
use crate::origin::{self, OriginTarget};
use crate::pending_drain::{self, PendingLetterPayload};
use crate::pii;

use crate::api::common::ErrorBody;
use crate::api::letters::{
    CommentView, ConfirmRequest, ConfirmResponse, ConfirmedLetter, DraftAnalysis,
    DraftAnonymization, DraftRisk, ExpandResponse, InboxLetter, InboxQuery, InboxResponse,
    LetterDetailResponse, LetterDraft, PreviewRequest, ReceivedReplyDto, ReplyTypeRequest,
    ReplyTypeResponse, ReplyView, ResonanceState, SentReplyDto,
};
use crate::api::{limits, rfc3339, rfc3339_opt};
use crate::auth::{AuthUser, ConsentedUser, MaybeStaff, StaffSession};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody, query_pairs};
use crate::locale::resolve_request_locale;
use crate::rate_limit::{RateRule, keys};
use crate::state::AppState;
use crate::translations::SourceMasking;

/// Upper bound for client-supplied entity ids (cuid2 ids are 24 characters).
pub(crate) const ID_MAX: usize = 128;
/// `GET /letters/inbox` list sizes.
const INBOX_DEFAULT: u32 = 10;
const INBOX_MAX: u32 = 50;
/// Sent replies: a person deletes the ones they wrote from this list, so it
/// reaches much further back than the newest page.
const INBOX_SENT_MAX: u32 = 500;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/letters", post(confirm))
        .route("/api/v1/letters/preview", post(preview))
        .route("/api/v1/letters/inbox", get(inbox))
        .route("/api/v1/letters/{id}", get(detail).delete(delete_letter))
        .route(
            "/api/v1/letters/{id}/draft",
            get(get_draft).delete(cancel_draft),
        )
        .route("/api/v1/letters/{id}/expand", post(expand))
        .route("/api/v1/letters/{id}/reply-type", patch(reply_type))
}

// ───────────────────────────── shared helpers ─────────────────────────────

pub(crate) fn is_admin(staff: Option<&StaffSession>) -> bool {
    staff.is_some_and(|s| s.is_admin())
}

/// A client-chosen locale: supported locales, or `debug` for ADMIN staff.
/// Blank means "not given". Errors are field codes (`enum`, `debug_requires_admin`).
pub(crate) fn validate_language(value: &str, admin: bool) -> Result<Option<String>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        Ok(None)
    } else if value == DEBUG_LOCALE {
        if admin {
            Ok(Some(value.to_owned()))
        } else {
            Err("debug_requires_admin")
        }
    } else if is_supported_locale(value) {
        Ok(Some(value.to_owned()))
    } else {
        Err("enum")
    }
}

/// Optional body field `language` (see [`validate_language`]).
pub(crate) fn opt_language(f: &mut Fields<'_>, admin: bool) -> Option<String> {
    let value = f.opt_string("language")?;
    match validate_language(&value, admin) {
        Ok(found) => found,
        Err(code) => {
            f.push("language", code);
            None
        }
    }
}

/// Optional query parameter `language` (see [`validate_language`]).
pub(crate) fn query_language(
    pairs: &BTreeMap<String, String>,
    admin: bool,
    errors: &mut Vec<FieldError>,
) -> Option<String> {
    match validate_language(pairs.get("language")?, admin) {
        Ok(found) => found,
        Err(code) => {
            errors.push(FieldError::new("language", code));
            None
        }
    }
}

/// Integer query parameter in `min..=max`; absent or blank → `default`.
/// Non-integers are `type`, out of range `range_{min}_{max}`.
pub(crate) fn query_u32(
    pairs: &BTreeMap<String, String>,
    key: &str,
    default: u32,
    (min, max): (u32, u32),
    errors: &mut Vec<FieldError>,
) -> u32 {
    let Some(raw) = pairs.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) else {
        return default;
    };
    match raw.parse::<i64>() {
        Ok(n) if (i64::from(min)..=i64::from(max)).contains(&n) => {
            u32::try_from(n).unwrap_or(default)
        }
        Ok(_) => {
            errors.push(FieldError::new(key, &format!("range_{min}_{max}")));
            default
        }
        Err(_) => {
            errors.push(FieldError::new(key, "type"));
            default
        }
    }
}

/// `debug` is a display mode: drafts are stored in the default locale.
fn stored_language(locale: &str, default_locale: &str) -> String {
    if is_supported_locale(locale) {
        locale.to_owned()
    } else {
        default_locale.to_owned()
    }
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

// ───────────────────────────── handlers ─────────────────────────────

#[utoipa::path(
    post,
    path = "/api/v1/letters/preview",
    tag = "letters",
    operation_id = "previewLetter",
    request_body = PreviewRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "DRAFT created from the AI-processed text (with the screening analysis)", body = LetterDraft),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`rawText` length_40_4000, `language` enum) | SPAM_DETECTED (`rawText` `spam_repetitive` / `spam_links` / `spam_duplicate` / `spam_ai`; never emitted when crisis risk is HIGH or BLOCKED)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (write_letter)", body = ErrorBody)
    )
)]
pub async fn preview(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    MaybeStaff(staff): MaybeStaff,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<LetterDraft>)> {
    let settings = state.settings();
    state.rate_limiter.enforce(
        &keys::write_letter(ctx.user_id()),
        RateRule::WriteLetter,
        &settings,
    )?;
    let admin = is_admin(staff.as_ref());
    let mut f = Fields::new(&body);
    let raw_text = f.string_len("rawText", limits::LETTER_MIN, limits::LETTER_MAX);
    let language = opt_language(&mut f, admin);
    f.finish()?;
    let Some(mut raw_text) = raw_text else {
        return Err(ApiError::field("rawText", "type"));
    };
    let locale = resolve_request_locale(
        language.as_deref(),
        &headers,
        admin,
        &settings.default_locale,
    );

    // 1. Offline crisis screen on unmasked text (crisis ALWAYS overrides spam).
    let raw_screen = screen_risk_level(&raw_text);
    let now = state.now();
    let crisis_signal = matches!(raw_screen, Some(RiskLevel::High | RiskLevel::Blocked));
    if !crisis_signal {
        if let Some(reason) = screen_spam_offline(&raw_text) {
            raw_text.zeroize();
            return Err(ApiError::with_fields(
                ErrorCode::SpamDetected,
                vec![FieldError::new("rawText", reason.code())],
            ));
        }
        if state
            .spam_guard
            .check_duplicate(ctx.user_id(), &raw_text, now)
        {
            raw_text.zeroize();
            return Err(ApiError::with_fields(
                ErrorCode::SpamDetected,
                vec![FieldError::new("rawText", "spam_duplicate")],
            ));
        }
    }
    // 2. Seal unmasked original text (`46hz-raw-v1`) before masking; never fails submission.
    let letter_id = new_id();
    let raw_seal = origin::seal_raw_text(
        state.seal.as_deref(),
        OriginTargetType::Letter,
        &letter_id,
        &raw_text,
        None,
        None,
        now,
    );
    // 3–4. Local Stage 1 PII masking (rules + optional local model + suffix pass).
    let masked = pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &raw_text,
        &locale,
        MaskKind::Letter,
    )
    .await;
    // 8. Wipe unmasked text from memory as soon as sealing and masking finish.
    raw_text.zeroize();

    let masked_screen = screen_risk_level(&masked.text);
    if !crisis_signal
        && !matches!(masked_screen, Some(RiskLevel::High | RiskLevel::Blocked))
        && state
            .spam_guard
            .check_duplicate(ctx.user_id(), &masked.text, now)
    {
        return Err(ApiError::with_fields(
            ErrorCode::SpamDetected,
            vec![FieldError::new("rawText", "spam_duplicate")],
        ));
    }
    let ai_input = ProcessLetterInput {
        text: masked.text.clone(),
        language: locale.clone(),
        preferred_reply_type: ctx.user.preferred_reply_type,
    };
    let ask_ai =
        masked.external_ai_allowed && state.take_ai_allowance(&keys::ai_day(ctx.user_id()));
    let mut result = if ask_ai {
        let mut res = state.ai.process_letter(ai_input).await;
        res.processed_text = pii::scrub_ai_output(&res.processed_text, &locale, MaskKind::Letter);
        res
    } else {
        hz_ai::offline_processed_letter(&ai_input, AiMode::OfflineFallback)
    };

    let mut final_risk = result
        .risk
        .level
        .combine_for_letter(masked.risk_hint.minimum_risk_level());
    for level in [raw_screen, masked_screen].into_iter().flatten() {
        final_risk = final_risk.combine_for_letter(level);
    }
    if final_risk != result.risk.level {
        result.risk.level = final_risk;
        result.risk.peer_safe = final_risk == RiskLevel::Normal;
        if matches!(final_risk, RiskLevel::High | RiskLevel::Blocked)
            && result.risk.support_message.is_none()
        {
            result.risk.support_message =
                hz_ai::offline::fail_safe_risk(&masked.text, &locale).support_message;
        }
    }
    // Stage 2 AI spam signal: only honored when risk is NOT HIGH or BLOCKED.
    if matches!(final_risk, RiskLevel::Normal | RiskLevel::Sensitive) && result.risk.spam {
        return Err(ApiError::with_fields(
            ErrorCode::SpamDetected,
            vec![FieldError::new("rawText", "spam_ai")],
        ));
    }
    let flagged_terms =
        pii::merge_flagged_terms(masked.flagged_terms, result.anonymization.flagged_terms);

    let stored_lang = stored_language(&locale, &settings.default_locale);
    let preview_raw = masked.text.clone();
    let preview_processed = result.processed_text.clone();
    let (db_raw, db_processed, mask_state, pending_text) = if masked.pending_masking {
        let mut payload = PendingLetterPayload {
            raw_text: masked.text,
            processed_text: result.processed_text,
            language: stored_lang.clone(),
        };
        let encrypted = pending_drain::encrypt_letter(&state.pending_cipher, &letter_id, &payload);
        payload.zeroize();
        (
            String::new(),
            String::new(),
            MaskState::Pending,
            Some(encrypted),
        )
    } else {
        (masked.text, result.processed_text, MaskState::Full, None)
    };

    let letter = state
        .storage
        .create_draft(
            NewDraft {
                letter_id: Some(letter_id),
                author_id: ctx.user.id.clone(),
                raw_text: db_raw,
                processed_text: db_processed,
                emotion_tags: result.emotion_tags,
                situation_tags: result.situation_tags,
                desired_reply_type: result.desired_reply_type,
                risk_level: result.risk.level,
                language: stored_lang,
                max_replies: settings.default_max_replies,
                raw_seal,
                mask_state,
                pending_text,
            },
            now,
        )
        .await?;
    let analysis = DraftAnalysis {
        risk: DraftRisk {
            level: result.risk.level,
            reasons: result.risk.reasons,
            peer_safe: result.risk.peer_safe,
            support_message: result.risk.support_message,
        },
        anonymization: DraftAnonymization { flagged_terms },
        ai_mode: result.ai_mode,
    };
    let mut draft_dto = LetterDraft::from_letter(&letter, Some(analysis));
    if letter.mask_state == MaskState::Pending {
        // Return the author's own rule-masked preview text in memory so they
        // can review and confirm while readable DB columns remain empty.
        draft_dto.raw_text = preview_raw;
        draft_dto.processed_text = preview_processed;
    } else if ask_ai {
        // Non-Korean drafts get a best-effort Korean translation right after
        // Stage 1+2 masking, cached in DB so /write/review and staff screens
        // show the Korean translation with a dropdown for the original text.
        draft_dto.korean_translation = crate::translations::auto_translate_best_effort(
            &state,
            TranslationTargetType::Letter,
            &letter.id,
            &letter.processed_text,
            Some(&letter.language),
            "ko_KR",
            MaskKind::Letter,
            SourceMasking::InThisRequest,
            Some(ctx.user_id()),
        )
        .await;
    }
    Ok((StatusCode::CREATED, Json(draft_dto)))
}

#[utoipa::path(
    get,
    path = "/api/v1/letters/{id}/draft",
    tag = "letters",
    operation_id = "getLetterDraft",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The caller's DRAFT", body = LetterDraft),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "DRAFT_NOT_FOUND (unknown, not the author, or no longer a draft)", body = ErrorBody)
    )
)]
pub async fn get_draft(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<LetterDraft>> {
    let draft = state
        .storage
        .get_draft(ctx.user_id(), &id)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::DraftNotFound))?;
    let mut dto = LetterDraft::from_letter(&draft, None);
    if draft.mask_state == MaskState::Pending
        && let Some(encrypted) = state
            .storage
            .get_draft_pending_text(ctx.user_id(), &id)
            .await?
        && let Ok(mut payload) =
            pending_drain::decrypt_letter(&state.pending_cipher, &draft.id, &encrypted)
    {
        dto.raw_text = std::mem::take(&mut payload.raw_text);
        dto.processed_text = std::mem::take(&mut payload.processed_text);
        payload.zeroize();
    } else if draft.mask_state == MaskState::Full {
        dto.korean_translation = crate::translations::load_cached_view(
            &state,
            TranslationTargetType::Letter,
            &draft.id,
            "ko_KR",
            &draft.processed_text,
            draft.mask_state,
        )
        .await;
    }
    Ok(Json(dto))
}

#[utoipa::path(
    delete,
    path = "/api/v1/letters/{id}/draft",
    tag = "letters",
    operation_id = "cancelLetterDraft",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "The caller's DRAFT is gone (idempotent)"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody)
    )
)]
pub async fn cancel_draft(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<StatusCode> {
    state.storage.cancel_draft(ctx.user_id(), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/api/v1/letters",
    tag = "letters",
    operation_id = "confirmLetter",
    request_body = ConfirmRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Submitted: PENDING, or ROUTED_TO_SUPPORT with `routedToSupport` (nothing automatic rejects a letter; servers before 2026-12 also answered REJECTED); `pool` COUNSELOR for someone aged 14 to 17 (a counselor answers; `counsel.letter` to counselors)", body = ConfirmResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 404, description = "DRAFT_NOT_FOUND", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`processedText` length_20_4000)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (confirm_letter, writeLetter limits)", body = ErrorBody)
    )
)]
pub async fn confirm(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    client: ClientIp,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<ConfirmResponse>> {
    state.rate_limiter.enforce(
        &keys::confirm_letter(ctx.user_id()),
        RateRule::WriteLetter,
        &state.settings(),
    )?;
    let mut f = Fields::new(&body);
    let letter_id = f.string_len("letterId", 1, ID_MAX);
    let processed = f.string_len("processedText", limits::REVIEW_MIN, limits::REVIEW_MAX);
    f.finish()?;
    let (Some(letter_id), Some(mut processed)) = (letter_id, processed) else {
        return Err(ApiError::field("*", "type"));
    };
    let mut draft = state
        .storage
        .get_draft(ctx.user_id(), &letter_id)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::DraftNotFound))?;

    let now = state.now();
    let mut prior_pending = if draft.mask_state == MaskState::Pending {
        state
            .storage
            .get_draft_pending_text(ctx.user_id(), &letter_id)
            .await?
            .and_then(|enc| {
                pending_drain::decrypt_letter(&state.pending_cipher, &letter_id, &enc).ok()
            })
    } else {
        None
    };
    if draft.mask_state == MaskState::Pending && prior_pending.is_none() {
        // The queue masked the draft between the two reads: its text is there now.
        draft = state
            .storage
            .get_draft(ctx.user_id(), &letter_id)
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::DraftNotFound))?;
    }
    let reprocessed = match &prior_pending {
        Some(prior) => processed != prior.processed_text.trim(),
        None => draft.mask_state == MaskState::Pending || processed != draft.processed_text.trim(),
    };

    let (
        raw_text_update,
        processed_text,
        origin_text,
        risk_level,
        edit_sealed,
        mask_state,
        pending_text,
    ) = if reprocessed || draft.mask_state == MaskState::Pending {
        let raw_screen = screen_risk_level(&processed);
        let edit_seal = if reprocessed {
            origin::seal_raw_text(
                state.seal.as_deref(),
                OriginTargetType::Letter,
                &letter_id,
                &processed,
                None,
                None,
                now,
            )
            .sealed
        } else {
            None
        };
        let masked_proc = pii::mask_text(
            state.local_pii.as_deref(),
            state.config.local_pii.required,
            &processed,
            &draft.language,
            MaskKind::Letter,
        )
        .await;
        processed.zeroize();
        let masked_screen = screen_risk_level(&masked_proc.text);

        // If the draft had a pending raw_text, try masking it too (or reuse
        // masked_proc when they are identical).
        let (candidate_raw, raw_pending, raw_risk_hint) =
            if let Some(prior) = prior_pending.as_ref() {
                if prior.raw_text.trim() == prior.processed_text.trim() && !reprocessed {
                    (
                        Some(masked_proc.text.clone()),
                        masked_proc.pending_masking,
                        masked_proc.risk_hint,
                    )
                } else if masked_proc.pending_masking {
                    // Local model is already failing; skip redundant second call.
                    (
                        Some(prior.raw_text.clone()),
                        true,
                        hz_ai::pii_local::LocalRiskHint::None,
                    )
                } else {
                    let m = pii::mask_text(
                        state.local_pii.as_deref(),
                        state.config.local_pii.required,
                        &prior.raw_text,
                        &draft.language,
                        MaskKind::Letter,
                    )
                    .await;
                    (Some(m.text), m.pending_masking, m.risk_hint)
                }
            } else {
                (None, false, hz_ai::pii_local::LocalRiskHint::None)
            };
        if let Some(mut prior) = prior_pending.take() {
            prior.zeroize();
        }

        let still_pending = masked_proc.pending_masking || raw_pending;
        let (final_text, ai_risk) = if !still_pending
            && masked_proc.external_ai_allowed
            && reprocessed
            && state.take_ai_allowance(&keys::ai_day(ctx.user_id()))
        {
            let (anonymized, risk) = tokio::join!(
                state.ai.anonymize(AnonymizationInput {
                    text: masked_proc.text.clone(),
                    language: draft.language.clone(),
                }),
                state.ai.classify_risk(RiskClassificationInput {
                    text: masked_proc.text.clone(),
                    language: draft.language.clone(),
                }),
            );
            (
                pii::scrub_ai_output(anonymized.text.trim(), &draft.language, MaskKind::Letter),
                risk.level,
            )
        } else {
            (
                masked_proc.text.trim().to_owned(),
                if reprocessed || still_pending {
                    RiskLevel::Sensitive
                } else {
                    draft.risk_level
                },
            )
        };
        let mut risk_level = draft
            .risk_level
            .combine_for_letter(masked_proc.risk_hint.minimum_risk_level())
            .combine_for_letter(raw_risk_hint.minimum_risk_level())
            .combine_for_letter(ai_risk);
        for level in [raw_screen, masked_screen].into_iter().flatten() {
            risk_level = risk_level.combine_for_letter(level);
        }

        if still_pending {
            let mut payload = PendingLetterPayload {
                raw_text: candidate_raw.unwrap_or_else(|| draft.raw_text.clone()),
                processed_text: final_text.clone(),
                language: draft.language.clone(),
            };
            let encrypted =
                pending_drain::encrypt_letter(&state.pending_cipher, &letter_id, &payload);
            payload.zeroize();
            (
                Some(String::new()),
                String::new(),
                final_text,
                risk_level,
                edit_seal,
                Some(MaskState::Pending),
                Some(encrypted),
            )
        } else {
            (
                candidate_raw,
                final_text.clone(),
                final_text,
                risk_level,
                edit_seal,
                Some(MaskState::Full),
                None,
            )
        }
    } else {
        (
            None,
            processed.clone(),
            processed,
            draft.risk_level,
            None,
            None,
            None,
        )
    };

    // Sealed before the write transaction, so the embedded writer lock is
    // never held during the signing and encryption.
    let origin = origin::collect(
        state.seal.as_deref(),
        &client,
        &headers,
        OriginTarget {
            kind: OriginTargetType::Letter,
            id: &letter_id,
            user_id: ctx.user_id(),
            client: origin::submission_client(ctx.session.client, &headers),
            text: &origin_text,
        },
        now,
    );
    let letter = state
        .storage
        .confirm_draft(
            ConfirmDraft {
                author_id: ctx.user.id.clone(),
                letter_id,
                raw_text: raw_text_update,
                processed_text,
                risk_level,
                origin,
                edit_sealed,
                mask_state,
                pending_text,
            },
            now,
        )
        .await?;
    state
        .spam_guard
        .record_confirmed(ctx.user_id(), &origin_text, now);
    if !draft.raw_text.is_empty() && draft.raw_text != origin_text {
        state
            .spam_guard
            .record_confirmed(ctx.user_id(), &draft.raw_text, now);
    }
    // If the author edited the draft (or local PII masking just completed),
    // refresh the cached Korean translation for non-Korean letters. Unchanged
    // drafts keep the DB-cached translation written during preview (0 AI calls).
    if (reprocessed || draft.mask_state == MaskState::Pending)
        && letter.mask_state == MaskState::Full
    {
        let _ = crate::translations::auto_translate_best_effort(
            &state,
            TranslationTargetType::Letter,
            &letter.id,
            &letter.processed_text,
            Some(&letter.language),
            "ko_KR",
            MaskKind::Letter,
            SourceMasking::InThisRequest,
            Some(ctx.user_id()),
        )
        .await;
    }
    let routed_to_support = should_show_support_resources(letter.risk_level);
    let masking_pending = letter.mask_state == MaskState::Pending;
    // Also while its personal data waits to be masked: staff cannot open it yet,
    // but they know that somebody is in danger and that the masking must work.
    if routed_to_support {
        state.bus.publish(HzEvent::ModerationAlert(ModerationAlert {
            target_type: ModerationTargetType::Letter.as_str().to_owned(),
            target_id: letter.id.clone(),
            risk_level: letter.risk_level,
            action: action::SAFETY_ROUTED.to_owned(),
            at: now,
            masking_pending: masking_pending.then_some(true),
        }));
    }
    // A letter of someone aged 14 to 17 waits for a counselor (a HIGH one too:
    // it is listed first).
    if !masking_pending && letter.pool == LetterPool::Counselor {
        state.bus.publish(HzEvent::CounselLetter(CounselLetter {
            letter_id: letter.id.clone(),
            risk_level: letter.risk_level,
            at: now,
        }));
    }
    Ok(Json(ConfirmResponse {
        letter: ConfirmedLetter {
            masked: should_mask_letter_content(letter.status, letter.risk_level),
            id: letter.id,
            status: letter.status,
            risk_level: letter.risk_level,
            processed_text: letter.processed_text,
            pool: Some(letter.pool),
            mask_state: Some(letter.mask_state),
        },
        routed_to_support,
        reprocessed,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/letters/inbox",
    tag = "letters",
    operation_id = "getInbox",
    params(InboxQuery),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Own confirmed letters (never an unsent DRAFT), sent replies and delivered replies", body = InboxResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`sentLimit` range_1_500, `receivedLimit` range_1_50)", body = ErrorBody)
    )
)]
pub async fn inbox(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    uri: Uri,
) -> ApiResult<Json<InboxResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let sent = (1, INBOX_SENT_MAX);
    let sent_limit = query_u32(&pairs, "sentLimit", INBOX_DEFAULT, sent, &mut errors);
    let received = (1, INBOX_MAX);
    let received_limit = query_u32(
        &pairs,
        "receivedLimit",
        INBOX_DEFAULT,
        received,
        &mut errors,
    );
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let now = state.now();
    let me = ctx.user_id();
    let (letters, sent, received) = tokio::try_join!(
        state.storage.list_author_letters(me, now),
        state.storage.list_sent_replies(me, sent_limit),
        state.storage.list_received_replies(me, now, received_limit),
    )?;
    let letter_locales: std::collections::HashMap<&str, String> = letters
        .iter()
        .map(|l| {
            (
                l.id.as_str(),
                hz_core::text::effective_letter_locale(&l.processed_text, &l.language),
            )
        })
        .collect();
    let received_ids: Vec<String> = received.iter().map(|r| r.id.clone()).collect();
    let cached_reply_translations = if received_ids.is_empty() {
        Vec::new()
    } else {
        state
            .storage
            .list_translations(TranslationTargetType::Reply, &received_ids, None)
            .await
            .unwrap_or_default()
    };
    let received_replies: Vec<ReceivedReplyDto> = received
        .iter()
        .map(|r| {
            let mut dto = ReceivedReplyDto::from_row(r);
            if let Some(target_locale) = letter_locales.get(r.letter_id.as_str()) {
                dto.auto_translation = cached_reply_translations
                    .iter()
                    .find(|tr| tr.target_id == r.id && tr.target_locale == *target_locale)
                    .and_then(|tr| crate::translations::view_if_fresh(tr, &r.coached_text));
            }
            dto
        })
        .collect();
    Ok(Json(InboxResponse {
        letters: letters.iter().map(InboxLetter::from_preview).collect(),
        sent_replies: sent.iter().map(SentReplyDto::from_row).collect(),
        received_replies,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/letters/{id}",
    tag = "letters",
    operation_id = "getLetter",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The letter for its author or a responder (masked when not peer-safe); `pool` for its author only", body = LetterDetailResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown or not visible to the caller; a counselor-pool letter to anyone but its writer, a reply written before the counselor pool existed included)", body = ErrorBody)
    )
)]
pub async fn detail(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<LetterDetailResponse>> {
    let settings = state.settings();
    let detail = state
        .storage
        .letter_detail(&id, ctx.user_id(), state.now())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let letter = &detail.letter;
    let is_author = detail.viewer_is_author;
    let masked = should_mask_letter_content(letter.status, letter.risk_level);
    let pending_masking = letter.mask_state == MaskState::Pending;
    // A masked letter shows no replies or comments, except that the author of
    // a counselor-pool letter always reads its delivered counselor replies.
    let mut replies = ReplyView::visible(&detail.replies, masked, letter.pool, is_author);
    if is_author && !pending_masking && !replies.is_empty() {
        let author_locale =
            hz_core::text::effective_letter_locale(&letter.processed_text, &letter.language);
        let reply_ids: Vec<String> = replies
            .iter()
            .filter(|r| !r.is_mine && r.mask_state == Some(MaskState::Full))
            .map(|r| r.id.clone())
            .collect();
        if !reply_ids.is_empty()
            && let Ok(cached) = state
                .storage
                .list_translations(
                    TranslationTargetType::Reply,
                    &reply_ids,
                    Some(&author_locale),
                )
                .await
        {
            for reply in &mut replies {
                if !reply.is_mine {
                    reply.auto_translation = cached
                        .iter()
                        .find(|tr| tr.target_id == reply.id)
                        .and_then(|tr| crate::translations::view_if_fresh(tr, &reply.coached_text));
                }
            }
        }
    }
    let comments: Vec<CommentView> = if masked {
        Vec::new()
    } else {
        detail
            .comments
            .iter()
            .map(CommentView::from_detail)
            .collect()
    };
    // `resonance.current = replies.length` (spec-api §7.6): a masked letter
    // shows no meter, so it never leaks how many peer replies were delivered,
    // and cannot be expanded (`409 LETTER_MASKED`).
    // A counselor-pool letter has no peer harmonic to expand.
    let resonance = ResonanceState::new(
        count(replies.len()),
        letter.max_replies,
        is_author && !masked && !pending_masking && letter.pool == LetterPool::Peer,
        settings.default_max_replies,
        settings.expanded_max_replies,
    );
    let retention = if is_author {
        Some(
            state
                .storage
                .letter_retention_info(&id, settings.troubling_retention_months)
                .await?,
        )
    } else {
        None
    };
    // Why a copy stays is the staff's judgement: the writer reads that one stays, until when and whom to ask.
    let (retained_on_delete, retained_until, appeal_contact) = match retention {
        Some(info) if info.retained_on_delete => {
            let contact = settings.retention_appeal_contact.trim();
            (
                Some(true),
                rfc3339_opt(info.retained_until),
                (!contact.is_empty()).then(|| contact.to_owned()),
            )
        }
        Some(_) => (Some(false), None, None),
        None => (None, None, None),
    };
    Ok(Json(LetterDetailResponse {
        id: letter.id.clone(),
        is_author,
        status: letter.status,
        risk_level: letter.risk_level,
        desired_reply_type: letter.desired_reply_type,
        emotion_tags: letter.emotion_tags.clone(),
        situation_tags: letter.situation_tags.clone(),
        language: letter.language.clone(),
        max_replies: letter.max_replies,
        created_at: rfc3339(letter.created_at),
        available_at: rfc3339(letter.available_at),
        masked,
        // The writer's own: a peer never learns the writer's age band from it
        // (storage serves a counselor-pool letter to its author only).
        pool: is_author.then_some(letter.pool),
        processed_text: (!masked && !pending_masking).then(|| letter.processed_text.clone()),
        raw_text: (is_author && !masked && !pending_masking).then(|| letter.raw_text.clone()),
        resonance,
        replies,
        comments,
        retained_on_delete,
        retained_until,
        appeal_contact,
        mask_state: Some(letter.mask_state),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/letters/{id}/expand",
    tag = "letters",
    operation_id = "expandResonance",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Harmonic cap raised to the live `expandedMaxReplies`", body = ExpandResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown or not the author)", body = ErrorBody),
        (status = 409, description = "ALREADY_EXPANDED (clients treat it as success) | LETTER_MASKED (the letter's content is masked) | INELIGIBLE_LETTER (a counselor-pool letter: counselors answer it, there is no peer harmonic)", body = ErrorBody)
    )
)]
pub async fn expand(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ExpandResponse>> {
    let expanded = state.settings().expanded_max_replies;
    let outcome = state
        .storage
        .expand_resonance(ctx.user_id(), &id, expanded, state.now())
        .await?;
    if !outcome.changed {
        return Err(ErrorCode::AlreadyExpanded.into());
    }
    Ok(Json(ExpandResponse {
        letter_id: outcome.letter.id,
        max_replies: outcome.letter.max_replies,
        changed: true,
    }))
}

#[utoipa::path(
    patch,
    path = "/api/v1/letters/{id}/reply-type",
    tag = "letters",
    operation_id = "updateDesiredReplyType",
    params(("id" = String, Path, description = "Letter id")),
    request_body = ReplyTypeRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Desired reply type updated (audited even when unchanged)", body = ReplyTypeResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown or not the author)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`desiredReplyType` type/enum)", body = ErrorBody)
    )
)]
pub async fn reply_type(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<ReplyTypeResponse>> {
    let mut f = Fields::new(&body);
    let reply_type = f.enum_value("desiredReplyType", ReplyType::parse);
    f.finish()?;
    let Some(reply_type) = reply_type else {
        return Err(ApiError::field("desiredReplyType", "type"));
    };
    let letter = state
        .storage
        .update_desired_reply_type(ctx.user_id(), &id, reply_type, state.now())
        .await?;
    Ok(Json(ReplyTypeResponse {
        letter_id: letter.id,
        desired_reply_type: letter.desired_reply_type,
    }))
}

#[utoipa::path(
    delete,
    path = "/api/v1/letters/{id}",
    tag = "letters",
    operation_id = "deleteLetter",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "Deleted with its replies, leases, feedback and comments"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown or not the author)", body = ErrorBody)
    )
)]
pub async fn delete_letter(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<StatusCode> {
    let letter = state
        .storage
        .get_letter(&id)
        .await?
        .filter(|l| l.author_id == ctx.user.id)
        .ok_or_else(ApiError::not_found)?;
    let outcome = state
        .storage
        .delete_letter_with_seal(
            ctx.user_id(),
            &id,
            state.now(),
            origin::build_seal_copy_fn(state.seal.clone()),
        )
        .await?;
    let _ = outcome;
    if letter.status == LetterStatus::Approved && letter.pool == LetterPool::Peer {
        // Peers may hold a lease on it: their views drop the letter (a
        // counselor-pool letter was never in a peer's pool).
        state.bus.publish(HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: letter.id,
            status: MatchStatus::Expired,
            expires_at: None,
            responder_id: String::new(),
        }));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(OpenApi)]
#[openapi(
    paths(
        preview,
        get_draft,
        cancel_draft,
        confirm,
        inbox,
        detail,
        expand,
        reply_type,
        delete_letter
    ),
    components(schemas(
        LetterDraft,
        DraftAnalysis,
        DraftRisk,
        DraftAnonymization,
        PreviewRequest,
        ConfirmRequest,
        ConfirmedLetter,
        ConfirmResponse,
        InboxLetter,
        SentReplyDto,
        ReceivedReplyDto,
        InboxResponse,
        ResonanceState,
        ReplyView,
        CommentView,
        LetterDetailResponse,
        MaskState,
        ReplyTypeRequest,
        ReplyTypeResponse,
        ExpandResponse
    )),
    tags((name = "letters", description = "Writing, reviewing and managing one's own letters"))
)]
pub struct LettersApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        assert_eq!(
            validate_language(" en_US ", false),
            Ok(Some("en_US".into()))
        );
        assert_eq!(validate_language("", false), Ok(None));
        assert_eq!(
            validate_language("debug", false),
            Err("debug_requires_admin")
        );
        assert_eq!(validate_language("debug", true), Ok(Some("debug".into())));
        assert_eq!(validate_language("fr_FR", true), Err("enum"));
        assert_eq!(stored_language("debug", "ko_KR"), "ko_KR");
        assert_eq!(stored_language("zh_CN", "ko_KR"), "zh_CN");
    }

    #[test]
    fn integer_query_parameters() {
        let pairs = query_pairs(Some("a=5&b=0&c=x&d="));
        let mut errors = Vec::new();
        assert_eq!(query_u32(&pairs, "a", 1, (1, 10), &mut errors), 5);
        assert_eq!(query_u32(&pairs, "b", 1, (1, 10), &mut errors), 1);
        assert_eq!(query_u32(&pairs, "c", 3, (1, 10), &mut errors), 3);
        assert_eq!(query_u32(&pairs, "d", 4, (1, 10), &mut errors), 4);
        assert_eq!(query_u32(&pairs, "missing", 7, (1, 10), &mut errors), 7);
        assert_eq!(
            errors,
            vec![
                FieldError::new("b", "range_1_10"),
                FieldError::new("c", "type")
            ]
        );
    }
}
