//! Sealed origin records (compliance P1, format v3): one per confirmed letter,
//! per submitted reply and per passage comment, written in the same
//! transaction; the network origin (address, source port, User-Agent), the
//! device model and OS the client reported and the address the request
//! arrived at exist only inside the seal. Staff see the OS family.
//!
//! To check what was sealed, these tests open seals with a throwaway
//! post-quantum representative key generated here (the shape `hz-unseal`
//! makes). The server never holds such a key and has no code that opens a
//! seal.

mod flow;

use std::sync::Arc;
use std::time::SystemTime;

use axum::http::HeaderMap;
use chrono::SecondsFormat;
use flow::*;
use hz_core::crypto::sha256_hex;
use hz_core::{OriginTargetType, OsFamily, SealState};
use hz_seal::{OriginKind, SealKeys, SealSigner, SealedOrigin, SignerKey, verify_unwrapped};
use hz_server::client_ip::{
    ClientIp, ClientIpPolicy, DEFAULT_PORT_HEADER, DEFAULT_SERVER_IP_HEADER,
    DEFAULT_SERVER_PORT_HEADER,
};
use hz_server::config::ClientIpMode;
use hz_server::origin::{self, OriginSeal, OriginTarget};
use hz_server::testing::{TestApp, TestUser};
use hz_storage::{OriginRecord, SessionClient};

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0 Safari/537.36";

struct Keys {
    seal: Arc<OriginSeal>,
    recipient: TestRepresentativeKey,
    recipient_fingerprint: String,
    signer_public: String,
}

/// A pure post-quantum v4 representative key and a fresh ML-DSA-87 server signing key.
fn keys() -> Keys {
    let recipient = representative_key("46Hz representative (test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let recipient_fingerprint = seal_keys.recipients().next().unwrap().fingerprint.clone();
    let generated = SealSigner::generate("test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Keys {
        seal: Arc::new(OriginSeal::new(seal_keys, signer).unwrap()),
        recipient,
        recipient_fingerprint,
        signer_public: generated.public_armored,
    }
}

/// Checks every recipient is pure post-quantum v4, decrypts with the test key,
/// checks the server ML-DSA-87 signature, parses.
fn open(sealed: &str, keys: &Keys) -> SealedOrigin {
    assert_post_quantum(sealed);
    let inner = decrypt_v4_inner(sealed, &keys.recipient);
    let signer = SignerKey::from_armored(&keys.signer_public).unwrap();
    verify_unwrapped(&inner, &signer)
        .expect("signed by the server key")
        .record
}

async fn records(app: &TestApp, kind: OriginTargetType, id: &str) -> Vec<OriginRecord> {
    app.storage().list_origin_records(kind, id).await.unwrap()
}

async fn the_record(app: &TestApp, kind: OriginTargetType, id: &str) -> OriginRecord {
    let mut list = records(app, kind, id).await;
    assert_eq!(list.len(), 1, "exactly one origin record: {list:?}");
    list.remove(0)
}

async fn latest_origin_is_none(app: &TestApp, user: &TestUser) -> bool {
    app.storage()
        .list_users(0)
        .await
        .unwrap()
        .into_iter()
        .find(|u| u.id == user.id)
        .unwrap()
        .latest_origin
        .is_none()
}

/// The stored letter text (what the record's hash covers).
async fn stored_letter_text(app: &TestApp, id: &str) -> String {
    app.storage()
        .get_letter(id)
        .await
        .unwrap()
        .unwrap()
        .processed_text
}

#[tokio::test]
async fn letters_and_replies_get_one_origin_record_each() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let stranger = app.onboard().await;

        // A preview writes no record; the confirm writes one.
        let draft = preview(&app, &writer, LETTER).await;
        let letter = draft["id"].as_str().unwrap().to_owned();
        assert!(
            records(&app, OriginTargetType::Letter, &letter)
                .await
                .is_empty()
        );
        // Someone else's confirm is refused and leaves nothing behind.
        confirm(&app, &stranger, &letter, LETTER)
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");
        assert!(
            records(&app, OriginTargetType::Letter, &letter)
                .await
                .is_empty()
        );
        assert!(latest_origin_is_none(&app, &stranger).await);
        confirm(
            &app,
            &writer,
            &letter,
            draft["processedText"].as_str().unwrap(),
        )
        .await
        .assert_status(200);

        let record = the_record(&app, OriginTargetType::Letter, &letter).await;
        assert_eq!(record.user_id, writer.id);
        assert_eq!(
            record.client,
            SessionClient::Maui,
            "the device session's client"
        );
        assert_eq!(
            record.seal_state,
            SealState::NoKey,
            "no keys in development"
        );
        assert!(record.sealed.is_none() && record.seal_signer.is_none());
        assert!(record.seal_recipients.is_empty());
        assert_eq!(
            record.content_sha256,
            sha256_hex(stored_letter_text(&app, &letter).await)
        );
        assert_eq!(record.collected_at, origin::whole_seconds(app.now()));
        assert!(record.os_family.is_none());

        // The reply: its own id, the responder, the coached text.
        approve_letter(&app, &letter).await;
        // Without a lease the submit is refused and leaves nothing behind.
        submit_reply(&app, &responder, &letter)
            .await
            .assert_error(409, "LEASE_REQUIRED");
        assert!(latest_origin_is_none(&app, &responder).await);
        let reply = replied(&app, &responder, &letter).await;
        let record = the_record(&app, OriginTargetType::Reply, &reply).await;
        assert_eq!(record.user_id, responder.id);
        assert_eq!(record.content_sha256, sha256_hex(REPLY));
        assert_eq!(record.seal_state, SealState::NoKey);
        assert!(
            records(&app, OriginTargetType::Letter, &reply)
                .await
                .is_empty(),
            "the reply's record is not filed under the letter"
        );
        app.close().await;
    }
}

