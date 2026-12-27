//! MCP server (`/api/v1/mcp`, alias `/api/mcp`; spec-api §8): JSON-RPC 2.0
//! over Streamable-HTTP-style POSTs, a discovery GET, an idle SSE GET,
//! DELETE to end a session and an unauthenticated OPTIONS preflight.
//!
//! **Auth** (contract §9): an ADMIN staff token (`X-Hz-Staff-Token`, a
//! Bearer containing `.`, or the staff cookie (`__Host-46hz_admin`, or
//! `46hz_admin` as [`crate::cookies::CookieNames::read`] allows) when the request has no
//! foreign `Origin`) whose account is still ACTIVE (checked per request), `Authorization: Bearer $HZ_MCP_TOKEN` (constant-time),
//! or — while `HZ_MCP_ALLOW_LOOPBACK` is on — a loopback TCP peer without
//! any proxy marker header ([`ClientIp::is_loopback_peer`]: `X-Forwarded-*`,
//! `Forwarded`, `Via`, client-IP headers) whose request does not come from a
//! browser page ([`is_local_tool_request`]: no `Origin`, `Sec-Fetch-Site`
//! absent or `none`, `Host` `localhost` / `127.0.0.1` / `[::1]`), so neither
//! a web page the operator visits nor a DNS-rebound name reaches it. A
//! same-host reverse proxy that adds no header at all (for example a default
//! `proxy_pass`, which also rewrites `Host`) cannot be told from a local
//! tool: keep `HZ_MCP_ALLOW_LOOPBACK` off behind any reverse proxy. Otherwise
//! `401 -32001` (`403 -32003` for a MODERATOR account's token).
//!
//! **Idle SSE stream** (`GET` with `Accept: text/event-stream`): counts
//! against the event-stream caps ([`SSE_MAX_STREAMS_PER_CREDENTIAL`] per
//! staff token / `HZ_MCP_TOKEN`, shared with `/events/stream`; the loopback
//! grant, which has no credential, is capped by the live `sseMaxStreamsPerIp`
//! per client IP key instead; beyond either `429` with `Retry-After`) and
//! ends with the staff token that opened it (logout, expiry, or its account
//! disabled or changed: re-checked in the database at every ping).
//!
//! **Sessions**: `Mcp-Session-Id` is reused when 1..128 characters after
//! trimming, else a new UUID v4 is issued; ids are only remembered (at most
//! [`MAX_SESSIONS`], oldest evicted), never validated.
//!
//! The router keeps its own `Access-Control-Allow-Origin: *` policy, so it is
//! merged outside the API CORS / CSRF layers (see [`crate::routes::router`]).

pub mod tools;

use std::collections::{HashSet, VecDeque};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures::Stream;
use hz_core::AccessLogOutcome;
use hz_core::crypto::{constant_time_eq, sha256_hex};
use hz_scheduler::Clock;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Map, Value, json};
use tokio::sync::{broadcast, watch};
use tokio::time::{Instant, Interval, MissedTickBehavior, Sleep};
use utoipa::OpenApi;

use crate::access_log::{
    AccessActor, MCP_LOOPBACK_ACTOR, MCP_TOKEN_ACTOR, outcome_from_status, record_entry,
};

use crate::api::mcp::{JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpDiscovery, McpServerInfo};
use crate::auth::{STAFF_TOKEN_HEADER, StaffSession, bearer, verify_staff_token};
use crate::client_ip::ClientIp;
use crate::config::{SSE_MAX_STREAMS_PER_CREDENTIAL, SSE_RETRY_AFTER_SECS};
use crate::cookies::Credential;
use crate::routes::events::{credential_key, guard as stream_guard, ip_slot_key};
use crate::security::origin_allowed;
use crate::sse::{Revocation, StreamGuard, next_revocation, wait_for_expiry, wait_for_shutdown};
use crate::state::AppState;

pub const SERVER_NAME: &str = "46hz-mcp-server";
pub const PROTOCOL_VERSION: &str = "2024-11-05";
pub const SESSION_HEADER: &str = "mcp-session-id";
pub const MAX_SESSIONS: usize = 1000;
pub const MAX_SESSION_ID_LEN: usize = 128;
pub const ALLOW_METHODS: &str = "GET, POST, DELETE, OPTIONS, HEAD";
pub const ALLOW_HEADERS: &str = "Content-Type, Mcp-Session-Id, Authorization, Accept";
pub const EXPOSE_HEADERS: &str = "Mcp-Session-Id";
/// Stream-slot key shared by every idle stream opened with `HZ_MCP_TOKEN`.
const MCP_TOKEN_SLOT: &str = "mcp:token";
pub const CONNECTED_COMMENT: &[u8] = b": connection established\n\n";
pub const PING_COMMENT: &[u8] = b": ping\n\n";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const SERVER_ERROR: i64 = -32000;
pub const UNAUTHORIZED: i64 = -32001;
pub const FORBIDDEN: i64 = -32003;

