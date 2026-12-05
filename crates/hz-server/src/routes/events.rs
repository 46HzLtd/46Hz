//! `GET /api/v1/events/stream` and `GET /api/v1/events/letters/{id}`
//! (contract §5): user or staff (neither → 401; suspended users → 403).
//! ADMIN sees every event; MODERATOR every event but `counsel.letter`;
//! COUNSELOR only `counsel.letter` (a letter of someone aged 14 to 17 was
//! confirmed into the counselor pool); users see lease updates, arrivals of
//! peer letters and replies to their own letters.
//!
//! Producers: the scheduler is the only publisher of `letter.available` /
//! `reply.delivered` (and of `lease.updated EXPIRED` for elapsed leases); the
//! letter API publishes `lease.updated` on claim (`OFFERED`), release
//! (`SKIPPED`), reply submission (`RESPONDED`) and deletion of an approved
//! letter (`EXPIRED`), `moderation.alert` when a confirmed letter is
//! routed HIGH/BLOCKED, and `counsel.letter` when a counselor-pool letter is
//! confirmed (`routes::{pool, replies, letters}`).
//!
//! A stream lives only as long as its credential: user streams end on
//! logout of that device, "log out everywhere" and suspension (and are
//! re-validated on every heartbeat); staff streams end on logout of their
//! token, on a change of their account (disable, reset, role, rotated sign-in
//! words; pushed, and re-checked in the database on every heartbeat)
//! and when the 12-hour token expires.
//!
//! Concurrency caps (checked after authentication, before the stream
//! starts): [`SSE_MAX_STREAMS_PER_CREDENTIAL`] per device session or staff
//! token and, for user sessions only, the live `sseMaxStreamsPerIp` per client
//! IP key (staff streams are exempt, so a crowd of throwaway sessions behind a
//! shared address cannot lock them out); beyond either → `429 RATE_LIMITED`.

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use hz_core::events::{Audience, CounselLetter, LetterAvailable, ModerationAlert, ReplyDelivered};
use hz_core::{AccessLogOutcome, ErrorCode};
use utoipa::OpenApi;

use crate::access_log::{AccessActor, record_entry};

use crate::api::common::ErrorBody;
use crate::api::events::{HeartbeatEvent, LeaseUpdatedFrame, ResyncEvent};
use crate::auth::{MaybeStaff, MaybeUser, StaffSession, UserContext};
use crate::client_ip::ClientIp;
use crate::config::{SSE_MAX_STREAMS_PER_CREDENTIAL, SSE_RETRY_AFTER_SECS};
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiPath;
use crate::sse::{SessionGuard, StaffGuard, StreamFilter, StreamGuard, event_stream, sse_response};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/events/stream", get(stream))
        .route("/api/v1/events/letters/{id}", get(letter_stream))
}

/// Staff wins (by role: ADMIN everything, MODERATOR everything but the
/// counselor pool's events, COUNSELOR only those); otherwise an active user.
pub fn audience(staff: Option<StaffSession>, user: Option<UserContext>) -> ApiResult<Audience> {
    if let Some(staff) = staff {
        return Ok(Audience::staff(staff.role));
    }
    match user {
        None => Err(ApiError::unauthenticated()),
        Some(ctx) if ctx.is_suspended() => Err(ErrorCode::Suspended.into()),
        Some(ctx) => Ok(Audience::User {
            user_id: ctx.user.id,
        }),
    }
}

/// What ends the stream besides shutdown (same precedence as [`audience`]).
pub fn guard(
    state: &AppState,
    staff: Option<&StaffSession>,
    user: Option<&UserContext>,
) -> StreamGuard {
    match (staff, user) {
        (Some(staff), _) => StreamGuard::staff_token(
            StaffGuard {
                tokens: state.staff_tokens.clone(),
                storage: state.storage.clone(),
                claims: staff.claims(),
                production: state.config.env.is_production(),
            },
            &state.revocations,
        ),
        (None, Some(ctx)) => StreamGuard::user(
            SessionGuard {
                storage: state.storage.clone(),
                user_id: ctx.user.id.clone(),
                token_hash: ctx.session.token_hash.clone(),
            },
            &state.revocations,
        ),
        (None, None) => StreamGuard::none(),
    }
}

/// The per-credential slot key (same precedence as [`audience`]).
pub fn credential_key(staff: Option<&StaffSession>, user: Option<&UserContext>) -> Option<String> {
    match (staff, user) {
        (Some(staff), _) => Some(format!(
            "staff:{}",
            staff
                .token_digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        )),
        (None, Some(ctx)) => Some(format!("session:{}", ctx.session.token_hash)),
        (None, None) => None,
    }
}

/// The per-address slot key (`ip:<client key>`).
pub fn ip_slot_key(client: &ClientIp) -> String {
    format!("ip:{}", client.key())
}

