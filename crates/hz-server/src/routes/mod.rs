//! The HTTP surface.
//!
//! Every route module exposes `routes() -> Router<AppState>` (full
//! `/api/v1/...` paths) and a `#[derive(OpenApi)]` part listing its
//! `#[utoipa::path]` handlers; [`api_routes`] merges the routers and
//! [`crate::openapi::document`] merges the parts.
//!
//! Adding a module (stages B/C): create `routes/<name>.rs` with `routes()` +
//! `<Name>Api`, add DTOs under `crate::api`, merge the router in
//! [`api_routes`] and the part in `openapi::document`, then add integration
//! tests under `tests/` using [`crate::testing::TestApp`]. MCP keeps its own
//! CORS: merge it in [`router`] after the CORS/origin-guard layers.

pub mod admin;
pub mod ai;
pub mod comments;
pub mod config;
pub mod diagnosis;
pub mod events;
pub mod feedback;
pub mod health;
pub mod letters;
pub mod pool;
pub mod replies;
pub mod session;
pub mod support;
pub mod translations;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, Method, Request, Uri};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::cookies::cookie_layer;
use crate::error::ApiError;
use crate::extract::API_BODY_LIMIT;
use crate::security::{RequestId, cors_layer, origin_guard, request_id, security_headers};
use crate::state::AppState;
use crate::web;

/// `/api/v1` routes behind CORS and the CSRF origin guard.
pub fn api_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .merge(health::routes())
        .merge(config::routes())
        .merge(diagnosis::routes())
        .merge(session::routes())
        .merge(events::routes())
        .merge(letters::routes())
        .merge(pool::routes())
        .merge(replies::routes())
        .merge(feedback::routes())
        .merge(comments::routes())
        .merge(ai::routes())
        .merge(support::routes())
        .merge(translations::routes())
        .merge(admin::routes().route_layer(from_fn_with_state(
            state.clone(),
            crate::access_log::middleware,
        )))
}

/// The complete application.
pub fn router(state: AppState) -> Router {
    let mut api = api_routes(&state).layer(from_fn_with_state(state.clone(), origin_guard));
    if let Some(cors) = cors_layer(&state.config) {
        api = api.layer(cors);
    }
    let trace = TraceLayer::new_for_http()
        .make_span_with(|req: &Request<axum::body::Body>| {
            let id = req
                .extensions()
                .get::<RequestId>()
                .map(|r| r.0.as_str())
                .unwrap_or("-");
            // Never the query string, headers or bodies (tokens, codes, text).
            tracing::info_span!("http", method = %req.method(), path = %req.uri().path(), request_id = %id)
        })
        // One line per request only at DEBUG: at INFO a request flood wrote
        // hundreds of bytes per request into the daily file. Server errors
        // are still logged (the trace layer's failure classification), and
        // the daily file has a size cap.
        .on_response(DefaultOnResponse::new().level(Level::DEBUG));
    Router::new()
        .merge(api)
        // Outside the API CORS / CSRF layers: MCP keeps its own `*` policy.
        .merge(crate::mcp::routes())
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(API_BODY_LIMIT))
        .layer(from_fn(cookie_layer))
        .layer(from_fn(security_headers))
        .layer(trace)
        .layer(from_fn(request_id))
        .with_state(state)
}

/// `/api/*` → JSON `404 NOT_FOUND`; anything else → the web export when
/// embedded (precompressed per `Accept-Encoding`, see [`web::serve`]), else
/// 404. Nothing under `/api` is ever compressed.
async fn fallback(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return ApiError::not_found().into_response();
    }
    if let Some(site) = &state.web
        && let Some(response) = web::serve(site.as_ref(), &method, path, &headers)
    {
        return response;
    }
    ApiError::not_found().into_response()
}
