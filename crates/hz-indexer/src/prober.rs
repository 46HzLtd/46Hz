//! Background health prober: every cycle it hot-reloads the servers file, probes
//! every enabled server concurrently (`GET {url}/api/v1/health`) and publishes
//! one sorted [`Snapshot`].
//!
//! Classification (contract §10):
//! - `ONLINE`: 2xx JSON with `service == "46hz-server"`, `status == "ok"` and
//!   latency ≤ `degraded_latency_ms`;
//! - `DEGRADED`: reachable 46Hz server but `status != "ok"` or slow;
//! - `OFFLINE`: connection error, timeout, non-2xx (redirects are not
//!   followed), unparsable body or wrong `service`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::config::IndexerConfig;
use crate::servers::{Reload, ServerCatalog, ServerEntry, ServersWatcher};

pub const HEALTH_PATH: &str = "/api/v1/health";
/// `service` value every hz-server reports in its health document.
pub const EXPECTED_SERVICE: &str = "46hz-server";
/// Health bodies larger than this are treated as invalid.
pub const MAX_HEALTH_BODY_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServerStatus {
    Online,
    Degraded,
    Offline,
}

impl ServerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ServerStatus::Online => "ONLINE",
            ServerStatus::Degraded => "DEGRADED",
            ServerStatus::Offline => "OFFLINE",
        }
    }

    fn rank(self) -> u8 {
        match self {
            ServerStatus::Online => 0,
            ServerStatus::Degraded => 1,
            ServerStatus::Offline => 2,
        }
    }
}

/// Why a probe classified a server as `OFFLINE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeFailure {
    Timeout,
    Unreachable,
    HttpStatus(u16),
    BodyTooLarge,
    InvalidBody,
    WrongService,
}

impl ProbeFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            ProbeFailure::Timeout => "timeout",
            ProbeFailure::Unreachable => "unreachable",
            ProbeFailure::HttpStatus(_) => "http_status",
            ProbeFailure::BodyTooLarge => "body_too_large",
            ProbeFailure::InvalidBody => "invalid_body",
            ProbeFailure::WrongService => "wrong_service",
        }
    }
}

/// The fields the indexer keeps from an hz-server health document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HealthReport {
    pub status: Option<String>,
    pub server_id: ReportedServerId,
    pub version: Option<String>,
    pub db_engine: Option<String>,
    pub schema_version: Option<i64>,
}

/// The health document's `serverId`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ReportedServerId {
    /// Absent or JSON `null`: the server has no `HZ_SERVER_ID` (null-tolerant).
    #[default]
    Unset,
    /// A short ASCII token.
    Token(String),
    /// Present but not a usable id (not a string, empty, too long, spaces,
    /// non-ASCII): never a configured id, so it counts as a mismatch.
    Invalid,
}

impl ReportedServerId {
    fn parse(value: Option<&Value>) -> Self {
        match value {
            None | Some(Value::Null) => Self::Unset,
            Some(value) => token(value).map_or(Self::Invalid, Self::Token),
        }
    }

    pub fn as_token(&self) -> Option<&str> {
        match self {
            Self::Token(id) => Some(id),
            Self::Unset | Self::Invalid => None,
        }
    }