#[tokio::test]
async fn staff_see_only_the_os_family_and_winui_is_its_own_client() {
    for app in TestApp::engines().await {
        // The Windows app says `winui` and reports its device on confirm.
        let writer = app.onboard_as("winui").await;
        let sessions = app.storage().list_sessions(&writer.id).await.unwrap();
        assert_eq!(sessions[0].client, SessionClient::Winui);
        let draft = preview(&app, &writer, LETTER).await;
        let letter = draft["id"].as_str().unwrap().to_owned();
        app.post("/api/v1/letters")
            .user(&writer)
            .header("x-hz-device-model", "LENOVO 21AH")
            .header("x-hz-device-os", "Windows 11")
            .json(&serde_json::json!({
                "letterId": letter,
                "processedText": draft["processedText"],
            }))
            .send()
            .await
            .assert_status(200);
        let record = the_record(&app, OriginTargetType::Letter, &letter).await;
        assert_eq!(record.client, SessionClient::Winui);
        assert_eq!(
            record.os_family,
            Some(OsFamily::Windows),
            "the family of the reported OS, nothing more exact"
        );

        // A browser's client hints (asked for with Accept-CH) on a reply.
        approve_letter(&app, &letter).await;
        let responder = app.onboard().await;
        claim(&app, &responder, &letter).await.assert_status(200);
        let res = app
            .post("/api/v1/replies")
            .user(&responder)
            .header("user-agent", BROWSER_UA)
            .header("sec-ch-ua-model", "\"Pixel 7\"")
            .header("sec-ch-ua-platform", "\"Android\"")
            .header("sec-ch-ua-platform-version", "\"14.0.0\"")
            .json(&serde_json::json!({
                "letterId": letter,
                "rawText": REPLY,
                "coachedText": REPLY,
            }))
            .send()
            .await;
        res.assert_status(201);
        let reply = res.json()["reply"]["id"].as_str().unwrap().to_owned();
        let record = the_record(&app, OriginTargetType::Reply, &reply).await;
        assert_eq!(record.client, SessionClient::Maui);
        assert_eq!(
            record.os_family,
            Some(OsFamily::Android),
            "the hinted platform wins over the User-Agent's Windows"
        );

        // Staff see the client kind and the OS family: no model, no exact
        // OS, no address, no UA.
        let users = app.get("/api/v1/admin/users").admin().send().await;
        users.assert_status(200);
        let items = users.json()["items"].as_array().unwrap().clone();
        let origin_of = |id: &str| {
            items
                .iter()
                .find(|u| u["id"] == id)
                .unwrap()
                .get("latestOrigin")
                .cloned()
                .unwrap()
        };
        let written = origin_of(&writer.id);
        assert_eq!(written["client"], "winui");
        assert_eq!(written["osFamily"], "windows");
        let replied = origin_of(&responder.id);
        assert_eq!(replied["osFamily"], "android");
        for summary in [&written, &replied] {
            assert!(summary.get("deviceModel").is_none() && summary.get("os").is_none());
        }
        let text = users.text();
        for sealed in [
            "Chrome/130",
            "LENOVO",
            "Pixel 7",
            "Windows 11",
            "Android 14",
        ] {
            assert!(!text.contains(sealed), "{sealed} stays sealed");
        }
        // No key in this server, so nothing was sealed: the exact model and
        // OS are then kept nowhere at all.
        for (table, column) in hz_storage::testing::text_columns(&app.sql).await.unwrap() {
            for value in hz_storage::testing::text_values(&app.sql, &table, &column)
                .await
                .unwrap()
            {
                for exact in ["LENOVO", "Pixel 7", "Windows 11", "Android 14"] {
                    assert!(!value.contains(exact), "{exact} in {table}.{column}");
                }
            }
        }

        // A Windows app that signed in while it still said `maui` keeps that
        // session; its submissions are recorded as `winui` once it says so.
        let old = app.onboard().await;
        let draft = preview(&app, &old, LETTER).await;
        let letter = draft["id"].as_str().unwrap().to_owned();
        app.post("/api/v1/letters")
            .user(&old)
            .header("x-hz-client", "winui")
            .json(&serde_json::json!({
                "letterId": letter,
                "processedText": draft["processedText"],
            }))
            .send()
            .await
            .assert_status(200);
        let sessions = app.storage().list_sessions(&old.id).await.unwrap();
        assert_eq!(
            sessions[0].client,
            SessionClient::Maui,
            "the session row stays"
        );
        assert_eq!(
            the_record(&app, OriginTargetType::Letter, &letter)
                .await
                .client,
            SessionClient::Winui
        );
        app.close().await;
    }
}