pub fn routes() -> Router<AppState> {
    let sessions = Arc::new(McpSessions::default());
    Router::new()
        .route(
            "/api/v1/mcp",
            get(discover)
                .post(rpc)
                .delete(end_session)
                .options(preflight),
        )
        // Legacy alias for v0.2.2 agent configurations (undocumented).
        .route(
            "/api/mcp",
            get(discover)
                .post(rpc)
                .delete(end_session)
                .options(preflight),
        )
        .layer(Extension(sessions))
}

// ───────────────────────────── sessions ─────────────────────────────

#[derive(Debug, Default)]
struct SessionSet {
    order: VecDeque<String>,
    ids: HashSet<String>,
}

/// Insertion-ordered set of seen session ids, capped at [`MAX_SESSIONS`].
#[derive(Debug, Default)]
pub struct McpSessions {
    inner: Mutex<SessionSet>,
}

impl McpSessions {
    fn with<R>(&self, f: impl FnOnce(&mut SessionSet) -> R) -> R {
        match self.inner.lock() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => f(&mut poisoned.into_inner()),
        }
    }

    pub fn register(&self, id: &str) {
        self.with(|set| {
            if set.ids.contains(id) {
                return;
            }
            while set.ids.len() >= MAX_SESSIONS {
                match set.order.pop_front() {
                    Some(oldest) => {
                        set.ids.remove(&oldest);
                    }
                    None => break,
                }
            }
            set.ids.insert(id.to_owned());
            set.order.push_back(id.to_owned());
        });
    }

    pub fn remove(&self, id: &str) {
        self.with(|set| {
            if set.ids.remove(id) {
                set.order.retain(|known| known != id);
            }
        });
    }

    pub fn contains(&self, id: &str) -> bool {
        self.with(|set| set.ids.contains(id))
    }

    pub fn len(&self) -> usize {
        self.with(|set| set.ids.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The client's id (1..128 characters after trimming) or a new UUID v4,
    /// registered either way.
    pub fn resolve(&self, headers: &HeaderMap) -> String {
        let id = headers
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| (1..=MAX_SESSION_ID_LEN).contains(&v.len()))
            .map(str::to_owned)
            .unwrap_or_else(uuid_v4);
        self.register(&id);
        id
    }
}

/// A random RFC 4122 version-4 UUID.
pub fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    if SystemRandom::new().fill(&mut b).is_err() {
        // The system RNG never fails in practice; fall back to a time-based seed.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        b = nanos.to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

// ───────────────────────────── auth ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpAccess {
    Granted,
    Unauthorized,
    Forbidden,
}

/// The staff session of an MCP request. The cookie only counts when the
/// request carries no foreign `Origin` (the `*` CORS policy must not turn
/// into ambient staff authority).
async fn mcp_staff(state: &AppState, headers: &HeaderMap) -> Option<StaffSession> {
    let explicit = headers
        .get(STAFF_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| bearer(headers).filter(|t| t.contains('.')))
        .map(str::to_owned);
    let token = match explicit {
        Some(token) => token,
        None => state
            .cookie_names(headers, &Uri::default())
            .read(headers, Credential::Staff)
            .map(|(token, _)| token)
            .filter(|_| origin_allowed(headers, &state.config))?,
    };
    // The account behind the token must still be ACTIVE with the same role
    // and credential version, and its console open; a storage failure grants
    // nothing.
    match verify_staff_token(state, &token).await {
        Ok(staff) => staff.filter(|staff| !staff.is_locked()),
        Err(error) => {
            tracing::warn!(%error, "mcp staff account check failed");
            None
        }
    }
}

/// `localhost`, `127.0.0.1` or `[::1]`, with an optional numeric port.
fn is_loopback_host(raw: &str) -> bool {
    let raw = raw.trim();
    let (name, port) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((inner, tail)) = rest.split_once(']') else {
            return false;
        };
        let port = match tail {
            "" => None,
            _ => match tail.strip_prefix(':') {
                Some(port) => Some(port),
                None => return false,
            },
        };
        (format!("[{inner}]"), port)
    } else {
        match raw.split_once(':') {
            Some((name, port)) => (name.to_owned(), Some(port)),
            None => (raw.to_owned(), None),
        }
    };
    let port_ok =
        port.is_none_or(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    port_ok
        && (name.eq_ignore_ascii_case("localhost")
            || name == "127.0.0.1"
            || name.eq_ignore_ascii_case("[::1]"))
}

