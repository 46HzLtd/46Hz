//! Integration tests for `GET /api/v1/diagnosis`, `/diagnosis/ping`, and
//! `/diagnosis/stream`: self-echo accuracy, trusted-proxy boundaries, strict
//! connection parsing, `Cache-Control: no-store`, zero persistence, signed-in
//! mailbox summaries, SSE stream cap and rate limits. The UDP origin probe is
//! gone: no `udpProbe` in the answer.

mod flow;

use std::sync::Arc;
use std::time::SystemTime;

use chrono::Duration;
use flow::*;
use hz_core::StaffRole;
use hz_core::crypto::hash_session_token;
use hz_seal::{MAX_USER_AGENT_BYTES, SealKeys, SealSigner};
use hz_server::api::rfc3339;
use hz_server::client_ip::ClientIpPolicy;
use hz_server::config::ClientIpMode;
use hz_server::origin::OriginSeal;
use hz_server::testing::TestApp;
use serde_json::json;

const DIAGNOSIS: &str = "/api/v1/diagnosis";
const PING: &str = "/api/v1/diagnosis/ping";
const STREAM: &str = "/api/v1/diagnosis/stream";

fn test_seal() -> Arc<OriginSeal> {
    let recipient =
        representative_key("46Hz representative (diagnosis test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let generated = SealSigner::generate("diagnosis-test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Arc::new(OriginSeal::new(seal_keys, signer).unwrap())
}

#[tokio::test]
async fn direct_peer_echoes_socket_addresses_and_ignores_spoofed_headers() {
    let app = TestApp::builder()
        .config(|c| c.client_ip = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor))
        .build()
        .await;

    let res = app
        .get(DIAGNOSIS)
        .peer("203.0.113.70:40999".parse().unwrap())
        .local(Some("198.51.100.10:8080".parse().unwrap()))
        .header("x-forwarded-for", "6.6.6.6")
        .header("x-hz-client-port", "1")
        .header("x-hz-server-ip", "6.6.6.7")
        .header("x-hz-server-port", "2")
        .header("x-hz-http-proto", "HTTP/3.0")
        .header("x-hz-tls-version", "tls1.3")
        .header("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256")
        .header("x-hz-tls-ech", "true")
        .header("x-hz-tls-group", "X25519MLKEM768")
        .send()
        .await;
    res.assert_status(200);
    assert_eq!(res.header("cache-control"), Some("no-store"));

    let body = res.json();
    assert_eq!(body["serverTime"], rfc3339(app.now()));
    assert_eq!(
        body["origin"],
        json!({
            "ip": "203.0.113.70",
            "port": 40999,
            "ipFamily": "IPV4",
            "viaProxy": false,
            "userAgent": null,
            "reportedDeviceModel": null,
            "reportedOs": null,
            "serverIp": "198.51.100.10",
            "serverPort": 8080,
            "osFamily": null,
            "asn": null,
            "asnName": null,
            "client": "other",
        })
    );
    assert_eq!(
        body["connection"],
        json!({
            "httpVersion": "HTTP/1.1",
            "tlsVersion": null,
            "tlsCipherSuite": null,
            "echAccepted": null,
            "secure": false,
        })
    );
    assert!(body["connection"].get("tlsGroup").is_none());
    assert_eq!(
        body["seal"],
        json!({ "keysConfigured": false, "addressKnown": true })
    );
    assert!(
        body.get("udpProbe").is_none(),
        "the UDP origin probe is gone"
    );
    assert!(body.get("mailbox").is_none());

    let v6 = app
        .get(DIAGNOSIS)
        .peer("[2001:db8::55]:41000".parse().unwrap())
        .local(Some("[2001:db8::1]:443".parse().unwrap()))
        .send()
        .await;
    v6.assert_status(200);
    assert_eq!(v6.json()["origin"]["ip"], "2001:db8::55");
    assert_eq!(v6.json()["origin"]["ipFamily"], "IPV6");

    app.close().await;
}

