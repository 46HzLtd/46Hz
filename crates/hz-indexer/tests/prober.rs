//! Prober classification against real local HTTP servers (axum on 127.0.0.1:0)
//! plus full probe rounds with hot reload.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use axum::Json;
use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use hz_indexer::prober::{
    ProbeFailure, ProbeOutcome, ProbeSettings, Prober, ServerStatus, build_client, probe_server,
    stopped,
};
use hz_indexer::servers::ServersWatcher;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

fn health_body(status: &str, server_id: Option<&str>) -> Value {
    json!({
        "status": status,
        "service": "46hz-server",
        "serverId": server_id,
        "version": "1.0.0",
        "dbEngine": "embedded",
        "schemaVersion": 2,
        "uptimeSeconds": 5
    })
}

async fn serve(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}")
}

/// A fake hz-server answering `/api/v1/health` with `body` after `delay`.
async fn fake(status: StatusCode, body: Value, delay: Duration) -> String {
    serve(Router::new().route(
        "/api/v1/health",
        get(move || {
            let body = body.clone();
            async move {
                tokio::time::sleep(delay).await;
                (status, Json(body))
            }
        }),
    ))
    .await
}

async fn online(server_id: Option<&str>) -> String {
    fake(StatusCode::OK, health_body("ok", server_id), Duration::ZERO).await
}

/// An address nothing listens on: a port the OS just handed out (and took
/// back) on 127.0.0.1, dialled on 127.0.0.2 so a parallel test that reuses the
/// port on 127.0.0.1 cannot answer it.
async fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.2:{port}")
}

async fn probe(base: &str, timeout_ms: u64) -> ProbeOutcome {
    let timeout = Duration::from_millis(timeout_ms);
    probe_server(&build_client(timeout).unwrap(), base, timeout).await
}

#[tokio::test]
async fn online_server() {
    let base = online(Some("kr-1")).await;
    let outcome = probe(&base, 3000).await;
    assert_eq!(outcome.classify(1500), ServerStatus::Online);
    match outcome {
        ProbeOutcome::Reachable { latency_ms, report } => {
            assert!(latency_ms < 1500);
            assert_eq!(report.status.as_deref(), Some("ok"));
            assert_eq!(report.server_id.as_token(), Some("kr-1"));
            assert_eq!(report.version.as_deref(), Some("1.0.0"));
            assert_eq!(report.db_engine.as_deref(), Some("embedded"));
            assert_eq!(report.schema_version, Some(2));
        }
        other => panic!("expected reachable, got {other:?}"),
    }
}

#[tokio::test]
async fn degraded_status_is_degraded() {
    let base = fake(
        StatusCode::OK,
        health_body("degraded", None),
        Duration::ZERO,
    )
    .await;
    assert_eq!(
        probe(&base, 3000).await.classify(1500),
        ServerStatus::Degraded
    );
}

#[tokio::test]
async fn slow_server_is_degraded() {
    let base = fake(
        StatusCode::OK,
        health_body("ok", None),
        Duration::from_millis(400),
    )
    .await;
    let outcome = probe(&base, 3000).await;
    assert_eq!(outcome.classify(150), ServerStatus::Degraded);
    assert_eq!(outcome.classify(2000), ServerStatus::Online);
    match outcome {
        ProbeOutcome::Reachable { latency_ms, .. } => assert!(latency_ms >= 400),
        other => panic!("expected reachable, got {other:?}"),
    }
}

#[tokio::test]
async fn http_500_is_offline() {
    let base = fake(
        StatusCode::INTERNAL_SERVER_ERROR,
        health_body("ok", None),
        Duration::ZERO,
    )
    .await;
    let outcome = probe(&base, 3000).await;
    assert_eq!(outcome, ProbeOutcome::Failed(ProbeFailure::HttpStatus(500)));
    assert_eq!(outcome.classify(1500), ServerStatus::Offline);
}