/// The loopback grant's browser guard: a local tool (CLI agent, IDE) sends
/// no `Origin`, no cross-site `Sec-Fetch-Site` and addresses the server as
/// `localhost` / `127.0.0.1` / `[::1]`. A page in the operator's browser
/// always sends `Origin` on cross-origin POSTs and `Sec-Fetch-Site`, and a
/// DNS-rebinding page names its own host in `Host`.
pub fn is_local_tool_request(headers: &HeaderMap, uri: &Uri) -> bool {
    if headers.contains_key(header::ORIGIN) {
        return false;
    }
    let fetch_site_ok = headers.get_all("sec-fetch-site").iter().all(|v| {
        v.to_str()
            .is_ok_and(|v| v.trim().eq_ignore_ascii_case("none"))
    });
    if !fetch_site_ok {
        return false;
    }
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = match (hosts.next(), hosts.next()) {
        (Some(value), None) => match value.to_str() {
            Ok(host) => Some(host),
            Err(_) => return false,
        },
        (None, _) => None,
        (Some(_), Some(_)) => return false,
    };
    let authority = uri.authority().map(|a| a.as_str());
    match (host, authority) {
        (None, None) => false,
        (host, authority) => {
            host.is_none_or(is_loopback_host) && authority.is_none_or(is_loopback_host)
        }
    }
}

/// What granted a request access (an idle stream's slot and lifetime
/// depend on it).
enum Grant {
    /// An ADMIN staff token: the stream ends with it.
    Staff(StaffSession),
    /// `HZ_MCP_TOKEN`.
    Token,
    /// The loopback grant.
    Loopback,
}

#[allow(clippy::result_large_err)] // the refusal carries the staff session for the access log
async fn authorize_with_staff(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    client: &ClientIp,
) -> Result<Grant, (McpAccess, Option<StaffSession>)> {
    let staff = mcp_staff(state, headers).await;
    let is_staff = staff.is_some();
    if let Some(admin) = staff.as_ref().filter(|s| s.is_admin()).cloned() {
        return Ok(Grant::Staff(admin));
    }
    if let (Some(expected), Some(token)) = (&state.config.mcp_token, bearer(headers))
        && !expected.is_empty()
        && constant_time_eq(
            sha256_hex(token).as_bytes(),
            sha256_hex(expected.expose()).as_bytes(),
        )
    {
        return Ok(Grant::Token);
    }
    if state.config.mcp_allow_loopback
        && client.is_loopback_peer()
        && is_local_tool_request(headers, uri)
    {
        return Ok(Grant::Loopback);
    }
    Err((
        if is_staff {
            McpAccess::Forbidden
        } else {
            McpAccess::Unauthorized
        },
        staff,
    ))
}

async fn authorize(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    client: &ClientIp,
) -> Result<Grant, McpAccess> {
    authorize_with_staff(state, headers, uri, client)
        .await
        .map_err(|(access, _)| access)
}

pub async fn check_access(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    client: &ClientIp,
) -> McpAccess {
    match authorize(state, headers, uri, client).await {
        Ok(_) => McpAccess::Granted,
        Err(access) => access,
    }
}

// ───────────────────────────── responses ─────────────────────────────

fn set(headers: &mut HeaderMap, name: HeaderName, value: &'static str) {
    headers.insert(name, HeaderValue::from_static(value));
}

fn cors(headers: &mut HeaderMap) {
    set(headers, header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    set(headers, header::ACCESS_CONTROL_ALLOW_METHODS, ALLOW_METHODS);
    set(headers, header::ACCESS_CONTROL_ALLOW_HEADERS, ALLOW_HEADERS);
    set(
        headers,
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        EXPOSE_HEADERS,
    );
}

fn session_header(headers: &mut HeaderMap, session: Option<&str>) {
    if let Some(value) = session.and_then(|s| HeaderValue::from_str(s).ok()) {
        headers.insert(HeaderName::from_static(SESSION_HEADER), value);
    }
}

fn json_response(status: StatusCode, session: Option<&str>, body: &Value) -> Response {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let mut response = (status, bytes).into_response();
    let h = response.headers_mut();
    set(h, header::CONTENT_TYPE, "application/json");
    cors(h);
    session_header(h, session);
    response
}

fn empty_response(status: StatusCode, session: Option<&str>) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    let h = response.headers_mut();
    cors(h);
    session_header(h, session);
    response
}

