//! Cross-language signature parity.
//!
//! `shared/fixtures/indexer-signature.json` holds responses produced and signed
//! by the real indexer router (bodies as base64 so every byte is preserved).
//! The native client's test suite (`apps/native/tests`) verifies the
//! same file with its own Ed25519 implementation, so both sides agree on the
//! header grammar and on "exact body bytes".
//!
//! Regenerate (new random key, new bodies) with
//! `cargo test -p hz-indexer --test signature_fixture -- --ignored write_fixture`.
//! No private key is ever written: only the public key is kept.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{TimeZone, Utc};
use http_body_util::BodyExt;
use hz_indexer::api::{AppState, router};
use hz_indexer::config::IndexerConfig;
use hz_indexer::prober::{
    ProbeFailure, ProbeState, ServerStatus, ServerView, Snapshot, sort_servers,
};
use hz_indexer::servers::parse_servers;
use hz_indexer::signing::{
    SignatureError, SigningKey, decode_public_key, generate_pkcs8, parse_signature_header,
};
use hz_indexer::verify_signature;
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt;

const FIXTURE_KEY_ID: &str = "fixture-2026";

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
zh_CN = "主服务器。"

[[server]]
id = "cn-shanghai-1"
url = "https://shanghai.example.com"
region = "CN"
[server.name]
ko_KR = "상하이 1"
zh_CN = "上海 1"

[[server]]
id = "kr-daegu-1"
url = "https://daegu.example.com:8443"
region = "KR"
[server.name]
ko_KR = "대구 1"
en_US = "Daegu 1"
"#;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("shared")
        .join("fixtures")
        .join("indexer-signature.json")
}

fn probe(status: ServerStatus, latency: Option<u64>) -> ProbeState {
    let offline = status == ServerStatus::Offline;
    let at = Utc.with_ymd_and_hms(2026, 11, 3, 9, 29, 58).unwrap();
    ProbeState {
        status,
        latency_ms: latency,
        version: Some("1.0.0".into()),
        db_engine: Some("embedded".into()),
        schema_version: Some(2),
        server_id_matches: (!offline).then_some(true),
        last_checked_at: at,
        last_online_at: (!offline).then_some(at),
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
        view("kr-daegu-1", probe(ServerStatus::Offline, None)),
        view("cn-shanghai-1", probe(ServerStatus::Degraded, Some(1730))),
        view("kr-seoul-1", probe(ServerStatus::Online, Some(42))),
    ];
    sort_servers(&mut servers);
    Snapshot {
        generated_at: Utc.with_ymd_and_hms(2026, 11, 3, 9, 30, 0).unwrap(),
        servers,
    }
}

async fn signed_response(router: &axum::Router, uri: &str) -> (StatusCode, String, Vec<u8>) {
    let response = router
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let header = response
        .headers()
        .get("x-hz-signature")
        .expect("signed response")
        .to_str()
        .unwrap()
        .to_owned();
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, header, body)
}

/// Writes the fixture with a fresh random key (run explicitly, see the module docs).
#[tokio::test]
#[ignore = "regenerates shared/fixtures/indexer-signature.json"]
async fn write_fixture() {
    let signer =
        Arc::new(SigningKey::from_pkcs8(&generate_pkcs8().unwrap(), Some(FIXTURE_KEY_ID)).unwrap());
    let other = SigningKey::from_pkcs8(&generate_pkcs8().unwrap(), None).unwrap();
    let (_publisher, receiver) = watch::channel(Some(Arc::new(snapshot())));
    let state = Arc::new(AppState::new(
        &IndexerConfig::default(),
        receiver,
        Some(Arc::clone(&signer)),
        None,
    ));
    let router = router(state);

    let cases = [
        ("servers", "/api/v1/servers?locale=en_US", "/api/v1/servers"),
        (
            "server",
            "/api/v1/servers/kr-seoul-1?locale=ko_KR",
            "/api/v1/servers/kr-seoul-1",
        ),
        (
            "notFound",
            "/api/v1/servers/kr-jeju-1?locale=ko_KR",
            "/api/v1/servers/kr-jeju-1",
        ),
    ];
    let mut responses = Vec::new();
    for (name, uri, path) in cases {
        let (status, header, body) = signed_response(&router, uri).await;
        assert_eq!(
            verify_signature(signer.public_key(), &body, &header).unwrap(),
            FIXTURE_KEY_ID
        );
        responses.push(json!({
            "name": name,
            "request": uri,
            "path": path,
            "status": status.as_u16(),
            "header": header,
            "bodyBase64": STANDARD.encode(&body),
        }));
    }
    let fixture = json!({
        "about": "Responses signed by the real hz-indexer router (crates/hz-indexer/tests/signature_fixture.rs). Verified by that test and by the native client's tests. Public keys only.",
        "alg": "ed25519",
        "keyId": signer.key_id(),
        "publicKey": signer.public_key_base64url(),
        "otherKeyId": other.key_id(),
        "otherPublicKey": other.public_key_base64url(),
        "responses": responses,
    });
    let path = fixture_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = serde_json::to_string_pretty(&fixture).unwrap();
    text.push('\n');
    std::fs::write(&path, text).unwrap();
}

