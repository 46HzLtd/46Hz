//! Health, public config, security headers, CORS, the CSRF origin guard,
//! JSON 404s, the static web resolver, SSE routes, the healthcheck probe
//! against a real socket, `serve::run` with graceful shutdown and the CLI.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use hz_core::events::{HzEvent, LeaseUpdated, ModerationAlert, ReplyDelivered};
use hz_core::{MatchStatus, RiskLevel, StaffRole};
use hz_server::ServerConfig;
use hz_server::ai_fallback::HoldForReviewAi;
use hz_server::security::{API_CSP, HTML_CSP, page_csp};
use hz_server::testing::{TestApp, TestResponse, TestUser};
use hz_server::web::{ContentEncoding, MemoryAssets, script_hash, sha256, variant_path};
use hz_storage::StorageConfig;

const FRAME_WAIT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn health_reports_engine_schema_and_server_id() {
    for app in
        TestApp::engines_with(|b| b.config(|c| c.server_id = Some("kr-seoul-1".into()))).await
    {
        let res = app.get("/api/v1/health").send().await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["status"], "ok");
        assert_eq!(body["service"], "46hz-server");
        assert_eq!(body["serverId"], "kr-seoul-1");
        assert_eq!(body["version"], hz_core::BUILD_VERSION);
        assert_eq!(body["dbEngine"], app.engine.as_str());
        assert_eq!(body["schemaVersion"], 27);
        assert!(body["uptimeSeconds"].as_u64().is_some());
        assert_eq!(res.header("cache-control"), Some("no-store"));
        let alias = app.get("/api/health").send().await;
        assert_eq!(alias.json()["service"], "46hz-server");

        // A dead database degrades the report but still answers 200.
        app.sql.close().await;
        let degraded = app.get("/api/v1/health").send().await;
        degraded.assert_status(200);
        let body = degraded.json();
        assert_eq!(body["status"], "degraded");
        assert!(body["schemaVersion"].is_null());
        app.close().await;
    }
}

#[tokio::test]
async fn public_config_mirrors_live_settings() {
    let app = TestApp::new().await;
    let body = app.get("/api/v1/config/public").send().await.json();
    // The factory name is the software's own; no Korean reading is stated until an operator sets one.
    assert_eq!(body["brand"]["name"], "46Hz");
    assert!(body["brand"].get("reading").is_none());
    // The build commit build.rs embedded (tests/build_commit.rs checks it is HEAD), or no member at all.
    // The source address is the workspace's repository, at that commit when there is one.
    let repository = env!("CARGO_PKG_REPOSITORY");
    assert!(
        repository.starts_with("https://github.com/"),
        "{repository}"
    );
    match option_env!("HZ_BUILD_COMMIT_SHORT") {
        Some(commit) => {
            assert_eq!(body["brand"]["commit"], commit);
            assert_eq!(
                body["brand"]["sourceUrl"],
                format!("{repository}/tree/{commit}")
            );
        }
        None => {
            assert!(body["brand"].get("commit").is_none());
            assert_eq!(body["brand"]["sourceUrl"], repository);
        }
    }
    assert_eq!(body["i18n"]["defaultLocale"], "ko_KR");
    assert_eq!(
        body["i18n"]["supportedLocales"],
        serde_json::json!(["ko_KR", "en_US", "zh_CN"])
    );
    assert_eq!(
        body["i18n"]["localeOptions"].as_array().unwrap().len(),
        3,
        "never debug"
    );
    assert_eq!(
        body["theme"]["supportedThemes"],
        serde_json::json!(["system", "light", "dark"])
    );
    assert_eq!(body["resonance"]["defaultMaxReplies"], 7);
    assert_eq!(
        body["resonance"]["harmonicLabels"]
            .as_array()
            .unwrap()
            .len(),
        15
    );
    assert_eq!(body["resonance"]["harmonicLabels"][6], "45.9Hz");
    assert_eq!(body["claiming"]["leaseDurationMinutes"], 15);
    assert_eq!(body["delivery"]["deliveryDelaySeconds"], 0);
    assert_eq!(body["session"]["migrationCodePrefix"], "46HZ-");
    assert_eq!(body["privacy"]["originRetentionMonths"], 3);
    assert_eq!(body["privacy"]["troublingRetentionMonths"], 12);
    assert!(body["privacy"].get("retentionAppealContact").is_none());
    assert_eq!(body["support"]["enableChinaSupportInfo"], false);
    assert_eq!(body["ai"]["enabled"], true);
    assert_eq!(body["validation"]["letterMin"], 40);
    assert_eq!(body["validation"]["replyMax"], 3000);
    assert_eq!(body["validation"]["staffReasonMax"], 800);
    assert!(!body.to_string().contains("aiApiKey"), "no secrets");
    app.set_settings(|s| {
        s.enable_ai = false;
        s.lease_duration_minutes = 20;
        s.origin_retention_months = 6;
        s.troubling_retention_months = 24;
        s.retention_appeal_contact = "  appeal@46hz.example  ".into();
        s.brand_name = "Maeum".into();
        s.brand_reading = "  마음  ".into();
    });
    let live = app.get("/api/v1/config/public").send().await.json();
    // An operator's own name and its Korean reading (trimmed) reach every client.
    assert_eq!(live["brand"]["name"], "Maeum");
    assert_eq!(live["brand"]["reading"], "마음");
    assert_eq!(live["claiming"]["leaseDurationMinutes"], 20);
    assert_eq!(live["privacy"]["originRetentionMonths"], 6);
    assert_eq!(live["privacy"]["troublingRetentionMonths"], 24);
    assert_eq!(
        live["privacy"]["retentionAppealContact"],
        "appeal@46hz.example"
    );
    assert_eq!(
        live["ai"]["writingSparks"], false,
        "sub-features follow the master switch"
    );
    app.close().await;
}