pub fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn denied(access: McpAccess) -> Response {
    let (status, code, message) = match access {
        McpAccess::Forbidden => (StatusCode::FORBIDDEN, FORBIDDEN, "Forbidden"),
        _ => (StatusCode::UNAUTHORIZED, UNAUTHORIZED, "Unauthorized"),
    };
    tracing::info!(status = status.as_u16(), "mcp access refused");
    let mut response = json_response(status, None, &rpc_error(Value::Null, code, message));
    set(response.headers_mut(), header::WWW_AUTHENTICATE, "Bearer");
    response
}

fn server_info(state: &AppState) -> Value {
    json!({
        "name": SERVER_NAME,
        "version": state.settings().brand_version,
        "protocolVersion": PROTOCOL_VERSION,
    })
}

pub fn capabilities() -> Value {
    json!({
        "tools": {"listChanged": false},
        "resources": {"subscribe": false, "listChanged": false},
        "prompts": {"listChanged": false},
        "logging": {},
    })
}

// ───────────────────────────── dispatch ─────────────────────────────

/// The outcome of one POST: HTTP status and an optional JSON body
/// (`None` = empty notification acknowledgement).
#[derive(Debug, Clone, PartialEq)]
pub struct RpcOutcome {
    pub status: StatusCode,
    pub body: Option<Value>,
}

impl RpcOutcome {
    fn ok(body: Value) -> Self {
        Self {
            status: StatusCode::OK,
            body: Some(body),
        }
    }

    fn accepted() -> Self {
        Self {
            status: StatusCode::ACCEPTED,
            body: None,
        }
    }

    fn error(status: StatusCode, id: Value, code: i64, message: &str) -> Self {
        Self {
            status,
            body: Some(rpc_error(id, code, message)),
        }
    }
}

/// spec-api §8.4, exactly (including the v0.2.2 quirks: `jsonrpc` is not
/// validated, implemented methods without `id` still answer with `id: null`).
pub async fn dispatch(state: &AppState, body: &[u8]) -> RpcOutcome {
    let Ok(parsed) = serde_json::from_slice::<Value>(body) else {
        return RpcOutcome::error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            PARSE_ERROR,
            "Parse error: Invalid JSON was received by the server.",
        );
    };
    let empty = Map::new();
    let obj = parsed.as_object().unwrap_or(&empty);
    let has_id = obj.contains_key("id");
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let method = obj.get("method").and_then(Value::as_str).unwrap_or("");
    let params = obj
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if method.is_empty() {
        return RpcOutcome::error(
            StatusCode::BAD_REQUEST,
            id,
            INVALID_REQUEST,
            "Invalid Request: 'method' field is required.",
        );
    }
    let protocol_notification = method.starts_with("notifications/") || method.starts_with("$/");
    let is_notification = !has_id || protocol_notification;
    if protocol_notification {
        return RpcOutcome::accepted();
    }
    match method {
        "ping" => RpcOutcome::ok(rpc_result(id, json!({}))),
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(PROTOCOL_VERSION);
            RpcOutcome::ok(rpc_result(
                id,
                json!({
                    "protocolVersion": version,
                    "serverInfo": {"name": SERVER_NAME, "version": state.settings().brand_version},
                    "capabilities": capabilities(),
                }),
            ))
        }
        "tools/list" => RpcOutcome::ok(rpc_result(id, json!({"tools": tools::tool_definitions()}))),
        "tools/call" => {
            let Some(name) = params
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
            else {
                return RpcOutcome::error(
                    StatusCode::BAD_REQUEST,
                    id,
                    INVALID_PARAMS,
                    "Invalid params: 'name' is required for tools/call.",
                );
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => Value::Object(Map::new()),
                Some(other) => other.clone(),
            };
            let result = match tools::call_tool(state, name, &args).await {
                Ok(result) => result,
                Err(message) => tools::tool_result(message, Some(true)),
            };
            RpcOutcome::ok(rpc_result(id, result))
        }
        "resources/list" => RpcOutcome::ok(rpc_result(
            id,
            json!({"resources": tools::resource_definitions()}),
        )),
        "resources/read" => {
            let Some(uri) = params
                .get("uri")
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            else {
                return RpcOutcome::error(
                    StatusCode::BAD_REQUEST,
                    id,
                    INVALID_PARAMS,
                    "Invalid params: 'uri' is required for resources/read.",
                );
            };
            match tools::read_resource(state, uri).await {
                Ok(text) => RpcOutcome::ok(rpc_result(
                    id,
                    json!({"contents": [{"uri": uri, "mimeType": "application/json", "text": text}]}),
                )),
                Err(message) => RpcOutcome::error(StatusCode::OK, id, SERVER_ERROR, &message),
            }
        }
        "resources/templates/list" => {
            RpcOutcome::ok(rpc_result(id, json!({"resourceTemplates": []})))
        }
        "prompts/list" => RpcOutcome::ok(rpc_result(id, json!({"prompts": []}))),
        "prompts/get" => RpcOutcome::error(StatusCode::OK, id, INVALID_PARAMS, "Prompt not found"),
        "logging/setLevel" => {
            if is_notification {
                RpcOutcome::accepted()
            } else {
                RpcOutcome::ok(rpc_result(id, json!({})))
            }
        }
        "completion/complete" => {
            RpcOutcome::ok(rpc_result(id, json!({"completion": {"values": []}})))
        }
        other => {
            if is_notification {
                RpcOutcome::accepted()
            } else {
                RpcOutcome::error(
                    StatusCode::NOT_FOUND,
                    id,
                    METHOD_NOT_FOUND,
                    &format!("Method not found: '{other}' is not supported."),
                )
            }
        }
    }
}

