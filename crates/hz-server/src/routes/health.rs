//! `GET /api/v1/health` (+ legacy alias `GET /api/health`): public, never
//! rate-limited, HTTP 200 with `status: degraded` when the DB probe fails.

use std::time::Duration;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use utoipa::OpenApi;

use crate::api::health::{HealthResponse, HealthStatus, SERVICE_NAME};
use crate::state::AppState;

/// DB probe timeout.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/health", get(health))
}

#[utoipa::path(
    get,
    path = "/api/v1/health",
    tag = "meta",
    operation_id = "getHealth",
    responses((status = 200, description = "Service status (degraded when the database is unreachable)", body = HealthResponse))
)]
pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let alive = matches!(
        tokio::time::timeout(PROBE_TIMEOUT, state.storage.ping()).await,
        Ok(Ok(()))
    );
    let schema_version = if alive {
        tokio::time::timeout(PROBE_TIMEOUT, state.storage.schema_version())
            .await
            .ok()
            .and_then(Result::ok)
    } else {
        None
    };
    Json(HealthResponse {
        status: if alive {
            HealthStatus::Ok
        } else {
            HealthStatus::Degraded
        },
        service: SERVICE_NAME.to_owned(),
        server_id: state.config.server_id.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        db_engine: state.storage.kind().as_str().to_owned(),
        schema_version,
        uptime_seconds: state.uptime_seconds(),
    })
}

#[derive(OpenApi)]
#[openapi(paths(health), components(schemas(HealthResponse, HealthStatus)))]
pub struct HealthApi;