/// The privacy policy (`/privacy`) reads every number and company fact it
/// states from the public config: unpublished facts are absent, published
/// ones trimmed. The UDP origin probe is gone, so nothing states it.
#[tokio::test]
async fn public_config_publishes_the_privacy_policy_facts() {
    let app = TestApp::new().await;
    let body = app.get("/api/v1/config/public").send().await.json();
    let privacy = &body["privacy"];
    for absent in [
        "operatorName",
        "officerName",
        "contact",
        "aiProcessorName",
        "aiProcessingRegion",
        "aiProcessingCountry",
        "policyEffectiveDate",
    ] {
        assert!(privacy.get(absent).is_none(), "{absent} is not published");
    }
    assert_eq!(privacy["staffAccessLogRetentionMonths"], 24);
    assert_eq!(privacy["preservationHoldDays"], 60);
    assert_eq!(privacy["preservationExtensionDays"], 30);
    assert!(privacy.get("udpProbeEnabled").is_none());

    app.set_settings(|s| {
        s.privacy_operator_name = "  46Hz LLC  ".into();
        s.privacy_officer_name = "Representative".into();
        s.privacy_contact = " privacy@46hz.example ".into();
        s.privacy_ai_processor_name = "Example AI Inc. (privacy@ai.example)".into();
        s.privacy_ai_processing_region = "domestic".into();
        s.privacy_policy_effective_date = "2026-12-01".into();
        s.staff_access_log_retention_months = 36;
        s.preservation_hold_days = 45;
    });
    let live = app.get("/api/v1/config/public").send().await.json();
    let privacy = &live["privacy"];
    assert_eq!(privacy["operatorName"], "46Hz LLC");
    assert_eq!(privacy["officerName"], "Representative");
    assert_eq!(privacy["contact"], "privacy@46hz.example");
    assert_eq!(
        privacy["aiProcessorName"],
        "Example AI Inc. (privacy@ai.example)"
    );
    assert_eq!(privacy["aiProcessingRegion"], "DOMESTIC");
    assert!(privacy.get("aiProcessingCountry").is_none());
    assert_eq!(privacy["policyEffectiveDate"], "2026-12-01");
    assert_eq!(privacy["staffAccessLogRetentionMonths"], 36);
    assert_eq!(privacy["preservationHoldDays"], 45);
    app.close().await;
}

/// Saving the privacy-policy facts through the settings studio: trimmed,
/// validated (region choice, calendar date) and audited without their text.
#[tokio::test]
async fn admin_saves_the_privacy_policy_facts() {
    let app = TestApp::new().await;
    let settings = app.get("/api/v1/admin/settings").admin().send().await;
    settings.assert_status(200);
    let body = settings.json();
    assert_eq!(body["factoryDefaults"]["privacyOperatorName"], "");
    assert_eq!(body["factoryDefaults"]["privacyAiProcessingRegion"], "");
    assert_eq!(
        body["bounds"]["privacyContact"],
        serde_json::json!({"min": 0, "max": 200})
    );
    assert_eq!(
        body["bounds"]["privacyPolicyEffectiveDate"],
        serde_json::json!({"min": 0, "max": 10})
    );
    assert!(body["bounds"].get("privacyAiProcessingRegion").is_none());

    for (patch, field, code) in [
        (
            serde_json::json!({"privacyAiProcessingRegion": "abroad"}),
            "privacyAiProcessingRegion",
            "unsupported",
        ),
        (
            serde_json::json!({"privacyPolicyEffectiveDate": "2026-02-30"}),
            "privacyPolicyEffectiveDate",
            "pattern",
        ),
        (
            serde_json::json!({"privacyContact": "a".repeat(201)}),
            "privacyContact",
            "length_0_200",
        ),
    ] {
        let res = app
            .put("/api/v1/admin/settings")
            .admin()
            .json(&patch)
            .send()
            .await;
        res.assert_error(422, "VALIDATION_FAILED");
        assert!(
            res.error_fields()
                .contains(&(field.to_owned(), code.to_owned())),
            "{patch}: {}",
            res.text()
        );
    }

    let saved = app
        .put("/api/v1/admin/settings")
        .admin()
        .json(&serde_json::json!({
            "privacyOperatorName": "  46Hz LLC  ",
            "privacyContact": " privacy@46hz.example ",
            "privacyAiProcessingRegion": "overseas",
            "privacyAiProcessingCountry": " United States ",
            "privacyPolicyEffectiveDate": "2026-12-01"
        }))
        .send()
        .await;
    saved.assert_status(200);
    let saved = saved.json();
    assert_eq!(saved["settings"]["privacyOperatorName"], "46Hz LLC");
    assert_eq!(saved["settings"]["privacyContact"], "privacy@46hz.example");
    assert_eq!(
        saved["settings"]["privacyAiProcessingCountry"],
        "United States"
    );
    let live = app.state.settings();
    assert_eq!(live.privacy_operator_name, "46Hz LLC");
    assert_eq!(live.privacy_ai_processing_region, "overseas");

    let public = app.get("/api/v1/config/public").send().await.json();
    assert_eq!(public["privacy"]["aiProcessingRegion"], "OVERSEAS");
    assert_eq!(public["privacy"]["aiProcessingCountry"], "United States");

    let log = app
        .get("/api/v1/admin/moderation-log?targetType=SYSTEM_SETTINGS&limit=1")
        .admin()
        .send()
        .await
        .json();
    let reason = log["items"][0]["reason"].as_str().unwrap().to_owned();
    assert!(reason.ends_with(", Privacy policy: updated)"), "{reason}");
    assert!(!reason.contains("46Hz LLC") && !reason.contains("privacy@"));
    app.close().await;
}

