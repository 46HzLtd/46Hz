//! Fail-closed recording of every staff console, staff SSE and MCP access (P6).
//!
//! - Admin REST routes (`/api/v1/admin/*`): [`middleware`] resolves the caller's
//!   staff identity (or captures the signed-in account from `POST /admin/login`),
//!   lets handlers enrich target metadata via [`TrackedAccess`], runs the handler,
//!   and persists a `staff_access_log` row before returning the response. If the
//!   log write fails, the response is replaced with `500 INTERNAL` (dropping any
//!   body or cookies), except a success marked [`CommittedRecord`] (a provision:
//!   committed, recorded in the disclosure register, and carrying the only copy
//!   of its bundle), which still leaves. The activity ping of an open console
//!   ([`ACTIVITY_ROUTE`], once a minute while somebody types) reads and changes
//!   nothing but its idle clock and is not recorded. Unauthenticated probes and public
//!   `login`/`logout`/`session` calls without a staff account write nothing (a
//!   refused set of words names no trusted account); MODERATOR or COUNSELOR 403s
//!   on ADMIN routes (and a COUNSELOR's on moderation routes, a MODERATOR's on
//!   the counselor console) write `DENIED`. User routes never run this middleware.
//! - Staff SSE streams (`/api/v1/events/stream`, `/api/v1/events/letters/{id}`):
//!   [`record_entry`] writes the entry before returning the SSE stream (user
//!   streams never touch `staff_access_log`).
//! - MCP (`/api/v1/mcp`): [`record_entry`] writes every authorized (and MODERATOR
//!   `DENIED`) call before returning a result.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{ConnectInfo, FromRef, FromRequestParts, MatchedPath, Request, State};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hz_core::AccessLogOutcome;
use hz_storage::NewStaffAccessLog;

use crate::auth::{StaffSession, resolve_staff};
use crate::client_ip::{ClientIp, Connection};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// MCP fallback identity labels when authorized via `HZ_MCP_TOKEN` or loopback
/// rather than a personal staff token.
pub const MCP_TOKEN_ACTOR: &str = "mcp-token";
pub const MCP_LOOPBACK_ACTOR: &str = "mcp-loopback";

const PATH_ID_MAX_CHARS: usize = 128;

/// `POST /admin/session/activity`: the one staff call without an entry.
pub const ACTIVITY_ROUTE: &str = "/api/v1/admin/session/activity";

/// A response extension for a success that carries what a committed,
/// irreversible write produced and that can never be produced again (a
/// provision's sealed bundle). When the access log cannot be written after
/// it, [`middleware`] still lets it leave and logs the failure at error level:
/// withholding it would undo nothing (the write is committed, and the
/// disclosure register entry names the account) and would lose the only copy.
#[derive(Debug, Clone, Copy)]
pub struct CommittedRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessActor {
    pub staff_id: String,
    pub login_id: String,
}

impl AccessActor {
    pub fn from_staff(staff: &StaffSession) -> Self {
        Self {
            staff_id: staff.account_id.clone(),
            login_id: staff.login_id.clone(),
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Metadata {
    actor: Option<AccessActor>,
    target_kind: Option<String>,
    target_id: Option<String>,
    target_user_id: Option<String>,
}

/// Request extension allowing `/api/v1/admin/*` handlers to enrich the
/// `staff_access_log` row recorded for the request.
#[derive(Debug, Clone, Default)]
pub struct AccessLogTarget {
    inner: Arc<Mutex<Metadata>>,
}

impl AccessLogTarget {
    pub fn set_actor(&self, staff_id: impl Into<String>, login_id: impl Into<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.actor = Some(AccessActor {
                staff_id: staff_id.into(),
                login_id: login_id.into(),
            });
        }
    }

    pub fn set_target(&self, kind: impl Into<String>, id: Option<&str>, user_id: Option<&str>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.target_kind = Some(kind.into());
            if let Some(id) = id {
                guard.target_id = Some(id.to_owned());
            }
            if let Some(user_id) = user_id {
                guard.target_user_id = Some(user_id.to_owned());
            }
        }
    }

    fn snapshot(&self) -> Metadata {
        self.inner
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

/// Infallible extractor for [`AccessLogTarget`] inside handlers. Direct unit-test
/// handler calls outside the router receive `TrackedAccess(None)`.
#[derive(Debug, Clone, Default)]
pub struct TrackedAccess(pub Option<AccessLogTarget>);

impl TrackedAccess {
    pub fn set_actor(&self, staff_id: impl Into<String>, login_id: impl Into<String>) {
        if let Some(t) = &self.0 {
            t.set_actor(staff_id, login_id);
        }
    }

    pub fn set_target(&self, kind: impl Into<String>, id: Option<&str>, user_id: Option<&str>) {
        if let Some(t) = &self.0 {
            t.set_target(kind, id, user_id);
        }
    }
}

impl<S> FromRequestParts<S> for TrackedAccess
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(parts.extensions.get::<AccessLogTarget>().cloned()))
    }
}