#[tokio::test]
async fn missing_health_route_is_offline() {
    let base = serve(Router::new()).await;
    assert_eq!(
        probe(&base, 3000).await,
        ProbeOutcome::Failed(ProbeFailure::HttpStatus(404))
    );
}

#[tokio::test]
async fn wrong_service_is_offline() {
    let base = fake(
        StatusCode::OK,
        json!({"status": "ok", "service": "some-other-api"}),
        Duration::ZERO,
    )
    .await;
    assert_eq!(
        probe(&base, 3000).await,
        ProbeOutcome::Failed(ProbeFailure::WrongService)
    );
}

#[tokio::test]
async fn non_json_body_is_offline() {
    let base = serve(Router::new().route(
        "/api/v1/health",
        get(|| async { ([(header::CONTENT_TYPE, "text/html")], "<html>ok</html>") }),
    ))
    .await;
    assert_eq!(
        probe(&base, 3000).await,
        ProbeOutcome::Failed(ProbeFailure::InvalidBody)
    );
}

#[tokio::test]
async fn oversized_body_is_offline() {
    let padding = "x".repeat(100 * 1024);
    let base = fake(
        StatusCode::OK,
        json!({"status": "ok", "service": "46hz-server", "padding": padding}),
        Duration::ZERO,
    )
    .await;
    assert_eq!(
        probe(&base, 3000).await,
        ProbeOutcome::Failed(ProbeFailure::BodyTooLarge)
    );
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let target = online(None).await;
    let location = format!("{target}/api/v1/health");
    let base = serve(Router::new().route(
        "/api/v1/health",
        get(move || {
            let location = location.clone();
            async move { (StatusCode::FOUND, [(header::LOCATION, location)]).into_response() }
        }),
    ))
    .await;
    assert_eq!(
        probe(&base, 3000).await,
        ProbeOutcome::Failed(ProbeFailure::HttpStatus(302))
    );
}

#[tokio::test]
async fn closed_port_is_offline() {
    let base = closed_port().await;
    let outcome = probe(&base, 1000).await;
    assert!(
        matches!(
            outcome,
            ProbeOutcome::Failed(ProbeFailure::Unreachable | ProbeFailure::Timeout)
        ),
        "{outcome:?}"
    );
    assert_eq!(outcome.classify(1000), ServerStatus::Offline);
}

#[tokio::test]
async fn timeout_is_offline_and_bounded() {
    let base = fake(
        StatusCode::OK,
        health_body("ok", None),
        Duration::from_secs(5),
    )
    .await;
    let started = Instant::now();
    let outcome = probe(&base, 300).await;
    assert_eq!(outcome, ProbeOutcome::Failed(ProbeFailure::Timeout));
    assert!(started.elapsed() < Duration::from_secs(2));
}

// ───────────────────────────── full rounds ─────────────────────────────

fn server_toml(id: &str, url: &str, extra: &str) -> String {
    format!(
        "[[server]]\nid = \"{id}\"\nurl = \"{url}\"\nregion = \"KR\"\n{extra}\n[server.name]\nko_KR = \"{id}\"\n\n"
    )
}

fn write_servers(path: &Path, text: &str, mtime_offset: u64) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + mtime_offset))
        .unwrap();
}

fn settings() -> ProbeSettings {
    ProbeSettings {
        timeout: Duration::from_millis(1500),
        degraded_latency_ms: 600,
        max_concurrent: 4,
    }
}

fn sorted_ids(snapshot: &hz_indexer::Snapshot) -> Vec<&str> {
    let mut ids = ids(snapshot);
    ids.sort_unstable();
    ids
}

fn ids(snapshot: &hz_indexer::Snapshot) -> Vec<&str> {
    snapshot
        .servers
        .iter()
        .map(|view| view.entry.id.as_str())
        .collect()
}