#[tokio::test]
async fn trusted_proxy_echoes_forwarded_origin_server_and_asn() {
    let asn_dir = tempfile::tempdir().unwrap();
    let asn_path = asn_dir.path().join("ip2asn-combined.tsv");
    std::fs::write(
        &asn_path,
        "203.0.113.0\t203.0.113.255\t4766\tKR\tKIXS-AS-KR\n\
         2001:db8:1::\t2001:db8:1::ffff\t64500\tUS\tTEST-V6\n",
    )
    .unwrap();

    let app = TestApp::builder()
        .config(move |c| {
            c.client_ip = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor);
            c.asn_data_path = asn_path;
        })
        .build()
        .await;

    let res = app
        .get(DIAGNOSIS)
        .header("x-forwarded-for", "6.6.6.6, 203.0.113.7")
        .header("x-hz-client-port", "61000")
        .header("x-hz-server-ip", "198.51.100.1")
        .header("x-hz-server-port", "443")
        .header(
            "user-agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0",
        )
        .send()
        .await;
    res.assert_status(200);
    let body = res.json();
    assert_eq!(
        body["origin"],
        json!({
            "ip": "203.0.113.7",
            "port": 61000,
            "ipFamily": "IPV4",
            "viaProxy": true,
            "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0",
            "reportedDeviceModel": null,
            "reportedOs": null,
            "serverIp": "198.51.100.1",
            "serverPort": 443,
            "osFamily": "windows",
            "asn": 4766,
            "asnName": "KIXS-AS-KR",
            "client": "web",
        })
    );

    let v6 = app
        .get(DIAGNOSIS)
        .header("x-forwarded-for", "2001:db8:1::9")
        .send()
        .await;
    v6.assert_status(200);
    let v6_origin = &v6.json()["origin"];
    assert_eq!(v6_origin["ip"], "2001:db8:1::9");
    assert_eq!(v6_origin["ipFamily"], "IPV6");
    assert_eq!(v6_origin["viaProxy"], true);
    assert_eq!(v6_origin["port"], json!(null));
    assert_eq!(v6_origin["serverIp"], json!(null));
    assert_eq!(v6_origin["serverPort"], json!(null));
    assert_eq!(v6_origin["asn"], 64500);
    assert_eq!(v6_origin["asnName"], "TEST-V6");

    app.close().await;
}

#[tokio::test]
async fn user_agent_cleaning_truncation_device_headers_and_seal_state() {
    let app = TestApp::builder().seal(test_seal()).build().await;

    let long_ua = format!("  \tMozilla/5.0 {}  ", "A".repeat(600));
    let native = app
        .get(DIAGNOSIS)
        .ip(&app.next_ip())
        .header("user-agent", &long_ua)
        .header("x-hz-device-model", "samsung SM-S918N")
        .header("x-hz-device-os", "Android 14")
        .header("x-hz-client", "maui")
        .send()
        .await;
    native.assert_status(200);
    let native_json = native.json();
    let echoed_ua = native_json["origin"]["userAgent"].as_str().unwrap();
    assert_eq!(echoed_ua.len(), MAX_USER_AGENT_BYTES);
    assert!(!echoed_ua.contains('\t'));
    assert!(echoed_ua.starts_with("Mozilla/5.0 "));
    assert_eq!(
        native_json["origin"]["reportedDeviceModel"],
        "samsung SM-S918N"
    );
    assert_eq!(native_json["origin"]["reportedOs"], "Android 14");
    assert_eq!(native_json["origin"]["osFamily"], "android");
    assert_eq!(native_json["origin"]["client"], "maui");
    assert_eq!(native_json["seal"]["keysConfigured"], true);

    // Client hints take precedence over native headers.
    let hinted = app
        .get(DIAGNOSIS)
        .ip(&app.next_ip())
        .header("sec-ch-ua-model", "\"Pixel 8\"")
        .header("sec-ch-ua-platform", "\"Windows\"")
        .header("sec-ch-ua-platform-version", "\"15.0.0\"")
        .header("x-hz-device-model", "ignored-model")
        .header("x-hz-device-os", "Android 14")
        .send()
        .await;
    hinted.assert_status(200);
    let hinted_origin = &hinted.json()["origin"];
    assert_eq!(hinted_origin["reportedDeviceModel"], "Pixel 8");
    assert_eq!(hinted_origin["reportedOs"], "Windows 11");
    assert_eq!(hinted_origin["osFamily"], "windows");

    // Invalid reported values are dropped cleanly.
    let bad = app
        .get(DIAGNOSIS)
        .ip(&app.next_ip())
        .header("x-hz-device-model", "user@example.com")
        .header("x-hz-device-os", &"x".repeat(65))
        .send()
        .await;
    bad.assert_status(200);
    assert!(bad.json()["origin"]["reportedDeviceModel"].is_null());
    assert!(bad.json()["origin"]["reportedOs"].is_null());

    app.close().await;
}

