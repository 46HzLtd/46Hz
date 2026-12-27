//! Process bootstrap: storage (migrations + crisis-resource seed), secrets,
//! layered settings, the scheduler daemons and the HTTP server with graceful
//! shutdown (Ctrl-C, SIGTERM on unix, console close / logoff / system
//! shutdown / Ctrl-Break on Windows → stop accepting, end SSE streams, drain
//! ≤ 10 s, then cancel the handlers still running (`503`), stop the daemons,
//! close the pool with a bound). Also the `healthcheck` probe.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use futures::future::BoxFuture;
use hz_ai::{AiEnv, LlmMiddleware, LocalPiiClient};
use hz_core::ai::AiMiddleware;
use hz_core::crypto::TokenSigner;
use hz_core::events::EventBus;
use hz_core::settings::SharedSettings;
use hz_scheduler::{Clock, Scheduler, SystemClock};
use hz_storage::seed::{DemoSeed, seed_demo_data, seed_support_resources_if_empty};
use hz_storage::{DynStorage, SqlStorage, StorageError};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::ai_budget::AiBudget;
use crate::api::health::{HealthResponse, HealthStatus, SERVICE_NAME};
use crate::asn::AsnTable;
use crate::auth::StaffTokens;
use crate::config::ServerConfig;
use crate::origin::OriginSeal;
use crate::rate_limit::RateLimiter;
use crate::routes::router;
use crate::secrets::{
    PendingTextCipher, PepperSource, SecretError, SettingsCipher, resolve_code_hasher,
};
use crate::settings_store::{SettingsPaths, SettingsStore, SettingsStoreError};
use crate::spam_guard::SpamGuard;
use crate::sse::{Revocations, StreamSlots};
use crate::staff::StaffCrypto;
use crate::staff::alerts::StaffPush;
use crate::state::AppState;
use crate::web::{AssetSource, embedded_assets};
use crate::web_push::PushSender;

/// Grace period for in-flight requests and daemons on shutdown.
pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
/// After the drain deadline: time for the cancelled handlers' `503`s to be
/// written and their connections to close.
pub const CANCEL_GRACE: Duration = Duration::from_secs(2);
/// Upper bound on closing the database pool at the end of a shutdown.
pub const POOL_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Shutdown timings of [`run_with`] ([`run`] uses the constants above).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutdownTimings {
    pub drain: Duration,
    pub cancel_grace: Duration,
    pub pool_close: Duration,
}