#[tokio::test]
async fn sealed_origins_open_to_the_representative_key_only() {
    let keys = keys();
    let app = TestApp::builder()
        .seal(keys.seal.clone())
        .config(|c| {
            c.client_ip.port_header = Some(DEFAULT_PORT_HEADER.to_owned());
            c.client_ip.server_ip_header = Some(DEFAULT_SERVER_IP_HEADER.to_owned());
            c.client_ip.server_port_header = Some(DEFAULT_SERVER_PORT_HEADER.to_owned());
        })
        .build()
        .await;
    let writer = app.onboard().await;
    let responder = app.onboard().await;

    // The default test peer is 127.0.0.1:40000 and no proxy header is sent.
    let draft = preview(&app, &writer, LETTER).await;
    let letter = draft["id"].as_str().unwrap().to_owned();
    app.post("/api/v1/letters")
        .user(&writer)
        .header("user-agent", BROWSER_UA)
        .json(&serde_json::json!({
            "letterId": letter,
            "processedText": draft["processedText"],
        }))
        .send()
        .await
        .assert_status(200);
    let record = the_record(&app, OriginTargetType::Letter, &letter).await;
    assert_eq!(record.seal_state, SealState::Sealed);
    assert_eq!(
        record.seal_signer.as_deref(),
        Some(keys.seal.signer_fingerprint())
    );
    assert_eq!(
        record.seal_recipients,
        vec![keys.recipient_fingerprint.clone()]
    );
    assert_eq!(
        record.os_family,
        Some(OsFamily::Windows),
        "the OS family stays in clear"
    );
    let sealed = record.sealed.as_deref().unwrap();
    assert!(sealed.starts_with("-----BEGIN 46HZ SEALED RECORD V4-----"));
    for secret in ["127.0.0.1", "40000", "Chrome"] {
        assert!(!sealed.contains(secret), "{secret} in clear");
    }

    let opened = open(sealed, &keys);
    assert_eq!(opened.binding.record_id, record.id);
    assert_eq!(opened.binding.kind, OriginKind::Letter);
    assert_eq!(opened.binding.target_id, letter);
    assert_eq!(
        opened.binding.collected_at,
        record
            .collected_at
            .to_rfc3339_opts(SecondsFormat::Secs, true)
    );
    assert_eq!(opened.binding.body_sha256, record.content_sha256);
    assert_eq!(opened.origin.ip.to_string(), "127.0.0.1");
    assert_eq!(
        opened.origin.port,
        Some(40000),
        "a direct peer keeps its port"
    );
    assert_eq!(opened.origin.user_agent.as_deref(), Some(BROWSER_UA));
    assert_eq!(opened.format, hz_seal::ORIGIN_FORMAT);
    assert_eq!(opened.format, "46hz-origin-v4");
    assert_eq!(
        (
            opened.origin.reported_device_model.as_deref(),
            opened.origin.reported_os.as_deref()
        ),
        (None, None),
        "this browser reported nothing: the User-Agent is not a report"
    );
    // A direct connection arrived at the accepted socket's local address.
    let server = opened.origin.server.expect("the arrival address");
    assert_eq!(
        std::net::SocketAddr::new(server.ip, server.port.unwrap()),
        hz_server::testing::TEST_LOCAL_ADDR
    );

    // Behind the local proxy (Caddy): the address it appended, the port it
    // set (`header_up X-Hz-Client-Port {remote_port}`) and where it accepted
    // the client (the server address and port headers). The browser reports
    // its device through client hints.
    approve_letter(&app, &letter).await;
    claim(&app, &responder, &letter).await.assert_status(200);
    let res = app
        .post("/api/v1/replies")
        .user(&responder)
        .ip("6.6.6.6, 203.0.113.50")
        .header("x-hz-client-port", "61000")
        .header("x-hz-server-ip", "198.51.100.1")
        .header("x-hz-server-port", "443")
        .header("sec-ch-ua-model", "\"Pixel 7\"")
        .header("sec-ch-ua-platform", "\"Android\"")
        .header("sec-ch-ua-platform-version", "\"14.0.0\"")
        .json(&serde_json::json!({ "letterId": letter, "rawText": REPLY, "coachedText": REPLY }))
        .send()
        .await;
    res.assert_status(201);
    let reply = res.json()["reply"]["id"].as_str().unwrap().to_owned();
    let record = the_record(&app, OriginTargetType::Reply, &reply).await;
    let opened = open(record.sealed.as_deref().unwrap(), &keys);
    assert_eq!(opened.binding.kind, OriginKind::Reply);
    assert_eq!(opened.binding.target_id, reply);
    assert_eq!(opened.binding.body_sha256, sha256_hex(REPLY));
    assert_eq!(
        opened.origin.ip.to_string(),
        "203.0.113.50",
        "the client's left entry is ignored"
    );
    assert_eq!(
        opened.origin.port,
        Some(61000),
        "the port the proxy saw, from its header"
    );
    assert_eq!(opened.origin.user_agent, None);
    assert_eq!(
        opened.origin.reported_device_model.as_deref(),
        Some("Pixel 7"),
        "the exact model is sealed"
    );
    assert_eq!(opened.origin.reported_os.as_deref(), Some("Android 14"));
    let server = opened.origin.server.expect("the arrival address");
    assert_eq!(
        (server.ip.to_string(), server.port),
        ("198.51.100.1".to_owned(), Some(443)),
        "where the proxy accepted the client, not the loopback socket"
    );
    assert_eq!(record.os_family, Some(OsFamily::Android));
    for secret in ["Pixel 7", "Android 14", "198.51.100.1"] {
        assert!(
            !record.sealed.as_deref().unwrap().contains(secret),
            "{secret} in clear"
        );
    }

    // No address, model or exact OS is stored in clear anywhere in the
    // database.
    for (table, column) in hz_storage::testing::text_columns(&app.sql).await.unwrap() {
        for value in hz_storage::testing::text_values(&app.sql, &table, &column)
            .await
            .unwrap()
        {
            for address in [
                "127.0.0.1",
                "203.0.113.50",
                "6.6.6.6",
                "198.51.100.1",
                "Pixel 7",
                "Android 14",
            ] {
                assert!(!value.contains(address), "{address} in {table}.{column}");
            }
        }
    }
    // Staff see the summary only.
    let users = app.get("/api/v1/admin/users").admin().send().await;
    users.assert_status(200);
    let text = users.text();
    assert!(!text.contains("203.0.113.50") && !text.contains("BEGIN 46HZ SEALED"));
    assert!(!text.contains("198.51.100.1") && !text.contains("Pixel 7"));
    assert_eq!(
        users.json()["items"][0]["latestOrigin"]["sealState"],
        "SEALED"
    );
    app.close().await;
}

