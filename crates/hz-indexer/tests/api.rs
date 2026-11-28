//! HTTP API: shapes, ordering, locale resolution, signing, caching, CORS,
//! security headers, readiness and rate limiting — plus one end-to-end run of
//! the real binary-equivalent stack against fake hz-servers.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::routing::get;
use chrono::{DateTime, TimeZone, Utc};
use http_body_util::BodyExt;
use hz_indexer::api::{AppState, router};
use hz_indexer::config::{ClientIpSource, IndexerConfig};
use hz_indexer::prober::{
    ProbeFailure, ProbeState, ServerStatus, ServerView, Snapshot, sort_servers,
};
use hz_indexer::ratelimit::RateLimiter;
use hz_indexer::servers::parse_servers;
use hz_indexer::signing::{SigningKey, decode_public_key, generate_pkcs8, write_new_key_file};
use hz_indexer::{Indexer, verify_signature};
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt;

const SERVERS: &str = r#"
[[server]]
id = "kr-seoul-1"
url = "https://seoul.46hz.kr"
region = "KR"
tags = ["official"]
[server.name]
ko_KR = "서울 1"
en_US = "Seoul 1"
zh_CN = "首尔 1"
[server.description]
ko_KR = "기본 서버예요."
en_US = "Primary server."

[[server]]
id = "kr-busan-1"
url = "https://busan.example.com"
region = "KR"
[server.name]
ko_KR = "부산 1"

[[server]]
id = "cn-shanghai-1"
url = "https://shanghai.example.com"
region = "CN"
[server.name]
ko_KR = "상하이 1"
zh_CN = "上海 1"

[[server]]
id = "kr-daegu-1"
url = "https://daegu.example.com"
region = "KR"
[server.name]
ko_KR = "대구 1"
en_US = "Daegu 1"
"#;

fn at(seconds: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(1_800_000_000 + seconds, 0).unwrap()
}

fn state(status: ServerStatus, latency: Option<u64>) -> ProbeState {
    let offline = status == ServerStatus::Offline;
    ProbeState {
        status,
        latency_ms: latency,
        version: Some("1.0.0".into()),
        db_engine: Some("embedded".into()),
        schema_version: Some(2),
        server_id_matches: (!offline).then_some(true),
        last_checked_at: at(100),
        last_online_at: (!offline).then(|| at(100)),
        consecutive_failures: u32::from(offline) * 3,
        failure: offline.then_some(ProbeFailure::Timeout),
    }
}

fn snapshot() -> Snapshot {
    let catalog = parse_servers(SERVERS).unwrap();
    let view = |id: &str, state: ProbeState| ServerView {
        entry: Arc::clone(catalog.get(id).unwrap()),
        state,
    };
    let mut servers = vec![
        view("kr-daegu-1", state(ServerStatus::Offline, None)),
        view("cn-shanghai-1", state(ServerStatus::Degraded, Some(40))),
        view("kr-busan-1", state(ServerStatus::Online, Some(90))),
        view("kr-seoul-1", state(ServerStatus::Online, Some(12))),
    ];
    sort_servers(&mut servers);
    Snapshot {
        generated_at: at(101),
        servers,
    }
}

struct Harness {
    router: Router,
    publisher: watch::Sender<Option<Arc<Snapshot>>>,
    signer: Option<Arc<SigningKey>>,
}

fn harness(config: IndexerConfig, ready: bool, signed: bool) -> Harness {
    let signer = signed.then(|| {
        Arc::new(SigningKey::from_pkcs8(&generate_pkcs8().unwrap(), Some("test-key")).unwrap())
    });
    let (publisher, receiver) = watch::channel(ready.then(|| Arc::new(snapshot())));
    let limiter = RateLimiter::from_config(&config).map(Arc::new);
    let state = Arc::new(AppState::new(&config, receiver, signer.clone(), limiter));
    Harness {
        router: router(state),
        publisher,
        signer,
    }
}

fn default_harness() -> Harness {
    harness(IndexerConfig::default(), true, true)
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|v| v.to_str().unwrap())
    }
}