#[tokio::test]
async fn security_headers_request_ids_and_json_404s() {
    let app = TestApp::new().await;
    let res = app.get("/api/v1/session/me").send().await;
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=(), browsing-topics=()",
        ),
        ("x-permitted-cross-domain-policies", "none"),
        ("content-security-policy", API_CSP),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
        ("vary", "sec-fetch-site"),
    ] {
        assert_eq!(res.header(name), Some(value), "{name}");
    }
    assert!(
        res.header("cross-origin-opener-policy").is_none(),
        "COOP is for documents"
    );
    assert!(
        res.header("strict-transport-security").is_none(),
        "no HSTS over http"
    );
    assert_eq!(res.header("x-request-id").map(str::len), Some(24));
    let https = app
        .get("/api/v1/session/me")
        .header("x-forwarded-proto", "https")
        .header("x-request-id", "client-req-42")
        .send()
        .await;
    assert_eq!(
        https.header("strict-transport-security"),
        Some("max-age=63072000; includeSubDomains; preload")
    );
    assert_eq!(https.header("x-request-id"), Some("client-req-42"));

    let missing = app.get("/api/v1/nope").send().await;
    missing.assert_error(404, "NOT_FOUND");
    assert_eq!(missing.header("content-type"), Some("application/json"));
    app.get("/letters/abc")
        .send()
        .await
        .assert_error(404, "NOT_FOUND");
    app.get("/").send().await.assert_error(404, "NOT_FOUND");
    // Even when a client asks for it, no API response is compressed.
    let asked = app
        .get("/api/v1/session/me")
        .header("accept-encoding", "br, gzip")
        .send()
        .await;
    asked.assert_status(200);
    assert!(asked.header("content-encoding").is_none());
    app.close().await;
}

/// Fetch Metadata resource isolation on `/api/v1/*`: another site (or a
/// sibling subdomain) cannot read the API unless it is a configured CORS
/// origin; the web client (same-origin), links (navigations) and clients that
/// send no `Sec-Fetch-*` (native apps, scripts) are unaffected.
async fn me_with(app: &TestApp, user: &TestUser, pairs: &[(&str, &str)]) -> TestResponse {
    let mut request = app.get("/api/v1/session/me").user_cookie(user);
    for (name, value) in pairs {
        request = request.header(name, value);
    }
    request.send().await
}

#[tokio::test]
async fn fetch_metadata_isolates_the_api() {
    let app = TestApp::builder()
        .config(|c| c.cors_origins = vec!["http://localhost:3000".into()])
        .build()
        .await;
    let user = app.onboard().await;
    let refused_cases: [(&str, &[(&str, &str)]); 2] = [
        (
            "cross-site read",
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "no-cors"),
            ],
        ),
        (
            "sibling subdomain",
            &[
                ("sec-fetch-site", "same-site"),
                ("sec-fetch-mode", "cors"),
                ("origin", "https://brief.46hz.test"),
            ],
        ),
    ];
    for (why, pairs) in refused_cases {
        let refused = me_with(&app, &user, pairs).await;
        refused.assert_error(403, "FORBIDDEN");
        assert!(
            refused.set_cookies().is_empty(),
            "{why}: refused before auth"
        );
        assert_eq!(refused.header("vary"), Some("sec-fetch-site"), "{why}");
    }
    let allowed_cases: [(&str, &[(&str, &str)]); 5] = [
        ("no fetch metadata", &[]),
        (
            "same-origin",
            &[
                ("sec-fetch-site", "same-origin"),
                ("sec-fetch-mode", "cors"),
            ],
        ),
        (
            "typed address",
            &[("sec-fetch-site", "none"), ("sec-fetch-mode", "navigate")],
        ),
        (
            "link from elsewhere",
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-dest", "document"),
            ],
        ),
        (
            "configured CORS origin",
            &[
                ("sec-fetch-site", "same-site"),
                ("sec-fetch-mode", "cors"),
                ("origin", "http://localhost:3000"),
            ],
        ),
    ];
    for (why, pairs) in allowed_cases {
        let ok = me_with(&app, &user, pairs).await;
        ok.assert_status(200);
        assert_eq!(ok.json()["user"]["id"], user.id.as_str(), "{why}");
    }
    // The event stream of the web client is same-origin.
    let stream = app
        .get("/api/v1/events/stream")
        .user_cookie(&user)
        .header("accept", "text/event-stream")
        .header("sec-fetch-site", "same-origin")
        .header("sec-fetch-mode", "cors")
        .stream()
        .await;
    assert_eq!(stream.status, 200);
    drop(stream);
    app.close().await;
}