#[tokio::test]
async fn rounds_sort_omit_disabled_track_failures_and_hot_reload() {
    let fast = online(Some("a-fast")).await;
    let medium = fake(
        StatusCode::OK,
        health_body("ok", Some("someone-else")),
        Duration::from_millis(150),
    )
    .await;
    let unhealthy = fake(
        StatusCode::OK,
        health_body("degraded", None),
        Duration::ZERO,
    )
    .await;
    let slow = fake(
        StatusCode::OK,
        health_body("ok", None),
        Duration::from_millis(900),
    )
    .await;
    let down = closed_port().await;
    let down2 = closed_port().await;
    let spare = online(None).await;
    let extra = online(None).await;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("servers.toml");
    let initial = [
        server_toml("z-down", &down, ""),
        server_toml("d-slow", &slow, ""),
        server_toml("a-fast", &fast, ""),
        server_toml("c-unhealthy", &unhealthy, ""),
        server_toml("b-medium", &medium, ""),
        server_toml("x-disabled", &spare, "enabled = false"),
    ]
    .concat();
    write_servers(&path, &initial, 0);

    let (watcher, catalog) = ServersWatcher::load(&path).unwrap();
    let (publisher, mut snapshots) = watch::channel(None);
    let mut prober = Prober::new(settings(), watcher, catalog, publisher).unwrap();
    assert!(
        snapshots.borrow().is_none(),
        "not ready before the first round"
    );

    let first = prober.run_round().await;
    assert!(snapshots.has_changed().unwrap());
    assert_eq!(
        snapshots.borrow_and_update().as_deref(),
        Some(first.as_ref())
    );
    assert_eq!(
        ids(&first),
        ["a-fast", "b-medium", "c-unhealthy", "d-slow", "z-down"],
        "ONLINE by latency, DEGRADED by latency, OFFLINE; disabled omitted"
    );
    let state = |snapshot: &hz_indexer::Snapshot, id: &str| snapshot.get(id).unwrap().state.clone();
    assert_eq!(state(&first, "a-fast").status, ServerStatus::Online);
    assert_eq!(state(&first, "a-fast").server_id_matches, Some(true));
    assert_eq!(state(&first, "b-medium").status, ServerStatus::Online);
    assert_eq!(state(&first, "b-medium").server_id_matches, Some(false));
    assert_eq!(state(&first, "c-unhealthy").status, ServerStatus::Degraded);
    assert_eq!(state(&first, "c-unhealthy").server_id_matches, None);
    assert_eq!(state(&first, "d-slow").status, ServerStatus::Degraded);
    let down_state = state(&first, "z-down");
    assert_eq!(down_state.status, ServerStatus::Offline);
    assert_eq!(down_state.latency_ms, None);
    assert_eq!(down_state.last_online_at, None);
    assert_eq!(down_state.consecutive_failures, 1);
    assert!(first.get("x-disabled").is_none());
    assert!(first.generated_at >= down_state.last_checked_at);

    let second = prober.run_round().await;
    assert_eq!(state(&second, "z-down").consecutive_failures, 2);
    assert_eq!(state(&second, "a-fast").consecutive_failures, 0);
    assert!(state(&second, "a-fast").last_online_at > state(&first, "a-fast").last_online_at);

    // Hot reload: drop the dead server, enable the spare, add a new one.
    let edited = [
        server_toml("a-fast", &fast, ""),
        server_toml("x-disabled", &spare, "enabled = true"),
        server_toml("n-new", &extra, ""),
    ]
    .concat();
    write_servers(&path, &edited, 10);
    let third = prober.run_round().await;
    let mut third_ids = ids(&third);
    third_ids.sort_unstable();
    assert_eq!(third_ids, ["a-fast", "n-new", "x-disabled"]);
    assert_eq!(prober.catalog().len(), 3);

    // Invalid edit: the previous list stays in service.
    write_servers(
        &path,
        &edited.replace("region = \"KR\"", "region = \"JP\""),
        20,
    );
    let fourth = prober.run_round().await;
    let mut fourth_ids = ids(&fourth);
    fourth_ids.sort_unstable();
    assert_eq!(fourth_ids, third_ids);

    // A removed-then-re-added server starts a fresh history; a changed URL too.
    let readded = [
        server_toml("a-fast", &down2, ""),
        server_toml("z-down", &down, ""),
    ]
    .concat();
    write_servers(&path, &readded, 30);
    let fifth = prober.run_round().await;
    assert_eq!(state(&fifth, "z-down").consecutive_failures, 1);
    let moved = state(&fifth, "a-fast");
    assert_eq!(moved.status, ServerStatus::Offline);
    assert_eq!(moved.consecutive_failures, 1);
    assert_eq!(
        moved.last_online_at, None,
        "history of the old URL is dropped"
    );
    assert_eq!(moved.version, None);
}

