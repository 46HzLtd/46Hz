//! The counselor console (`/api/v1/admin/counsel/*`): staff (MODERATOR and
//! ADMIN) answer the letters of people who said they are 14 to 17. Those
//! letters never enter the peer pool. Guard: [`Counselor`] (ADMIN | MODERATOR);
//! every call is recorded in the staff access log.
//!
//! | route | notes |
//! |---|---|
//! | `GET /api/v1/admin/counsel/letters?state=unanswered\|answered\|all` | the counselor queue (PENDING, APPROVED and ROUTED_TO_SUPPORT counselor-pool letters): `unanswered` HIGH first, then oldest first; `answered` and `all` newest first (the cap drops the oldest); excerpts of the processed text |
//! | `GET /api/v1/admin/counsel/letters/{id}` | one letter's processed (masked) text and the counselors' replies; `404` for a peer letter, a DRAFT or a REJECTED one |
//! | `POST /api/v1/admin/counsel/replies` | `{letterId, text}`: one reply per counselor per letter (`409 ALREADY_REPLIED`, also after a moderator rejected that counselor's reply), stored APPROVED and delivered after the live `deliveryDelaySeconds`, written by the counselor's `users` row (created with its first reply), with a sealed origin record ([`crate::origin`]) and a `COUNSELOR_REPLIED` audit row; a PENDING letter becomes APPROVED |
//!
//! A counselor never sees a letter's raw text, its author's handle or trust
//! score, an origin, or another letter of the same person. Counselor replies
//! are staff-authored and audited: no coaching, screening or masking of what is
//! stored and delivered. Only a masked copy goes to the external translator
//! when the letter is in another language ([`crate::translations`]). The
//! staff access log names the letter's author as the data subject of a read
//! or a reply (ADMIN-only; never in a counselor's response).

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_ai::pii_local::MaskKind;
use hz_core::settings::FieldError;
use hz_core::{MaskState, OriginTargetType, TranslationTargetType, new_id};
use hz_storage::{CounselQuery, CounselState, StorageError, SubmitCounselorReply};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::common::ErrorBody;
use crate::api::counsel::{
    CounselLetterDetailResponse, CounselLetterItem, CounselLetterListResponse, CounselQueryParams,
    CounselReplyRequest, CounselReplyResponse, CounselReplyView,
};
use crate::api::{limits, rfc3339};
use crate::auth::Counselor;
use crate::client_ip::ClientIp;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody, query_pairs};
use crate::origin::{self, OriginTarget};
use crate::routes::letters::ID_MAX;
use crate::state::AppState;
use crate::translations::SourceMasking;

/// Letters one queue page lists at most.
const QUEUE_LIMIT: u32 = 200;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/counsel/letters", get(list_letters))
        .route("/api/v1/admin/counsel/letters/{id}", get(letter_detail))
        .route("/api/v1/admin/counsel/replies", post(reply))
}