#[tokio::test]
async fn ping_and_all_diagnosis_routes_return_no_store() {
    let app = TestApp::new().await;

    let diag = app.get(DIAGNOSIS).ip(&app.next_ip()).send().await;
    diag.assert_status(200);
    assert_eq!(diag.header("cache-control"), Some("no-store"));

    let ping = app.get(PING).send().await;
    ping.assert_status(200);
    assert_eq!(ping.header("cache-control"), Some("no-store"));
    assert_eq!(ping.json(), json!({ "serverTime": rfc3339(app.now()) }));

    let stream = app.get(STREAM).ip(&app.next_ip()).stream().await;
    assert_eq!(stream.status, 200);
    assert_eq!(
        stream
            .headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    drop(stream);

    app.close().await;
}

#[tokio::test]
async fn diagnosis_stores_no_origin_or_audit_rows() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let admin_token = app.admin_token();
        let before_origins = app.storage().origin_stats(app.now()).await.unwrap();
        let before_records = app.storage().user_records(&user.id, 50).await.unwrap();
        let before_access = app
            .storage()
            .list_staff_access_logs(Default::default())
            .await
            .unwrap()
            .total_count;
        let before_mod = app
            .storage()
            .list_moderation_events(Default::default())
            .await
            .unwrap()
            .len();

        app.get(DIAGNOSIS)
            .ip(&app.next_ip())
            .send()
            .await
            .assert_status(200);
        app.get(DIAGNOSIS)
            .ip(&app.next_ip())
            .user(&user)
            .send()
            .await
            .assert_status(200);
        app.get(DIAGNOSIS)
            .ip(&app.next_ip())
            .staff(&admin_token)
            .send()
            .await
            .assert_status(200);
        app.get(PING).send().await.assert_status(200);
        let stream = app.get(STREAM).ip(&app.next_ip()).stream().await;
        assert_eq!(stream.status, 200);
        drop(stream);

        assert_eq!(
            app.storage().origin_stats(app.now()).await.unwrap(),
            before_origins
        );
        assert_eq!(
            app.storage().user_records(&user.id, 50).await.unwrap(),
            before_records
        );
        assert_eq!(
            app.storage()
                .list_staff_access_logs(Default::default())
                .await
                .unwrap()
                .total_count,
            before_access
        );
        assert_eq!(
            app.storage()
                .list_moderation_events(Default::default())
                .await
                .unwrap()
                .len(),
            before_mod
        );

        app.close().await;
    }
}