#[tokio::test]
async fn a_truncated_servers_file_keeps_the_directory_and_its_history() {
    let base = online(Some("kr-1")).await;
    let impostor = fake(
        StatusCode::OK,
        json!({"status": "ok", "service": "46hz-server", "serverId": "not a token"}),
        Duration::ZERO,
    )
    .await;
    let down = closed_port().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("servers.toml");
    let text = [
        server_toml("kr-1", &base, ""),
        server_toml("kr-2", &impostor, ""),
        server_toml("kr-3", &down, ""),
    ]
    .concat();
    write_servers(&path, &text, 0);
    let (watcher, catalog) = ServersWatcher::load(&path).unwrap();
    let (publisher, _snapshots) = watch::channel(None);
    let mut prober = Prober::new(settings(), watcher, catalog, publisher).unwrap();

    let first = prober.run_round().await;
    assert_eq!(sorted_ids(&first), ["kr-1", "kr-2", "kr-3"]);
    assert_eq!(first.get("kr-3").unwrap().state.consecutive_failures, 1);
    assert_eq!(
        first.get("kr-2").unwrap().state.server_id_matches,
        Some(false),
        "an invalid serverId is a mismatch"
    );

    // A non-atomic save caught after the truncate but before the write.
    write_servers(&path, "", 10);
    let second = prober.run_round().await;
    assert_eq!(
        sorted_ids(&second),
        ["kr-1", "kr-2", "kr-3"],
        "previous list kept"
    );
    assert_eq!(prober.catalog().len(), 3);
    assert_eq!(
        second.get("kr-3").unwrap().state.consecutive_failures,
        2,
        "probe history kept"
    );

    // The save completes.
    write_servers(
        &path,
        &[
            server_toml("kr-1", &base, ""),
            server_toml("kr-3", &down, ""),
        ]
        .concat(),
        20,
    );
    let third = prober.run_round().await;
    assert_eq!(sorted_ids(&third), ["kr-1", "kr-3"]);
    assert_eq!(third.get("kr-3").unwrap().state.consecutive_failures, 3);
}

#[tokio::test]
async fn run_publishes_the_first_round_then_stops_on_signal() {
    let base = online(None).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("servers.toml");
    write_servers(&path, &server_toml("kr-1", &base, ""), 0);
    let (watcher, catalog) = ServersWatcher::load(&path).unwrap();
    let (publisher, mut snapshots) = watch::channel(None);
    let prober = Prober::new(settings(), watcher, catalog, publisher).unwrap();
    let (stop_tx, stop_rx) = watch::channel(false);
    let task = tokio::spawn(prober.run(Duration::from_millis(50), stop_rx));

    let first = tokio::time::timeout(Duration::from_secs(10), snapshots.wait_for(Option::is_some))
        .await
        .expect("first round within 10s")
        .unwrap()
        .clone()
        .unwrap();
    assert_eq!(ids(&first), ["kr-1"]);
    // Rounds keep coming at the interval.
    tokio::time::timeout(Duration::from_secs(10), snapshots.changed())
        .await
        .expect("a second round")
        .unwrap();

    stop_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("prober stops promptly")
        .unwrap();

    // `stopped` also resolves when the sender is gone.
    let (gone_tx, mut gone_rx) = watch::channel(false);
    drop(gone_tx);
    tokio::time::timeout(Duration::from_secs(1), stopped(&mut gone_rx))
        .await
        .unwrap();
}