// ───────────────────────────── handlers ─────────────────────────────

fn wants_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.to_ascii_lowercase().contains("text/event-stream"))
}

struct PingState {
    connected: bool,
    interval: Interval,
    shutdown: watch::Receiver<bool>,
    clock: Arc<dyn Clock>,
    guard: StreamGuard,
    expiry: Option<Pin<Box<Sleep>>>,
}

enum Idle {
    Stop,
    Revoked(Result<Revocation, broadcast::error::RecvError>),
    Ping,
}

/// `: connection established`, then `: ping` every heartbeat until shutdown
/// or until the staff token in `guard` is revoked or expires. `guard` also
/// holds the stream's slot.
fn ping_stream(
    period: std::time::Duration,
    shutdown: watch::Receiver<bool>,
    clock: Arc<dyn Clock>,
    guard: StreamGuard,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    let period = period.max(std::time::Duration::from_millis(1));
    let mut interval = tokio::time::interval_at(Instant::now() + period, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let expiry = guard.expiry_timer(clock.as_ref());
    let state = PingState {
        connected: false,
        interval,
        shutdown,
        clock,
        guard,
        expiry,
    };
    // The state (and with it the stream slot) is dropped when the stream
    // ends or the response body is dropped.
    futures::stream::unfold(state, |mut st| async move {
        if !st.connected {
            st.connected = true;
            return Some((Ok(Bytes::from_static(CONNECTED_COMMENT)), st));
        }
        loop {
            let step = tokio::select! {
                biased;
                () = wait_for_shutdown(&mut st.shutdown) => Idle::Stop,
                () = wait_for_expiry(&mut st.expiry) => Idle::Stop,
                revoked = next_revocation(&mut st.guard.revocations) => Idle::Revoked(revoked),
                _ = st.interval.tick() => Idle::Ping,
            };
            match step {
                Idle::Stop => return None,
                Idle::Revoked(Ok(revocation)) => {
                    if st.guard.is_revoked_by(&revocation) {
                        return None;
                    }
                }
                Idle::Revoked(Err(broadcast::error::RecvError::Lagged(_))) => {
                    // Missed revocations: ask the token set and the database.
                    if !st.guard.staff_valid(st.clock.as_ref()).await {
                        return None;
                    }
                }
                Idle::Revoked(Err(broadcast::error::RecvError::Closed)) => {
                    st.guard.revocations = None;
                }
                Idle::Ping => {
                    // The staff account may have been disabled or changed
                    // (also by another instance): re-check it every ping.
                    if !st.guard.staff_valid(st.clock.as_ref()).await {
                        return None;
                    }
                    return Some((Ok(Bytes::from_static(PING_COMMENT)), st));
                }
            }
        }
    })
}

fn grant_actor(grant: &Grant) -> AccessActor {
    match grant {
        Grant::Staff(staff) => AccessActor::from_staff(staff),
        Grant::Token => AccessActor {
            staff_id: MCP_TOKEN_ACTOR.to_owned(),
            login_id: MCP_TOKEN_ACTOR.to_owned(),
        },
        Grant::Loopback => AccessActor {
            staff_id: MCP_LOOPBACK_ACTOR.to_owned(),
            login_id: MCP_LOOPBACK_ACTOR.to_owned(),
        },
    }
}

fn log_failed_response(session: Option<&str>) -> Response {
    json_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        session,
        &rpc_error(Value::Null, SERVER_ERROR, "Internal server error"),
    )
}

#[allow(clippy::result_large_err)] // the refusal is the ready HTTP response
async fn authorize_and_log_denied(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    client: &ClientIp,
    task: &str,
) -> Result<Grant, Response> {
    match authorize_with_staff(state, headers, uri, client).await {
        Ok(grant) => Ok(grant),
        Err((access, maybe_staff)) => {
            if access == McpAccess::Forbidden
                && let Some(staff) = maybe_staff
                && record_entry(
                    state,
                    AccessActor::from_staff(&staff),
                    client,
                    task.to_owned(),
                    None,
                    None,
                    None,
                    AccessLogOutcome::Denied,
                )
                .await
                .is_err()
            {
                return Err(log_failed_response(None));
            }
            Err(denied(access))
        }
    }
}