#[tokio::test]
async fn the_trusted_header_mode_decides_the_sealed_address() {
    let keys = keys();
    // cf-connecting-ip: X-Forwarded-For is ignored.
    let cf = TestApp::builder()
        .seal(keys.seal.clone())
        .config(|c| c.client_ip.mode = ClientIpMode::CfConnectingIp)
        .build()
        .await;
    let writer = cf.onboard().await;
    let draft = preview(&cf, &writer, LETTER).await;
    let letter = draft["id"].as_str().unwrap().to_owned();
    cf.post("/api/v1/letters")
        .user(&writer)
        .ip("198.51.100.1")
        .header("cf-connecting-ip", "198.51.100.77")
        .json(&serde_json::json!({ "letterId": letter, "processedText": draft["processedText"] }))
        .send()
        .await
        .assert_status(200);
    let record = the_record(&cf, OriginTargetType::Letter, &letter).await;
    let opened = open(record.sealed.as_deref().unwrap(), &keys);
    assert_eq!(opened.origin.ip.to_string(), "198.51.100.77");
    assert_eq!(opened.origin.port, None, "no port header was sent");
    cf.close().await;

    // A client that reaches the server directly (not through the trusted
    // proxy) cannot choose its sealed address or port, whatever it sends.
    let direct = TestApp::builder()
        .seal(keys.seal.clone())
        .config(|c| c.client_ip.port_header = Some(DEFAULT_PORT_HEADER.to_owned()))
        .build()
        .await;
    let writer = direct.onboard().await;
    let draft = preview(&direct, &writer, LETTER).await;
    let letter = draft["id"].as_str().unwrap().to_owned();
    direct
        .post("/api/v1/letters")
        .user(&writer)
        .peer("203.0.113.70:40999".parse().unwrap())
        .ip("6.6.6.6")
        .header("x-hz-client-port", "1")
        .json(&serde_json::json!({ "letterId": letter, "processedText": draft["processedText"] }))
        .send()
        .await
        .assert_status(200);
    let record = the_record(&direct, OriginTargetType::Letter, &letter).await;
    let opened = open(record.sealed.as_deref().unwrap(), &keys);
    assert_eq!(opened.origin.ip.to_string(), "203.0.113.70");
    assert_eq!(opened.origin.port, Some(40999));
    direct.close().await;

    // none: the socket peer, with its port, whatever the headers say.
    let none = TestApp::builder()
        .seal(keys.seal.clone())
        .config(|c| c.client_ip.mode = ClientIpMode::None)
        .build()
        .await;
    let writer = none.onboard().await;
    let draft = preview(&none, &writer, LETTER).await;
    let letter = draft["id"].as_str().unwrap().to_owned();
    none.post("/api/v1/letters")
        .user(&writer)
        .peer("127.0.0.2:5000".parse().unwrap())
        .ip("203.0.113.1")
        .json(&serde_json::json!({ "letterId": letter, "processedText": draft["processedText"] }))
        .send()
        .await
        .assert_status(200);
    let record = the_record(&none, OriginTargetType::Letter, &letter).await;
    let opened = open(record.sealed.as_deref().unwrap(), &keys);
    assert_eq!(
        opened.origin.ip.to_string(),
        "127.0.0.2",
        "a trusted peer, so only mode none explains the ignored header"
    );
    assert_eq!(opened.origin.port, Some(5000));
    none.close().await;
}

#[test]
fn no_address_and_failed_seals_are_recorded_without_a_seal() {
    let keys = keys();
    let target = |id| OriginTarget {
        kind: OriginTargetType::Letter,
        id,
        user_id: "user1",
        client: SessionClient::Web,
        text: "text",
    };
    let now = chrono::Utc::now();
    let unknown = ClientIp::resolve(
        &HeaderMap::new(),
        None,
        &ClientIpPolicy::behind_local_proxy(ClientIpMode::None),
    );
    let record = origin::collect(
        Some(&keys.seal),
        &unknown,
        &HeaderMap::new(),
        target("letter1"),
        now,
    );
    assert_eq!(record.seal_state, SealState::NoAddress);
    assert!(record.sealed.is_none() && record.seal_signer.is_none());

    // A target id the sealed format refuses: FAILED, and the submission goes on.
    let peer = ClientIp::resolve(
        &HeaderMap::new(),
        Some("192.0.2.1:1000".parse().unwrap()),
        &ClientIpPolicy::behind_local_proxy(ClientIpMode::None),
    );
    let record = origin::collect(
        Some(&keys.seal),
        &peer,
        &HeaderMap::new(),
        target("bad/id"),
        now,
    );
    assert_eq!(record.seal_state, SealState::Failed);
    assert!(record.sealed.is_none() && record.seal_recipients.is_empty());

    let record = origin::collect(
        Some(&keys.seal),
        &peer,
        &HeaderMap::new(),
        target("letter1"),
        now,
    );
    assert_eq!(record.seal_state, SealState::Sealed);
    assert_eq!(
        open(record.sealed.as_deref().unwrap(), &keys).origin.port,
        Some(1000)
    );
}

// ── Comments ──

fn comment_path(letter: &str) -> String {
    format!("/api/v1/letters/{letter}/comments")
}

async fn comment_origins(app: &TestApp) -> i64 {
    hz_storage::testing::text_values(&app.sql, "origin_records", "target_type")
        .await
        .unwrap()
        .iter()
        .filter(|kind| kind.as_str() == "COMMENT")
        .count() as i64
}