impl Default for ShutdownTimings {
    fn default() -> Self {
        Self {
            drain: DRAIN_TIMEOUT,
            cancel_grace: CANCEL_GRACE,
            pool_close: POOL_CLOSE_TIMEOUT,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("settings: {0}")]
    Settings(#[from] SettingsStoreError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("origin seal: {0}")]
    Seal(#[from] hz_seal::SealError),
    #[error("local PII client: {0}")]
    LocalPii(String),
    #[error("push client: {0}")]
    Push(#[from] reqwest::Error),
}

/// Builds the AI middleware from the live settings handle.
pub type AiFactory = Box<dyn FnOnce(SharedSettings) -> Arc<dyn AiMiddleware> + Send>;

/// How [`build_state`] obtains the AI middleware: a ready instance (test
/// doubles, [`HoldForReviewAi`](crate::ai_fallback::HoldForReviewAi)) or a
/// factory over the live settings handle, so admin edits reach the engine
/// without a restart.
pub enum AiSource {
    Ready(Arc<dyn AiMiddleware>),
    FromSettings(AiFactory),
    /// The production engine ([`AiSource::llm_middleware`]).
    Llm(Box<AiEnv>),
}

impl AiSource {
    pub fn ready(ai: Arc<dyn AiMiddleware>) -> Self {
        Self::Ready(ai)
    }

    pub fn from_settings(
        factory: impl FnOnce(SharedSettings) -> Arc<dyn AiMiddleware> + Send + 'static,
    ) -> Self {
        Self::FromSettings(Box::new(factory))
    }

    /// The production engine: [`hz_ai::LlmMiddleware`] over the live
    /// settings and the given provider environment. With no API key anywhere
    /// it runs its offline safety net (PII redaction, every letter held as
    /// `SENSITIVE` for a moderator). The `[ai] base_url` of the operator's
    /// `settings.toml` counts as a trusted endpoint for environment keys (see
    /// [`hz_ai::AiEnv::operator_base_url`]); base URLs changed through the
    /// admin settings API do not.
    pub fn llm_middleware(env: AiEnv) -> Self {
        Self::Llm(Box::new(env))
    }

    fn build(
        self,
        settings: &SharedSettings,
        operator_base_url: &str,
        budget: Arc<AiBudget>,
    ) -> Arc<dyn AiMiddleware> {
        match self {
            Self::Ready(ai) => ai,
            Self::FromSettings(factory) => factory(settings.clone()),
            Self::Llm(env) => llm_engine(
                settings.clone(),
                (*env).with_operator_base_url(operator_base_url),
                budget,
            ),
        }
    }
}

/// [`LlmMiddleware`] over `settings`, counting its calls into `budget`, with
/// the boot log of its state (no key values, URLs or other secrets).
fn llm_engine(
    settings: SharedSettings,
    env: AiEnv,
    budget: Arc<AiBudget>,
) -> Arc<dyn AiMiddleware> {
    let saved = hz_core::settings::snapshot(&settings);
    let engine = LlmMiddleware::new(settings, env.clone()).with_meter(budget);
    let resolved = engine.resolved_config();
    if !saved.ai_api_key.is_empty() && saved.ai_default_provider != resolved.provider.as_str() {
        tracing::warn!(
            provider = resolved.provider.as_str(),
            saved_for = %saved.ai_default_provider,
            "AI_PROVIDER names another AI provider than the settings: the key saved there is not used"
        );
    }
    if engine.is_configured() {
        tracing::info!(
            provider = resolved.provider.as_str(),
            model = %resolved.model,
            "AI provider configured"
        );
    } else if env.has_key_for(resolved.provider) {
        tracing::warn!(
            provider = resolved.provider.as_str(),
            "an environment AI API key is set but withheld: the AI base URL is neither the one the environment configures (GEMINI_BASE_URL / OPENAI_BASE_URL / BEDROCK_BASE_URL / AI_BASE_URL, else the provider default) nor the one in settings.toml, so letters get the offline PII scrub and are held for manual review; set the matching *_BASE_URL or type the key together with that URL in the admin settings"
        );
    } else {
        tracing::warn!(
            provider = resolved.provider.as_str(),
            "no AI API key configured: letters get the offline PII scrub and are held for manual review"
        );
    }
    Arc::new(engine)
}

impl From<Arc<dyn AiMiddleware>> for AiSource {
    fn from(ai: Arc<dyn AiMiddleware>) -> Self {
        Self::Ready(ai)
    }
}

impl std::fmt::Debug for AiSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Ready(_) => "AiSource::Ready",
            Self::FromSettings(_) => "AiSource::FromSettings",
            Self::Llm(_) => "AiSource::Llm",
        })
    }
}

/// Overridable parts of the state (tests inject a manual clock / assets /
/// seal keys).
pub struct StateOptions {
    pub clock: Arc<dyn Clock>,
    pub web: Option<Arc<dyn AssetSource>>,
    /// Seal keys to use instead of loading `HZ_SEAL_*` (tests).
    pub seal: Option<Arc<OriginSeal>>,
    /// Local Stage 1 PII masking client override (tests).
    pub local_pii: Option<Arc<LocalPiiClient>>,
    /// Pending-text cipher override (tests).
    pub pending_cipher: Option<Arc<PendingTextCipher>>,
    /// Client of the push services override (tests).
    pub push: Option<PushSender>,
}

impl Default for StateOptions {
    fn default() -> Self {
        Self {
            clock: Arc::new(SystemClock),
            web: embedded_assets(),
            seal: None,
            local_pii: None,
            pending_cipher: None,
            push: None,
        }
    }
}

