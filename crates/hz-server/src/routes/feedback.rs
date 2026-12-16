//! `POST /api/v1/replies/{id}/feedback` (spec-api §7.15): the letter author
//! rates a delivered APPROVED reply once; the responder's trust score moves
//! in the same transaction and a report reason raises a `REPORTED` audit row.
//!
//! Errors: unknown reply or a caller unrelated to the letter → `404`; another
//! responder of the letter → `403 FORBIDDEN`; the author on a reply that is
//! not APPROVED and delivered yet → `409 CONFLICT`; a second submission →
//! `409 FEEDBACK_EXISTS` (insert-once, nothing changes).

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use hz_core::ErrorCode;
use hz_storage::{StorageError, SubmitFeedback};
use utoipa::OpenApi;

use crate::api::common::ErrorBody;
use crate::api::limits;
use crate::api::replies::{
    FeedbackRequest, FeedbackResponse, SatisfactionRequest, SatisfactionResponse,
};
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/replies/{id}/feedback", post(feedback))
        .route("/api/v1/replies/{id}/satisfaction", post(satisfaction))
}

/// Storage answers `Forbidden` both for the letter's other responders and for
/// the author on an undeliverable reply; the API tells them apart.
async fn refusal(state: &AppState, reply_id: &str, user_id: &str) -> ApiResult<ApiError> {
    let Some(reply) = state.storage.get_reply(reply_id).await? else {
        return Ok(ApiError::not_found());
    };
    let author = state
        .storage
        .get_letter(&reply.letter_id)
        .await?
        .is_some_and(|l| l.author_id == user_id);
    Ok(if author {
        ApiError::new(ErrorCode::Conflict)
    } else {
        ApiError::forbidden()
    })
}

#[utoipa::path(
    post,
    path = "/api/v1/replies/{id}/feedback",
    tag = "replies",
    operation_id = "submitFeedback",
    params(("id" = String, Path, description = "Reply id")),
    request_body = FeedbackRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Feedback stored (the trust score is not exposed)", body = FeedbackResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | FORBIDDEN (a responder of the letter)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (reply not delivered yet) | FEEDBACK_EXISTS (clients treat it as saved)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (booleans `type`, `reportReason` length_0_800)", body = ErrorBody)
    )
)]
pub async fn feedback(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(reply_id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<FeedbackResponse>)> {
    let mut f = Fields::new(&body);
    let felt_understood = f.opt_bool("feltUnderstood").unwrap_or(false);
    let helpful = f.opt_bool("helpful").unwrap_or(false);
    let too_judgmental = f.opt_bool("tooJudgmental").unwrap_or(false);
    let too_much_advice = f.opt_bool("tooMuchAdvice").unwrap_or(false);
    let report_reason = f
        .opt_string_len("reportReason", 0, limits::REPORT_REASON_MAX)
        .filter(|r| !r.is_empty());
    f.finish()?;
    let reported = report_reason.is_some();
    let outcome = state
        .storage
        .submit_feedback(
            SubmitFeedback {
                reply_id: reply_id.clone(),
                from_user_id: ctx.user.id.clone(),
                felt_understood,
                helpful,
                too_judgmental,
                too_much_advice,
                report_reason,
            },
            state.now(),
        )
        .await;
    match outcome {
        Ok(outcome) => Ok((
            StatusCode::CREATED,
            Json(FeedbackResponse {
                reply_id,
                feedback_id: outcome.feedback_id,
                reported,
            }),
        )),
        Err(StorageError::Forbidden) => Err(refusal(&state, &reply_id, ctx.user_id()).await?),
        Err(other) => Err(other.into()),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/replies/{id}/satisfaction",
    tag = "replies",
    operation_id = "submitSatisfaction",
    params(("id" = String, Path, description = "Reply id")),
    request_body = SatisfactionRequest,
    security(("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Anonymous satisfaction rating counted in UTC day bucket (decoupled from reply/user)", body = SatisfactionResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED | FORBIDDEN (a responder of the letter)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 409, description = "CONFLICT (reply not delivered yet) | FEEDBACK_EXISTS (already rated)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`score` integer 1..=5)", body = ErrorBody)
    )
)]
pub async fn satisfaction(
    State(state): State<AppState>,
    AuthUser(ctx): AuthUser,
    ApiPath(reply_id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<SatisfactionResponse>)> {
    let mut f = Fields::new(&body);
    let score: Option<u8> = match f.raw("score") {
        Some(v) => match v.as_i64() {
            Some(n) if (1..=5).contains(&n) => u8::try_from(n).ok(),
            Some(_) => {
                f.push("score", "range_1_5");
                None
            }
            None => {
                f.push("score", "type");
                None
            }
        },
        None => {
            f.push("score", "required");
            None
        }
    };
    f.finish()?;
    let score = score.expect("validated 1..=5");
    match state
        .storage
        .submit_satisfaction(&reply_id, &ctx.user.id, score, state.now())
        .await
    {
        Ok(()) => Ok((
            StatusCode::CREATED,
            Json(SatisfactionResponse {
                reply_id,
                recorded: true,
            }),
        )),
        Err(StorageError::Forbidden) => Err(refusal(&state, &reply_id, ctx.user_id()).await?),
        Err(other) => Err(other.into()),
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(feedback, satisfaction),
    components(schemas(
        FeedbackRequest,
        FeedbackResponse,
        SatisfactionRequest,
        SatisfactionResponse
    ))
)]
pub struct FeedbackApi;
