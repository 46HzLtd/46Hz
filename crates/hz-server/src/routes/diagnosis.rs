//! `GET /api/v1/diagnosis`, `/api/v1/diagnosis/ping`, `/api/v1/diagnosis/stream`:
//! public connection, origin and session self-echo endpoints.
//!
//! Narrow exception: echoes the requester's own live request metadata back to
//! them alone with `Cache-Control: no-store`. Never writes to storage, never
//! reads or opens stored origin records, never logs or traces echoed values,
//! and never writes to `staff_access_log`.

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Version, header};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use chrono::Duration;
use utoipa::OpenApi;

use crate::api::common::ErrorBody;
use crate::api::diagnosis::{
    DiagnosisConnection, DiagnosisCounts, DiagnosisMailbox, DiagnosisOrigin, DiagnosisPing,
    DiagnosisResponse, DiagnosisSeal, DiagnosisSession, DiagnosisStreamEvent,
};
use crate::api::rfc3339;
use crate::auth::{MaybeUser, session_client};
use crate::client_ip::ClientIp;
use crate::config::SSE_RETRY_AFTER_SECS;
use crate::connection;
use crate::error::{ApiError, ApiResult};
use crate::origin::{build_origin_secret, submission_client};
use crate::rate_limit::{RateRule, keys};
use crate::sse::{diagnosis_stream, sse_response};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/diagnosis", get(diagnosis))
        .route("/api/v1/diagnosis/ping", get(ping))
        .route("/api/v1/diagnosis/stream", get(stream))
}