    /// `serverIdMatches`: `None` only when the server reports no id.
    pub fn matches(&self, configured_id: &str) -> Option<bool> {
        match self {
            Self::Unset => None,
            Self::Token(id) => Some(id == configured_id),
            Self::Invalid => Some(false),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    Reachable {
        latency_ms: u64,
        report: HealthReport,
    },
    Failed(ProbeFailure),
}

impl ProbeOutcome {
    pub fn classify(&self, degraded_latency_ms: u64) -> ServerStatus {
        match self {
            ProbeOutcome::Failed(_) => ServerStatus::Offline,
            ProbeOutcome::Reachable { latency_ms, report } => {
                if report.status.as_deref() == Some("ok") && *latency_ms <= degraded_latency_ms {
                    ServerStatus::Online
                } else {
                    ServerStatus::Degraded
                }
            }
        }
    }
}

/// Validates a health body: a JSON object whose `service` is `46hz-server`.
/// Free-form values are kept only when they are short ASCII tokens.
pub fn parse_health(body: &[u8]) -> Result<HealthReport, ProbeFailure> {
    let value: Value = serde_json::from_slice(body).map_err(|_| ProbeFailure::InvalidBody)?;
    let object = value.as_object().ok_or(ProbeFailure::InvalidBody)?;
    if object.get("service").and_then(Value::as_str) != Some(EXPECTED_SERVICE) {
        return Err(ProbeFailure::WrongService);
    }
    Ok(HealthReport {
        status: object.get("status").and_then(token),
        server_id: ReportedServerId::parse(object.get("serverId")),
        version: object.get("version").and_then(token),
        db_engine: object.get("dbEngine").and_then(token),
        schema_version: object.get("schemaVersion").and_then(schema_version),
    })
}

fn token(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    ((1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic()))
        .then(|| text.to_owned())
}

fn schema_version(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text)
            if (1..=18).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()) =>
        {
            text.parse().ok()
        }
        _ => None,
    }
}

/// Probe tuning derived from the config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeSettings {
    pub timeout: Duration,
    pub degraded_latency_ms: u64,
    pub max_concurrent: usize,
}

impl ProbeSettings {
    pub fn from_config(config: &IndexerConfig) -> Self {
        Self {
            timeout: config.probe_timeout(),
            degraded_latency_ms: config.degraded_latency_ms,
            max_concurrent: config.max_concurrent_probes,
        }
    }
}

