//! hz-indexer: server discovery for the native (MAUI) client.
//!
//! The client ships with a hardcoded indexer URL and a pinned Ed25519 public
//! key. It asks the indexer which 46Hz servers exist and how they are doing
//! (`GET /api/v1/servers?locale=..`, signed), the user picks one, and from then
//! on the client talks to that hz-server directly and remembers it. The indexer
//! only relays operator-curated server metadata and probe results: it receives
//! and stores no user data and never logs client addresses.
//!
//! Modules: [`config`] (`indexer.toml` + `HZ_INDEXER_*`), [`servers`]
//! (`servers.toml` validation + hot reload), [`prober`] (health probes and
//! snapshots), [`api`] (axum routes), [`serve`] (accept loop with timeouts and
//! a connection cap), [`signing`] (Ed25519 signing and the client-side
//! [`signing::verify_signature`]), [`ratelimit`], [`manage`] (the server
//! manager's `manage status`, `service start|stop|restart|status` and
//! `config check|write|history|diff|restore|snapshot`).

pub mod api;
pub mod config;
pub mod manage;
pub mod prober;
pub mod ratelimit;
pub mod serve;
pub mod servers;
pub mod signing;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::TcpListener;
use tokio::sync::watch;

pub use config::{ConfigError, IndexerConfig};
pub use prober::{ServerStatus, Snapshot, SnapshotReceiver};
pub use servers::ServersError;
pub use signing::{SignatureError, SigningError, SigningKey, verify_signature};

/// Full 4-part build version, reported as `indexer.version`.
pub const VERSION: &str = hz_platform::BUILD_VERSION;
/// `service` value of the indexer's own health document.
pub const SERVICE_NAME: &str = "46hz-indexer";

/// Log targets that can print socket addresses. They are switched off after
/// the operator's filter is parsed, so no `HZ_INDEXER_LOG` / `RUST_LOG` value
/// can turn them back on (the indexer never logs client addresses).
pub const SILENCED_LOG_TARGETS: [&str; 1] = ["axum::serve"];

/// The binary's log filter: `spec` (an `EnvFilter` directive string; invalid
/// or missing → `info`) with [`SILENCED_LOG_TARGETS`] forced off.
pub fn log_filter(spec: Option<&str>) -> tracing_subscriber::EnvFilter {
    use tracing_subscriber::EnvFilter;
    let mut filter = spec
        .and_then(|spec| EnvFilter::try_new(spec).ok())
        .unwrap_or_else(|| EnvFilter::new("info"));
    for target in SILENCED_LOG_TARGETS {
        if let Ok(directive) = format!("{target}=off").parse() {
            filter = filter.add_directive(directive);
        }
    }
    filter
}

#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Servers(#[from] ServersError),
    #[error(transparent)]
    Signing(#[from] SigningError),
    #[error("cannot build the probe HTTP client: {0}")]
    Client(#[from] reqwest::Error),
    #[error("cannot bind {addr}: {source}")]
    Bind {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },
}

/// A bound, not yet running indexer.
pub struct Indexer {
    listener: TcpListener,
    router: axum::Router,
    prober: prober::Prober,
    probe_interval: Duration,
    limiter: Option<Arc<ratelimit::RateLimiter>>,
    snapshots: SnapshotReceiver,
    limits: serve::ServeLimits,
}

impl std::fmt::Debug for Indexer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Indexer")
            .field("local_addr", &self.listener.local_addr().ok())
            .field("probe_interval", &self.probe_interval)
            .finish_non_exhaustive()
    }
}

impl Indexer {
    /// Loads the servers file and signing key, then binds the listener.
    /// Nothing is probed until [`Indexer::run`].
    pub async fn bind(config: IndexerConfig) -> Result<Self, IndexerError> {
        let (watcher, catalog) = servers::ServersWatcher::load(&config.servers_file)?;
        let signer = match &config.signing_key_file {
            Some(path) => Some(Arc::new(SigningKey::load(path, config.key_id.as_deref())?)),
            None => None,
        };
        match &signer {
            Some(signer) => tracing::info!(
                key_id = signer.key_id(),
                public_key = signer.public_key_base64url(),
                "response signing enabled"
            ),
            None => tracing::warn!(
                "no signing_key_file: responses are unsigned and clients with a pinned key will reject them"
            ),
        }
        tracing::info!(
            servers = catalog.len(),
            enabled = catalog.enabled().count(),
            "servers file loaded"
        );

        let (publisher, snapshots) = watch::channel(None);
        let prober = prober::Prober::new(
            prober::ProbeSettings::from_config(&config),
            watcher,
            catalog,
            publisher,
        )?;
        let limiter = ratelimit::RateLimiter::from_config(&config).map(Arc::new);
        let state = Arc::new(api::AppState::new(
            &config,
            snapshots.clone(),
            signer,
            limiter.clone(),
        ));
        let router = api::router(state);
        let listener =
            TcpListener::bind(config.bind)
                .await
                .map_err(|source| IndexerError::Bind {
                    addr: config.bind,
                    source,
                })?;
        Ok(Self {
            listener,
            router,
            prober,
            probe_interval: config.probe_interval(),
            limiter,
            snapshots,
            limits: serve::ServeLimits::new(config.max_connections),
        })
    }

    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Overrides the connection limits (defaults: [`serve::ServeLimits::new`]
    /// with the configured `max_connections`).
    #[must_use]
    pub fn with_limits(mut self, limits: serve::ServeLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Published snapshots (`None` until the first probe round completes).
    pub fn snapshots(&self) -> SnapshotReceiver {
        self.snapshots.clone()
    }

    /// Serves until `shutdown` resolves, then drains connections and stops the
    /// prober. The first probe round starts immediately; until it completes
    /// `/api/v1/health` reports `starting` (503) and `/api/v1/servers*` answer
    /// `503 NOT_READY`.
    pub async fn run<F>(self, shutdown: F) -> Result<(), IndexerError>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (stop_tx, stop_rx) = watch::channel(false);
        let prober_task = tokio::spawn(self.prober.run(self.probe_interval, stop_rx.clone()));
        let sweeper = self
            .limiter
            .map(|limiter| tokio::spawn(sweep_rate_limiter(limiter, stop_rx)));

        if let Ok(addr) = self.listener.local_addr() {
            tracing::info!(%addr, version = VERSION, "hz-indexer listening");
        }
        serve::serve(self.listener, self.router, self.limits, shutdown).await;

        let _ = stop_tx.send(true);
        let _ = prober_task.await;
        if let Some(sweeper) = sweeper {
            let _ = sweeper.await;
        }
        tracing::info!("hz-indexer stopped");
        Ok(())
    }
}

async fn sweep_rate_limiter(limiter: Arc<ratelimit::RateLimiter>, mut stop: watch::Receiver<bool>) {
    let mut ticker = tokio::time::interval(limiter.window());
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            () = prober::stopped(&mut stop) => break,
            _ = ticker.tick() => limiter.prune(Instant::now()),
        }
    }
}