/// Loads the origin seal keys named by the configuration (relative paths
/// against the working directory) and logs their fingerprints; `None` when
/// none are configured (development only, see [`ServerConfig`]). A key that
/// cannot be read or checked refuses the start, except for an expired
/// representative's key, which is logged at error level and still used (as
/// it is when it expires while the server runs; see [`OriginSeal::load`]).
pub fn load_seal(config: &ServerConfig) -> Result<Option<Arc<OriginSeal>>, ServeError> {
    let Some(signing_key) = &config.seal_signing_key else {
        return Ok(None);
    };
    let seal = OriginSeal::load(signing_key, &config.seal_public_keys, SystemTime::now())?;
    if hz_platform::private_fs::broad_access(signing_key).is_ok_and(|a| a.read) {
        tracing::warn!(
            file = %signing_key.display(),
            "other users can read the origin signing key file; restrict it to Administrators, SYSTEM and the service account"
        );
    }
    seal.log_key_expiry(SystemTime::now());
    for recipient in seal.keys().recipients() {
        let expires = recipient
            .expires_at
            .map(|at| at.format("%Y-%m-%d").to_string());
        tracing::info!(
            fingerprint = %recipient.fingerprint,
            expires = expires.as_deref().unwrap_or("never"),
            "origins are sealed to this key"
        );
    }
    tracing::info!(
        signer = seal.signer_fingerprint(),
        "origins are signed with this server key"
    );
    Ok(Some(Arc::new(seal)))
}

/// Log targets that print client socket addresses (`axum::serve` logs
/// `connection <peer> accepted` at TRACE). Forced off by [`log_filter`]
/// whatever the operator's filter says: addresses never reach the logs.
pub const SILENCED_LOG_TARGETS: [&str; 1] = ["axum::serve"];

/// Default log filter when `RUST_LOG` is unset or invalid.
pub const DEFAULT_LOG_FILTER: &str = "info,sqlx=warn";

/// The binary's log filter: `spec` (an `EnvFilter` directive string, the
/// `RUST_LOG` value; invalid or missing → [`DEFAULT_LOG_FILTER`]) with
/// [`SILENCED_LOG_TARGETS`] forced off.
pub fn log_filter(spec: Option<&str>) -> tracing_subscriber::EnvFilter {
    use tracing_subscriber::EnvFilter;
    let mut filter = spec
        .and_then(|spec| EnvFilter::try_new(spec).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT_LOG_FILTER));
    for target in SILENCED_LOG_TARGETS {
        if let Ok(directive) = format!("{target}=off").parse() {
            filter = filter.add_directive(directive);
        }
    }
    filter
}

/// A random 32-byte session secret for a development process started
/// without `HZ_SESSION_SECRET` (staff sessions and non-dev passphrases last
/// until the process ends; the development accounts' digests are refreshed on
/// each start).
fn ephemeral_secret() -> [u8; 32] {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut secret = [0u8; 32];
    SystemRandom::new()
        .fill(&mut secret)
        .expect("system RNG unavailable");
    secret
}

/// Logs configuration warnings (operator-facing, no secret values).
pub fn log_config_warnings(config: &ServerConfig) {
    for warning in &config.warnings {
        tracing::warn!(env = config.env.as_str(), "{}", warning.message());
    }
}

