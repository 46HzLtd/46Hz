//! Public, read-only HTTP API (axum).
//!
//! - `GET /api/v1/servers?locale=ko_KR` — sorted directory (signed)
//! - `GET /api/v1/servers/{id}` — one server (signed)
//! - `GET /api/v1/health` — indexer liveness/readiness
//! - `GET /api/v1/keys` — signing key id + public key (diagnostics only)
//!
//! Every `/api/v1/servers*` response, errors included, carries
//! `X-Hz-Signature` when a signing key is configured. Error bodies name the
//! request path and the time they were generated, so a captured signed error
//! cannot be replayed as the answer to another request or indefinitely.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::rejection::PathRejection;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use tower_http::cors::{Any, CorsLayer};

use crate::config::{ClientIpSource, IndexerConfig};
use crate::prober::{ServerStatus, ServerView, Snapshot, SnapshotReceiver};
use crate::ratelimit::{Decision, RateLimiter, client_ip};
use crate::servers::{Locale, LocalizedText, Region};
use crate::signing::{ALGORITHM, SIGNATURE_HEADER, SigningKey};
use crate::{SERVICE_NAME, VERSION};

pub const SERVERS_PATH: &str = "/api/v1/servers";
pub const SERVER_PATH: &str = "/api/v1/servers/{id}";
pub const HEALTH_PATH: &str = "/api/v1/health";
pub const KEYS_PATH: &str = "/api/v1/keys";

/// Added to every response unless a handler set them already.
pub const SECURITY_HEADERS: [(&str, &str); 9] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    (
        "permissions-policy",
        "camera=(), microphone=(), geolocation=(), browsing-topics=()",
    ),
    (
        "content-security-policy",
        "default-src 'none'; frame-ancestors 'none'",
    ),
    ("x-permitted-cross-domain-policies", "none"),
    (
        "strict-transport-security",
        "max-age=63072000; includeSubDomains",
    ),
    ("cross-origin-resource-policy", "cross-origin"),
    ("cache-control", "no-store"),
];

/// Shared handler state.
#[derive(Debug)]
pub struct AppState {
    name: String,
    ttl_seconds: u64,
    public_cache: HeaderValue,
    snapshot: SnapshotReceiver,
    signer: Option<Arc<SigningKey>>,
    limiter: Option<Arc<RateLimiter>>,
    client_ip_source: ClientIpSource,
    started_at: Instant,
}

impl AppState {
    pub fn new(
        config: &IndexerConfig,
        snapshot: SnapshotReceiver,
        signer: Option<Arc<SigningKey>>,
        limiter: Option<Arc<RateLimiter>>,
    ) -> Self {
        let public_cache =
            HeaderValue::from_str(&format!("public, max-age={}", config.cache_ttl_seconds))
                .unwrap_or_else(|_| HeaderValue::from_static("no-store"));
        Self {
            name: config.name.clone(),
            ttl_seconds: config.cache_ttl_seconds,
            public_cache,
            snapshot,
            signer,
            limiter,
            client_ip_source: config.client_ip_header,
            started_at: Instant::now(),
        }
    }

    fn current(&self) -> Option<Arc<Snapshot>> {
        self.snapshot.borrow().clone()
    }

    fn indexer_info(&self) -> IndexerInfo<'_> {
        IndexerInfo {
            name: &self.name,
            version: VERSION,
        }
    }

    /// Serializes `value` once and signs exactly those bytes when `sign`.
    fn json<T: Serialize>(
        &self,
        status: StatusCode,
        value: &T,
        cache_control: HeaderValue,
        sign: bool,
    ) -> Response {
        let Ok(body) = serde_json::to_vec(value) else {
            // Unsigned on purpose: clients treat it as non-authoritative.
            let mut response = Response::new(Body::from(r#"{"error":{"code":"INTERNAL"}}"#));
            *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, no_store());
            return response;
        };
        let signature = self
            .signer
            .as_deref()
            .filter(|_| sign)
            .map(|signer| signer.signature_header(&body))
            .and_then(|value| HeaderValue::from_str(&value).ok());
        let mut response = Response::new(Body::from(body));
        *response.status_mut() = status;
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(header::CACHE_CONTROL, cache_control);
        if let Some(signature) = signature {
            headers.insert(HeaderName::from_static(SIGNATURE_HEADER), signature);
        }
        response
    }

    fn error(&self, path: &str, status: StatusCode, code: &'static str) -> Response {
        self.json(
            status,
            &ErrorBody::new(code, path, Utc::now()),
            no_store(),
            is_signed_path(path),
        )
    }

    fn not_ready(&self, path: &str) -> Response {
        let mut response = self.error(path, StatusCode::SERVICE_UNAVAILABLE, "NOT_READY");
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        response
    }
}