fn mcp_rpc_meta(body: &[u8]) -> (String, Option<String>, Option<String>) {
    let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(body) else {
        return ("MCP parse-error".to_owned(), None, None);
    };
    let Some(method) = obj
        .get("method")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
    else {
        return ("MCP invalid-request".to_owned(), None, None);
    };
    let params = obj.get("params").and_then(Value::as_object);
    match method {
        "tools/call" => {
            if let Some(name) = params
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
            {
                (
                    format!("MCP tools/call:{name}"),
                    Some("MCP_TOOL".to_owned()),
                    Some(name.to_owned()),
                )
            } else {
                ("MCP tools/call".to_owned(), None, None)
            }
        }
        "resources/read" => {
            if let Some(uri) = params
                .and_then(|p| p.get("uri"))
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            {
                (
                    format!("MCP resources/read:{uri}"),
                    Some("MCP_RESOURCE".to_owned()),
                    Some(uri.to_owned()),
                )
            } else {
                ("MCP resources/read".to_owned(), None, None)
            }
        }
        other => (format!("MCP {other}"), None, None),
    }
}

fn mcp_rpc_outcome(outcome: &RpcOutcome) -> AccessLogOutcome {
    if outcome.status == StatusCode::BAD_REQUEST {
        return AccessLogOutcome::Rejected;
    }
    if outcome.status == StatusCode::NOT_FOUND {
        return AccessLogOutcome::NotFound;
    }
    if outcome.status.is_server_error() {
        return AccessLogOutcome::Error;
    }
    if let Some(err) = outcome.body.as_ref().and_then(|b| b.get("error")) {
        return if err.get("code").and_then(Value::as_i64) == Some(SERVER_ERROR) {
            AccessLogOutcome::Error
        } else {
            AccessLogOutcome::Rejected
        };
    }
    outcome_from_status(outcome.status)
}

/// `Mcp-Session-Id`-tagged idle stream of a granted `GET`, or `429` while
/// the credential (or the client IP) already holds its share of streams.
async fn idle_stream(
    state: &AppState,
    grant: &Grant,
    client: &ClientIp,
    session: &str,
) -> Response {
    let credential = match grant {
        Grant::Staff(staff) => credential_key(Some(staff), None),
        Grant::Token => Some(MCP_TOKEN_SLOT.to_owned()),
        Grant::Loopback => None,
    };
    let mut limits = Vec::with_capacity(2);
    match credential {
        Some(key) => limits.push((key, SSE_MAX_STREAMS_PER_CREDENTIAL)),
        // Only a credential-less local client is held to the address cap;
        // streams of a staff token or `HZ_MCP_TOKEN` are not crowded out
        // by throwaway user sessions behind the same address.
        None => limits.push((
            ip_slot_key(client),
            state.settings().sse_max_streams_per_ip as usize,
        )),
    }
    let Some(slot) = state.stream_slots.acquire(&limits) else {
        tracing::info!("mcp event stream refused: too many concurrent streams");
        if record_entry(
            state,
            grant_actor(grant),
            client,
            "SSE /api/v1/mcp".to_owned(),
            None,
            None,
            None,
            AccessLogOutcome::Rejected,
        )
        .await
        .is_err()
        {
            return log_failed_response(Some(session));
        }
        let mut response = json_response(
            StatusCode::TOO_MANY_REQUESTS,
            Some(session),
            &rpc_error(Value::Null, SERVER_ERROR, "Too many concurrent streams"),
        );
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(SSE_RETRY_AFTER_SECS));
        return response;
    };
    if record_entry(
        state,
        grant_actor(grant),
        client,
        "SSE /api/v1/mcp".to_owned(),
        None,
        None,
        None,
        AccessLogOutcome::Allowed,
    )
    .await
    .is_err()
    {
        return log_failed_response(Some(session));
    }
    let guard = match grant {
        Grant::Staff(staff) => stream_guard(state, Some(staff), None),
        Grant::Token | Grant::Loopback => StreamGuard::none(),
    }
    .with_slot(slot);
    let stream = ping_stream(
        state.config.sse_heartbeat,
        state.shutdown.clone(),
        state.clock.clone(),
        guard,
    );
    let mut response = Response::new(Body::from_stream(stream));
    let h = response.headers_mut();
    set(h, header::CONTENT_TYPE, "text/event-stream");
    set(h, header::CACHE_CONTROL, "no-cache, no-transform");
    set(h, header::CONNECTION, "keep-alive");
    set(h, header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    set(h, header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSE_HEADERS);
    session_header(h, Some(session));
    response
}