/// Secrets, settings store and signer around an already-migrated engine.
pub async fn build_state(
    config: ServerConfig,
    storage: DynStorage,
    ai: AiSource,
    shutdown: watch::Receiver<bool>,
    options: StateOptions,
) -> Result<AppState, ServeError> {
    let (code_hasher, pepper) = resolve_code_hasher(&config)?;
    if let PepperSource::DevFile { path, created } = &pepper {
        tracing::warn!(
            path = %path.display(),
            created,
            "DEVELOPMENT migration-code pepper file in use; set HZ_MIGRATION_CODE_PEPPER before production (rotating it invalidates every code)"
        );
    }
    let cipher = SettingsCipher::from_config(&config);
    let store = SettingsStore::load(
        storage.clone(),
        SettingsPaths {
            toml: config.settings_path.clone(),
            override_json: config.settings_override_path.clone(),
        },
        cipher,
    )
    .await?;
    for warning in store.warnings() {
        tracing::warn!(?warning, "a stored settings layer was skipped or degraded");
    }
    // Staff tokens and the staff passphrase digest key derive from
    // HZ_SESSION_SECRET (required in production); a development process
    // without one uses a random secret for its lifetime.
    let session_secret = config
        .session_secret
        .as_ref()
        .map(|s| s.expose().to_vec())
        .unwrap_or_else(|| ephemeral_secret().to_vec());
    let staff_tokens = Arc::new(StaffTokens::new(TokenSigner::new(&session_secret)));
    let staff_crypto = Arc::new(StaffCrypto::new(
        &session_secret,
        config.staff_passphrase_iterations,
    ));
    let now = options.clock.now();
    // Development creates (and refreshes) the dev accounts; production
    // disables them.
    crate::staff::prepare_accounts(storage.as_ref(), &config, &staff_crypto, now).await?;
    // Logouts survive a restart: reload the persisted, unexpired revocations
    // (failing to read them would silently revive logged-out tokens, so the
    // start is refused).
    let revoked = storage.list_staff_token_revocations(now).await?;
    staff_tokens.restore(
        revoked.iter().filter_map(|r| {
            crate::auth::parse_digest_hex(&r.token_digest).map(|digest| (digest, r.expires_at))
        }),
        now,
    );
    let seal = match options.seal {
        Some(seal) => Some(seal),
        None => load_seal(&config)?,
    };
    let local_pii = match options.local_pii {
        Some(client) => Some(client),
        None if config.local_pii.enabled => {
            let client = LocalPiiClient::new(config.local_pii.clone())
                .map_err(|e| ServeError::LocalPii(e.to_string()))?;
            tracing::info!(
                model = %config.local_pii.model,
                required = config.local_pii.required,
                has_api_key = config.local_pii.has_api_key(),
                "local Stage 1 PII masker configured"
            );
            Some(Arc::new(client))
        }
        None => None,
    };
    if config.env.is_production() {
        match storage.count_unsealed_raw().await {
            Ok(counts) if counts.total() > 0 => {
                tracing::warn!(
                    letters = counts.letters,
                    replies = counts.replies,
                    comments = counts.comments,
                    "existing rows are not yet sealed to 46hz-raw-v1; run `hz-server seal-existing` to seal and mask them"
                );
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(error = %err, "could not count unsealed raw text rows at startup");
            }
        }
    }
    let pending_cipher = options.pending_cipher.unwrap_or_else(|| {
        Arc::new(
            PendingTextCipher::from_config(&config).unwrap_or_else(PendingTextCipher::ephemeral),
        )
    });
    let asn = if config.asn_data_path.as_os_str().is_empty() {
        Arc::new(AsnTable::empty())
    } else {
        Arc::new(AsnTable::load(&config.asn_data_path))
    };
    let settings = store.shared();
    let ai_budget =
        Arc::new(AiBudget::load(storage.clone(), options.clock.clone(), settings.clone()).await?);
    let ai = ai.build(&settings, store.operator_ai_base_url(), ai_budget.clone());
    let push = match options.push {
        Some(sender) => sender,
        None => PushSender::new(!config.env.is_production())?,
    };
    let staff_push = Arc::new(StaffPush::new(push));
    Ok(AppState {
        storage,
        ai,
        ai_budget,
        settings,
        settings_store: Arc::new(store),
        bus: EventBus::default(),
        rate_limiter: Arc::new(RateLimiter::new()),
        staff_tokens,
        staff_crypto,
        staff_push,
        code_hasher,
        config: Arc::new(config),
        clock: options.clock,
        started_at: Instant::now(),
        shutdown,
        revocations: Revocations::default(),
        stream_slots: Arc::new(StreamSlots::default()),
        web: options.web,
        seal,
        local_pii,
        pending_cipher,
        asn,
        spam_guard: Arc::new(SpamGuard::new()),
    })
}

/// Ctrl-C everywhere; SIGTERM on unix (the container stop signal); on
/// Windows also Ctrl-Break, closing the console window, logoff and system
/// shutdown (service wrappers send these). Windows allows only a few
/// seconds after a close / logoff / shutdown event, so the drain is best
/// effort there.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(windows)]
    let terminate = windows_console_events();
    #[cfg(not(any(unix, windows)))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