#[utoipa::path(
    get,
    path = "/api/v1/diagnosis",
    tag = "diagnosis",
    operation_id = "getDiagnosis",
    security((), ("sessionCookie" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Live self-echo of what the server sees on this connection (and the caller's own device sessions and activity counts when signed in; suspended users are served too). Echoed to the requester alone with `Cache-Control: no-store`; never stored, logged, traced, or shown to staff", body = DiagnosisResponse),
        (status = 429, description = "RATE_LIMITED (diagnosis, writeLetter limits)", body = ErrorBody)
    )
)]
pub async fn diagnosis(
    State(state): State<AppState>,
    client: ClientIp,
    headers: HeaderMap,
    version: Version,
    MaybeUser(ctx): MaybeUser,
) -> ApiResult<(
    [(header::HeaderName, &'static str); 1],
    Json<DiagnosisResponse>,
)> {
    let settings = state.settings();
    state.rate_limiter.enforce_client(
        keys::diagnosis,
        &client,
        RateRule::WriteLetter,
        &settings,
    )?;

    let secret = build_origin_secret(&client, &headers);
    let device = crate::device::from_headers(&headers);
    let asn_info = client.ip.and_then(|ip| state.asn.lookup(ip));
    let conn = connection::resolve(&headers, version, &client, &state.config.client_ip);
    let client_kind = match &ctx {
        Some(c) => submission_client(c.session.client, &headers),
        None => session_client(&headers),
    }
    .as_str()
    .to_owned();

    let address_known = secret.is_some();
    let origin = match secret {
        Some(secret) => DiagnosisOrigin {
            ip_family: Some(if secret.ip.is_ipv4() { "IPV4" } else { "IPV6" }.to_owned()),
            ip: Some(secret.ip.to_string()),
            port: secret.port,
            via_proxy: client.proxied,
            user_agent: secret.user_agent,
            reported_device_model: secret.reported_device_model,
            reported_os: secret.reported_os,
            server_ip: secret.server.map(|s| s.ip.to_string()),
            server_port: secret.server.and_then(|s| s.port),
            os_family: device.os_family,
            asn: asn_info
                .as_ref()
                .and_then(|info| u32::try_from(info.asn).ok()),
            asn_name: asn_info.and_then(|info| info.name),
            client: client_kind,
        },
        None => DiagnosisOrigin {
            ip: None,
            port: None,
            ip_family: None,
            via_proxy: client.proxied,
            user_agent: None,
            reported_device_model: None,
            reported_os: None,
            server_ip: None,
            server_port: None,
            os_family: device.os_family,
            asn: asn_info
                .as_ref()
                .and_then(|info| u32::try_from(info.asn).ok()),
            asn_name: asn_info.and_then(|info| info.name),
            client: client_kind,
        },
    };

    let connection = DiagnosisConnection {
        http_version: conn.http_version,
        tls_version: conn.tls_version,
        tls_cipher_suite: conn.tls_cipher_suite,
        tls_group: conn.tls_group,
        ech_accepted: conn.ech_accepted,
        secure: conn.secure,
    };

    let mailbox = match ctx {
        Some(ctx) => {
            let (sessions, counts) = tokio::try_join!(
                state.storage.list_sessions(ctx.user_id()),
                state.storage.user_activity_counts(ctx.user_id()),
            )?;
            let cookie_max_age = Duration::seconds(settings.cookie_max_age_seconds());
            let sessions = sessions
                .into_iter()
                .map(|s| DiagnosisSession {
                    client: s.client.as_str().to_owned(),
                    created_at: rfc3339(s.created_at),
                    last_seen_at: rfc3339(s.last_seen_at),
                    expires_at: rfc3339(s.last_seen_at + cookie_max_age),
                    current: s.token_hash == ctx.session.token_hash,
                })
                .collect();
            Some(DiagnosisMailbox {
                sessions,
                counts: DiagnosisCounts {
                    letters: counts.letters,
                    replies: counts.replies,
                    comments: counts.comments,
                },
            })
        }
        None => None,
    };

    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(DiagnosisResponse {
            server_time: rfc3339(state.now()),
            origin,
            connection,
            seal: DiagnosisSeal {
                keys_configured: state.seal.is_some(),
                address_known,
            },
            mailbox,
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/diagnosis/ping",
    tag = "diagnosis",
    operation_id = "pingDiagnosis",
    responses(
        (status = 200, description = "Lightweight uncached server timestamp for round-trip latency and clock-offset checks", body = DiagnosisPing)
    )
)]
pub async fn ping(
    State(state): State<AppState>,
) -> ([(header::HeaderName, &'static str); 1], Json<DiagnosisPing>) {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(DiagnosisPing {
            server_time: rfc3339(state.now()),
        }),
    )
}

#[utoipa::path(
    get,
    path = "/api/v1/diagnosis/stream",
    tag = "diagnosis",
    operation_id = "streamDiagnosis",
    responses(
        (status = 200, description = "Short-lived public SSE test stream: `: connected`, then 3 `event: diagnosis` frames spaced 500 ms apart (`Cache-Control: no-store`)", content_type = "text/event-stream", body = String),
        (status = 429, description = "RATE_LIMITED (more than `sseMaxStreamsPerIp` concurrent diagnosis streams for this client IP)", body = ErrorBody)
    )
)]
pub async fn stream(State(state): State<AppState>, client: ClientIp) -> ApiResult<Response> {
    let settings = state.settings();
    let Some(slot) = state.stream_slots.acquire(&[(
        format!("diagnosis:{}", client.key()),
        settings.sse_max_streams_per_ip as usize,
    )]) else {
        tracing::info!("diagnosis event stream refused: too many concurrent streams");
        return Err(ApiError::rate_limited(SSE_RETRY_AFTER_SECS));
    };
    let mut response = sse_response(diagnosis_stream(
        state.shutdown.clone(),
        state.clock.clone(),
        slot,
    ));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[derive(OpenApi)]
#[openapi(
    paths(diagnosis, ping, stream),
    components(schemas(
        DiagnosisResponse,
        DiagnosisOrigin,
        DiagnosisConnection,
        DiagnosisSeal,
        DiagnosisMailbox,
        DiagnosisSession,
        DiagnosisCounts,
        DiagnosisPing,
        DiagnosisStreamEvent
    )),
    tags((name = "diagnosis", description = "Self-service connection and session diagnosis (self-echo only; never stored or logged)"))
)]
pub struct DiagnosisApi;