#[tokio::test]
async fn comments_get_one_origin_record_each() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let stranger = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let path = comment_path(&letter);
        let records_before = records(&app, OriginTargetType::Letter, &letter).await;

        // Refused comments leave no record: a stranger, an empty text, and a
        // letter that is not there.
        app.post(&path)
            .user(&stranger)
            .json(&serde_json::json!({ "content": "지나가요." }))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.post(&path)
            .user(&writer)
            .json(&serde_json::json!({ "content": "   " }))
            .send()
            .await
            .assert_status(422);
        app.post(&comment_path("missing"))
            .user(&writer)
            .json(&serde_json::json!({ "content": "여기요." }))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        assert_eq!(comment_origins(&app).await, 0);
        assert!(latest_origin_is_none(&app, &stranger).await);

        // A stored comment writes exactly one, under the comment's own id.
        let res = app
            .post(&path)
            .user(&writer)
            .header("user-agent", BROWSER_UA)
            .json(&serde_json::json!({
                "selectedText": "마음",
                "content": "  이 문장이 오래 남아요.  ",
            }))
            .send()
            .await;
        res.assert_status(201);
        let comment = res.json()["id"].as_str().unwrap().to_owned();
        let record = the_record(&app, OriginTargetType::Comment, &comment).await;
        assert_eq!(record.target_type, OriginTargetType::Comment);
        assert_eq!(record.user_id, writer.id);
        assert_eq!(record.client, SessionClient::Maui);
        assert_eq!(record.os_family, Some(OsFamily::Windows));
        assert_eq!(record.seal_state, SealState::NoKey);
        assert!(record.sealed.is_none());
        assert_eq!(
            record.content_sha256,
            sha256_hex("이 문장이 오래 남아요."),
            "the stored (trimmed) comment text"
        );
        assert_eq!(record.collected_at, origin::whole_seconds(app.now()));
        assert_eq!(
            records(&app, OriginTargetType::Letter, &letter).await,
            records_before,
            "the letter's own record is untouched"
        );
        assert!(
            records(&app, OriginTargetType::Letter, &comment)
                .await
                .is_empty()
                && records(&app, OriginTargetType::Reply, &comment)
                    .await
                    .is_empty(),
            "the comment's record is filed as a comment only"
        );

        // A responder's comment is theirs; the cap refusal leaves nothing.
        claim(&app, &responder, &letter).await.assert_status(200);
        submit_reply(&app, &responder, &letter)
            .await
            .assert_status(201);
        let res = app
            .post(&path)
            .user(&responder)
            .json(&serde_json::json!({ "content": "고마워요." }))
            .send()
            .await;
        res.assert_status(201);
        let theirs = res.json()["id"].as_str().unwrap().to_owned();
        let record = the_record(&app, OriginTargetType::Comment, &theirs).await;
        assert_eq!(record.user_id, responder.id);
        assert_eq!(record.os_family, None);
        app.set_settings(|s| s.comment_max_per_user = 1);
        app.post(&path)
            .user(&writer)
            .json(&serde_json::json!({ "content": "한 번 더요." }))
            .send()
            .await
            .assert_error(409, "COMMENT_LIMIT_REACHED");
        assert_eq!(comment_origins(&app).await, 2);

        // Deleting a comment keeps its record until the retention purge.
        app.delete(&format!("/api/v1/comments/{comment}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        assert_eq!(
            records(&app, OriginTargetType::Comment, &comment)
                .await
                .len(),
            1
        );

        // Staff see the newest record's summary, a comment's included.
        let users = app.get("/api/v1/admin/users").admin().send().await;
        users.assert_status(200);
        let items = users.json()["items"].as_array().unwrap().clone();
        let latest = items
            .iter()
            .find(|u| u["id"] == responder.id.as_str())
            .unwrap()["latestOrigin"]
            .clone();
        assert_eq!(latest["sealState"], "NO_KEY");
        assert!(latest["osFamily"].is_null(), "{latest}");
        app.close().await;
    }
}