/// The Windows console control events besides Ctrl-C. A listener that
/// cannot be installed never fires (the others still do).
#[cfg(windows)]
async fn windows_console_events() {
    use tokio::signal::windows;

    macro_rules! console_event {
        ($install:path) => {
            async {
                match $install() {
                    Ok(mut event) => {
                        event.recv().await;
                    }
                    Err(_) => std::future::pending::<()>().await,
                }
            }
        };
    }
    tokio::select! {
        () = console_event!(windows::ctrl_break) => tracing::info!("Ctrl-Break received"),
        () = console_event!(windows::ctrl_close) => tracing::info!("console closed"),
        () = console_event!(windows::ctrl_logoff) => tracing::info!("user logoff"),
        () = console_event!(windows::ctrl_shutdown) => tracing::info!("system shutdown"),
    }
}

/// Cancels a still-running handler once `cancel` turns `true` (the drain
/// deadline passed): the request gets `503` + `Connection: close` and the
/// handler future is dropped (open transactions roll back, the embedded
/// writer lock and pooled connections are released), so the connection can
/// finish and the pool close does not wait on it.
async fn cancel_after_deadline(
    mut cancel: watch::Receiver<bool>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let cancelled = async move {
        if cancel.wait_for(|cancelled| *cancelled).await.is_err() {
            // The sender is gone without a cut-off: never cancel.
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        response = next.run(request) => response,
        () = cancelled => cancelled_response(),
    }
}

/// `503` + `Connection: close` + `Retry-After` with the `INTERNAL` error body.
pub fn cancelled_response() -> axum::response::Response {
    use axum::http::{HeaderValue, StatusCode, header};
    use axum::response::IntoResponse;

    let mut response = crate::error::ApiError::internal().into_response();
    *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    let headers = response.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    headers.insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// Startup storage work: connect, apply migrations and seed the crisis
/// resources on first start. Await it directly (it is not `Send`-provable:
/// sqlx executor futures behind higher-ranked lifetimes, rust#102211); the
/// returned engine is then handed to the spawnable [`run`].
pub async fn prepare_storage(config: &ServerConfig) -> Result<SqlStorage, ServeError> {
    log_config_warnings(config);
    let sql = hz_storage::connect(&config.storage).await?;
    match seed_support_resources_if_empty(&sql, Utc::now()).await {
        Ok(0) => {}
        Ok(seeded) => tracing::info!(seeded, "seeded crisis support resources"),
        Err(error) => tracing::warn!(%error, "could not seed crisis support resources"),
    }
    Ok(sql)
}

fn close_boxed(sql: &SqlStorage) -> BoxFuture<'_, ()> {
    Box::pin(sql.close())
}

/// `hz-server serve` over a [`prepare_storage`] engine: runs until `stop`
/// resolves (normally [`shutdown_signal`]), then drains and closes the pool.
pub async fn run(
    config: ServerConfig,
    sql: SqlStorage,
    ai: AiSource,
    stop: impl std::future::Future<Output = ()> + Send,
) -> Result<(), ServeError> {
    run_with(config, sql, ai, stop, ShutdownTimings::default()).await
}

/// [`run`] that calls `listening` once the port is bound, before the first
/// request is served (the Windows service reports RUNNING then, so a start
/// that fails while reading the configuration, migrating or binding is seen
/// as a failed start).
pub async fn run_announcing(
    config: ServerConfig,
    sql: SqlStorage,
    ai: AiSource,
    stop: impl std::future::Future<Output = ()> + Send,
    listening: impl FnOnce() + Send,
) -> Result<(), ServeError> {
    run_inner(
        config,
        sql,
        ai,
        stop,
        ShutdownTimings::default(),
        Box::new(listening),
    )
    .await
}

/// [`run`] with explicit shutdown timings. On `stop`: stop accepting and end
/// SSE streams, wait up to `drain` for in-flight requests, then cancel the
/// handlers still running (`503`) and wait up to `cancel_grace` for their
/// connections, stop the scheduler (≤ `drain`) and close the pool (≤
/// `pool_close`). Returns within roughly `2 × drain + cancel_grace +
/// pool_close` whatever the handlers do.
pub async fn run_with(
    config: ServerConfig,
    sql: SqlStorage,
    ai: AiSource,
    stop: impl std::future::Future<Output = ()> + Send,
    timings: ShutdownTimings,
) -> Result<(), ServeError> {
    run_inner(config, sql, ai, stop, timings, Box::new(|| {})).await
}

async fn run_inner(
    config: ServerConfig,
    sql: SqlStorage,
    ai: AiSource,
    stop: impl std::future::Future<Output = ()> + Send,
    timings: ShutdownTimings,
    listening: Box<dyn FnOnce() + Send + '_>,
) -> Result<(), ServeError> {
    let storage: DynStorage = Arc::new(sql.clone());
    let (stop_tx, stop_rx) = watch::channel(false);
    let bind = config.bind;
    let state = build_state(
        config,
        storage.clone(),
        ai,
        stop_rx.clone(),
        StateOptions::default(),
    )
    .await?;
    let scheduler = Scheduler::new(storage.clone(), state.settings.clone(), state.bus.clone())
        .with_clock(state.clock.clone())
        // For the letters the purge daemon deletes from an expired mailbox
        // (troubling or held letters keep a copy).
        .with_seal_copy(crate::origin::seal_copy_factory(state.seal.clone()));
    // Before the port is bound: the newest activity in the database was then
    // written before this start (see hz_scheduler::kept_time). A failure is
    // logged and retried by the purge daemon's first pass.
    scheduler.prime_kept_time().await;

    // Bound before the daemons start:
    // a second process that cannot serve (the port is taken by the running
    // service) must not run a dispatch pass, which would hand matured letters
    // and replies out and announce them on an event bus nobody listens to.
    let listener = TcpListener::bind(bind).await?;
    let local = listener.local_addr()?;
    let scheduler = scheduler.spawn(stop_rx.clone());
    if let Some(seal) = state.seal.clone() {
        tokio::spawn(crate::origin::watch_key_expiry(seal, stop_rx.clone()));
    }
    if state.local_pii.is_some() {
        tokio::spawn(crate::pending_drain::watch_pending_masking(
            state.clone(),
            stop_rx.clone(),
        ));
    }
    tokio::spawn(crate::staff::alerts::watch_alerts(
        state.clone(),
        state.bus.subscribe(),
        stop_rx.clone(),
    ));
    tracing::info!(
        bind = %local,
        engine = storage.kind().as_str(),
        version = hz_core::BUILD_VERSION,
        "46hz-server listening"
    );
    listening();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let app = router(state).layer(axum::middleware::from_fn(move |request, next| {
        cancel_after_deadline(cancel_rx.clone(), request, next)
    }));
    let mut server_stop = stop_rx.clone();
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<crate::client_ip::Connection>(),
    )
    .with_graceful_shutdown(async move {
        let _ = server_stop.wait_for(|stopped| *stopped).await;
    });
    let mut server_task = tokio::spawn(async move { server.await });

    let early = tokio::select! {
        () = stop => None,
        result = &mut server_task => Some(result),
    };
    tracing::info!("shutting down");
    let _ = stop_tx.send(true);
    let served = match early {
        Some(result) => result,
        None => match tokio::time::timeout(timings.drain, &mut server_task).await {
            Ok(result) => result,
            Err(_) => {
                tracing::warn!(
                    "in-flight requests did not finish in time; cancelling them with 503"
                );
                let _ = cancel_tx.send(true);
                match tokio::time::timeout(timings.cancel_grace, &mut server_task).await {
                    Ok(result) => result,
                    Err(_) => {
                        tracing::warn!(
                            "connections still open after the cancellation grace; leaving them to the runtime"
                        );
                        server_task.abort();
                        Ok(Ok(()))
                    }
                }
            }
        },
    };

    let deadline = tokio::time::Instant::now() + timings.drain;
    while !scheduler.is_finished() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if !scheduler.is_finished() {
        tracing::warn!("scheduler daemons did not stop in time; aborting them");
        scheduler.abort();
    }
    let _ = scheduler.join().await;
    if tokio::time::timeout(timings.pool_close, close_boxed(&sql))
        .await
        .is_err()
    {
        tracing::warn!("database pool did not close in time; leaving it to the runtime");
    }
    tracing::info!("stopped");
    match served {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(ServeError::Io(e)),
        Err(join) => Err(ServeError::Io(std::io::Error::other(join.to_string()))),
    }
}