/// HTTP client for probes: no redirects, no proxies (latency must be the
/// direct path), fresh connections every probe (DNS/TLS problems surface).
pub fn build_client(timeout: Duration) -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .user_agent(concat!("46hz-indexer/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .pool_max_idle_per_host(0)
        .connect_timeout(timeout)
        .timeout(timeout)
        .build()
}

/// One health probe against `base_url` (an origin without trailing slash).
pub async fn probe_server(
    client: &reqwest::Client,
    base_url: &str,
    timeout: Duration,
) -> ProbeOutcome {
    let url = format!("{base_url}{HEALTH_PATH}");
    let started = Instant::now();
    let result = tokio::time::timeout(timeout, fetch_health(client, &url)).await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match result {
        Err(_) => ProbeOutcome::Failed(ProbeFailure::Timeout),
        Ok(Err(failure)) => ProbeOutcome::Failed(failure),
        Ok(Ok(report)) => ProbeOutcome::Reachable { latency_ms, report },
    }
}

async fn fetch_health(client: &reqwest::Client, url: &str) -> Result<HealthReport, ProbeFailure> {
    let mut response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(request_failure)?;
    let status = response.status();
    if !status.is_success() {
        return Err(ProbeFailure::HttpStatus(status.as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_HEALTH_BODY_BYTES as u64)
    {
        return Err(ProbeFailure::BodyTooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(request_failure)? {
        if body.len() + chunk.len() > MAX_HEALTH_BODY_BYTES {
            return Err(ProbeFailure::BodyTooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    parse_health(&body)
}

fn request_failure(err: reqwest::Error) -> ProbeFailure {
    if err.is_timeout() {
        ProbeFailure::Timeout
    } else {
        ProbeFailure::Unreachable
    }
}

/// What the indexer knows about one server after its latest probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeState {
    pub status: ServerStatus,
    /// Latency of the latest probe; `None` when it failed.
    pub latency_ms: Option<u64>,
    /// Last values reported by the server (kept while it is offline).
    pub version: Option<String>,
    pub db_engine: Option<String>,
    pub schema_version: Option<i64>,
    /// Health `serverId` vs configured id; `None` when the server reports none
    /// (absent or `null`), `false` for any other id, invalid ones included.
    pub server_id_matches: Option<bool>,
    pub last_checked_at: DateTime<Utc>,
    /// Last probe that reached a 46Hz server (`ONLINE` or `DEGRADED`).
    pub last_online_at: Option<DateTime<Utc>>,
    /// Consecutive `OFFLINE` probes.
    pub consecutive_failures: u32,
    pub failure: Option<ProbeFailure>,
}

impl ProbeState {
    pub fn next(
        previous: Option<&ProbeState>,
        configured_id: &str,
        outcome: &ProbeOutcome,
        degraded_latency_ms: u64,
        checked_at: DateTime<Utc>,
    ) -> Self {
        let status = outcome.classify(degraded_latency_ms);
        match outcome {
            ProbeOutcome::Reachable { latency_ms, report } => ProbeState {
                status,
                latency_ms: Some(*latency_ms),
                version: report.version.clone(),
                db_engine: report.db_engine.clone(),
                schema_version: report.schema_version,
                server_id_matches: report.server_id.matches(configured_id),
                last_checked_at: checked_at,
                last_online_at: Some(checked_at),
                consecutive_failures: 0,
                failure: None,
            },
            ProbeOutcome::Failed(failure) => ProbeState {
                status,
                latency_ms: None,
                version: previous.and_then(|p| p.version.clone()),
                db_engine: previous.and_then(|p| p.db_engine.clone()),
                schema_version: previous.and_then(|p| p.schema_version),
                server_id_matches: previous.and_then(|p| p.server_id_matches),
                last_checked_at: checked_at,
                last_online_at: previous.and_then(|p| p.last_online_at),
                consecutive_failures: previous
                    .map_or(0, |p| p.consecutive_failures)
                    .saturating_add(1),
                failure: Some(*failure),
            },
        }
    }
}

/// One enabled server with its latest probe result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerView {
    pub entry: Arc<ServerEntry>,
    pub state: ProbeState,
}

/// One published probe round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// When the round completed (the `generatedAt` of every response built from it).
    pub generated_at: DateTime<Utc>,
    /// Enabled servers only, in [`sort_servers`] order.
    pub servers: Vec<ServerView>,
}

impl Snapshot {
    pub fn get(&self, id: &str) -> Option<&ServerView> {
        self.servers.iter().find(|view| view.entry.id == id)
    }
}

/// `ONLINE` (fastest first) → `DEGRADED` (fastest first) → `OFFLINE`; ties by id.
pub fn sort_servers(servers: &mut [ServerView]) {
    servers.sort_by(|a, b| {
        a.state
            .status
            .rank()
            .cmp(&b.state.status.rank())
            .then_with(|| {
                let latency = |v: &ServerView| v.state.latency_ms.unwrap_or(u64::MAX);
                latency(a).cmp(&latency(b))
            })
            .then_with(|| a.entry.id.cmp(&b.entry.id))
    });
}

/// Receiving side of the published snapshots (`None` until the first round).
pub type SnapshotReceiver = watch::Receiver<Option<Arc<Snapshot>>>;
pub type SnapshotSender = watch::Sender<Option<Arc<Snapshot>>>;

#[derive(Debug)]
struct Tracked {
    url: String,
    state: ProbeState,
}

/// Owns the servers list and the probe history; publishes snapshots.
#[derive(Debug)]
pub struct Prober {
    client: reqwest::Client,
    settings: ProbeSettings,
    watcher: ServersWatcher,
    catalog: ServerCatalog,
    tracked: HashMap<String, Tracked>,
    publisher: SnapshotSender,
}

impl Prober {
    pub fn new(
        settings: ProbeSettings,
        watcher: ServersWatcher,
        catalog: ServerCatalog,
        publisher: SnapshotSender,
    ) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: build_client(settings.timeout)?,
            settings,
            watcher,
            catalog,
            tracked: HashMap::new(),
            publisher,
        })
    }

    pub fn catalog(&self) -> &ServerCatalog {
        &self.catalog
    }

    /// Hot-reload check, one concurrent probe of every enabled server, publish.
    pub async fn run_round(&mut self) -> Arc<Snapshot> {
        self.reload_servers();

        let client = &self.client;
        let settings = self.settings;
        let enabled: Vec<Arc<ServerEntry>> = self.catalog.enabled().cloned().collect();
        let results: Vec<(Arc<ServerEntry>, ProbeOutcome, DateTime<Utc>)> =
            futures::stream::iter(enabled)
                .map(|entry| async move {
                    let outcome = probe_server(client, &entry.url, settings.timeout).await;
                    (entry, outcome, Utc::now())
                })
                .buffer_unordered(settings.max_concurrent.max(1))
                .collect()
                .await;

        let mut tracked = HashMap::with_capacity(results.len());
        let mut views = Vec::with_capacity(results.len());
        for (entry, outcome, checked_at) in results {
            // A changed URL is a different server: start its history over.
            let previous = self
                .tracked
                .get(&entry.id)
                .filter(|t| t.url == entry.url)
                .map(|t| &t.state);
            let state = ProbeState::next(
                previous,
                &entry.id,
                &outcome,
                settings.degraded_latency_ms,
                checked_at,
            );
            log_transition(&entry.id, previous, &state);
            tracked.insert(
                entry.id.clone(),
                Tracked {
                    url: entry.url.clone(),
                    state: state.clone(),
                },
            );
            views.push(ServerView { entry, state });
        }
        self.tracked = tracked;
        sort_servers(&mut views);
        let snapshot = Arc::new(Snapshot {
            generated_at: Utc::now(),
            servers: views,
        });
        self.publisher.send_replace(Some(Arc::clone(&snapshot)));
        snapshot
    }

    /// Runs a round immediately, then every `interval`, until `stop` turns true
    /// (or its sender is dropped). An in-flight round is abandoned on stop.
    pub async fn run(mut self, interval: Duration, mut stop: watch::Receiver<bool>) {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                () = stopped(&mut stop) => break,
                _ = ticker.tick() => {}
            }
            tokio::select! {
                biased;
                () = stopped(&mut stop) => break,
                _ = self.run_round() => {}
            }
        }
        tracing::debug!("prober stopped");
    }

    fn reload_servers(&mut self) {
        match self.watcher.poll() {
            Reload::Unchanged => {}
            Reload::Reloaded(catalog) => {
                tracing::info!(
                    servers = catalog.len(),
                    enabled = catalog.enabled().count(),
                    "servers file reloaded"
                );
                self.catalog = catalog;
            }
            Reload::Failed(err) => {
                tracing::error!(
                    error = %err,
                    servers = self.catalog.len(),
                    "servers file reload failed; keeping the previous server list"
                );
            }
        }
    }
}

