//! The HTTP/1.1 accept loop.
//!
//! `axum::serve` gives hyper no timer (so hyper's header-read timeout never
//! fires), has no connection cap and logs peer addresses at TRACE. This loop:
//! - closes a connection whose request head does not arrive within
//!   [`ServeLimits::header_read_timeout`]; hyper arms that timer whenever it
//!   starts reading a head, so idle keep-alive and never-speaking connections
//!   are closed too (slowloris);
//! - caps the buffered request head at [`MAX_REQUEST_HEAD_BYTES`];
//! - keeps at most [`ServeLimits::max_connections`] connections open; further
//!   clients wait in the listen backlog until a slot frees;
//! - gracefully closes connections older than
//!   [`ServeLimits::max_connection_age`] (slow readers cannot pin a slot);
//! - on shutdown stops accepting, lets in-flight requests finish and waits at
//!   most [`ServeLimits::drain_timeout`];
//! - never logs a peer address (it only reaches the rate limiter, through the
//!   [`ConnectInfo`] request extension).

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tower::ServiceExt;

/// Request heads (request line + headers) larger than this are rejected.
pub const MAX_REQUEST_HEAD_BYTES: usize = 16 * 1024;
pub const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_MAX_CONNECTION_AGE: Duration = Duration::from_secs(300);
pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// Connection limits of [`serve`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServeLimits {
    pub max_connections: usize,
    /// Time allowed for a complete request head, from the moment hyper starts
    /// waiting for it (connection open, or the previous response sent).
    pub header_read_timeout: Duration,
    /// Connections are asked to close (after the current request) at this age.
    pub max_connection_age: Duration,
    /// How long shutdown and age-based closes wait for in-flight requests.
    pub drain_timeout: Duration,
}

impl ServeLimits {
    pub fn new(max_connections: usize) -> Self {
        Self {
            max_connections,
            header_read_timeout: DEFAULT_HEADER_READ_TIMEOUT,
            max_connection_age: DEFAULT_MAX_CONNECTION_AGE,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
        }
    }
}

/// Serves `router` on `listener` until `shutdown` resolves, then drains.
pub async fn serve<F>(listener: TcpListener, router: Router, limits: ServeLimits, shutdown: F)
where
    F: Future<Output = ()>,
{
    let max_connections = limits
        .max_connections
        .clamp(1, u32::MAX as usize)
        .min(Semaphore::MAX_PERMITS);
    let slots = Arc::new(Semaphore::new(max_connections));
    let (closing_tx, closing_rx) = watch::channel(false);
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(limits.header_read_timeout)
        .keep_alive(true)
        .max_buf_size(MAX_REQUEST_HEAD_BYTES);

    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        // Wait for a free slot before accepting: excess clients queue in the
        // kernel backlog instead of costing a task and a buffer each.
        let slot = tokio::select! {
            biased;
            () = &mut shutdown => break,
            slot = Arc::clone(&slots).acquire_owned() => match slot {
                Ok(slot) => slot,
                Err(_) => break,
            },
        };
        let (stream, peer) = tokio::select! {
            biased;
            () = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    accept_failed(err).await;
                    continue;
                }
            },
        };
        let _ = stream.set_nodelay(true);
        let service = router
            .clone()
            .map_request(move |request: Request<Incoming>| {
                let mut request = request.map(Body::new);
                request
                    .extensions_mut()
                    .insert(ConnectInfo::<SocketAddr>(peer));
                request
            });
        let connection =
            http.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
        let mut closing = closing_rx.clone();
        tokio::spawn(async move {
            let mut connection = std::pin::pin!(connection);
            let done = tokio::select! {
                result = connection.as_mut() => Some(result),
                () = tokio::time::sleep(limits.max_connection_age) => None,
                () = crate::prober::stopped(&mut closing) => None,
            };
            let result = match done {
                Some(result) => Some(result),
                None => {
                    // Finish the in-flight request (if any), then close.
                    connection.as_mut().graceful_shutdown();
                    tokio::time::timeout(limits.drain_timeout, connection.as_mut())
                        .await
                        .ok()
                }
            };
            if let Some(Err(err)) = result {
                // No peer address, no request data: only the kind of failure.
                tracing::debug!(
                    timeout = err.is_timeout(),
                    "connection closed with an error"
                );
            }
            drop(slot);
        });
    }

    drop(listener);
    let _ = closing_tx.send(true);
    let all = u32::try_from(max_connections).unwrap_or(u32::MAX);
    let drained = tokio::time::timeout(
        limits.drain_timeout + Duration::from_secs(1),
        slots.acquire_many(all),
    )
    .await;
    if drained.is_err() {
        tracing::warn!("connections still open after the drain timeout");
    }
}

/// Per-connection accept failures are skipped; anything else (e.g. out of
/// file descriptors) backs off for a second instead of spinning.
async fn accept_failed(err: io::Error) {
    if matches!(
        err.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::Interrupted
    ) {
        return;
    }
    tracing::error!(error = %err, "accepting a connection failed; retrying in 1s");
    tokio::time::sleep(Duration::from_secs(1)).await;
}
