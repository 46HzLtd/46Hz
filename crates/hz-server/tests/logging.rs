//! Client socket addresses never reach the logs, even at TRACE level and
//! through the real accept loop (`axum::serve` logs `connection <peer>
//! accepted` at TRACE), nor does collecting a sealed origin. (Own test
//! binary: it installs a thread-local subscriber and must not race other
//! tests.)

mod flow;

use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hz_server::serve::log_filter;
use hz_server::testing::TestApp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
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

/// One request on its own connection; returns the response and the client's
/// own socket address (what the server sees as the peer).
async fn raw_get(addr: SocketAddr, path: &str) -> (String, SocketAddr) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let local = stream.local_addr().unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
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
    // The binary's own filter, asked for everything `axum` can say and for
    // the request lines (DEBUG since LTSv1: a request flood filled the disk).
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_env_filter(log_filter(Some("info,tower_http=debug,axum=trace")))
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let app = TestApp::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = app
        .router
        .clone()
        .into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, service).await });

    let mut peers = Vec::new();
    for path in ["/api/v1/health", "/api/v1/config", "/api/v1/nothing-here"] {
        let (response, local) = raw_get(addr, path).await;
        assert!(response.starts_with("HTTP/1.1 "), "{response}");
        peers.push(local);
    }
    server.abort();
    app.close().await;

    let logs = capture.text();
    assert!(
        logs.contains("finished processing request"),
        "the request log was captured:\n{logs}"
    );
    assert!(!logs.contains("accepted"), "{logs}");
    assert!(!logs.contains("127.0.0.1"), "{logs}");
    for peer in peers {
        let peer = peer.to_string();
        assert!(!logs.contains(&peer), "peer {peer} leaked:\n{logs}");
    }
}

/// Collecting an origin logs neither the address, the User-Agent, the reported
/// device model and OS nor the address the request arrived at, even at TRACE
/// level and when the seal fails (a seal error is never logged).
#[tokio::test]
async fn origin_collection_logs_no_address_or_user_agent() {
    use hz_core::{OriginTargetType, SealState};
    use hz_server::client_ip::{ClientIp, ClientIpPolicy};
    use hz_server::config::ClientIpMode;
    use hz_server::origin::{self, OriginSeal, OriginTarget};

    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_env_filter(log_filter(Some("trace")))
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    // A real confirm through the router (no keys: NO_KEY).
    let app = TestApp::new().await;
    let writer = app.onboard().await;
    let draft = flow::preview(&app, &writer, flow::LETTER).await;
    app.post("/api/v1/letters")
        .user(&writer)
        .ip("203.0.113.99")
        .local(Some("198.51.100.44:443".parse().unwrap()))
        .header("user-agent", "SecretAgent/9.9")
        .header("x-hz-device-model", "SecretModel X9")
        .header("x-hz-device-os", "SecretOS 77")
        .json(&serde_json::json!({ "letterId": draft["id"], "processedText": draft["processedText"] }))
        .send()
        .await
        .assert_status(200);
    // A comment through the router, reported device included.
    app.post(&format!(
        "/api/v1/letters/{}/comments",
        draft["id"].as_str().unwrap()
    ))
    .user(&writer)
    .ip("203.0.113.99")
    .local(Some("198.51.100.44:443".parse().unwrap()))
    .header("user-agent", "SecretAgent/9.9")
    .header("sec-ch-ua-model", "\"SecretModel X9\"")
    .header("sec-ch-ua-platform", "\"SecretOS\"")
    .json(&serde_json::json!({ "content": "이 문장이 오래 남아요." }))
    .send()
    .await
    .assert_status(201);
    app.close().await;

    // A failed seal: the post-quantum fixture key (made by hz-seal's fixture
    // generator), and a target id the sealed format refuses.
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../hz-seal/tests/fixtures/good.asc");
    let keys = hz_seal::SealKeys::load(&[fixture], std::time::SystemTime::now()).unwrap();
    let generated = hz_seal::SealSigner::generate("logging-test").unwrap();
    let signer = hz_seal::SealSigner::from_armored(&generated.secret_armored).unwrap();
    let seal = OriginSeal::new(keys, signer).unwrap();
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("user-agent", "SecretAgent/9.9".parse().unwrap());
    headers.insert("x-hz-device-model", "SecretModel X9".parse().unwrap());
    headers.insert("x-hz-device-os", "SecretOS 77".parse().unwrap());
    let peer = ClientIp::resolve_at(
        &headers,
        Some("203.0.113.98:4321".parse().unwrap()),
        Some("198.51.100.45:443".parse().unwrap()),
        &ClientIpPolicy::behind_local_proxy(ClientIpMode::None),
    );
    assert!(peer.server.is_some());
    // Debug output of what is collected shows nothing sealed either.
    tracing::info!(client = ?peer.server, device = ?hz_server::device::from_headers(&headers), "collected");
    let record = origin::collect(
        Some(&seal),
        &peer,
        &headers,
        OriginTarget {
            kind: OriginTargetType::Reply,
            id: "bad/id",
            user_id: "user1",
            client: hz_storage::SessionClient::Web,
            text: "text",
        },
        chrono::Utc::now(),
    );
    assert_eq!(record.seal_state, SealState::Failed);

    let logs = capture.text();
    assert!(
        logs.contains("origin seal failed"),
        "the failure is logged:\n{logs}"
    );
    // The source port as a log line would carry it: after an address (`:4321`)
    // or as a field (`=4321`). A bare "4321" also matches a timestamp's
    // microseconds (02:50:31.334321Z), which made this test flaky.
    for secret in [
        "203.0.113.99",
        "203.0.113.98",
        ":4321",
        "=4321",
        "SecretAgent",
        "SecretModel",
        "SecretOS",
        "198.51.100.44",
        "198.51.100.45",
    ] {
        assert!(!logs.contains(secret), "{secret} leaked:\n{logs}");
    }
}