struct Fixture {
    key_id: String,
    public_key: [u8; 32],
    other_public_key: [u8; 32],
    responses: Vec<(Value, Vec<u8>, String)>,
}

fn load() -> Fixture {
    let text = std::fs::read_to_string(fixture_path()).expect("fixture present");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["alg"], "ed25519");
    let key = |name: &str| decode_public_key(value[name].as_str().unwrap()).unwrap();
    let responses = value["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let body = STANDARD
                .decode(entry["bodyBase64"].as_str().unwrap())
                .unwrap();
            let header = entry["header"].as_str().unwrap().to_owned();
            (entry.clone(), body, header)
        })
        .collect();
    Fixture {
        key_id: value["keyId"].as_str().unwrap().to_owned(),
        public_key: key("publicKey"),
        other_public_key: key("otherPublicKey"),
        responses,
    }
}

#[test]
fn fixture_signatures_verify() {
    let fixture = load();
    assert_eq!(fixture.responses.len(), 3);
    for (entry, body, header) in &fixture.responses {
        assert_eq!(
            verify_signature(&fixture.public_key, body, header).as_deref(),
            Ok(fixture.key_id.as_str()),
            "{}",
            entry["name"]
        );
        // The body is the indexer's JSON, bound to the request path.
        let json: Value = serde_json::from_slice(body).unwrap();
        assert!(json["generatedAt"].is_string());
        match entry["status"].as_u64().unwrap() {
            200 => assert_eq!(json["indexer"]["name"], "46hz-indexer"),
            404 => {
                assert_eq!(json["error"]["code"], "NOT_FOUND");
                assert_eq!(json["path"], entry["path"]);
            }
            other => panic!("unexpected status {other}"),
        }
    }
    let (_, servers, _) = &fixture.responses[0];
    let json: Value = serde_json::from_slice(servers).unwrap();
    let ids: Vec<&str> = json["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["kr-seoul-1", "cn-shanghai-1", "kr-daegu-1"]);
}

#[test]
fn fixture_tampering_is_rejected() {
    let fixture = load();
    for (entry, body, header) in &fixture.responses {
        let name = &entry["name"];
        for index in [0, body.len() / 2, body.len() - 1] {
            let mut tampered = body.clone();
            tampered[index] ^= 0x01;
            assert_eq!(
                verify_signature(&fixture.public_key, &tampered, header),
                Err(SignatureError::Mismatch),
                "{name} byte {index}"
            );
        }
        let mut extended = body.clone();
        extended.push(b'\n');
        assert_eq!(
            verify_signature(&fixture.public_key, &extended, header),
            Err(SignatureError::Mismatch),
            "{name} trailing newline"
        );
        assert_eq!(
            verify_signature(&fixture.other_public_key, body, header),
            Err(SignatureError::Mismatch),
            "{name} wrong key"
        );
        // A flipped signature bit, re-encoded canonically.
        let parsed = parse_signature_header(header).unwrap();
        let mut sig = parsed.signature;
        sig[10] ^= 0x04;
        let forged = format!(
            "keyid={}; alg=ed25519; sig={}",
            parsed.key_id,
            URL_SAFE_NO_PAD.encode(sig)
        );
        assert_eq!(
            verify_signature(&fixture.public_key, body, &forged),
            Err(SignatureError::Mismatch),
            "{name} forged signature"
        );
    }
    // A signature is bound to its own body: swapping two responses fails.
    let (_, first_body, _) = &fixture.responses[0];
    let (_, _, second_header) = &fixture.responses[1];
    assert_eq!(
        verify_signature(&fixture.public_key, first_body, second_header),
        Err(SignatureError::Mismatch)
    );
}