fn no_store() -> HeaderValue {
    HeaderValue::from_static("no-store")
}

fn is_signed_path(path: &str) -> bool {
    path.starts_with(SERVERS_PATH)
}

/// RFC 3339 UTC with milliseconds, e.g. `2026-11-03T09:30:00.000Z`.
pub fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IndexerInfo<'a> {
    name: &'a str,
    version: &'static str,
}

/// `{"error":{"code":..},"path":"/api/v1/servers/x","generatedAt":".."}`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorBody<'a> {
    error: ErrorDetail,
    /// The request path (raw, without the query) this answer belongs to.
    path: &'a str,
    generated_at: String,
}

#[derive(Debug, Serialize)]
struct ErrorDetail {
    code: &'static str,
}

impl<'a> ErrorBody<'a> {
    fn new(code: &'static str, path: &'a str, now: DateTime<Utc>) -> Self {
        Self {
            error: ErrorDetail { code },
            path,
            generated_at: timestamp(now),
        }
    }
}

/// One server as clients see it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDto<'a> {
    pub id: &'a str,
    /// Name in the resolved locale (falls back to `ko_KR`).
    pub name: &'a str,
    pub names: &'a LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<&'a str>,
    pub url: &'a str,
    pub region: Region,
    pub tags: &'a [String],
    pub status: ServerStatus,
    pub latency_ms: Option<u64>,
    pub version: Option<&'a str>,
    pub db_engine: Option<&'a str>,
    pub schema_version: Option<i64>,
    pub server_id_matches: Option<bool>,
    pub consecutive_failures: u32,
    pub last_checked_at: String,
    pub last_online_at: Option<String>,
}

impl<'a> ServerDto<'a> {
    pub fn new(view: &'a ServerView, locale: Locale) -> Self {
        let entry = &view.entry;
        let state = &view.state;
        Self {
            id: &entry.id,
            name: entry.name.resolve(locale),
            names: &entry.name,
            description: entry.description.as_ref().map(|text| text.resolve(locale)),
            url: &entry.url,
            region: entry.region,
            tags: &entry.tags,
            status: state.status,
            latency_ms: state.latency_ms,
            version: state.version.as_deref(),
            db_engine: state.db_engine.as_deref(),
            schema_version: state.schema_version,
            server_id_matches: state.server_id_matches,
            consecutive_failures: state.consecutive_failures,
            last_checked_at: timestamp(state.last_checked_at),
            last_online_at: state.last_online_at.map(timestamp),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ServersResponse<'a> {
    indexer: IndexerInfo<'a>,
    generated_at: String,
    ttl_seconds: u64,
    locale: &'static str,
    servers: Vec<ServerDto<'a>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerResponse<'a> {
    indexer: IndexerInfo<'a>,
    generated_at: String,
    ttl_seconds: u64,
    locale: &'static str,
    server: ServerDto<'a>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusCounts {
    total: usize,
    online: usize,
    degraded: usize,
    offline: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse<'a> {
    status: &'static str,
    service: &'static str,
    name: &'a str,
    version: &'static str,
    ready: bool,
    uptime_seconds: u64,
    generated_at: Option<String>,
    servers: StatusCounts,
    signing: bool,
    key_id: Option<&'a str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct KeyDto<'a> {
    key_id: &'a str,
    alg: &'static str,
    public_key: &'a str,
}

#[derive(Debug, Serialize)]
struct KeysResponse<'a> {
    keys: Vec<KeyDto<'a>>,
}

/// The full router with CORS, security headers, access log and rate limiting.
pub fn router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::HEAD])
        .allow_headers(Any)
        .expose_headers([
            HeaderName::from_static(SIGNATURE_HEADER),
            header::RETRY_AFTER,
        ])
        .max_age(Duration::from_secs(86_400));
    Router::new()
        .route(SERVERS_PATH, get(list_servers))
        .route(SERVER_PATH, get(get_server))
        .route(HEALTH_PATH, get(health))
        .route(KEYS_PATH, get(keys))
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            rate_limit,
        ))
        .layer(cors)
        .layer(middleware::from_fn(access_log))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