pub fn format_client_ip(client: &ClientIp) -> String {
    client
        .ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

pub fn client_ip_from_parts(parts: &Parts, state: &AppState) -> ClientIp {
    let (peer, local) = match parts.extensions.get::<ConnectInfo<Connection>>() {
        Some(ConnectInfo(connection)) => (Some(connection.peer), connection.local),
        None => (
            parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|c| c.0),
            None,
        ),
    };
    ClientIp::resolve_at(&parts.headers, peer, local, &state.config.client_ip)
}

pub fn outcome_from_status(status: StatusCode) -> AccessLogOutcome {
    if status.is_success() {
        AccessLogOutcome::Allowed
    } else if matches!(
        status,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::LOCKED
    ) {
        AccessLogOutcome::Denied
    } else if status == StatusCode::NOT_FOUND {
        AccessLogOutcome::NotFound
    } else if status.is_server_error() {
        AccessLogOutcome::Error
    } else {
        AccessLogOutcome::Rejected
    }
}

fn segment_after(path: &str, prefix: &str) -> Option<String> {
    let rest = path.strip_prefix(prefix)?;
    let raw = rest.split('/').next()?.trim();
    if raw.is_empty() {
        None
    } else {
        Some(raw.chars().take(PATH_ID_MAX_CHARS).collect())
    }
}

fn infer_target(
    method: &Method,
    template: &str,
    uri_path: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    match template {
        "/api/v1/admin/letters/{id}" | "/api/v1/admin/letters/{id}/risk" => (
            Some("LETTER".to_owned()),
            segment_after(uri_path, "/api/v1/admin/letters/"),
            None,
        ),
        // The counselor console: a refused or unknown read names the letter too.
        "/api/v1/admin/counsel/letters/{id}" => (
            Some("LETTER".to_owned()),
            segment_after(uri_path, "/api/v1/admin/counsel/letters/"),
            None,
        ),
        "/api/v1/admin/counsel/letters" => (Some("COUNSEL_QUEUE".to_owned()), None, None),
        "/api/v1/admin/counsel/replies" => (Some("LETTER".to_owned()), None, None),
        "/api/v1/admin/replies/{id}" => (
            Some("REPLY".to_owned()),
            segment_after(uri_path, "/api/v1/admin/replies/"),
            None,
        ),
        "/api/v1/admin/staff/{id}"
        | "/api/v1/admin/staff/{id}/reset"
        | "/api/v1/admin/staff/{id}/events" => (
            Some("STAFF_ACCOUNT".to_owned()),
            segment_after(uri_path, "/api/v1/admin/staff/"),
            None,
        ),
        "/api/v1/admin/account/passphrase"
        | "/api/v1/admin/account/authenticator"
        | "/api/v1/admin/account/authenticator/confirm" => {
            (Some("STAFF_ACCOUNT".to_owned()), None, None)
        }
        "/api/v1/admin/users/{id}/suspend"
        | "/api/v1/admin/users/{id}/unsuspend"
        | "/api/v1/admin/users/{id}/delete" => {
            let id = segment_after(uri_path, "/api/v1/admin/users/");
            (Some("USER".to_owned()), id.clone(), id)
        }
        "/api/v1/admin/trust-score" => (Some("USER".to_owned()), None, None),
        "/api/v1/admin/support-resources/{id}" => (
            Some("SUPPORT_RESOURCE".to_owned()),
            segment_after(uri_path, "/api/v1/admin/support-resources/"),
            None,
        ),
        "/api/v1/admin/settings" if *method == Method::PUT => {
            (Some("SETTINGS".to_owned()), None, None)
        }
        "/api/v1/admin/settings/reset" => (Some("SETTINGS".to_owned()), None, None),
        "/api/v1/admin/access-log/reviews" => (Some("ACCESS_LOG_REVIEW".to_owned()), None, None),
        // Requests from authorities: a refused call (every account but the
        // representative's) is recorded with what it was aimed at too.
        "/api/v1/admin/requests/holds" => (Some("PRESERVATION_HOLD".to_owned()), None, None),
        "/api/v1/admin/requests/holds/{id}/extend"
        | "/api/v1/admin/requests/holds/{id}/release" => (
            Some("PRESERVATION_HOLD".to_owned()),
            segment_after(uri_path, "/api/v1/admin/requests/holds/"),
            None,
        ),
        "/api/v1/admin/requests/provisions" | "/api/v1/admin/requests/own-records" => {
            (Some("DISCLOSURE_CASE".to_owned()), None, None)
        }
        "/api/v1/admin/requests/provisions/{id}"
        | "/api/v1/admin/requests/provisions/{id}/receipt"
        | "/api/v1/admin/requests/provisions/{id}/notice" => (
            Some("DISCLOSURE_CASE".to_owned()),
            segment_after(uri_path, "/api/v1/admin/requests/provisions/"),
            None,
        ),
        "/api/v1/admin/requests"
        | "/api/v1/admin/requests/register"
        | "/api/v1/admin/requests/report" => (Some("DISCLOSURE_REGISTER".to_owned()), None, None),
        _ => (None, None, None),
    }
}

