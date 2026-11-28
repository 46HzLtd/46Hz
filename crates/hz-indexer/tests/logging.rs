//! Client addresses never reach the logs, even at TRACE level and even when a
//! client is rate limited — through the router and through the real accept
//! loop (`Indexer::run` on a TCP listener). (Own test binary: it installs a
//! thread-local subscriber and must not race other tests.)

use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use hz_indexer::api::{AppState, router};
use hz_indexer::config::{ClientIpSource, IndexerConfig};
use hz_indexer::prober::{ProbeSettings, Prober};
use hz_indexer::ratelimit::RateLimiter;
use hz_indexer::serve::ServeLimits;
use hz_indexer::servers::ServersWatcher;
use hz_indexer::{Indexer, log_filter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

const PEER: [u8; 4] = [198, 51, 100, 23];
const CLIENT_ADDRESSES: [&str; 4] = [
    "198.51.100.23",
    "203.0.113.77",
    "2001:db8::77",
    "2001:db8:0:0:0:0:0:77",
];

/// One request on its own connection; returns the response and the client's
/// own socket address (what the server sees as the peer).
async fn raw_get(addr: SocketAddr, path: &str, forwarded: Option<&str>) -> (String, SocketAddr) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let local = stream.local_addr().unwrap();
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: indexer\r\nConnection: close\r\n");
    if let Some(forwarded) = forwarded {
        request.push_str(&format!("X-Forwarded-For: {forwarded}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    tokio::time::timeout(
        Duration::from_secs(10),
        stream.read_to_string(&mut response),
    )
    .await
    .expect("response within 10s")
    .unwrap();
    (response, local)
}

#[tokio::test]
async fn client_addresses_never_reach_the_logs() {
    let capture = Capture::default();
    // The binary's own filter, asked for everything.
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_env_filter(log_filter(Some("trace")))
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    // A real (empty) probe round so the prober's logging runs too.
    let dir = tempfile::tempdir().unwrap();
    let servers_file = dir.path().join("servers.toml");
    std::fs::write(&servers_file, "").unwrap();
    let config = IndexerConfig {
        rate_limit_requests: 2,
        servers_file: servers_file.clone(),
        client_ip_header: ClientIpSource::XForwardedFor,
        ..IndexerConfig::default()
    };
    let (watcher, catalog) = ServersWatcher::load(&servers_file).unwrap();
    let (publisher, receiver) = watch::channel(None);
    let mut prober = Prober::new(
        ProbeSettings::from_config(&config),
        watcher,
        catalog,
        publisher,
    )
    .unwrap();
    prober.run_round().await;

    let limiter = RateLimiter::from_config(&config).map(Arc::new);
    let app = router(Arc::new(AppState::new(&config, receiver, None, limiter)));

    let mut limited = 0;
    for forwarded in [Some("203.0.113.77"), Some("2001:db8::77"), None] {
        for path in [
            "/api/v1/servers?locale=en_US",
            "/api/v1/servers/kr-1",
            "/api/v1/health",
            "/api/v1/nothing-here",
        ] {
            let mut builder = Request::builder()
                .uri(path)
                .extension(ConnectInfo(SocketAddr::from((PEER, 51_234))));
            if let Some(forwarded) = forwarded {
                builder = builder.header("x-forwarded-for", forwarded);
            }
            let response = app
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            if response.status() == StatusCode::TOO_MANY_REQUESTS {
                limited += 1;
            }
            let _ = response.into_body().collect().await.unwrap();
        }
    }
    assert_eq!(limited, 6, "each of the three clients was limited twice");

    // The real accept loop, which is where `axum::serve` used to log
    // `connection <peer> accepted` at TRACE.
    let indexer = Indexer::bind(IndexerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..config.clone()
    })
    .await
    .unwrap()
    .with_limits(ServeLimits {
        header_read_timeout: Duration::from_millis(300),
        ..ServeLimits::new(16)
    });
    let addr = indexer.local_addr().unwrap();
    let mut snapshots = indexer.snapshots();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(indexer.run(async move {
        let _ = stop_rx.await;
    }));
    tokio::time::timeout(Duration::from_secs(10), snapshots.wait_for(Option::is_some))
        .await
        .expect("first round")
        .unwrap();

    let mut peers = Vec::new();
    let mut real_limited = 0;
    for forwarded in [Some("203.0.113.77"), None] {
        for path in ["/api/v1/servers", "/api/v1/health", "/api/v1/servers/x"] {
            let (response, local) = raw_get(addr, path, forwarded).await;
            assert!(response.starts_with("HTTP/1.1 "), "{response}");
            if response.starts_with("HTTP/1.1 429") {
                real_limited += 1;
            }
            peers.push(local);
        }
    }
    assert_eq!(
        real_limited, 2,
        "the third request of each client is limited"
    );
    // A connection that never finishes its request head is closed by the
    // header-read timeout (and that close is logged without the address).
    let mut slow = TcpStream::connect(addr).await.unwrap();
    peers.push(slow.local_addr().unwrap());
    slow.write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: x\r\n")
        .await
        .unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), slow.read_to_end(&mut rest))
        .await
        .expect("slow connection closed by the server")
        .ok();

    stop_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(15), running)
        .await
        .expect("graceful shutdown")
        .unwrap()
        .unwrap();

    let logs = capture.text();
    assert!(logs.contains("request rate limited"), "{logs}");
    assert!(logs.contains("hz_indexer::access"), "{logs}");
    assert!(logs.contains("/api/v1/servers"), "{logs}");
    assert!(logs.contains("hz-indexer listening"), "{logs}");
    assert!(
        logs.contains("connection closed with an error"),
        "the timed-out connection is logged:\n{logs}"
    );
    for address in CLIENT_ADDRESSES {
        assert!(
            !logs.contains(address),
            "client address {address} leaked:\n{logs}"
        );
    }
    for peer in peers {
        let peer = peer.to_string();
        assert!(!logs.contains(&peer), "peer {peer} leaked:\n{logs}");
    }
    assert!(
        !logs.contains("locale=en_US"),
        "queries are not logged:\n{logs}"
    );
}

/// Regression: `HZ_INDEXER_LOG=trace` used to print `axum::serve`'s
/// `connection <peer> accepted` line for every client.
#[test]
fn the_filter_cannot_re_enable_address_logging_targets() {
    for spec in [
        Some("trace"),
        Some("info,axum::serve=trace"),
        Some("warn,axum=trace,axum::serve=trace"),
        Some("not a [valid filter"),
        None,
    ] {
        let capture = Capture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_env_filter(log_filter(spec))
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "axum::serve", "connection 192.0.2.1:50000 accepted");
            tracing::error!(target: "axum::serve", "connection 192.0.2.1:50000 failed");
            tracing::error!(target: "hz_indexer::filter_check", "other targets still log");
        });
        let logs = capture.text();
        assert!(!logs.contains("192.0.2.1"), "{spec:?}: {logs}");
        assert!(logs.contains("other targets still log"), "{spec:?}: {logs}");
    }
}