#[tokio::test]
async fn signed_in_mailbox_returns_sessions_counts_and_serves_suspended_users() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;

        // Recover a second session on another client type at a later timestamp.
        app.advance(Duration::minutes(5));
        let recovered = app
            .post("/api/v1/session/recover")
            .ip(&app.next_ip())
            .header("x-hz-client", "winui")
            .json(&json!({ "migrationCode": writer.migration_code }))
            .send()
            .await;
        recovered.assert_status(200);
        let second_token = recovered.json()["sessionToken"]
            .as_str()
            .unwrap()
            .to_owned();

        // Writer: 1 approved letter + 1 draft + 1 comment; Responder: 1 reply.
        let letter_id = approved_letter(&app, &writer).await;
        let _draft = preview(&app, &writer, &format!("{LETTER} Unfinished draft.")).await;
        replied(&app, &responder, &letter_id).await;
        app.post(&format!("/api/v1/letters/{letter_id}/comments"))
            .user(&writer)
            .json(&json!({ "content": "이 문장이 오래 남아요." }))
            .send()
            .await
            .assert_status(201);

        let res = app
            .get(DIAGNOSIS)
            .ip(&app.next_ip())
            .user(&writer)
            .header("x-hz-client", "winui")
            .send()
            .await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["origin"]["client"], "winui");
        assert_eq!(
            body["mailbox"]["counts"],
            json!({ "letters": 2, "replies": 0, "comments": 1 })
        );

        let sessions = body["mailbox"]["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 2);
        let cookie_secs = app.state.settings().cookie_max_age_seconds();
        assert_eq!(sessions[0]["client"], "winui");
        assert_eq!(sessions[0]["current"], false);
        assert_eq!(sessions[1]["client"], "maui");
        assert_eq!(sessions[1]["current"], true);
        let expected_expiry = rfc3339(app.now() + Duration::seconds(cookie_secs));
        assert_eq!(sessions[0]["expiresAt"], expected_expiry);
        assert_eq!(sessions[1]["expiresAt"], expected_expiry);

        // No token hash, user id, or secret leaks in the response text.
        let text = res.text();
        let writer_hash = hash_session_token(&writer.token);
        let second_hash = hash_session_token(&second_token);
        for hidden in [
            writer.id.as_str(),
            writer.token.as_str(),
            second_token.as_str(),
            writer.migration_code.as_str(),
            writer_hash.as_str(),
            second_hash.as_str(),
            "tokenHash",
            "userId",
        ] {
            assert!(!text.contains(hidden), "{hidden} leaked in {text}");
        }

        // Cookie auth with the second session flips `current`.
        let cookie_res = app
            .get(DIAGNOSIS)
            .ip(&app.next_ip())
            .cookie(&format!("46hz_session={second_token}"))
            .send()
            .await;
        cookie_res.assert_status(200);
        let cookie_sessions = cookie_res.json()["mailbox"]["sessions"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(cookie_sessions[0]["current"], true);
        assert_eq!(cookie_sessions[1]["current"], false);

        // Responder's own counts.
        let resp_res = app
            .get(DIAGNOSIS)
            .ip(&app.next_ip())
            .user(&responder)
            .send()
            .await;
        resp_res.assert_status(200);
        assert_eq!(
            resp_res.json()["mailbox"]["counts"],
            json!({ "letters": 0, "replies": 1, "comments": 0 })
        );

        // Suspended users are still served their mailbox summary.
        app.storage()
            .suspend_user(
                &writer.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        let suspended = app
            .get(DIAGNOSIS)
            .ip(&app.next_ip())
            .user(&writer)
            .send()
            .await;
        suspended.assert_status(200);
        assert_eq!(
            suspended.json()["mailbox"]["counts"],
            json!({ "letters": 2, "replies": 0, "comments": 1 })
        );

        // Invalid session cookie still succeeds as anonymous and clears cookie.
        let invalid = app
            .get(DIAGNOSIS)
            .ip(&app.next_ip())
            .cookie("46hz_session=not-a-valid-token")
            .send()
            .await;
        invalid.assert_status(200);
        assert!(invalid.json().get("mailbox").is_none());
        assert_eq!(invalid.cookie_value("46hz_session").as_deref(), Some(""));

        // Staff token alone has no user mailbox.
        let admin = app.get(DIAGNOSIS).ip(&app.next_ip()).admin().send().await;
        admin.assert_status(200);
        assert!(admin.json().get("mailbox").is_none());

        app.close().await;
    }
}

#[tokio::test]
async fn connection_headers_require_trusted_proxy_and_strict_formats() {
    let app = TestApp::builder()
        .config(|c| c.client_ip = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor))
        .build()
        .await;

    let caddy = app
        .get(DIAGNOSIS)
        .ip(&app.next_ip())
        .header("x-hz-http-proto", "HTTP/3.0")
        .header("x-hz-tls-version", "tls1.3")
        .header("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256")
        .header("x-hz-tls-ech", "true")
        .header("x-hz-tls-group", "X25519MLKEM768")
        .send()
        .await;
    caddy.assert_status(200);
    assert_eq!(
        caddy.json()["connection"],
        json!({
            "httpVersion": "HTTP/3",
            "tlsVersion": "TLS 1.3",
            "tlsCipherSuite": "TLS_AES_128_GCM_SHA256",
            "tlsGroup": "X25519MLKEM768",
            "echAccepted": true,
            "secure": true,
        })
    );

    let nginx = app
        .get(DIAGNOSIS)
        .ip(&app.next_ip())
        .header("x-hz-http-proto", "h2")
        .header("x-hz-tls-version", "TLSv1.2")
        .header("x-hz-tls-cipher", "ECDHE-RSA-AES128-GCM-SHA256")
        .send()
        .await;
    nginx.assert_status(200);
    assert_eq!(
        nginx.json()["connection"],
        json!({
            "httpVersion": "HTTP/2",
            "tlsVersion": "TLS 1.2",
            "tlsCipherSuite": "ECDHE-RSA-AES128-GCM-SHA256",
            "echAccepted": null,
            "secure": true,
        })
    );

    // Unexpanded Caddy placeholders or bad values become null (with axum HTTP version fallback).
    let literal = app
        .get(DIAGNOSIS)
        .ip(&app.next_ip())
        .header("x-hz-http-proto", "{http.request.proto}")
        .header("x-hz-tls-version", "{http.request.tls.version}")
        .header("x-hz-tls-cipher", "{http.request.tls.cipher_suite}")
        .header("x-hz-tls-ech", "{http.request.tls.ech}")
        .header("x-hz-tls-group", "{hz.tls.group}")
        .send()
        .await;
    literal.assert_status(200);
    assert_eq!(
        literal.json()["connection"],
        json!({
            "httpVersion": "HTTP/1.1",
            "tlsVersion": null,
            "tlsCipherSuite": null,
            "echAccepted": null,
            "secure": null,
        })
    );

    // Untrusted peer cannot supply any of those headers.
    let untrusted = app
        .get(DIAGNOSIS)
        .peer("203.0.113.50:40123".parse().unwrap())
        .header("x-forwarded-for", "6.6.6.6")
        .header("x-hz-http-proto", "HTTP/3.0")
        .header("x-hz-tls-version", "tls1.3")
        .header("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256")
        .header("x-hz-tls-ech", "true")
        .header("x-hz-tls-group", "X25519MLKEM768")
        .send()
        .await;
    untrusted.assert_status(200);
    assert_eq!(
        untrusted.json()["connection"],
        json!({
            "httpVersion": "HTTP/1.1",
            "tlsVersion": null,
            "tlsCipherSuite": null,
            "echAccepted": null,
            "secure": false,
        })
    );

    app.close().await;
}