fn query_param(uri: &Uri, name: &str) -> Option<String> {
    let query = uri.query()?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

async fn list_servers(State(state): State<Arc<AppState>>, uri: Uri) -> Response {
    let locale = Locale::resolve(query_param(&uri, "locale").as_deref());
    let Some(snapshot) = state.current() else {
        return state.not_ready(uri.path());
    };
    let body = ServersResponse {
        indexer: state.indexer_info(),
        generated_at: timestamp(snapshot.generated_at),
        ttl_seconds: state.ttl_seconds,
        locale: locale.as_str(),
        servers: snapshot
            .servers
            .iter()
            .map(|view| ServerDto::new(view, locale))
            .collect(),
    };
    state.json(StatusCode::OK, &body, state.public_cache.clone(), true)
}

async fn get_server(
    State(state): State<Arc<AppState>>,
    id: Result<Path<String>, PathRejection>,
    uri: Uri,
) -> Response {
    let locale = Locale::resolve(query_param(&uri, "locale").as_deref());
    let Some(snapshot) = state.current() else {
        return state.not_ready(uri.path());
    };
    // An undecodable id is just an unknown id (and stays a signed JSON answer).
    let Some(view) = id.ok().and_then(|Path(id)| snapshot.get(&id)) else {
        return state.error(uri.path(), StatusCode::NOT_FOUND, "NOT_FOUND");
    };
    let body = ServerResponse {
        indexer: state.indexer_info(),
        generated_at: timestamp(snapshot.generated_at),
        ttl_seconds: state.ttl_seconds,
        locale: locale.as_str(),
        server: ServerDto::new(view, locale),
    };
    state.json(StatusCode::OK, &body, state.public_cache.clone(), true)
}

async fn health(State(state): State<Arc<AppState>>) -> Response {
    let snapshot = state.current();
    let mut counts = StatusCounts::default();
    for view in snapshot.iter().flat_map(|s| s.servers.iter()) {
        counts.total += 1;
        match view.state.status {
            ServerStatus::Online => counts.online += 1,
            ServerStatus::Degraded => counts.degraded += 1,
            ServerStatus::Offline => counts.offline += 1,
        }
    }
    let ready = snapshot.is_some();
    let body = HealthResponse {
        status: if ready { "ok" } else { "starting" },
        service: SERVICE_NAME,
        name: &state.name,
        version: VERSION,
        ready,
        uptime_seconds: state.started_at.elapsed().as_secs(),
        generated_at: snapshot.as_ref().map(|s| timestamp(s.generated_at)),
        servers: counts,
        signing: state.signer.is_some(),
        key_id: state.signer.as_deref().map(SigningKey::key_id),
    };
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    state.json(status, &body, no_store(), false)
}

async fn keys(State(state): State<Arc<AppState>>) -> Response {
    let body = KeysResponse {
        keys: state
            .signer
            .as_deref()
            .map(|signer| KeyDto {
                key_id: signer.key_id(),
                alg: ALGORITHM,
                public_key: signer.public_key_base64url(),
            })
            .into_iter()
            .collect(),
    };
    state.json(StatusCode::OK, &body, state.public_cache.clone(), false)
}

async fn not_found(State(state): State<Arc<AppState>>, uri: Uri) -> Response {
    state.error(uri.path(), StatusCode::NOT_FOUND, "NOT_FOUND")
}

async fn rate_limit(State(state): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    let Some(limiter) = state.limiter.as_deref() else {
        return next.run(request).await;
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let Some(ip) = client_ip(request.headers(), peer, state.client_ip_source) else {
        return next.run(request).await;
    };
    match limiter.check(ip, Instant::now()) {
        Decision::Allowed => next.run(request).await,
        Decision::Limited { retry_after } => {
            // Never log the address; the path is enough to spot abuse patterns.
            tracing::debug!(path = ?request.uri().path(), "request rate limited");
            let mut response = state.error(
                request.uri().path(),
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
            );
            if let Ok(value) =
                HeaderValue::from_str(&Decision::retry_after_seconds(retry_after).to_string())
            {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            response
        }
    }
}

/// Method, path, status and duration only: no addresses, headers or queries.
async fn access_log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path: String = request.uri().path().chars().take(200).collect();
    let started = Instant::now();
    let response = next.run(request).await;
    tracing::debug!(
        target: "hz_indexer::access",
        method = %method,
        path = ?path,
        status = response.status().as_u16(),
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "request"
    );
    response
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in SECURITY_HEADERS {
        headers
            .entry(HeaderName::from_static(name))
            .or_insert(HeaderValue::from_static(value));
    }
    response
}
