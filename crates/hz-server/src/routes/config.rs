//! `GET /api/v1/config/public` (spec-api §6.2): live, non-secret settings.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use utoipa::OpenApi;

use crate::api::config::PublicConfig;
use crate::locale::locale_options;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/config/public", get(public_config))
}

#[utoipa::path(
    get,
    path = "/api/v1/config/public",
    tag = "meta",
    operation_id = "getPublicConfig",
    responses((status = 200, description = "Live public configuration", body = PublicConfig))
)]
pub async fn public_config(State(state): State<AppState>) -> Json<PublicConfig> {
    // With the month's AI budget used up no helper is offered.
    Json(PublicConfig::from_settings(
        &state.ai_settings(),
        locale_options(false),
    ))
}

#[derive(OpenApi)]
#[openapi(paths(public_config), components(schemas(PublicConfig)))]
pub struct ConfigApi;