#[utoipa::path(
    get,
    path = "/api/v1/mcp",
    tag = "mcp",
    operation_id = "mcpDiscover",
    security((), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Discovery document; with `Accept: text/event-stream` an idle SSE stream (`: ping` comments)", body = McpDiscovery),
        (status = 401, description = "-32001 Unauthorized", body = JsonRpcResponse),
        (status = 403, description = "-32003 Forbidden (a MODERATOR account's token)", body = JsonRpcResponse),
        (status = 429, description = "-32000 Too many concurrent streams (idle stream only, with `Retry-After`): more than 4 open streams for this staff token / `HZ_MCP_TOKEN`, or, for the credential-less loopback grant, more than `sseMaxStreamsPerIp` for this client IP", body = JsonRpcResponse)
    )
)]
pub async fn discover(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<McpSessions>>,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let grant =
        match authorize_and_log_denied(&state, &headers, &uri, &client, "GET /api/v1/mcp").await {
            Ok(grant) => grant,
            Err(response) => return response,
        };
    let session = sessions.resolve(&headers);
    if wants_event_stream(&headers) {
        return idle_stream(&state, &grant, &client, &session).await;
    }
    if record_entry(
        &state,
        grant_actor(&grant),
        &client,
        "GET /api/v1/mcp".to_owned(),
        None,
        None,
        None,
        AccessLogOutcome::Allowed,
    )
    .await
    .is_err()
    {
        return log_failed_response(Some(&session));
    }
    let body = json!({
        "jsonrpc": "2.0",
        "server": server_info(&state),
        "capabilities": capabilities(),
        "tools": tools::tool_definitions(),
        "resources": tools::resource_definitions(),
        "prompts": [],
    });
    json_response(StatusCode::OK, Some(&session), &body)
}

#[utoipa::path(
    post,
    path = "/api/v1/mcp",
    tag = "mcp",
    operation_id = "mcpRpc",
    request_body = JsonRpcRequest,
    security((), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "JSON-RPC result (or a -32000 / prompts/get -32602 error)", body = JsonRpcResponse),
        (status = 202, description = "Notification accepted (empty body)"),
        (status = 400, description = "-32700 parse error, -32600 missing method, -32602 missing tool name / resource uri", body = JsonRpcResponse),
        (status = 401, description = "-32001 Unauthorized", body = JsonRpcResponse),
        (status = 403, description = "-32003 Forbidden (a MODERATOR account's token)", body = JsonRpcResponse),
        (status = 404, description = "-32601 method not found", body = JsonRpcResponse)
    )
)]
pub async fn rpc(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<McpSessions>>,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let grant =
        match authorize_and_log_denied(&state, &headers, &uri, &client, "POST /api/v1/mcp").await {
            Ok(grant) => grant,
            Err(response) => return response,
        };
    let session = sessions.resolve(&headers);
    // An unreadable body (e.g. over the limit) is a parse error.
    let bytes = body.unwrap_or_default();
    let (task, target_kind, target_id) = mcp_rpc_meta(&bytes);
    let outcome = dispatch(&state, &bytes).await;
    let log_outcome = mcp_rpc_outcome(&outcome);
    if record_entry(
        &state,
        grant_actor(&grant),
        &client,
        task,
        target_kind,
        target_id,
        None,
        log_outcome,
    )
    .await
    .is_err()
    {
        return log_failed_response(Some(&session));
    }
    match outcome.body {
        Some(body) => json_response(outcome.status, Some(&session), &body),
        None => empty_response(outcome.status, Some(&session)),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/mcp",
    tag = "mcp",
    operation_id = "mcpEndSession",
    security((), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "Session forgotten (`Mcp-Session-Id` echoed)"),
        (status = 401, description = "-32001 Unauthorized", body = JsonRpcResponse),
        (status = 403, description = "-32003 Forbidden (a MODERATOR account's token)", body = JsonRpcResponse)
    )
)]
pub async fn end_session(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<McpSessions>>,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let grant =
        match authorize_and_log_denied(&state, &headers, &uri, &client, "DELETE /api/v1/mcp").await
        {
            Ok(grant) => grant,
            Err(response) => return response,
        };
    let session = sessions.resolve(&headers);
    if record_entry(
        &state,
        grant_actor(&grant),
        &client,
        "DELETE /api/v1/mcp".to_owned(),
        None,
        None,
        None,
        AccessLogOutcome::Allowed,
    )
    .await
    .is_err()
    {
        return log_failed_response(Some(&session));
    }
    sessions.remove(&session);
    empty_response(StatusCode::NO_CONTENT, Some(&session))
}