#[tokio::test]
async fn a_comments_origin_is_sealed_like_a_letters() {
    let keys = keys();
    let app = TestApp::builder()
        .seal(keys.seal.clone())
        .config(|c| {
            c.client_ip.port_header = Some(DEFAULT_PORT_HEADER.to_owned());
            c.client_ip.server_ip_header = Some(DEFAULT_SERVER_IP_HEADER.to_owned());
            c.client_ip.server_port_header = Some(DEFAULT_SERVER_PORT_HEADER.to_owned());
        })
        .build()
        .await;
    let writer = app.onboard_as("winui").await;
    let letter = approved_letter(&app, &writer).await;

    // The Windows app sends its device headers on a comment too.
    let res = app
        .post(&comment_path(&letter))
        .user(&writer)
        .ip("203.0.113.61")
        .header("x-hz-client-port", "52000")
        .header("x-hz-server-ip", "2001:db8::46")
        .header("x-hz-server-port", "8443")
        .header("user-agent", "46Hz-Windows/1.0.0")
        .header("x-hz-device-model", "LENOVO 21AH")
        .header("x-hz-device-os", "Windows 11")
        .json(&serde_json::json!({ "content": "이 문장이 오래 남아요." }))
        .send()
        .await;
    res.assert_status(201);
    let comment = res.json()["id"].as_str().unwrap().to_owned();
    let record = the_record(&app, OriginTargetType::Comment, &comment).await;
    assert_eq!(record.seal_state, SealState::Sealed);
    assert_eq!(record.client, SessionClient::Winui);
    assert_eq!(record.os_family, Some(OsFamily::Windows));
    assert_eq!(
        record.seal_signer.as_deref(),
        Some(keys.seal.signer_fingerprint())
    );
    let sealed = record.sealed.as_deref().unwrap();
    for secret in ["203.0.113.61", "LENOVO", "Windows 11", "2001:db8::46"] {
        assert!(!sealed.contains(secret), "{secret} in clear");
    }

    let opened = open(sealed, &keys);
    assert_eq!(opened.format, hz_seal::ORIGIN_FORMAT);
    assert_eq!(opened.binding.kind, OriginKind::Comment);
    assert_eq!(opened.binding.record_id, record.id);
    assert_eq!(opened.binding.target_id, comment);
    assert_eq!(
        opened.binding.body_sha256,
        sha256_hex("이 문장이 오래 남아요.")
    );
    assert_eq!(opened.binding.body_sha256, record.content_sha256);
    assert_eq!(opened.origin.ip.to_string(), "203.0.113.61");
    assert_eq!(opened.origin.port, Some(52000));
    assert_eq!(
        opened.origin.user_agent.as_deref(),
        Some("46Hz-Windows/1.0.0")
    );
    assert_eq!(
        opened.origin.reported_device_model.as_deref(),
        Some("LENOVO 21AH")
    );
    assert_eq!(opened.origin.reported_os.as_deref(), Some("Windows 11"));
    let server = opened.origin.server.expect("the arrival address");
    assert_eq!(
        (server.ip.to_string(), server.port),
        ("2001:db8::46".to_owned(), Some(8443))
    );

    // Odd device headers are dropped, never repaired; the comment is stored.
    let res = app
        .post(&comment_path(&letter))
        .user(&writer)
        .ip("203.0.113.61")
        .header("x-hz-device-model", "mail someone@example.com")
        .header("x-hz-device-os", "http://example.com/os")
        .json(&serde_json::json!({ "content": "둘째 댓글이에요." }))
        .send()
        .await;
    res.assert_status(201);
    let second = res.json()["id"].as_str().unwrap().to_owned();
    let record = the_record(&app, OriginTargetType::Comment, &second).await;
    assert_eq!(record.os_family, None);
    let opened = open(record.sealed.as_deref().unwrap(), &keys);
    assert_eq!(opened.origin.reported_device_model, None);
    assert_eq!(opened.origin.reported_os, None);
    assert_eq!(
        opened.origin.server, None,
        "behind the proxy without its server headers: unknown, not the loopback socket"
    );

    // The UDP origin probe is gone: an old client's probe id is ignored, and
    // nothing of it reaches the seal.
    let res = app
        .post(&comment_path(&letter))
        .user(&writer)
        .json(&serde_json::json!({ "content": "셋째예요.", "originProbeId": 7 }))
        .send()
        .await;
    res.assert_status(201);
    let third = res.json()["id"].as_str().unwrap().to_owned();
    let record = the_record(&app, OriginTargetType::Comment, &third).await;
    assert_eq!(record.seal_state, SealState::Sealed);
    let json = open(record.sealed.as_deref().unwrap(), &keys)
        .to_json()
        .unwrap();
    let json = String::from_utf8_lossy(&json);
    assert!(!json.contains("udpProbe"), "{json}");
    app.close().await;
}

// ── `hz-server origin stats` ──