/// `RUST_LOG=trace` (or an explicit `axum::serve=trace`) used to print the
/// peer of every connection.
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
            tracing::error!(target: "hz_server::filter_check", "other targets still log");
        });
        let logs = capture.text();
        assert!(!logs.contains("192.0.2.1"), "{spec:?}: {logs}");
        assert!(logs.contains("other targets still log"), "{spec:?}: {logs}");
    }
}

/// Calling `/diagnosis`, `/diagnosis/ping`, and `/diagnosis/stream` logs none
/// of the echoed origin, device, or TLS/cipher values, even at TRACE level.
#[tokio::test]
async fn diagnosis_echo_logs_no_origin_device_or_connection_values() {
    use hz_server::client_ip::ClientIpPolicy;
    use hz_server::config::ClientIpMode;

    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_env_filter(log_filter(Some("trace")))
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let app = TestApp::builder()
        .config(|c| c.client_ip = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor))
        .build()
        .await;
    let writer = app.onboard().await;

    let proxied = app
        .get("/api/v1/diagnosis")
        .user(&writer)
        .ip("203.0.113.88")
        .header("x-hz-client-port", "54321")
        .header("x-hz-server-ip", "198.51.100.88")
        .header("x-hz-server-port", "8443")
        .header("user-agent", "DiagnosisSecretAgent/9.0")
        .header("x-hz-device-model", "DiagSecretModel X1")
        .header("x-hz-device-os", "DiagSecretOS 99")
        .header("x-hz-http-proto", "HTTP/3.0")
        .header("x-hz-tls-version", "tls1.3")
        .header("x-hz-tls-cipher", "TLS_CHACHA20_POLY1305_SHA256")
        .header("x-hz-tls-ech", "true")
        .header("x-hz-tls-group", "SecP384r1MLKEM1024")
        .send()
        .await;
    proxied.assert_status(200);
    let body = proxied.json();
    assert_eq!(body["origin"]["ip"], "203.0.113.88");
    assert_eq!(
        body["connection"]["tlsCipherSuite"],
        "TLS_CHACHA20_POLY1305_SHA256"
    );
    assert_eq!(body["connection"]["tlsGroup"], "SecP384r1MLKEM1024");

    let direct = app
        .get("/api/v1/diagnosis")
        .peer("203.0.113.89:54322".parse().unwrap())
        .local(Some("198.51.100.89:9443".parse().unwrap()))
        .header("user-agent", "DirectDiagAgent/1.0")
        .header("sec-ch-ua-model", "\"DirectModel P2\"")
        .header("sec-ch-ua-platform", "\"Android\"")
        .header("sec-ch-ua-platform-version", "\"15.0.0\"")
        .send()
        .await;
    direct.assert_status(200);
    assert_eq!(direct.json()["origin"]["ip"], "203.0.113.89");

    app.get("/api/v1/diagnosis/ping")
        .ip("203.0.113.88")
        .send()
        .await
        .assert_status(200);
    let stream = app
        .get("/api/v1/diagnosis/stream")
        .ip("203.0.113.88")
        .stream()
        .await;
    assert_eq!(stream.status, 200);
    drop(stream);
    app.close().await;

    let logs = capture.text();
    assert!(
        logs.contains("finished processing request"),
        "TRACE/DEBUG request logs were captured:\n{logs}"
    );
    for secret in [
        "203.0.113.88",
        "203.0.113.89",
        ":54321",
        "=54321",
        ":54322",
        "=54322",
        "198.51.100.88",
        "198.51.100.89",
        ":8443",
        "=8443",
        ":9443",
        "=9443",
        "DiagnosisSecretAgent",
        "DirectDiagAgent",
        "DiagSecretModel",
        "DirectModel",
        "DiagSecretOS",
        "Android 15",
        "TLS_CHACHA20_POLY1305_SHA256",
        "SecP384r1MLKEM1024",
        "TLS 1.3",
        "tls1.3",
        "HTTP/3",
        writer.token.as_str(),
    ] {
        assert!(!logs.contains(secret), "{secret} leaked:\n{logs}");
    }
}
