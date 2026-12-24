//! Passage comments (spec-api §7.16). Active user required.
//!
//! | route | notes |
//! |---|---|
//! | `POST /api/v1/letters/{id}/comments` | letter author or a responder who replied (any status); strangers `404`, and so is anyone but the writer of a counselor-pool letter; someone aged 14 to 17 on a peer letter they answered before the counselor pool existed `403 MINOR_PEER_REPLY`; masked letters `409 LETTER_MASKED`; a caller already holding the live `commentMaxPerUser` comments on the letter `409 COMMENT_LIMIT_REACHED`; a crisis signal `422 COMMENT_CRISIS_SIGNAL` or a threat of harm `422 COMMENT_BLOCKED` (not posted); personal details masked before it is stored; `comment:<userId>` (writeLetter limits); one sealed origin record ([`crate::origin`]) in the same transaction |
//! | `DELETE /api/v1/comments/{id}` | comment author or letter author; other responders `403`, strangers `404`; a comment a preservation request covers leaves a sealed copy, silently |
//!
//! A responder's comments reach other viewers only once their reply is
//! APPROVED and delivered (storage read model).
//!
//! Comments get the same offline safety net as a letter ([`hz_ai::offline`],
//! deterministic, no AI and no network, so it holds with AI off): the crisis
//! lexicon screens the comment and its quoted passage first (both are free
//! text other viewers read), and a comment it rates HIGH or BLOCKED is
//! not posted (no comment, no origin record); the writer's client shows where
//! to find help instead. Otherwise the offline scrubber masks personal details
//! in the comment and its quoted passage before they are stored, so other
//! viewers only ever read the masked text. Unlike a letter there is no staff
//! review queue for comments.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, post};
use axum::{Json, Router};
use hz_ai::offline::screen_comment_risk_level;
use hz_ai::pii_local::{LocalRiskHint, MaskKind};
use hz_core::lease::ClaimError;
use hz_core::{ErrorCode, MaskState, OriginTargetType, RiskLevel, new_id};
use hz_storage::{NewComment, StorageError};
use utoipa::OpenApi;
use zeroize::Zeroize;

use crate::api::common::ErrorBody;
use crate::api::letters::CommentView;
use crate::api::replies::CreateCommentRequest;
use crate::api::{limits, rfc3339};
use crate::auth::{AuthUser, ConsentedUser};
use crate::client_ip::ClientIp;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody};
use crate::locale::resolve_request_locale;
use crate::origin::{self, OriginTarget};
use crate::pending_drain::{self, PendingCommentPayload};
use crate::pii;
use crate::rate_limit::{RateRule, keys};
use crate::routes::pool::minor_refusal;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/letters/{id}/comments", post(create_comment))
        .route("/api/v1/comments/{id}", delete(delete_comment))
}