#[tokio::test]
async fn the_key_exchange_group_is_echoed_only_from_a_configured_trusted_proxy_header() {
    let app = TestApp::builder()
        .config(|c| c.client_ip = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor))
        .build()
        .await;
    let group =
        |res: &hz_server::testing::TestResponse| res.json()["connection"].get("tlsGroup").cloned();

    for (value, expected) in [
        ("X25519MLKEM768", Some(json!("X25519MLKEM768"))),
        (" SecP256r1MLKEM768 ", Some(json!("SecP256r1MLKEM768"))),
        ("X25519", Some(json!("X25519"))),
        ("CurveP256", Some(json!("CurveP256"))),
        // Not a group name: absent, never echoed as sent.
        ("{hz.tls.group}", None),
        ("CurveID(4588)", None),
        ("X25519 MLKEM768", None),
        ("<script>", None),
        ("", None),
    ] {
        let res = app
            .get(DIAGNOSIS)
            .ip(&app.next_ip())
            .header("x-hz-tls-group", value)
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(group(&res), expected, "{value:?}");
    }

    // A visitor that reaches the server directly cannot supply it.
    let direct = app
        .get(DIAGNOSIS)
        .peer("203.0.113.51:40124".parse().unwrap())
        .header("x-forwarded-for", "6.6.6.6")
        .header("x-hz-tls-group", "X25519MLKEM768")
        .send()
        .await;
    direct.assert_status(200);
    assert_eq!(group(&direct), None);
    app.close().await;

    // Without HZ_TLS_GROUP_HEADER the field is absent even from a trusted proxy.
    let unconfigured = TestApp::builder()
        .config(|c| {
            c.client_ip = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor);
            c.client_ip.tls_group_header = None;
        })
        .build()
        .await;
    let res = unconfigured
        .get(DIAGNOSIS)
        .ip(&unconfigured.next_ip())
        .header("x-hz-tls-group", "X25519MLKEM768")
        .header("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256")
        .send()
        .await;
    res.assert_status(200);
    assert_eq!(group(&res), None);
    assert_eq!(
        res.json()["connection"]["tlsCipherSuite"],
        "TLS_AES_128_GCM_SHA256"
    );
    unconfigured.close().await;
}