/// `state`: `unanswered` (also when absent or blank), `answered` or `all`,
/// any case; anything else is `enum`.
fn state_param(pairs: &BTreeMap<String, String>, errors: &mut Vec<FieldError>) -> CounselState {
    match pairs
        .get("state")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
    {
        None => CounselState::Unanswered,
        Some(raw) => CounselState::parse(&raw.to_ascii_lowercase()).unwrap_or_else(|| {
            errors.push(FieldError::new("state", "enum"));
            CounselState::Unanswered
        }),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/counsel/letters",
    tag = "admin",
    operation_id = "listCounselLetters",
    params(CounselQueryParams),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The counselor queue: letters of people aged 14 to 17 (PENDING, APPROVED, ROUTED_TO_SUPPORT); `unanswered` HIGH first, then oldest first, `answered` and `all` newest first; processed-text excerpts only", body = CounselLetterListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`state` enum)", body = ErrorBody)
    )
)]
pub async fn list_letters(
    Counselor(staff): Counselor,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<CounselLetterListResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let queue_state = state_param(&pairs, &mut errors);
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let rows = state
        .storage
        .list_counsel_letters(CounselQuery {
            state: queue_state,
            account_id: staff.account_id.clone(),
            limit: QUEUE_LIMIT,
        })
        .await?;
    Ok(Json(CounselLetterListResponse {
        items: rows.iter().map(CounselLetterItem::from_row).collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/counsel/letters/{id}",
    tag = "admin",
    operation_id = "getCounselLetter",
    params(("id" = String, Path, description = "Letter id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The letter's processed (masked) text and the counselors' replies (never its raw text, author or origin)", body = CounselLetterDetailResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (unknown, a peer letter, a DRAFT or a REJECTED letter)", body = ErrorBody)
    )
)]
pub async fn letter_detail(
    Counselor(staff): Counselor,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<CounselLetterDetailResponse>> {
    let detail = state
        .storage
        .counsel_letter_detail(&id, &staff.account_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    // The access log names whose letter was read (ADMIN-only; the counselor
    // never sees the author).
    tracked.set_target("LETTER", Some(&detail.letter.id), Some(&detail.author_id));
    let letter = &detail.letter;
    let korean_translation = crate::translations::load_cached_view(
        &state,
        TranslationTargetType::Letter,
        &letter.id,
        "ko_KR",
        &letter.processed_text,
        MaskState::Full,
    )
    .await;
    Ok(Json(CounselLetterDetailResponse {
        id: letter.id.clone(),
        created_at: rfc3339(letter.created_at),
        risk_level: letter.risk_level,
        status: letter.status,
        language: letter.language.clone(),
        preferred_reply_type: letter.desired_reply_type,
        processed_text: letter.processed_text.clone(),
        answered_by_me: letter.answered_by_me,
        replies: detail
            .replies
            .iter()
            .map(|r| CounselReplyView::from_row(&letter.id, r))
            .collect(),
        korean_translation,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/counsel/replies",
    tag = "admin",
    operation_id = "submitCounselReply",
    request_body = CounselReplyRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Stored APPROVED and delivered to the writer's inbox after the live `deliveryDelaySeconds` (no coaching, screening or masking); a PENDING letter becomes APPROVED", body = CounselReplyResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND (not a letter of the counselor queue)", body = ErrorBody),
        (status = 409, description = "ALREADY_REPLIED (one reply per counselor per letter, a reply a moderator rejected included) | CONFLICT (the account's first reply was being written at the same time: send again)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`letterId` length_1_128, `text` length_20_3000)", body = ErrorBody)
    )
)]
pub async fn reply(
    Counselor(staff): Counselor,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<CounselReplyResponse>)> {
    let mut f = Fields::new(&body);
    let letter_id = f.string_len("letterId", 1, ID_MAX);
    let text = f.string_len("text", limits::REPLY_MIN, limits::REPLY_MAX);
    f.finish()?;
    let (Some(letter_id), Some(text)) = (letter_id, text) else {
        return Err(ApiError::field("*", "type"));
    };
    tracked.set_target("LETTER", Some(&letter_id), None);
    // The counselor's `users` row: the one linked to the account, or a new
    // id the storage creates it with in the reply's own transaction.
    let counselor_user_id = state
        .storage
        .counselor_user_id(&staff.account_id)
        .await?
        .unwrap_or_else(new_id);
    let now = state.now();
    // Sealed before the write transaction (see `letters::confirm`): the
    // counselor's own network origin, like any submitted reply's.
    let reply_id = new_id();
    let raw_seal = origin::seal_raw_text(
        state.seal.as_deref(),
        OriginTargetType::Reply,
        &reply_id,
        &text,
        None,
        None,
        now,
    );
    let origin = origin::collect(
        state.seal.as_deref(),
        &client,
        &headers,
        OriginTarget {
            kind: OriginTargetType::Reply,
            id: &reply_id,
            user_id: &counselor_user_id,
            client: crate::auth::session_client(&headers),
            text: &text,
        },
        now,
    );
    let submitted = state
        .storage
        .submit_counselor_reply(
            SubmitCounselorReply {
                reply_id,
                letter_id,
                counselor_user_id,
                text,
                actor: staff.actor(),
                origin,
                raw_seal,
            },
            now,
            state.settings().delivery_delay_seconds,
        )
        .await
        .map_err(|error| match error {
            // The account changed between the token check and the write.
            StorageError::Forbidden => ApiError::forbidden(),
            other => other.into(),
        })?;
    // The access log names the letter's writer as the data subject of the
    // reply (ADMIN-only; the counselor never sees the author).
    let reply = submitted.reply;
    tracked.set_target("REPLY", Some(&reply.id), Some(&submitted.letter_author_id));
    // Auto-translate the counselor's reply into the letter author's language
    // when written in another language (cached in DB; fail-safe).
    if reply.mask_state == MaskState::Full
        && let Ok(Some(parent)) = state.storage.get_letter(&reply.letter_id).await
    {
        let target_locale =
            hz_core::text::effective_letter_locale(&parent.processed_text, &parent.language);
        let _ = crate::translations::auto_translate_best_effort(
            &state,
            TranslationTargetType::Reply,
            &reply.id,
            &reply.coached_text,
            None,
            &target_locale,
            MaskKind::Reply,
            SourceMasking::Unknown,
            None,
        )
        .await;
    }
    Ok((
        StatusCode::CREATED,
        Json(CounselReplyResponse {
            reply: CounselReplyView::from_reply(&reply),
        }),
    ))
}

#[derive(OpenApi)]
#[openapi(
    paths(list_letters, letter_detail, reply),
    components(schemas(
        CounselLetterItem,
        CounselLetterListResponse,
        CounselLetterDetailResponse,
        CounselReplyView,
        CounselReplyRequest,
        CounselReplyResponse
    ))
)]
pub struct CounselApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_states_parse_in_any_case() {
        let mut errors = Vec::new();
        let pairs = |v: &str| BTreeMap::from([("state".to_owned(), v.to_owned())]);
        assert_eq!(
            state_param(&BTreeMap::new(), &mut errors),
            CounselState::Unanswered
        );
        assert_eq!(
            state_param(&pairs(" "), &mut errors),
            CounselState::Unanswered
        );
        assert_eq!(
            state_param(&pairs("ANSWERED"), &mut errors),
            CounselState::Answered
        );
        assert_eq!(state_param(&pairs("all"), &mut errors), CounselState::All);
        assert!(errors.is_empty());
        state_param(&pairs("open"), &mut errors);
        assert_eq!(errors, vec![FieldError::new("state", "enum")]);
    }
}