/// Resolves once `stop` is true or its sender is gone.
pub async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

fn log_transition(id: &str, previous: Option<&ProbeState>, state: &ProbeState) {
    let reason = state.failure.map(ProbeFailure::as_str);
    match previous {
        None => tracing::info!(
            server = id,
            status = state.status.as_str(),
            reason,
            latency_ms = state.latency_ms,
            "server probed"
        ),
        Some(previous) if previous.status != state.status => tracing::warn!(
            server = id,
            from = previous.status.as_str(),
            to = state.status.as_str(),
            reason,
            "server status changed"
        ),
        Some(_) => tracing::debug!(
            server = id,
            status = state.status.as_str(),
            latency_ms = state.latency_ms,
            "server probed"
        ),
    }
    let mismatch_is_new = previous.is_none_or(|p| p.server_id_matches != Some(false));
    if state.server_id_matches == Some(false) && mismatch_is_new {
        tracing::warn!(
            server = id,
            "health serverId differs from the configured id (check the url)"
        );
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::servers::parse_servers;

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_800_000_000 + seconds, 0).unwrap()
    }

    fn ok_report() -> HealthReport {
        HealthReport {
            status: Some("ok".into()),
            server_id: ReportedServerId::Token("kr-1".into()),
            version: Some("1.0.0".into()),
            db_engine: Some("embedded".into()),
            schema_version: Some(2),
        }
    }

    #[test]
    fn health_body_parsing() {
        let report = parse_health(
            br#"{"status":"ok","service":"46hz-server","serverId":"kr-1","version":"1.0.0",
                "dbEngine":"postgres","schemaVersion":7,"uptimeSeconds":12}"#,
        )
        .unwrap();
        assert_eq!(report.status.as_deref(), Some("ok"));
        assert_eq!(report.server_id.as_token(), Some("kr-1"));
        assert_eq!(report.db_engine.as_deref(), Some("postgres"));
        assert_eq!(report.schema_version, Some(7));

        let report =
            parse_health(br#"{"service":"46hz-server","serverId":null,"schemaVersion":"0007"}"#)
                .unwrap();
        assert_eq!(report.status, None);
        assert_eq!(report.server_id, ReportedServerId::Unset);
        assert_eq!(report.schema_version, Some(7));
        let report = parse_health(br#"{"service":"46hz-server"}"#).unwrap();
        assert_eq!(report.server_id, ReportedServerId::Unset);

        let report = parse_health(
            br#"{"service":"46hz-server","status":"ok","version":"1.0 <script>","schemaVersion":"v2"}"#,
        )
        .unwrap();
        assert_eq!(report.version, None, "non-token values are dropped");
        assert_eq!(report.schema_version, None);

        assert_eq!(
            parse_health(br#"{"service":"other","status":"ok"}"#),
            Err(ProbeFailure::WrongService)
        );
        assert_eq!(
            parse_health(br#"{"status":"ok"}"#),
            Err(ProbeFailure::WrongService)
        );
        assert_eq!(parse_health(b"<html>"), Err(ProbeFailure::InvalidBody));
        assert_eq!(
            parse_health(br#"["46hz-server"]"#),
            Err(ProbeFailure::InvalidBody)
        );
    }

    #[test]
    fn classification() {
        let online = ProbeOutcome::Reachable {
            latency_ms: 100,
            report: ok_report(),
        };
        assert_eq!(online.classify(1500), ServerStatus::Online);
        assert_eq!(
            online.classify(100),
            ServerStatus::Online,
            "threshold is inclusive"
        );
        assert_eq!(online.classify(99), ServerStatus::Degraded);
        let degraded = ProbeOutcome::Reachable {
            latency_ms: 10,
            report: HealthReport {
                status: Some("degraded".into()),
                ..ok_report()
            },
        };
        assert_eq!(degraded.classify(1500), ServerStatus::Degraded);
        assert_eq!(
            ProbeOutcome::Failed(ProbeFailure::HttpStatus(500)).classify(1500),
            ServerStatus::Offline
        );
    }

    #[test]
    fn state_tracking_across_probes() {
        let reachable = ProbeOutcome::Reachable {
            latency_ms: 40,
            report: ok_report(),
        };
        let first = ProbeState::next(None, "kr-1", &reachable, 1500, at(0));
        assert_eq!(first.status, ServerStatus::Online);
        assert_eq!(first.latency_ms, Some(40));
        assert_eq!(first.server_id_matches, Some(true));
        assert_eq!(first.last_online_at, Some(at(0)));
        assert_eq!(first.consecutive_failures, 0);

        let failed = ProbeOutcome::Failed(ProbeFailure::Timeout);
        let second = ProbeState::next(Some(&first), "kr-1", &failed, 1500, at(30));
        let third = ProbeState::next(Some(&second), "kr-1", &failed, 1500, at(60));
        assert_eq!(third.status, ServerStatus::Offline);
        assert_eq!(third.latency_ms, None);
        assert_eq!(third.consecutive_failures, 2);
        assert_eq!(third.last_checked_at, at(60));
        assert_eq!(third.last_online_at, Some(at(0)), "kept while offline");
        assert_eq!(
            third.version.as_deref(),
            Some("1.0.0"),
            "last known version kept"
        );
        assert_eq!(third.failure, Some(ProbeFailure::Timeout));

        let back = ProbeState::next(Some(&third), "kr-1", &reachable, 1500, at(90));
        assert_eq!(back.consecutive_failures, 0);
        assert_eq!(back.last_online_at, Some(at(90)));
        assert_eq!(back.failure, None);

        let never = ProbeState::next(None, "kr-1", &failed, 1500, at(0));
        assert_eq!(never.last_online_at, None);
        assert_eq!(never.consecutive_failures, 1);
        assert_eq!(never.version, None);
    }

    #[test]
    fn server_id_matching_is_null_tolerant() {
        let with_id = |id: Option<&str>| ProbeOutcome::Reachable {
            latency_ms: 1,
            report: HealthReport {
                server_id: id.map_or(ReportedServerId::Unset, |id| {
                    ReportedServerId::Token(id.to_owned())
                }),
                ..ok_report()
            },
        };
        let state = |id| ProbeState::next(None, "kr-1", &with_id(id), 1500, at(0));
        assert_eq!(state(Some("kr-1")).server_id_matches, Some(true));
        assert_eq!(state(Some("kr-2")).server_id_matches, Some(false));
        assert_eq!(state(None).server_id_matches, None);
        assert_eq!(
            state(None).status,
            ServerStatus::Online,
            "a missing id is not a failure"
        );
        assert_eq!(state(Some("kr-2")).status, ServerStatus::Online);
    }

    #[test]
    fn an_invalid_reported_server_id_is_a_mismatch_not_a_missing_id() {
        let long = format!(
            r#"{{"service":"46hz-server","status":"ok","serverId":"{}"}}"#,
            "k".repeat(65)
        );
        for body in [
            br#"{"service":"46hz-server","status":"ok","serverId":"kr 1"}"#.as_slice(),
            r#"{"service":"46hz-server","status":"ok","serverId":"서울-1"}"#.as_bytes(),
            br#"{"service":"46hz-server","status":"ok","serverId":""}"#,
            br#"{"service":"46hz-server","status":"ok","serverId":7}"#,
            br#"{"service":"46hz-server","status":"ok","serverId":["kr-1"]}"#,
            br#"{"service":"46hz-server","status":"ok","serverId":false}"#,
            long.as_bytes(),
        ] {
            let report = parse_health(body).unwrap();
            assert_eq!(
                report.server_id,
                ReportedServerId::Invalid,
                "{}",
                String::from_utf8_lossy(body)
            );
            let outcome = ProbeOutcome::Reachable {
                latency_ms: 1,
                report,
            };
            let state = ProbeState::next(None, "kr-1", &outcome, 1500, at(0));
            assert_eq!(state.server_id_matches, Some(false));
            assert_eq!(state.status, ServerStatus::Online, "still not a failure");
        }
        assert_eq!(ReportedServerId::Invalid.as_token(), None);
        assert_eq!(ReportedServerId::Unset.matches("kr-1"), None);
    }

    #[test]
    fn ordering_is_deterministic() {
        let mut text = String::new();
        for id in ["a", "b", "c", "d", "e", "f", "g"] {
            text.push_str(&format!(
                "[[server]]\nid = \"{id}\"\nurl = \"https://{id}.example.com\"\nregion = \"KR\"\n[server.name]\nko_KR = \"{id}\"\n"
            ));
        }
        let catalog = parse_servers(&text).unwrap();
        let view = |id: &str, status: ServerStatus, latency: Option<u64>| ServerView {
            entry: Arc::clone(catalog.get(id).unwrap()),
            state: ProbeState {
                status,
                latency_ms: latency,
                version: None,
                db_engine: None,
                schema_version: None,
                server_id_matches: None,
                last_checked_at: at(0),
                last_online_at: None,
                consecutive_failures: 0,
                failure: None,
            },
        };
        let mut views = vec![
            view("a", ServerStatus::Offline, None),
            view("b", ServerStatus::Degraded, Some(20)),
            view("c", ServerStatus::Online, Some(300)),
            view("d", ServerStatus::Online, Some(80)),
            view("e", ServerStatus::Degraded, Some(5)),
            view("f", ServerStatus::Online, Some(80)),
            view("g", ServerStatus::Offline, None),
        ];
        let mut reversed = views.clone();
        reversed.reverse();
        sort_servers(&mut views);
        sort_servers(&mut reversed);
        let ids: Vec<&str> = views.iter().map(|v| v.entry.id.as_str()).collect();
        assert_eq!(ids, ["d", "f", "c", "e", "b", "a", "g"]);
        assert_eq!(views, reversed);
    }
}