async fn send(router: &Router, request: Request<Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

fn request(path: &str) -> axum::http::request::Builder {
    Request::builder()
        .uri(path)
        .extension(ConnectInfo(SocketAddr::from(([192, 0, 2, 10], 50_000))))
}

async fn get_path(router: &Router, path: &str) -> Reply {
    send(router, request(path).body(Body::empty()).unwrap()).await
}

/// `{"error":{"code":..},"path":<raw request path>,"generatedAt":<now>}`.
fn assert_error(reply: &Reply, code: &str, path: &str) {
    let body = reply.json();
    assert_eq!(body.as_object().unwrap().len(), 3, "{body}");
    assert_eq!(body["error"], json!({ "code": code }), "{body}");
    assert_eq!(body["path"], path, "{body}");
    let generated: DateTime<Utc> = body["generatedAt"].as_str().unwrap().parse().unwrap();
    let age = Utc::now() - generated;
    assert!(
        age >= chrono::Duration::zero() && age < chrono::Duration::seconds(10),
        "generatedAt must be the time of the answer: {body}"
    );
}

#[tokio::test]
async fn servers_list_shape_and_order() {
    let h = default_harness();
    let reply = get_path(&h.router, "/api/v1/servers?locale=en_US").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.header("content-type"), Some("application/json"));
    assert_eq!(reply.header("cache-control"), Some("public, max-age=30"));
    let body = reply.json();
    assert_eq!(body["indexer"]["name"], "46hz-indexer");
    assert_eq!(body["indexer"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["generatedAt"], "2027-01-15T08:01:41.000Z");
    assert_eq!(body["ttlSeconds"], 30);
    assert_eq!(body["locale"], "en_US");

    let servers = body["servers"].as_array().unwrap();
    let ids: Vec<&str> = servers.iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        ["kr-seoul-1", "kr-busan-1", "cn-shanghai-1", "kr-daegu-1"],
        "ONLINE by latency, then DEGRADED, then OFFLINE"
    );
    let seoul = &servers[0];
    assert_eq!(
        seoul,
        &json!({
            "id": "kr-seoul-1",
            "name": "Seoul 1",
            "names": {"ko_KR": "서울 1", "en_US": "Seoul 1", "zh_CN": "首尔 1"},
            "description": "Primary server.",
            "url": "https://seoul.46hz.kr",
            "region": "KR",
            "tags": ["official"],
            "status": "ONLINE",
            "latencyMs": 12,
            "version": "1.0.0",
            "dbEngine": "embedded",
            "schemaVersion": 2,
            "serverIdMatches": true,
            "consecutiveFailures": 0,
            "lastCheckedAt": "2027-01-15T08:01:40.000Z",
            "lastOnlineAt": "2027-01-15T08:01:40.000Z"
        })
    );
    // en_US missing → ko_KR; no description → field omitted.
    assert_eq!(servers[1]["name"], "부산 1");
    assert!(servers[1].get("description").is_none());
    assert_eq!(servers[2]["status"], "DEGRADED");
    assert_eq!(servers[2]["region"], "CN");
    let daegu = &servers[3];
    assert_eq!(daegu["status"], "OFFLINE");
    assert_eq!(daegu["latencyMs"], Value::Null);
    assert_eq!(daegu["lastOnlineAt"], Value::Null);
    assert_eq!(daegu["consecutiveFailures"], 3);

    // Same snapshot → byte-identical body (cache- and signature-friendly).
    let again = get_path(&h.router, "/api/v1/servers?locale=en_US").await;
    assert_eq!(again.body, reply.body);
}