#[utoipa::path(
    post,
    path = "/api/v1/letters/{id}/comments",
    tag = "comments",
    operation_id = "createComment",
    params(("id" = String, Path, description = "Letter id")),
    request_body = CreateCommentRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Comment stored with personal details masked by the offline scrubber (the response carries the stored, masked text), with one sealed origin record like a letter or a reply", body = CommentView),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | MINOR_PEER_REPLY (someone aged 14 to 17 on a peer letter they answered before the counselor pool existed; carries the localized `message`) | CONSENT_REQUIRED (the consent has to be renewed first, `POST /session/consent`; with a localized `message`)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown or not visible to the caller; a counselor-pool letter to anyone but its writer)", body = ErrorBody),
        (status = 409, description = "LETTER_MASKED (the letter's content is masked) | COMMENT_LIMIT_REACHED (the caller already holds `commentMaxPerUser` comments on this letter; deleting one of them frees its place)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`content` length_1_1000, `selectedText` length_0_500) | COMMENT_CRISIS_SIGNAL (the offline crisis screen found a crisis signal: not posted; show the writer the support resources) | COMMENT_BLOCKED (the screen found a threat of harm: not posted)", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (comment, writeLetter limits)", body = ErrorBody)
    )
)]
pub async fn create_comment(
    State(state): State<AppState>,
    ConsentedUser(ctx): ConsentedUser,
    client: ClientIp,
    headers: HeaderMap,
    ApiPath(letter_id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<CommentView>)> {
    state.rate_limiter.enforce(
        &keys::comment(ctx.user_id()),
        RateRule::WriteLetter,
        &state.settings(),
    )?;
    let mut f = Fields::new(&body);
    let mut selected_text = f
        .opt_string_len("selectedText", 0, limits::SELECTED_TEXT_MAX)
        .unwrap_or_default();
    let content = f.string_len("content", 1, limits::COMMENT_MAX);
    f.finish()?;
    let Some(mut content) = content else {
        return Err(ApiError::field("content", "type"));
    };
    // The offline safety net (module docs): screen the text as written, then
    // locally mask and seal what is stored. The screen only escalates; nothing
    // it misses is a clearance, but there is no queue to hold a comment in.
    // The quoted passage is free text other viewers read too, so it is
    // screened as well (a real passage rarely trips it: comments only open on
    // NORMAL letters).
    let screened = match (
        screen_comment_risk_level(&content),
        screen_comment_risk_level(&selected_text),
    ) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    match screened {
        Some(RiskLevel::Blocked) => {
            content.zeroize();
            selected_text.zeroize();
            return Err(ApiError::new(ErrorCode::CommentBlocked));
        }
        Some(RiskLevel::High) => {
            content.zeroize();
            selected_text.zeroize();
            return Err(ApiError::new(ErrorCode::CommentCrisisSignal));
        }
        _ => {}
    }
    let locale = resolve_request_locale(None, &headers, false, &state.settings().default_locale);
    let masked_content = pii::mask_text(
        state.local_pii.as_deref(),
        state.config.local_pii.required,
        &content,
        &locale,
        MaskKind::Comment,
    )
    .await;
    let masked_selected = if selected_text.is_empty() {
        None
    } else {
        Some(
            pii::mask_text(
                state.local_pii.as_deref(),
                state.config.local_pii.required,
                &selected_text,
                &locale,
                MaskKind::Comment,
            )
            .await,
        )
    };
    if masked_content.risk_hint != LocalRiskHint::None
        || masked_selected
            .as_ref()
            .is_some_and(|m| m.risk_hint != LocalRiskHint::None)
    {
        content.zeroize();
        selected_text.zeroize();
        return Err(ApiError::new(ErrorCode::CommentCrisisSignal));
    }
    let now = state.now();
    // The comment id is made here so the sealed raw text and origin can name it;
    // sealed before the write transaction (see `letters::confirm`). A comment
    // the storage then refuses leaves no record: both are one transaction.
    let comment_id = new_id();
    let raw_seal = origin::seal_raw_text(
        state.seal.as_deref(),
        OriginTargetType::Comment,
        &comment_id,
        &content,
        None,
        (!selected_text.is_empty()).then_some(selected_text.as_str()),
        now,
    );
    content.zeroize();
    selected_text.zeroize();

    let pending_masking = masked_content.pending_masking
        || masked_selected.as_ref().is_some_and(|m| m.pending_masking);
    let origin_text = masked_content.text.clone();
    let origin = origin::collect(
        state.seal.as_deref(),
        &client,
        &headers,
        OriginTarget {
            kind: OriginTargetType::Comment,
            id: &comment_id,
            user_id: ctx.user_id(),
            client: origin::submission_client(ctx.session.client, &headers),
            text: &origin_text,
        },
        now,
    );
    let (selected_text, content, mask_state, pending_text) = if pending_masking {
        let mut payload = PendingCommentPayload {
            selected_text: masked_selected.map(|m| m.text).unwrap_or_default(),
            content: masked_content.text,
            language: locale,
        };
        let encrypted =
            pending_drain::encrypt_comment(&state.pending_cipher, &comment_id, &payload);
        payload.zeroize();
        (
            String::new(),
            String::new(),
            MaskState::Pending,
            Some(encrypted),
        )
    } else {
        (
            masked_selected.map(|m| m.text).unwrap_or_default(),
            masked_content.text,
            MaskState::Full,
            None,
        )
    };
    let comment = state
        .storage
        .add_comment(
            NewComment {
                comment_id,
                letter_id,
                author_id: ctx.user.id.clone(),
                selected_text,
                content,
                max_per_user: state.settings().comment_max_per_user,
                origin,
                raw_seal,
                mask_state,
                pending_text,
            },
            now,
        )
        .await
        .map_err(|error| match error {
            StorageError::Claim(ClaimError::MinorResponder) => {
                minor_refusal(&ctx, &headers, &state.settings())
            }
            other => other.into(),
        })?;
    Ok((
        StatusCode::CREATED,
        Json(CommentView {
            id: comment.id,
            is_mine: true,
            can_delete: true,
            selected_text: comment.selected_text,
            content: comment.content,
            created_at: rfc3339(comment.created_at),
            mask_state: Some(comment.mask_state),
        }),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/comments/{id}",
    tag = "comments",
    operation_id = "deleteComment",
    params(("id" = String, Path, description = "Comment id")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "Comment deleted"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | FORBIDDEN (neither its author nor the letter author)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody)
    )
)]
pub async fn delete_comment(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<StatusCode> {
    // Storage keeps a sealed copy by itself when a preservation request covers
    // the comment. The answer is the same either way: nothing here tells the
    // caller whether such a request exists.
    state
        .storage
        .delete_comment_with_seal(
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
    paths(create_comment, delete_comment),
    components(schemas(CreateCommentRequest, CommentView)),
    tags((name = "comments", description = "Passage comments on letters"))
)]
pub struct CommentsApi;