#[tokio::test]
async fn embedded_web_export_with_spa_fallbacks() {
    let site = MemoryAssets::default()
        .with("index.html", "<!doctype html>home")
        .with("404.html", "<!doctype html>missing")
        .with("letters/_/index.html", "<!doctype html>letter")
        .with("letters/_/index.txt", "rsc")
        .with("admin/replies/_/index.html", "<!doctype html>admin-reply")
        .with(
            "write/index.html",
            "<!doctype html><script>boot()</script>write",
        )
        .with("_next/static/chunks/a.js", "js")
        .with(
            &variant_path(&sha256(b"js"), ContentEncoding::Brotli),
            "br-bytes",
        );
    let app = TestApp::builder().web(site).build().await;
    let home = app.get("/").send().await;
    home.assert_status(200);
    assert_eq!(home.text(), "<!doctype html>home");
    assert_eq!(home.header("content-security-policy"), Some(HTML_CSP));
    assert_eq!(home.header("x-xss-protection"), None);
    assert_eq!(
        home.header("accept-ch"),
        Some("Sec-CH-UA-Model, Sec-CH-UA-Platform-Version"),
        "pages ask for the device model and OS version (origin records)"
    );
    assert_eq!(home.header("cache-control"), Some("no-cache"));
    assert_eq!(
        home.header("cross-origin-opener-policy"),
        Some("same-origin")
    );
    assert_eq!(
        home.header("cross-origin-resource-policy"),
        Some("same-origin")
    );
    assert!(!HTML_CSP.contains("unsafe-eval"));
    assert!(
        HTML_CSP.contains("connect-src 'self';"),
        "pages may connect to this origin only (no bare ws:/wss:, which would allow any host)"
    );
    assert!(HTML_CSP.contains("base-uri 'none'"));
    // A page with inline scripts allows exactly those, by hash.
    let scripted = app.get("/write/").send().await;
    scripted.assert_status(200);
    let csp = scripted.header("content-security-policy").unwrap();
    assert_eq!(csp, page_csp(&[script_hash(b"boot()")]), "{csp}");
    assert!(csp.contains("'unsafe-inline'") && csp.contains("base-uri 'none'"));
    assert_eq!(
        app.get("/letters/l123/").send().await.text(),
        "<!doctype html>letter"
    );
    assert_eq!(
        app.get("/letters/l123/index.txt").send().await.text(),
        "rsc"
    );
    assert_eq!(
        app.get("/admin/replies/r9").send().await.text(),
        "<!doctype html>admin-reply"
    );
    let js = app.get("/_next/static/chunks/a.js").send().await;
    assert_eq!(
        js.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert!(js.header("content-security-policy").is_none());
    assert!(js.header("accept-ch").is_none(), "pages only");
    assert!(js.header("content-encoding").is_none());
    assert_eq!(js.header("vary"), Some("accept-encoding"));
    assert_eq!(
        js.header("cross-origin-resource-policy"),
        Some("same-origin")
    );
    assert!(js.header("cross-origin-opener-policy").is_none());
    let br = app
        .get("/_next/static/chunks/a.js")
        .header("accept-encoding", "gzip, deflate, br")
        .send()
        .await;
    assert_eq!(br.header("content-encoding"), Some("br"));
    assert_eq!(br.text(), "br-bytes");
    assert_eq!(
        br.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    let missing = app.get("/no/such/page").send().await;
    missing.assert_status(404);
    assert_eq!(missing.text(), "<!doctype html>missing");
    app.get("/../etc/passwd").send().await.assert_status(404);
    // The UI never answers for the API.
    app.get("/api/v1/nope")
        .send()
        .await
        .assert_error(404, "NOT_FOUND");
    app.close().await;
}

#[tokio::test]
async fn cors_is_credentialed_for_configured_origins_only() {
    let app = TestApp::builder()
        .config(|c| c.cors_origins = vec!["http://localhost:3000".into()])
        .build()
        .await;
    let preflight = app
        .request(axum::http::Method::OPTIONS, "/api/v1/session/preferences")
        .header("origin", "http://localhost:3000")
        .header("access-control-request-method", "PATCH")
        .header("access-control-request-headers", "content-type")
        .send()
        .await;
    assert!(preflight.status.is_success(), "{}", preflight.status);
    assert_eq!(
        preflight.header("access-control-allow-origin"),
        Some("http://localhost:3000")
    );
    assert_eq!(
        preflight.header("access-control-allow-credentials"),
        Some("true")
    );
    assert!(
        preflight
            .header("access-control-allow-methods")
            .is_some_and(|m| m.contains("PATCH"))
    );

    let listed = app
        .get("/api/v1/session/me")
        .header("origin", "http://localhost:3000")
        .send()
        .await;
    assert_eq!(
        listed.header("access-control-allow-origin"),
        Some("http://localhost:3000")
    );
    let other = app
        .get("/api/v1/session/me")
        .header("origin", "https://evil.test")
        .send()
        .await;
    assert!(other.header("access-control-allow-origin").is_none());
    app.close().await;

    let none = TestApp::new().await;
    let res = none
        .get("/api/v1/session/me")
        .header("origin", "http://localhost:3000")
        .send()
        .await;
    assert!(
        res.header("access-control-allow-origin").is_none(),
        "no CORS without HZ_CORS_ORIGINS"
    );
    none.close().await;
}

#[tokio::test]
async fn mutations_from_foreign_origins_are_refused() {
    let app = TestApp::builder()
        .config(|c| c.cors_origins = vec!["http://localhost:3000".into()])
        .build()
        .await;
    let user = app.onboard().await;
    app.post("/api/v1/session/rotate-code")
        .user_cookie(&user)
        .header("origin", "https://evil.test")
        .header("host", "api.46hz.test")
        .send()
        .await
        .assert_error(403, "FORBIDDEN");
    app.post("/api/v1/session/rotate-code")
        .user_cookie(&user)
        .header("origin", "https://api.46hz.test")
        .header("host", "api.46hz.test")
        .send()
        .await
        .assert_status(200);
    app.post("/api/v1/session/rotate-code")
        .user_cookie(&user)
        .header("origin", "http://localhost:3000")
        .send()
        .await
        .assert_status(200);
    // Reads are never blocked; requests without Origin (MAUI) pass.
    app.get("/api/v1/session/me")
        .header("origin", "https://evil.test")
        .send()
        .await
        .assert_status(200);
    app.post("/api/v1/session/rotate-code")
        .user(&user)
        .send()
        .await
        .assert_status(200);
    app.close().await;
}

fn lease(letter: &str) -> HzEvent {
    HzEvent::LeaseUpdated(LeaseUpdated {
        letter_id: letter.into(),
        status: MatchStatus::Offered,
        expires_at: Some(Utc::now()),
        responder_id: "hidden-responder".into(),
    })
}

fn alert(letter: &str) -> HzEvent {
    HzEvent::ModerationAlert(ModerationAlert {
        target_type: "LETTER".into(),
        target_id: letter.into(),
        risk_level: RiskLevel::High,
        action: "SAFETY_ROUTED".into(),
        at: Utc::now(),
        masking_pending: None,
    })
}

#[tokio::test]
async fn sse_routes_authenticate_and_filter() {
    for app in
        TestApp::engines_with(|b| b.config(|c| c.sse_heartbeat = Duration::from_millis(200))).await
    {
        app.get("/api/v1/events/stream")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        let user = app.onboard().await;
        let other = app.onboard().await;

        let mut stream = app.get("/api/v1/events/stream").user(&user).stream().await;
        assert_eq!(stream.status, 200);
        assert_eq!(stream.headers["content-type"], "text/event-stream");
        assert_eq!(stream.headers["cache-control"], "no-cache, no-transform");
        assert_eq!(stream.headers["x-accel-buffering"], "no");
        assert_eq!(
            stream.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );

        let mut staff = app.get("/api/v1/events/stream").admin().stream().await;
        assert_eq!(
            staff.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );
        let mut letter = app
            .get("/api/v1/events/letters/l-watch")
            .user_cookie(&other)
            .stream()
            .await;
        assert_eq!(
            letter.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );

        app.state.bus.publish(alert("l-watch"));
        app.state
            .bus
            .publish(HzEvent::ReplyDelivered(ReplyDelivered {
                letter_id: "l-other".into(),
                reply_id: "r1".into(),
                delivered_at: Utc::now(),
                letter_author_id: other.id.clone(),
            }));
        app.state.bus.publish(lease("l-watch"));

        let frame = stream.next_frame(FRAME_WAIT).await.unwrap();
        assert!(
            frame.starts_with("event: lease.updated\ndata: "),
            "user skips staff + others' events: {frame}"
        );
        assert!(!frame.contains("hidden-responder"));
        assert!(
            staff
                .next_frame(FRAME_WAIT)
                .await
                .unwrap()
                .starts_with("event: moderation.alert\n")
        );
        assert!(
            staff
                .next_frame(FRAME_WAIT)
                .await
                .unwrap()
                .starts_with("event: reply.delivered\n")
        );
        let watched = letter.next_frame(FRAME_WAIT).await.unwrap();
        assert!(
            watched.starts_with("event: lease.updated\n"),
            "letter stream: only its letter, no alerts: {watched}"
        );

        // Heartbeats keep idle streams alive.
        let beat = stream.next_event("heartbeat", FRAME_WAIT).await.unwrap();
        assert!(beat.contains("\"at\":\""), "{beat}");

        app.storage()
            .suspend_user(
                &other.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        app.get("/api/v1/events/stream")
            .user(&other)
            .send()
            .await
            .assert_error(403, "SUSPENDED");

        // Shutdown ends open streams.
        let mut tail = app.get("/api/v1/events/stream").moderator().stream().await;
        tail.next_frame(FRAME_WAIT).await.unwrap();
        app.close().await;
        let mut ended = false;
        for _ in 0..10 {
            if tail.next_frame(FRAME_WAIT).await.is_none() {
                ended = true;
                break;
            }
        }
        assert!(ended, "the stream ends on shutdown");
    }
}

#[tokio::test]
async fn healthcheck_probe_against_a_real_socket() {
    let app = TestApp::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = app
        .router
        .clone()
        .into_make_service_with_connect_info::<std::net::SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, service).await });
    let url = format!("http://{addr}/api/v1/health");
    let probe_url = url.clone();
    let report = tokio::task::spawn_blocking(move || {
        hz_server::serve::probe_health(&probe_url, Duration::from_secs(5))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(report.service, "46hz-server");
    let healthy = tokio::task::spawn_blocking(move || {
        hz_server::serve::healthcheck(&url, Duration::from_secs(5))
    })
    .await
    .unwrap();
    assert!(healthy);

    // The real socket peer reaches the extractors (ConnectInfo).
    let client = reqwest_like_onboard(addr).await;
    assert!(client.contains("\"sessionToken\""), "{client}");
    server.abort();
    app.close().await;
}

/// Raw HTTP/1.1 onboarding over TCP (no client crate needed).
async fn reqwest_like_onboard(addr: std::net::SocketAddr) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = hz_server::testing::onboard_body(serde_json::json!({
        "ageRange": "ADULT",
        "preferredReplyType": "COMFORT"
    }))
    .to_string();
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "POST /api/v1/session/onboard HTTP/1.1\r\nHost: {addr}\r\nX-Hz-Client: maui\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn serve_runs_the_scheduler_and_shuts_down_gracefully() {
    let dir = tempfile::TempDir::new().unwrap();
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    let mut config = ServerConfig::for_tests(StorageConfig::embedded(dir.path().join("serve.db")));
    config.bind = format!("127.0.0.1:{port}").parse().unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let sql = hz_server::serve::prepare_storage(&config).await.unwrap();
    let server = tokio::spawn(hz_server::serve::run(
        config,
        sql,
        hz_server::serve::AiSource::ready(Arc::new(HoldForReviewAi)),
        async move {
            let _ = stop_rx.await;
        },
    ));
    let url = format!("http://127.0.0.1:{port}/api/v1/health");
    let mut healthy = false;
    for _ in 0..100 {
        let probe = url.clone();
        if tokio::task::spawn_blocking(move || {
            hz_server::serve::healthcheck(&probe, Duration::from_millis(500))
        })
        .await
        .unwrap()
        {
            healthy = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(healthy, "server became healthy");
    stop_tx.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(30), server)
        .await
        .expect("shut down within the drain window")
        .unwrap();
    assert!(result.is_ok(), "{result:?}");
    // Crisis resources were seeded on first start.
    let sql = hz_storage::connect(&StorageConfig::embedded(dir.path().join("serve.db")))
        .await
        .unwrap();
    use hz_storage::StorageEngine as _;
    let resources = sql
        .list_support_resources(hz_storage::SupportResourceOrder::Public)
        .await
        .unwrap();
    assert!(!resources.is_empty());
    sql.close().await;
}

/// An AI double whose writing sparks never answer: a handler stuck past the
/// drain deadline.
struct StuckSparks(hz_server::testing::FakeAi);

#[async_trait::async_trait]
impl hz_core::ai::AiMiddleware for StuckSparks {
    async fn process_letter(
        &self,
        input: hz_core::ai::ProcessLetterInput,
    ) -> hz_core::ai::ProcessedLetterResult {
        self.0.process_letter(input).await
    }
    async fn classify_risk(
        &self,
        input: hz_core::ai::RiskClassificationInput,
    ) -> hz_core::ai::RiskClassificationResult {
        self.0.classify_risk(input).await
    }
    async fn anonymize(
        &self,
        input: hz_core::ai::AnonymizationInput,
    ) -> hz_core::ai::AnonymizationResult {
        self.0.anonymize(input).await
    }
    async fn coach_reply(
        &self,
        input: hz_core::ai::CoachReplyInput,
    ) -> hz_core::ai::CoachedReplyResult {
        self.0.coach_reply(input).await
    }
    async fn generate_writing_sparks(
        &self,
        _input: hz_core::ai::WritingSparksInput,
    ) -> hz_core::ai::WritingSparksResult {
        std::future::pending().await
    }
    async fn match_resonant_letters(
        &self,
        input: hz_core::ai::ResonanceMatchInput,
    ) -> hz_core::ai::ResonanceMatchResult {
        self.0.match_resonant_letters(input).await
    }
    async fn test_connection(
        &self,
        overrides: hz_core::ai::AiConnectionOverrides,
    ) -> hz_core::ai::AiConnectionTestResult {
        self.0.test_connection(overrides).await
    }
}

/// Raw HTTP/1.1 request over TCP; the whole response as text.
async fn raw_request(addr: std::net::SocketAddr, head: &str, body: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "{head}\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

/// The drain deadline is a real cut-off: a handler still running then is
/// cancelled with `503`, and `run_with` returns promptly (scheduler stopped,
/// pool closed) instead of waiting on it.
#[tokio::test]
async fn shutdown_cancels_handlers_stuck_past_the_drain() {
    let dir = tempfile::TempDir::new().unwrap();
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let mut config = ServerConfig::for_tests(StorageConfig::embedded(dir.path().join("stuck.db")));
    config.bind = addr;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let sql = hz_server::serve::prepare_storage(&config).await.unwrap();
    let timings = hz_server::serve::ShutdownTimings {
        drain: Duration::from_millis(300),
        cancel_grace: Duration::from_secs(2),
        pool_close: Duration::from_secs(2),
    };
    let server = tokio::spawn(hz_server::serve::run_with(
        config,
        sql,
        hz_server::serve::AiSource::ready(Arc::new(StuckSparks(
            hz_server::testing::FakeAi::default(),
        ))),
        async move {
            let _ = stop_rx.await;
        },
        timings,
    ));
    let url = format!("http://{addr}/api/v1/health");
    let mut healthy = false;
    for _ in 0..100 {
        let probe = url.clone();
        if tokio::task::spawn_blocking(move || {
            hz_server::serve::healthcheck(&probe, Duration::from_millis(500))
        })
        .await
        .unwrap()
        {
            healthy = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(healthy, "server became healthy");

    let onboarded = reqwest_like_onboard(addr).await;
    let body = &onboarded[onboarded.find("\r\n\r\n").unwrap() + 4..];
    let token = body
        .split("\"sessionToken\":\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a session token")
        .to_owned();
    let stuck = tokio::spawn(async move {
        raw_request(
            addr,
            &format!("POST /api/v1/ai/writing-sparks HTTP/1.1\r\nAuthorization: Bearer {token}"),
            "{}",
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!stuck.is_finished(), "the handler is stuck in the AI call");

    let started = std::time::Instant::now();
    stop_tx.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("run_with returns despite the stuck handler")
        .unwrap();
    assert!(result.is_ok(), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "bounded by the timings: {:?}",
        started.elapsed()
    );
    let response = tokio::time::timeout(Duration::from_secs(5), stuck)
        .await
        .expect("the stuck request was answered")
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(
        response.to_ascii_lowercase().contains("connection: close"),
        "{response}"
    );
    assert!(response.contains("\"INTERNAL\""), "{response}");
}

#[test]
fn cli_emits_openapi_and_reports_version() {
    let bin = env!("CARGO_BIN_EXE_hz-server");
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("openapi.v1.json");
    let status = std::process::Command::new(bin)
        .args(["emit-openapi", path.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(status.success());
    let first = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        first,
        hz_server::openapi::to_json(),
        "the CLI writes the library document"
    );
    std::process::Command::new(bin)
        .args(["emit-openapi", path.to_str().unwrap()])
        .status()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        first,
        "deterministic"
    );

    let version = std::process::Command::new(bin)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        format!("hz-server {}", hz_core::BUILD_VERSION)
    );
    let unhealthy = std::process::Command::new(bin)
        .args([
            "healthcheck",
            "--url",
            "http://127.0.0.1:9/api/v1/health",
            "--timeout-ms",
            "300",
        ])
        .status()
        .unwrap();
    assert_eq!(unhealthy.code(), Some(1));
    let unknown = std::process::Command::new(bin)
        .arg("frobnicate")
        .status()
        .unwrap();
    assert_eq!(unknown.code(), Some(2));
    let refused = std::process::Command::new(bin)
        .arg("seed-demo")
        .env("HZ_ENV", "production")
        .env(
            "HZ_MIGRATION_CODE_PEPPER",
            "0123456789abcdef0123456789abcdef-pepper",
        )
        .env("HZ_DATABASE_PATH", dir.path().join("prod.db"))
        // Parsed only: the seed refusal comes before any key file is read.
        .env("HZ_SEAL_SIGNING_KEY", dir.path().join("seal-signer.asc"))
        .env("HZ_SEAL_PUBLIC_KEYS", dir.path().join("representative.asc"))
        .env_remove("HZ_ALLOW_SEED")
        .status()
        .unwrap();
    assert_eq!(refused.code(), Some(2), "demo seed refused in production");
}

/// `hz-server migrate --dry-run` reads a database without changing it and
/// says what `migrate` would do; `migrate` then applies it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_migrate_dry_run_reads_only() {
    let bin = env!("CARGO_BIN_EXE_hz-server");
    let (older, dir) = hz_storage::testing::temp_storage_at(16).await;
    older.close().await;
    let path = dir.path().join("46hz-test.db");
    let run = |args: &[&str], database: &std::path::Path| {
        std::process::Command::new(bin)
            .args(args)
            .env("HZ_ENV", "development")
            .env("HZ_DB_ENGINE", "embedded")
            .env("HZ_DATABASE_PATH", database)
            .env_remove("HZ_SEAL_SIGNING_KEY")
            .env_remove("HZ_SEAL_PUBLIC_KEYS")
            .output()
            .unwrap()
    };

    let dry = run(&["migrate", "--dry-run", "--json"], &path);
    assert_eq!(dry.status.code(), Some(0), "{dry:?}");
    let plan: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(plan["schemaVersion"], 16);
    assert_eq!(plan["latestVersion"], 27);
    assert_eq!(
        plan["pending"],
        serde_json::json!([
            { "version": 17, "name": "seal_reset" },
            { "version": 18, "name": "raw_text_sealing" },
            { "version": 19, "name": "staff_passphrases" },
            { "version": 20, "name": "unify_counselor_moderator" },
            { "version": 21, "name": "content_translations" },
            { "version": 22, "name": "anonymous_satisfaction" },
            { "version": 23, "name": "own_records" },
            { "version": 24, "name": "staff_authenticator" },
            { "version": 25, "name": "ai_usage" },
            { "version": 26, "name": "staff_push" },
            { "version": 27, "name": "staff_wrong_codes" }
        ])
    );
    assert_eq!(plan["sealReset"]["sealedOriginsDeleted"], 0);
    assert_eq!(
        plan["sealReset"]["retiredRegisterEntries"],
        serde_json::json!({ "DISC_SHREDDED": 0, "MANIFEST": 0 })
    );
    assert_eq!(plan["wouldSucceed"], true);
    let text = run(&["migrate", "--dry-run"], &path);
    let shown = String::from_utf8_lossy(&text.stdout);
    assert!(shown.contains("pending: 0017_seal_reset"), "{shown}");
    assert!(shown.contains("nothing was changed"), "{shown}");
    // Nothing was migrated.
    let again = hz_storage::plan_migrations(&StorageConfig::embedded(&path))
        .await
        .unwrap();
    assert_eq!(again.schema_version, 16);

    // A missing database is refused, never created.
    let missing = dir.path().join("none.db");
    let refused = run(&["migrate", "--dry-run"], &missing);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no database"));
    assert!(!missing.exists());
    // Usage errors.
    assert_eq!(run(&["migrate", "--json"], &path).status.code(), Some(2));
    assert_eq!(run(&["migrate", "now"], &path).status.code(), Some(2));

    // `migrate` applies it; the dry run then has nothing to do.
    let migrated = run(&["migrate"], &path);
    assert_eq!(migrated.status.code(), Some(0), "{migrated:?}");
    assert!(String::from_utf8_lossy(&migrated.stdout).contains("schema version 27"));
    let current = run(&["migrate", "--dry-run"], &path);
    assert_eq!(current.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&current.stdout).contains("up to date"));
}

#[tokio::test]
async fn a_service_start_is_announced_only_once_the_port_is_bound() {
    use std::sync::atomic::{AtomicBool, Ordering};

    // The port is taken: the start fails, and it was never announced (the
    // Windows service would have reported RUNNING for a dead server).
    let dir = tempfile::TempDir::new().unwrap();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = ServerConfig::for_tests(StorageConfig::embedded(dir.path().join("a.db")));
    config.bind = taken.local_addr().unwrap();
    let sql = hz_server::serve::prepare_storage(&config).await.unwrap();
    // A letter that is due: a process that cannot serve must not hand it out
    // (its announcement would go to an event bus nobody listens to).
    let author = hz_storage::testing::create_user(&sql, chrono::Utc::now()).await;
    hz_storage::testing::create_approved_letter(
        &sql,
        &author.id,
        chrono::Utc::now() - chrono::Duration::minutes(1),
    )
    .await;
    let announced = Arc::new(AtomicBool::new(false));
    let flag = announced.clone();
    let result = hz_server::serve::run_announcing(
        config,
        sql,
        hz_server::serve::AiSource::ready(Arc::new(HoldForReviewAi)),
        std::future::pending::<()>(),
        move || flag.store(true, Ordering::SeqCst),
    )
    .await;
    assert!(result.is_err(), "the port is taken");
    assert!(!announced.load(Ordering::SeqCst), "never announced");
    let check = hz_storage::connect(&StorageConfig::embedded(dir.path().join("a.db")))
        .await
        .unwrap();
    use hz_storage::StorageEngine as _;
    assert_eq!(
        check
            .take_due_letter_dispatches(chrono::Utc::now(), 10)
            .await
            .unwrap()
            .len(),
        1,
        "no dispatch pass ran in the process that could not serve"
    );
    check.close().await;
    drop(taken);

    // A free port: announced, and the server answers by then.
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    let mut config = ServerConfig::for_tests(StorageConfig::embedded(dir.path().join("b.db")));
    config.bind = format!("127.0.0.1:{port}").parse().unwrap();
    let sql = hz_server::serve::prepare_storage(&config).await.unwrap();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(hz_server::serve::run_announcing(
        config,
        sql,
        hz_server::serve::AiSource::ready(Arc::new(HoldForReviewAi)),
        async move {
            let _ = stop_rx.await;
        },
        move || {
            let _ = ready_tx.send(());
        },
    ));
    tokio::time::timeout(Duration::from_secs(30), ready_rx)
        .await
        .expect("announced")
        .unwrap();
    let url = format!("http://127.0.0.1:{port}/api/v1/health");
    assert!(
        tokio::task::spawn_blocking(move || {
            hz_server::serve::healthcheck(&url, Duration::from_secs(5))
        })
        .await
        .unwrap(),
        "listening when announced"
    );
    stop_tx.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(30), server)
        .await
        .unwrap()
        .unwrap();
    assert!(result.is_ok(), "{result:?}");
}