#[tokio::test]
async fn origin_stats_report_counts_and_keys_without_any_record_content() {
    use hz_server::origin_cli::{self, OriginArgs};

    // Key files as an operator keeps them: the server's signing key and the
    // representative's public key.
    let dir = tempfile::tempdir().unwrap();
    let signing_key = dir.path().join("seal-signer.asc");
    let written = origin::write_signing_key(&signing_key, "stats-test").unwrap();
    let keys = keys();
    let public_key = dir.path().join("representative.asc");
    std::fs::write(&public_key, public_armored(&keys.recipient)).unwrap();

    let seal = Arc::new(
        OriginSeal::load(
            &signing_key,
            std::slice::from_ref(&public_key),
            SystemTime::now(),
        )
        .unwrap(),
    );

    let app = TestApp::builder().seal(seal.clone()).build().await;
    // An admin's edit: the live setting the report must show.
    app.put("/api/v1/admin/settings")
        .admin()
        .json(&serde_json::json!({ "originRetentionMonths": 6 }))
        .send()
        .await
        .assert_status(200);
    let writer = app.onboard().await;
    let responder = app.onboard().await;
    let letter = approved_letter(&app, &writer).await;
    replied(&app, &responder, &letter).await;
    app.post(&comment_path(&letter))
        .user(&writer)
        .header("user-agent", "SecretAgent/9.9")
        .json(&serde_json::json!({ "content": "이 문장이 오래 남아요." }))
        .send()
        .await
        .assert_status(201);

    let mut config = (*app.state.config).clone();
    config.seal_signing_key = Some(signing_key.clone());
    config.seal_public_keys = vec![public_key.clone()];
    let report = origin_cli::report(&config, app.state.storage.clone(), app.now())
        .await
        .unwrap();
    assert_eq!(report.retention_months, 6, "the live setting");
    let count = |state: &str| {
        let row = report
            .counts
            .iter()
            .find(|c| c.seal_state.as_str() == state)
            .unwrap();
        (row.last_24_hours, row.last_30_days, row.all_time)
    };
    assert_eq!(count("SEALED"), (3, 3, 3), "letter, reply and comment");
    assert_eq!(count("FAILED"), (0, 0, 0));
    assert_eq!(count("NO_KEY"), (0, 0, 0));
    assert_eq!(report.counts.len(), 4);
    assert_eq!(report.newest_failed_at, None);
    let keys_report = report.seal.clone().expect("the configured keys");
    assert_eq!(keys_report.signer_fingerprint, written.fingerprint);
    assert_eq!(keys_report.recipients.len(), 1);
    assert_eq!(
        keys_report.recipients[0].fingerprint,
        keys.recipient_fingerprint
    );
    assert_eq!(keys_report.recipients[0].expires_at, None);
    assert!(!keys_report.recipients[0].expires_soon);
    assert_eq!(report.seal_error, None);

    // Nothing of a record: no id, no user, no address, no sealed text.
    let json = serde_json::to_string(&report).unwrap();
    let text = report.to_text();
    for hidden in [
        letter.as_str(),
        writer.id.as_str(),
        responder.id.as_str(),
        "127.0.0.1",
        "SecretAgent",
        "BEGIN 46HZ SEALED",
    ] {
        assert!(!json.contains(hidden) && !text.contains(hidden), "{hidden}");
    }

    // A later look: outside both windows, still stored.
    let later = origin_cli::report(
        &config,
        app.state.storage.clone(),
        app.now() + chrono::Duration::days(31),
    )
    .await
    .unwrap();
    let sealed = later
        .counts
        .iter()
        .find(|c| c.seal_state == SealState::Sealed)
        .unwrap();
    assert_eq!(
        (sealed.last_24_hours, sealed.last_30_days, sealed.all_time),
        (0, 0, 3)
    );

    // Keys that cannot be loaded are reported, and the counts still come.
    let mut broken = config.clone();
    broken.seal_public_keys = vec![dir.path().join("missing.asc")];
    let report = origin_cli::report(&broken, app.state.storage.clone(), app.now())
        .await
        .unwrap();
    assert!(report.seal.is_none());
    assert!(
        report
            .seal_error
            .as_deref()
            .unwrap()
            .contains("missing.asc"),
        "{:?}",
        report.seal_error
    );
    assert_eq!(report.counts.len(), 4);
    // No keys configured at all.
    let mut none = config.clone();
    none.seal_signing_key = None;
    none.seal_public_keys = Vec::new();
    let report = origin_cli::report(&none, app.state.storage.clone(), app.now())
        .await
        .unwrap();
    assert!(report.seal.is_none() && report.seal_error.is_none());
    app.close().await;

    // The command itself: it reads the server's embedded database as it is,
    // and never creates or migrates one.
    let database = dir.path().join("46hz.db");
    let mut cli = hz_server::ServerConfig::for_tests(hz_storage::StorageConfig::Embedded {
        path: database.clone(),
    });
    let args = OriginArgs {
        env_file: None,
        json: true,
    };
    let refused = origin_cli::run(&cli, &args).await.unwrap_err();
    assert!(refused.contains("no database"), "{refused}");
    assert!(!database.exists(), "a missing database is not created");
    hz_storage::connect(&cli.storage)
        .await
        .unwrap()
        .close()
        .await;
    let output = origin_cli::run(&cli, &args).await.unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(parsed["retentionMonths"], 3);
    assert_eq!(parsed["counts"].as_array().unwrap().len(), 4);
    assert_eq!(parsed["counts"][0]["sealState"], "SEALED");
    assert_eq!(parsed["counts"][0]["allTime"], 0);
    assert!(parsed["newestFailedAt"].is_null() && parsed["seal"].is_null());
    assert!(parsed["sealError"].is_null());
    assert_eq!(parsed["pendingMasking"]["total"], 0);
    assert!(parsed["generatedAt"].as_str().unwrap().ends_with('Z'));
    let mut keys_of: Vec<&str> = parsed
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys_of.sort_unstable();
    assert_eq!(
        keys_of,
        [
            "counts",
            "generatedAt",
            "newestFailedAt",
            "pendingMasking",
            "retentionMonths",
            "seal",
            "sealError"
        ]
    );
    cli.seal_signing_key = Some(signing_key);
    cli.seal_public_keys = vec![public_key];
    let text = origin_cli::run(
        &cli,
        &OriginArgs {
            env_file: None,
            json: false,
        },
    )
    .await
    .unwrap();
    assert!(
        text.contains(&format!("signed with: {}", written.fingerprint)),
        "{text}"
    );
    assert!(
        text.contains(&format!("sealed to:   {}", keys.recipient_fingerprint)),
        "{text}"
    );
}