async fn open(
    state: &AppState,
    staff: Option<StaffSession>,
    user: Option<UserContext>,
    client: &ClientIp,
    filter: StreamFilter,
) -> ApiResult<Response> {
    let guard = guard(state, staff.as_ref(), user.as_ref());
    let credential = credential_key(staff.as_ref(), user.as_ref());
    let is_staff = staff.is_some();
    let actor = staff.as_ref().map(AccessActor::from_staff);
    let (task, target_id) = match &filter {
        StreamFilter::All => ("SSE /api/v1/events/stream".to_owned(), None),
        StreamFilter::Letter(id) => (
            "SSE /api/v1/events/letters/{id}".to_owned(),
            Some(id.clone()),
        ),
    };
    let target_kind = target_id.as_ref().map(|_| "LETTER".to_owned());
    // 401 / 403 come before the concurrency caps.
    let audience = audience(staff, user)?;
    let mut limits = Vec::with_capacity(2);
    if let Some(key) = credential {
        limits.push((key, SSE_MAX_STREAMS_PER_CREDENTIAL));
    }
    // The address cap is the coarse backstop against throwaway user
    // sessions. Staff hold a personal account's token (capped per token,
    // minted only by a rate-limited login), so a crowd of anonymous sessions behind
    // the same address cannot lock them out of their live updates.
    if !is_staff {
        limits.push((
            ip_slot_key(client),
            state.settings().sse_max_streams_per_ip as usize,
        ));
    }
    let Some(slot) = state.stream_slots.acquire(&limits) else {
        tracing::info!("event stream refused: too many concurrent streams");
        if let Some(actor) = actor {
            record_entry(
                state,
                actor,
                client,
                task,
                target_kind,
                target_id,
                None,
                AccessLogOutcome::Rejected,
            )
            .await?;
        }
        return Err(ApiError::rate_limited(SSE_RETRY_AFTER_SECS));
    };
    if let Some(actor) = actor {
        record_entry(
            state,
            actor,
            client,
            task,
            target_kind,
            target_id,
            None,
            AccessLogOutcome::Allowed,
        )
        .await?;
    }
    let guard = guard.with_slot(slot);
    // Subscribe before answering so nothing published after the handshake is missed.
    let rx = state.bus.subscribe();
    Ok(sse_response(event_stream(
        rx,
        audience,
        filter,
        state.config.sse_heartbeat,
        state.shutdown.clone(),
        state.clock.clone(),
        guard,
    )))
}

#[utoipa::path(
    get,
    path = "/api/v1/events/stream",
    tag = "events",
    operation_id = "streamEvents",
    security(("sessionCookie" = []), ("bearerAuth" = []), ("staffToken" = []), ("staffCookie" = [])),
    responses(
        (status = 200, description = "text/event-stream: `: connected`, then `event: lease.updated | letter.available | reply.delivered | moderation.alert (ADMIN, MODERATOR) | counsel.letter (ADMIN, COUNSELOR) | heartbeat (15 s) | resync` (a COUNSELOR gets only `counsel.letter`, heartbeats and resyncs)", content_type = "text/event-stream", body = String),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (more than 4 open streams for this session / staff token, or, for user sessions, more than `sseMaxStreamsPerIp` for this client IP; staff streams are exempt from the IP cap)", body = ErrorBody)
    )
)]
pub async fn stream(
    State(state): State<AppState>,
    MaybeStaff(staff): MaybeStaff,
    MaybeUser(user): MaybeUser,
    client: ClientIp,
) -> ApiResult<Response> {
    open(&state, staff, user, &client, StreamFilter::All).await
}

#[utoipa::path(
    get,
    path = "/api/v1/events/letters/{id}",
    tag = "events",
    operation_id = "streamLetterEvents",
    params(("id" = String, Path, description = "Letter id")),
    security(("sessionCookie" = []), ("bearerAuth" = []), ("staffToken" = []), ("staffCookie" = [])),
    responses(
        (status = 200, description = "text/event-stream of the events concerning one letter", content_type = "text/event-stream", body = String),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "SUSPENDED", body = ErrorBody),
        (status = 429, description = "RATE_LIMITED (more than 4 open streams for this session / staff token, or, for user sessions, more than `sseMaxStreamsPerIp` for this client IP; staff streams are exempt from the IP cap)", body = ErrorBody)
    )
)]
pub async fn letter_stream(
    State(state): State<AppState>,
    MaybeStaff(staff): MaybeStaff,
    MaybeUser(user): MaybeUser,
    client: ClientIp,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Response> {
    open(&state, staff, user, &client, StreamFilter::Letter(id)).await
}

#[derive(OpenApi)]
#[openapi(
    paths(stream, letter_stream),
    components(schemas(
        HeartbeatEvent,
        ResyncEvent,
        LeaseUpdatedFrame,
        LetterAvailable,
        ReplyDelivered,
        ModerationAlert,
        CounselLetter
    ))
)]
pub struct EventsApi;