/// Persists one `staff_access_log` entry and refuses the caller with `500`
/// if persistence fails.
#[allow(clippy::too_many_arguments)]
pub async fn record_entry(
    state: &AppState,
    actor: AccessActor,
    client: &ClientIp,
    task: String,
    target_kind: Option<String>,
    target_id: Option<String>,
    target_user_id: Option<String>,
    outcome: AccessLogOutcome,
) -> ApiResult<()> {
    let entry = NewStaffAccessLog {
        staff_id: actor.staff_id,
        login_id: actor.login_id,
        accessed_at: state.now(),
        client_ip: format_client_ip(client),
        task,
        target_kind,
        target_id,
        target_user_id,
        outcome,
    };
    state
        .storage
        .record_staff_access(entry)
        .await
        .map_err(|error| {
            tracing::error!(%error, "staff access log write failed; refusing staff request");
            ApiError::internal()
        })?;
    Ok(())
}

/// Axum `route_layer` attached to `/api/v1/admin/*` routes.
pub async fn middleware(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    let (mut parts, body) = req.into_parts();
    let client = client_ip_from_parts(&parts, &state);
    let template = parts
        .extensions
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned())
        .unwrap_or_else(|| parts.uri.path().to_owned());
    if template == ACTIVITY_ROUTE {
        return next.run(Request::from_parts(parts, body)).await;
    }
    let task = format!("{} {}", parts.method, template);
    let (inferred_kind, inferred_id, inferred_user_id) =
        infer_target(&parts.method, &template, parts.uri.path());

    let staff = match resolve_staff(&mut parts, &state).await {
        Ok(staff) => staff,
        Err(error) => {
            tracing::error!(%error, "staff session resolution failed");
            return ApiError::internal().into_response();
        }
    };
    let tracker = AccessLogTarget {
        inner: Arc::new(Mutex::new(Metadata {
            actor: staff.as_ref().map(AccessActor::from_staff),
            target_kind: inferred_kind,
            target_id: inferred_id,
            target_user_id: inferred_user_id,
        })),
    };
    parts.extensions.insert(tracker.clone());
    let cookies = crate::cookies::PendingCookies::of(&mut parts);

    let response = next.run(Request::from_parts(parts, body)).await;
    let meta = tracker.snapshot();
    let Some(actor) = meta.actor else {
        return response;
    };
    let outcome = outcome_from_status(response.status());
    let committed =
        response.status().is_success() && response.extensions().get::<CommittedRecord>().is_some();
    let route = task.clone();
    if let Err(err) = record_entry(
        &state,
        actor,
        &client,
        task,
        meta.target_kind,
        meta.target_id,
        meta.target_user_id,
        outcome,
    )
    .await
    {
        if committed {
            tracing::error!(
                route = %route,
                "the staff access log could not be written after a committed provision; the response still leaves (the disclosure register records the provision)"
            );
            return response;
        }
        // Fail closed: neither the handler's body nor the cookies it queued
        // (a fresh staff token on sign-in) may leave with the refusal.
        cookies.discard();
        return err.into_response();
    }
    response
}