/// The offline ASN table serves the /diagnosis self-echo only (schema 15): a
/// loaded table changes nothing that is stored, shown to staff or shown in
/// "my records", while /diagnosis shows the network live and follows the file
/// on disk without a restart.
#[tokio::test]
async fn asn_table_serves_only_diagnosis_and_hot_reloads() {
    let dir = tempfile::tempdir().unwrap();
    let tsv_path = dir.path().join("ip2asn-combined.tsv");
    std::fs::write(
        &tsv_path,
        "203.0.113.0\t203.0.113.255\t4766\tKR\tKIXS-AS-KR\n\
         0.0.0.0\t0.255.255.255\t0\tNone\tNot routed\n",
    )
    .unwrap();

    let tsv_for_cfg = tsv_path.clone();
    let app = TestApp::builder()
        .config(move |c| c.asn_data_path = tsv_for_cfg)
        .build()
        .await;
    async fn diagnosis_origin(app: &TestApp) -> serde_json::Value {
        let res = app.get("/api/v1/diagnosis").ip("203.0.113.10").send().await;
        res.assert_status(200);
        res.json()["origin"].clone()
    }

    let shown = diagnosis_origin(&app).await;
    assert_eq!(shown["asn"], 4766, "{shown}");
    assert_eq!(shown["asnName"], "KIXS-AS-KR", "{shown}");

    let dash = app
        .get("/api/v1/admin/dashboard")
        .admin()
        .send()
        .await
        .assert_status(200)
        .json();
    assert!(dash.get("asnTableUpdatedAt").is_none(), "{dash}");

    let writer = app.onboard().await;
    let draft = preview(&app, &writer, LETTER).await;
    let letter_id = draft["id"].as_str().unwrap().to_owned();
    let processed_text = draft["processedText"].as_str().unwrap().to_owned();
    app.post("/api/v1/letters")
        .user(&writer)
        .ip("203.0.113.10")
        .json(&serde_json::json!({
            "letterId": letter_id,
            "processedText": processed_text,
        }))
        .send()
        .await
        .assert_status(200);
    // The record exists and keeps only its coarse columns.
    let rec = the_record(&app, OriginTargetType::Letter, &letter_id).await;
    assert_eq!(rec.target_id, letter_id);

    let users = app
        .get("/api/v1/admin/users")
        .admin()
        .send()
        .await
        .assert_status(200)
        .json();
    let u = users["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == writer.id)
        .unwrap();
    let latest = &u["latestOrigin"];
    assert!(latest.is_object(), "{u}");
    for absent in ["asn", "asnName", "countryCode"] {
        assert!(latest.get(absent).is_none(), "{absent}: {latest}");
    }
    let records = app
        .get("/api/v1/session/records")
        .user(&writer)
        .send()
        .await
        .assert_status(200)
        .text();
    assert!(!records.contains("\"asn"), "{records}");
    assert!(!records.contains("KIXS-AS-KR") && !records.contains("4766"));

    // Hot-reload after replacing the TSV file on disk (no restart).
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(
        &tsv_path,
        "203.0.113.0\t203.0.113.255\t9318\tKR\tSKB-ASN-UPDATED\n",
    )
    .unwrap();
    let shown = diagnosis_origin(&app).await;
    assert_eq!(shown["asn"], 9318, "{shown}");
    assert_eq!(shown["asnName"], "SKB-ASN-UPDATED", "{shown}");

    // Deleting the file clears the table: /diagnosis shows an unknown
    // network and submissions go on.
    std::fs::remove_file(&tsv_path).unwrap();
    let shown = diagnosis_origin(&app).await;
    assert!(
        shown["asn"].is_null() && shown["asnName"].is_null(),
        "{shown}"
    );
    let draft2 = preview(
        &app,
        &writer,
        "Second letter, sent while the ASN table file is missing.",
    )
    .await;
    let letter2_id = draft2["id"].as_str().unwrap().to_owned();
    let processed2 = draft2["processedText"].as_str().unwrap().to_owned();
    app.post("/api/v1/letters")
        .user(&writer)
        .ip("203.0.113.10")
        .json(&serde_json::json!({
            "letterId": letter2_id,
            "processedText": processed2,
        }))
        .send()
        .await
        .assert_status(200);
    the_record(&app, OriginTargetType::Letter, &letter2_id).await;

    app.close().await;
}
#[test]
fn an_expired_representative_key_does_not_stop_a_restart() {
    // The key expired while the server ran (sealing went on, as it must);
    // the next start (a reboot, a crash restart) uses it again and logs an
    // error instead of refusing to start until the representative is reached.
    let dir = tempfile::TempDir::new().unwrap();
    let signing_key = dir.path().join("seal-signer.asc");
    let written = origin::write_signing_key(&signing_key, "test").unwrap();
    let expired = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hz-seal/tests/fixtures/expired-primary.asc");
    let mut config = hz_server::config::ServerConfig::from_lookup(|key| {
        (key == "HZ_ENV").then(|| "development".to_owned())
    })
    .unwrap();
    config.seal_signing_key = Some(signing_key.clone());
    config.seal_public_keys = vec![expired.clone()];

    let seal = hz_server::serve::load_seal(&config)
        .unwrap()
        .expect("the configured keys");
    let now = SystemTime::now();
    assert_eq!(seal.signer_fingerprint(), written.fingerprint);
    assert!(seal.keys().recipients().all(|r| r.is_expired(now)));
    // Loading made a trial seal to it, so sealing works (hz-unseal opens it).
    assert_eq!(seal.log_key_expiry(now), 1);
    assert!(
        SealKeys::load(&[&expired], now).is_err(),
        "key-check stays strict"
    );
}

#[test]
fn a_classical_representative_key_refuses_the_start() {
    // The seal takes post-quantum keys only: a classical key (or a pair with
    // one) stops the start, `service install` and every report on the keys.
    let dir = tempfile::TempDir::new().unwrap();
    let signing_key = dir.path().join("seal-signer.asc");
    origin::write_signing_key(&signing_key, "test").unwrap();
    let classical = dir.path().join("classical.asc");
    std::fs::write(&classical, classical_representative_public()).unwrap();
    let good =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../hz-seal/tests/fixtures/good.asc");
    let mut config = hz_server::config::ServerConfig::from_lookup(|key| {
        (key == "HZ_ENV").then(|| "development".to_owned())
    })
    .unwrap();
    config.seal_signing_key = Some(signing_key.clone());
    for keys in [
        vec![classical.clone()],
        vec![good.clone(), classical.clone()],
    ] {
        config.seal_public_keys = keys;
        let error = hz_server::serve::load_seal(&config).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("classical"), "{text}");
        assert!(
            OriginSeal::load_new(&signing_key, &config.seal_public_keys, SystemTime::now())
                .is_err()
        );
    }
    // The post-quantum fixture alone loads, and what it seals is post-quantum.
    config.seal_public_keys = vec![good];
    let seal = hz_server::serve::load_seal(&config).unwrap().unwrap();
    let sealed = seal
        .keys()
        .seal(
            &SealedOrigin::sample(chrono::Utc::now()),
            &SealSigner::load(&signing_key).unwrap(),
        )
        .unwrap();
    assert_post_quantum(&sealed);
}