/// Opens (and migrates) the configured engine.
pub async fn connect(config: &ServerConfig) -> Result<SqlStorage, ServeError> {
    Ok(hz_storage::connect(&config.storage).await?)
}

/// `hz-server seed-demo`: wipes the domain tables and loads the demo set.
/// Codes are digested with this server's pepper so they work for recovery.
pub async fn seed_demo(config: &ServerConfig) -> Result<DemoSeed, ServeError> {
    let sql = connect(config).await?;
    let (hasher, _) = resolve_code_hasher(config)?;
    let store = SettingsStore::load(
        Arc::new(sql.clone()),
        SettingsPaths {
            toml: config.settings_path.clone(),
            override_json: config.settings_override_path.clone(),
        },
        SettingsCipher::from_config(config),
    )
    .await?;
    let prefix = store.snapshot().migration_code_prefix;
    let seeded = seed_demo_data(&sql, &prefix, &hasher, Utc::now()).await;
    sql.close().await;
    Ok(seeded?)
}

/// `http://<host>:<port>/api/v1/health` for a bind address (unspecified → loopback).
pub fn health_url_from_bind(bind: SocketAddr) -> String {
    let ip = match bind.ip() {
        ip if ip.is_unspecified() && ip.is_ipv4() => std::net::IpAddr::from([127, 0, 0, 1]),
        ip if ip.is_unspecified() => std::net::IpAddr::from(std::net::Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    format!("http://{}/api/v1/health", SocketAddr::new(ip, bind.port()))
}

fn decode_chunked(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&body[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

/// Minimal blocking HTTP/1.1 GET of a health URL (`http://` only).
pub fn probe_health(url: &str, timeout: Duration) -> Result<HealthResponse, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "only http:// URLs are supported".to_owned())?;
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, "/api/v1/health".to_owned()),
    };
    let target = if authority
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
        && !authority.ends_with(']')
    {
        authority.to_owned()
    } else {
        format!("{authority}:80")
    };
    let addr = target
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| "address did not resolve".to_owned())?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {authority}\r\nAccept: application/json\r\nUser-Agent: hz-server-healthcheck\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream
        .take(256 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response".to_owned())?;
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let body = &raw[split + 4..];
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| "malformed status line".to_owned())?;
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let body = if head.contains("transfer-encoding: chunked") {
        decode_chunked(body).ok_or_else(|| "malformed chunked body".to_owned())?
    } else {
        body.to_vec()
    };
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