#[tokio::test]
async fn locale_resolution_falls_back_to_korean() {
    let h = default_harness();
    let name_of = |body: &Value, id: &str| {
        body["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    for (query, locale, shanghai) in [
        ("", "ko_KR", "상하이 1"),
        ("?locale=ko_KR", "ko_KR", "상하이 1"),
        ("?locale=zh_CN", "zh_CN", "上海 1"),
        ("?locale=zh-Hans-CN", "zh_CN", "上海 1"),
        ("?locale=en-GB", "en_US", "상하이 1"),
        ("?locale=fr_FR", "ko_KR", "상하이 1"),
        ("?locale=", "ko_KR", "상하이 1"),
        ("?other=1&locale=zh", "zh_CN", "上海 1"),
    ] {
        let body = get_path(&h.router, &format!("/api/v1/servers{query}"))
            .await
            .json();
        assert_eq!(body["locale"], locale, "{query}");
        assert_eq!(name_of(&body, "cn-shanghai-1"), shanghai, "{query}");
    }
    let body = get_path(&h.router, "/api/v1/servers?locale=zh_CN")
        .await
        .json();
    assert_eq!(name_of(&body, "kr-busan-1"), "부산 1");
    // Description: requested → ko_KR.
    let seoul = &body["servers"][0];
    assert_eq!(seoul["description"], "기본 서버예요.");
}

#[tokio::test]
async fn single_server_lookup() {
    let h = default_harness();
    let reply = get_path(&h.router, "/api/v1/servers/cn-shanghai-1?locale=zh_CN").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.header("cache-control"), Some("public, max-age=30"));
    let body = reply.json();
    assert_eq!(body["server"]["id"], "cn-shanghai-1");
    assert_eq!(body["server"]["name"], "上海 1");
    assert_eq!(body["locale"], "zh_CN");
    assert_eq!(body["ttlSeconds"], 30);
    assert_eq!(body["indexer"]["name"], "46hz-indexer");

    for path in [
        "/api/v1/servers/kr-jeju-1",
        "/api/v1/servers/NOT%20AN%20ID",
        "/api/v1/servers/%FF%FE",
    ] {
        let missing = get_path(&h.router, path).await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "{path}");
        assert_error(&missing, "NOT_FOUND", path);
        assert_eq!(missing.header("cache-control"), Some("no-store"));
    }
}

#[tokio::test]
async fn servers_responses_are_signed_over_the_exact_body() {
    let h = default_harness();
    let signer = h.signer.clone().unwrap();
    let pinned = decode_public_key(signer.public_key_base64url()).unwrap();
    for path in [
        "/api/v1/servers",
        "/api/v1/servers?locale=en_US",
        "/api/v1/servers/kr-seoul-1",
        "/api/v1/servers/unknown",
        "/api/v1/servers/%FF",
        "/api/v1/servers/a/b",
    ] {
        let reply = get_path(&h.router, path).await;
        let header = reply
            .header("x-hz-signature")
            .unwrap_or_else(|| panic!("{path} must be signed"));
        assert!(header.starts_with("keyid=test-key; alg=ed25519; sig="));
        assert_eq!(
            verify_signature(&pinned, &reply.body, header).unwrap(),
            "test-key",
            "{path}"
        );
        let mut tampered = reply.body.clone();
        tampered.push(b' ');
        assert!(verify_signature(&pinned, &tampered, header).is_err());
    }
    // Health and keys are diagnostics, not signed.
    for path in ["/api/v1/health", "/api/v1/keys", "/nope"] {
        assert!(
            get_path(&h.router, path)
                .await
                .header("x-hz-signature")
                .is_none()
        );
    }

    let unsigned = harness(IndexerConfig::default(), true, false);
    let reply = get_path(&unsigned.router, "/api/v1/servers").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.header("x-hz-signature").is_none());
}