#[utoipa::path(
    options,
    path = "/api/v1/mcp",
    tag = "mcp",
    operation_id = "mcpPreflight",
    responses((status = 204, description = "CORS preflight (`*`, max-age 86400); never authenticated"))
)]
pub async fn preflight() -> Response {
    let mut response = empty_response(StatusCode::NO_CONTENT, None);
    set(
        response.headers_mut(),
        header::ACCESS_CONTROL_MAX_AGE,
        "86400",
    );
    response
}

#[derive(OpenApi)]
#[openapi(
    paths(discover, rpc, end_session, preflight),
    components(schemas(
        JsonRpcRequest,
        JsonRpcResponse,
        JsonRpcError,
        McpDiscovery,
        McpServerInfo
    )),
    tags((name = "mcp", description = "Model Context Protocol (JSON-RPC 2.0) for operators and agents"))
)]
pub struct McpApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_capped_oldest_first() {
        let sessions = McpSessions::default();
        for i in 0..MAX_SESSIONS {
            sessions.register(&format!("s{i}"));
        }
        assert_eq!(sessions.len(), MAX_SESSIONS);
        sessions.register("s0"); // already known: no eviction
        assert!(sessions.contains("s0"));
        sessions.register("new");
        assert_eq!(sessions.len(), MAX_SESSIONS);
        assert!(!sessions.contains("s0"), "oldest evicted");
        assert!(sessions.contains("s1") && sessions.contains("new"));
        sessions.remove("new");
        assert!(!sessions.contains("new"));
        assert_eq!(sessions.len(), MAX_SESSIONS - 1);
    }

    #[test]
    fn local_tool_requests_are_recognized() {
        let headers = |pairs: &[(&'static str, &'static str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.append(*k, HeaderValue::from_static(v));
            }
            h
        };
        let path: Uri = "/api/v1/mcp".parse().unwrap();
        for host in [
            "localhost",
            "LOCALHOST:4646",
            "127.0.0.1",
            "127.0.0.1:4646",
            "[::1]",
            "[::1]:4646",
        ] {
            assert!(
                is_local_tool_request(&headers(&[("host", host)]), &path),
                "{host}"
            );
        }
        assert!(is_local_tool_request(
            &headers(&[("host", "localhost:4646"), ("sec-fetch-site", "none")]),
            &path
        ));
        let absolute: Uri = "http://127.0.0.1:4646/api/v1/mcp".parse().unwrap();
        assert!(is_local_tool_request(&HeaderMap::new(), &absolute));
        // Refusals: browser signals, foreign or rebound names, ambiguity.
        for refused in [
            headers(&[("host", "localhost"), ("origin", "http://localhost:4646")]),
            headers(&[("host", "localhost"), ("origin", "null")]),
            headers(&[("host", "localhost"), ("sec-fetch-site", "cross-site")]),
            headers(&[("host", "localhost"), ("sec-fetch-site", "same-origin")]),
            headers(&[("host", "localhost"), ("sec-fetch-site", "same-site")]),
            headers(&[("host", "rebind.attacker.example")]),
            headers(&[("host", "127.0.0.2")]),
            headers(&[("host", "localhost.attacker.example")]),
            headers(&[("host", "localhost:")]),
            headers(&[("host", "localhost:46x6")]),
            headers(&[("host", "::1")]),
            headers(&[("host", "localhost"), ("host", "evil.example")]),
            HeaderMap::new(),
        ] {
            assert!(!is_local_tool_request(&refused, &path), "{refused:?}");
        }
        let foreign: Uri = "http://evil.example/api/v1/mcp".parse().unwrap();
        assert!(!is_local_tool_request(
            &headers(&[("host", "localhost")]),
            &foreign
        ));
    }

    #[test]
    fn session_ids_are_reused_or_generated() {
        let sessions = McpSessions::default();
        let mut h = HeaderMap::new();
        h.insert(SESSION_HEADER, HeaderValue::from_static("  client-id  "));
        assert_eq!(sessions.resolve(&h), "client-id");
        h.insert(
            SESSION_HEADER,
            HeaderValue::from_str(&"x".repeat(129)).unwrap(),
        );
        let generated = sessions.resolve(&h);
        assert_eq!(generated.len(), 36);
        assert_ne!(generated, uuid_v4());
        let bytes = generated.as_bytes();
        assert_eq!(bytes[14], b'4', "version 4");
        assert!(
            matches!(bytes[19], b'8' | b'9' | b'a' | b'b'),
            "RFC 4122 variant"
        );
        assert!(sessions.contains("client-id") && sessions.contains(&generated));
    }
}