/// `hz-server healthcheck`: healthy iff HTTP 200, `service == 46hz-server`
/// and `status == ok`.
pub fn healthcheck(url: &str, timeout: Duration) -> bool {
    matches!(
        probe_health(url, timeout),
        Ok(HealthResponse { ref service, status: HealthStatus::Ok, .. }) if service == SERVICE_NAME
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_addresses_map_to_probe_urls() {
        assert_eq!(
            health_url_from_bind("0.0.0.0:4646".parse().unwrap()),
            "http://127.0.0.1:4646/api/v1/health"
        );
        assert_eq!(
            health_url_from_bind("[::]:4646".parse().unwrap()),
            "http://[::1]:4646/api/v1/health"
        );
        assert_eq!(
            health_url_from_bind("10.0.0.2:80".parse().unwrap()),
            "http://10.0.0.2:80/api/v1/health"
        );
    }

    #[test]
    fn chunked_bodies_decode() {
        assert_eq!(
            decode_chunked(b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap(),
            b"abcde"
        );
        assert!(decode_chunked(b"zz\r\n").is_none());
    }

    #[test]
    fn unreachable_targets_are_unhealthy() {
        assert!(!healthcheck(
            "https://example.invalid/",
            Duration::from_millis(50)
        ));
        // Port 9 on loopback is almost never listening.
        assert!(!healthcheck(
            "http://127.0.0.1:9/api/v1/health",
            Duration::from_millis(200)
        ));
    }
}