#[tokio::test]
async fn not_ready_until_the_first_round() {
    let h = harness(IndexerConfig::default(), false, true);
    let reply = get_path(&h.router, "/api/v1/servers").await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_error(&reply, "NOT_READY", "/api/v1/servers");
    assert_eq!(reply.header("retry-after"), Some("1"));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert!(reply.header("x-hz-signature").is_some());
    assert_eq!(
        get_path(&h.router, "/api/v1/servers/kr-seoul-1")
            .await
            .status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let health = get_path(&h.router, "/api/v1/health").await;
    assert_eq!(health.status, StatusCode::SERVICE_UNAVAILABLE);
    let body = health.json();
    assert_eq!(body["status"], "starting");
    assert_eq!(body["ready"], false);
    assert_eq!(body["generatedAt"], Value::Null);

    h.publisher.send_replace(Some(Arc::new(snapshot())));
    assert_eq!(
        get_path(&h.router, "/api/v1/servers").await.status,
        StatusCode::OK
    );
    assert_eq!(
        get_path(&h.router, "/api/v1/health").await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn health_and_keys() {
    let h = default_harness();
    let reply = get_path(&h.router, "/api/v1/health").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let body = reply.json();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "46hz-indexer");
    assert_eq!(body["ready"], true);
    assert_eq!(body["generatedAt"], "2027-01-15T08:01:41.000Z");
    assert_eq!(
        body["servers"],
        json!({"total": 4, "online": 2, "degraded": 1, "offline": 1})
    );
    assert_eq!(body["signing"], true);
    assert_eq!(body["keyId"], "test-key");
    assert!(body["uptimeSeconds"].is_u64());

    let keys = get_path(&h.router, "/api/v1/keys").await.json();
    let signer = h.signer.unwrap();
    assert_eq!(
        keys,
        json!({"keys": [{
            "keyId": "test-key",
            "alg": "ed25519",
            "publicKey": signer.public_key_base64url()
        }]})
    );

    let unsigned = harness(IndexerConfig::default(), true, false);
    assert_eq!(
        get_path(&unsigned.router, "/api/v1/keys").await.json(),
        json!({"keys": []})
    );
    let body = get_path(&unsigned.router, "/api/v1/health").await.json();
    assert_eq!(body["signing"], false);
    assert_eq!(body["keyId"], Value::Null);
}

#[tokio::test]
async fn ttl_follows_the_config() {
    let config = IndexerConfig {
        cache_ttl_seconds: 7,
        ..IndexerConfig::default()
    };
    let h = harness(config, true, false);
    let reply = get_path(&h.router, "/api/v1/servers").await;
    assert_eq!(reply.header("cache-control"), Some("public, max-age=7"));
    assert_eq!(reply.json()["ttlSeconds"], 7);
}

#[tokio::test]
async fn security_headers_and_cors() {
    let h = default_harness();
    for path in ["/api/v1/servers", "/api/v1/health", "/missing"] {
        let reply = send(
            &h.router,
            request(path)
                .header(header::ORIGIN, "https://app.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(
            reply.header("x-content-type-options"),
            Some("nosniff"),
            "{path}"
        );
        assert_eq!(reply.header("x-frame-options"), Some("DENY"));
        assert_eq!(reply.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(
            reply.header("content-security-policy"),
            Some("default-src 'none'; frame-ancestors 'none'")
        );
        assert!(reply.header("permissions-policy").is_some());
        assert!(reply.header("strict-transport-security").is_some());
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        let exposed = reply
            .header("access-control-expose-headers")
            .unwrap()
            .to_ascii_lowercase();
        assert!(exposed.contains("x-hz-signature"), "{exposed}");
    }

    let preflight = send(
        &h.router,
        request("/api/v1/servers")
            .method(Method::OPTIONS)
            .header(header::ORIGIN, "https://app.example")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(preflight.status.is_success());
    assert_eq!(preflight.header("access-control-allow-origin"), Some("*"));
    assert!(
        preflight
            .header("access-control-allow-methods")
            .unwrap()
            .contains("GET")
    );

    let post = send(
        &h.router,
        request("/api/v1/servers")
            .method(Method::POST)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(post.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn unknown_routes_are_json_404() {
    let h = default_harness();
    let reply = get_path(&h.router, "/api/v1/letters").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_error(&reply, "NOT_FOUND", "/api/v1/letters");
    assert_eq!(reply.header("content-type"), Some("application/json"));
}

/// Regression: signed error bodies used to be request-independent constants,
/// so one captured signed 404 verified as the answer to any `/servers*`
/// request, forever.
#[tokio::test]
async fn signed_errors_are_bound_to_their_path_and_time() {
    let h = default_harness();
    let signer = h.signer.clone().unwrap();
    let pinned = decode_public_key(signer.public_key_base64url()).unwrap();
    let verified = |reply: &Reply| {
        verify_signature(
            &pinned,
            &reply.body,
            reply.header("x-hz-signature").unwrap(),
        )
        .is_ok()
    };

    let jeju = get_path(&h.router, "/api/v1/servers/kr-jeju-1?locale=en_US").await;
    let mokpo = get_path(&h.router, "/api/v1/servers/kr-mokpo-1").await;
    assert!(verified(&jeju) && verified(&mokpo));
    assert_error(&jeju, "NOT_FOUND", "/api/v1/servers/kr-jeju-1");
    assert_error(&mokpo, "NOT_FOUND", "/api/v1/servers/kr-mokpo-1");
    assert_ne!(jeju.body, mokpo.body, "each error names its own request");

    // A client asking for its saved server can tell a replayed 404 apart.
    let saved = get_path(&h.router, "/api/v1/servers/kr-seoul-1").await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_ne!(jeju.json()["path"], "/api/v1/servers/kr-seoul-1");

    // The path and time are covered by the signature.
    let forged = String::from_utf8(jeju.body.clone())
        .unwrap()
        .replace("kr-jeju-1", "kr-seoul-1");
    assert!(
        verify_signature(
            &pinned,
            forged.as_bytes(),
            jeju.header("x-hz-signature").unwrap()
        )
        .is_err()
    );

    // The same error later is a different (fresher) body.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let again = get_path(&h.router, "/api/v1/servers/kr-jeju-1").await;
    assert!(verified(&again));
    assert_ne!(again.json()["generatedAt"], jeju.json()["generatedAt"]);
}

fn from_ip(path: &str, forwarded: Option<&str>, peer: [u8; 4]) -> Request<Body> {
    let mut builder = Request::builder()
        .uri(path)
        .extension(ConnectInfo(SocketAddr::from((peer, 40_000))));
    if let Some(forwarded) = forwarded {
        builder = builder.header("x-forwarded-for", forwarded);
    }
    builder.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn rate_limit_per_client_ip() {
    let config = IndexerConfig {
        rate_limit_requests: 2,
        client_ip_header: ClientIpSource::XForwardedFor,
        ..IndexerConfig::default()
    };
    let h = harness(config, true, true);
    let peer = [10, 0, 0, 1];
    for _ in 0..2 {
        let reply = send(
            &h.router,
            from_ip("/api/v1/servers", Some("203.0.113.1"), peer),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
    }
    let limited = send(
        &h.router,
        from_ip("/api/v1/servers", Some("203.0.113.1"), peer),
    )
    .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_error(&limited, "RATE_LIMITED", "/api/v1/servers");
    // 2 used in this window: the decaying count drops to 1 after 1.5 windows.
    let retry_after: u64 = limited.header("retry-after").unwrap().parse().unwrap();
    assert!((89..=90).contains(&retry_after), "{retry_after}");
    assert_eq!(limited.header("cache-control"), Some("no-store"));
    assert_eq!(limited.header("x-content-type-options"), Some("nosniff"));
    let signer = h.signer.clone().unwrap();
    assert!(
        verify_signature(
            signer.public_key(),
            &limited.body,
            limited.header("x-hz-signature").unwrap()
        )
        .is_ok()
    );
    // Every route counts against the same client.
    assert_eq!(
        send(
            &h.router,
            from_ip("/api/v1/health", Some("203.0.113.1"), peer)
        )
        .await
        .status,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Another client behind the same proxy is unaffected.
    assert_eq!(
        send(
            &h.router,
            from_ip("/api/v1/servers", Some("203.0.113.2"), peer)
        )
        .await
        .status,
        StatusCode::OK
    );
    // Without a header the socket peer is the key.
    assert_eq!(
        send(&h.router, from_ip("/api/v1/servers", None, peer))
            .await
            .status,
        StatusCode::OK
    );
    // Only the right-most entry (appended by the proxy) counts: a client cannot
    // prepend random addresses to get a fresh bucket.
    for spoofed in ["198.51.100.1, 203.0.113.1", "198.51.100.2, 203.0.113.1"] {
        assert_eq!(
            send(&h.router, from_ip("/api/v1/servers", Some(spoofed), peer))
                .await
                .status,
            StatusCode::TOO_MANY_REQUESTS,
            "{spoofed}"
        );
    }
}

#[tokio::test]
async fn default_config_keys_on_the_socket_peer() {
    let config = IndexerConfig {
        rate_limit_requests: 1,
        ..IndexerConfig::default()
    };
    assert_eq!(config.client_ip_header, ClientIpSource::SocketPeer);
    let h = harness(config, true, false);
    let peer = [198, 51, 100, 9];
    assert_eq!(
        send(
            &h.router,
            from_ip("/api/v1/servers", Some("203.0.113.1"), peer)
        )
        .await
        .status,
        StatusCode::OK
    );
    // A spoofed header on a directly exposed indexer changes nothing.
    assert_eq!(
        send(
            &h.router,
            from_ip("/api/v1/servers", Some("203.0.113.2"), peer)
        )
        .await
        .status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn socket_peer_mode_ignores_spoofed_headers() {
    let config = IndexerConfig {
        rate_limit_requests: 1,
        client_ip_header: ClientIpSource::SocketPeer,
        ..IndexerConfig::default()
    };
    let h = harness(config, true, false);
    let peer = [198, 51, 100, 4];
    assert_eq!(
        send(
            &h.router,
            from_ip("/api/v1/servers", Some("203.0.113.1"), peer)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &h.router,
            from_ip("/api/v1/servers", Some("203.0.113.99"), peer)
        )
        .await
        .status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn disabled_rate_limit_never_limits() {
    let config = IndexerConfig {
        rate_limit_requests: 0,
        ..IndexerConfig::default()
    };
    let h = harness(config, true, false);
    for _ in 0..300 {
        assert_eq!(
            send(&h.router, from_ip("/api/v1/servers", None, [192, 0, 2, 1]))
                .await
                .status,
            StatusCode::OK
        );
    }
}

// ───────────────────────────── end to end ─────────────────────────────

async fn fake_hz_server(server_id: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/api/v1/health",
        get(move || async move {
            axum::Json(json!({
                "status": "ok",
                "service": "46hz-server",
                "serverId": server_id,
                "version": "1.0.0",
                "dbEngine": "postgres",
                "schemaVersion": 2,
                "uptimeSeconds": 1
            }))
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn end_to_end_signed_directory() {
    let seoul = fake_hz_server("kr-seoul-1").await;
    let busan = fake_hz_server("kr-busan-1").await;
    let hidden = fake_hz_server("kr-hidden-1").await;

    let dir = tempfile::tempdir().unwrap();
    let servers_file = dir.path().join("servers.toml");
    std::fs::write(
        &servers_file,
        format!(
            r#"
[[server]]
id = "kr-seoul-1"
url = "{seoul}"
region = "KR"
[server.name]
ko_KR = "서울 1"
en_US = "Seoul 1"

[[server]]
id = "kr-busan-1"
url = "{busan}"
region = "KR"
[server.name]
ko_KR = "부산 1"

[[server]]
id = "kr-hidden-1"
url = "{hidden}"
region = "KR"
enabled = false
[server.name]
ko_KR = "숨김"
"#
        ),
    )
    .unwrap();
    let key_file = dir.path().join("indexer.pk8");
    let generated = write_new_key_file(&key_file).unwrap();
    let pinned = decode_public_key(&generated.public_key_base64url).unwrap();

    let config = IndexerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        servers_file: servers_file.clone(),
        probe_interval_seconds: 3600,
        signing_key_file: Some(key_file),
        key_id: Some("e2e".into()),
        ..IndexerConfig::default()
    };
    let indexer = Indexer::bind(config).await.unwrap();
    let addr = indexer.local_addr().unwrap();
    let mut snapshots = indexer.snapshots();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(indexer.run(async move {
        let _ = shutdown_rx.await;
    }));

    tokio::time::timeout(Duration::from_secs(15), snapshots.wait_for(Option::is_some))
        .await
        .expect("first probe round")
        .unwrap();

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{addr}");
    let response = client
        .get(format!("{base}/api/v1/servers?locale=en_US"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let signature = response
        .headers()
        .get("x-hz-signature")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let body = response.bytes().await.unwrap();
    assert_eq!(verify_signature(&pinned, &body, &signature).unwrap(), "e2e");
    let json: Value = serde_json::from_slice(&body).unwrap();
    let servers = json["servers"].as_array().unwrap();
    let mut ids: Vec<&str> = servers.iter().map(|s| s["id"].as_str().unwrap()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["kr-busan-1", "kr-seoul-1"], "disabled server omitted");
    for server in servers {
        assert_eq!(server["status"], "ONLINE");
        assert_eq!(server["serverIdMatches"], true);
        assert_eq!(server["dbEngine"], "postgres");
    }
    let seoul_entry = servers.iter().find(|s| s["id"] == "kr-seoul-1").unwrap();
    assert_eq!(seoul_entry["name"], "Seoul 1");
    assert_eq!(seoul_entry["url"], seoul.as_str());

    // The client then talks to the chosen server directly.
    let direct: Value = client
        .get(format!(
            "{}/api/v1/health",
            seoul_entry["url"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(direct["service"], "46hz-server");
    assert_eq!(direct["serverId"], "kr-seoul-1");

    let health: Value = client
        .get(format!("{base}/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ready"], true);
    assert_eq!(health["servers"]["online"], 2);

    let item = client
        .get(format!("{base}/api/v1/servers/kr-hidden-1"))
        .send()
        .await
        .unwrap();
    assert_eq!(item.status(), 404);

    shutdown_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("graceful shutdown")
        .unwrap()
        .unwrap();
}