#[tokio::test]
async fn diagnosis_stream_emits_events_ends_and_enforces_slot_cap() {
    let app = TestApp::builder()
        .settings(|s| s.sse_max_streams_per_ip = 2)
        .build()
        .await;

    let mut stream = app.get(STREAM).ip("203.0.113.10").stream().await;
    assert_eq!(stream.status, 200);
    assert_eq!(
        stream
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/event-stream")
    );
    assert_eq!(
        stream.next_frame(FRAME_WAIT).await.as_deref(),
        Some(": connected\n\n")
    );
    for expected_seq in 1..=3 {
        let frame = stream.next_event("diagnosis", FRAME_WAIT).await.unwrap();
        let data = frame
            .strip_prefix("event: diagnosis\ndata: ")
            .and_then(|f| f.strip_suffix("\n\n"))
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(data).unwrap();
        assert_eq!(payload["sequence"], expected_seq);
        assert_eq!(payload["at"], rfc3339(app.now()));
    }
    assert!(stream.next_frame(FRAME_WAIT).await.is_none());
    drop(stream);

    // Concurrency cap is per `diagnosis:<ip>` key and does not block `/events/stream`.
    let user = app.onboard().await;
    let s1 = app.get(STREAM).ip("203.0.113.11").stream().await;
    let s2 = app.get(STREAM).ip("203.0.113.11").stream().await;
    assert_eq!((s1.status.as_u16(), s2.status.as_u16()), (200, 200));

    let refused = app.get(STREAM).ip("203.0.113.11").send().await;
    refused.assert_error(429, "RATE_LIMITED");
    assert!(refused.header("retry-after").is_some());

    let user_stream = app
        .get("/api/v1/events/stream")
        .user(&user)
        .ip("203.0.113.11")
        .stream()
        .await;
    assert_eq!(user_stream.status, 200);
    drop(user_stream);

    // Dropping one diagnosis stream frees its slot.
    drop(s1);
    let s3 = app.get(STREAM).ip("203.0.113.11").stream().await;
    assert_eq!(s3.status, 200);
    drop((s2, s3));

    app.close().await;
}

#[tokio::test]
async fn diagnosis_rate_limits_per_client_while_ping_is_unthrottled() {
    let app = TestApp::builder()
        .settings(|s| s.write_letter_max_requests = 2)
        .build()
        .await;

    for _ in 0..2 {
        app.get(DIAGNOSIS)
            .ip("203.0.113.20")
            .send()
            .await
            .assert_status(200);
    }
    let limited = app.get(DIAGNOSIS).ip("203.0.113.20").send().await;
    limited.assert_error(429, "RATE_LIMITED");
    assert!(limited.header("retry-after").is_some());

    // Another client IP and `/diagnosis/ping` stay unblocked.
    app.get(DIAGNOSIS)
        .ip("203.0.113.21")
        .send()
        .await
        .assert_status(200);
    app.get(PING)
        .ip("203.0.113.20")
        .send()
        .await
        .assert_status(200);

    app.close().await;
}
