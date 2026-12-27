//! Staff console API (stage C): RBAC matrix, staff sessions, dashboard,
//! queues, moderation transitions + audit, users, reports, the support
//! directory, settings (validation / redaction / encryption / reset), the AI
//! probe and compliance packets — on the embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, on Postgres.

mod flow;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::Method;
use chrono::Duration;
use flow::*;
use hz_core::StaffRole;
use hz_core::ai::{
    AiConnectionOverrides, AiConnectionTestResult, AiMiddleware, AnonymizationInput,
    AnonymizationResult, CoachReplyInput, CoachedReplyResult, ProcessLetterInput,
    ProcessedLetterResult, ResonanceMatchInput, ResonanceMatchResult, RiskClassificationInput,
    RiskClassificationResult, WritingSparksInput, WritingSparksResult,
};
use hz_server::api::rfc3339;
use hz_server::config::Secret;
use hz_server::testing::{FakeAi, TestApp, TestResponse, TestUser};
use serde_json::{Value, json};

const MISSING: &str = "missing-id";

fn codes(res: &TestResponse) -> Vec<(String, String)> {
    res.error_fields()
}

fn has_field(res: &TestResponse, name: &str, code: &str) -> bool {
    codes(res).contains(&field(name, code))
}

// ───────────────────────────── RBAC ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guard {
    Staff,
    Admin,
    /// An ADMIN route switched off for every caller (403 even for ADMIN).
    Disabled,
}

struct Route {
    method: Method,
    path: String,
    body: Option<Value>,
    guard: Guard,
}

fn route(method: Method, path: &str, body: Option<Value>, guard: Guard) -> Route {
    Route {
        method,
        path: path.to_owned(),
        body,
        guard,
    }
}

fn admin_routes() -> Vec<Route> {
    use Guard::{Admin, Disabled, Staff};
    let resource = json!({
        "title": "청소년 상담전화 (1388)",
        "description": "24시간 청소년 상담",
        "region": "KR",
        "language": "ko",
        "phone": "1388",
        "active": true
    });
    vec![
        route(Method::GET, "/api/v1/admin/dashboard", None, Staff),
        route(Method::GET, "/api/v1/admin/operations-report", None, Staff),
        route(Method::GET, "/api/v1/admin/letters", None, Staff),
        route(
            Method::GET,
            &format!("/api/v1/admin/letters/{MISSING}"),
            None,
            Staff,
        ),
        route(Method::GET, "/api/v1/admin/replies", None, Staff),
        route(
            Method::GET,
            &format!("/api/v1/admin/replies/{MISSING}"),
            None,
            Staff,
        ),
        route(
            Method::POST,
            "/api/v1/admin/moderate",
            Some(json!({"targetType": "LETTER", "targetId": MISSING, "status": "APPROVED"})),
            Staff,
        ),
        route(
            Method::POST,
            &format!("/api/v1/admin/letters/{MISSING}/risk"),
            Some(json!({"riskLevel": "HIGH"})),
            Staff,
        ),
        route(
            Method::POST,
            "/api/v1/admin/trust-score",
            Some(
                json!({"targetType": "USER", "targetId": MISSING, "trustScore": 50, "reason": "checked"}),
            ),
            Staff,
        ),
        route(Method::GET, "/api/v1/admin/reports", None, Staff),
        route(Method::GET, "/api/v1/admin/moderation-log", None, Staff),
        route(Method::GET, "/api/v1/admin/compliance", None, Staff),
        route(Method::GET, "/api/v1/admin/users", None, Admin),
        route(
            Method::POST,
            &format!("/api/v1/admin/users/{MISSING}/suspend"),
            Some(json!({})),
            Admin,
        ),
        route(
            Method::POST,
            &format!("/api/v1/admin/users/{MISSING}/unsuspend"),
            Some(json!({})),
            Admin,
        ),
        route(
            Method::POST,
            &format!("/api/v1/admin/users/{MISSING}/delete"),
            Some(json!({"anonymousHandle": "Letter AAAAA", "reason": "on request"})),
            Admin,
        ),
        route(Method::GET, "/api/v1/admin/support-resources", None, Admin),
        route(
            Method::POST,
            "/api/v1/admin/support-resources",
            Some(resource.clone()),
            Admin,
        ),
        route(
            Method::PUT,
            &format!("/api/v1/admin/support-resources/{MISSING}"),
            Some(resource),
            Admin,
        ),
        route(
            Method::DELETE,
            &format!("/api/v1/admin/support-resources/{MISSING}"),
            None,
            Admin,
        ),
        route(Method::GET, "/api/v1/admin/settings", None, Admin),
        route(
            Method::PUT,
            "/api/v1/admin/settings",
            Some(json!({"brandName": "46Hz"})),
            Admin,
        ),
        route(Method::POST, "/api/v1/admin/settings/reset", None, Admin),
        route(
            Method::POST,
            "/api/v1/admin/ai/test-connection",
            Some(json!({})),
            Admin,
        ),
        route(Method::GET, "/api/v1/admin/ai/usage", None, Admin),
        route(
            Method::POST,
            "/api/v1/admin/compliance-packet",
            Some(json!({"targetId": MISSING})),
            Disabled,
        ),
        // My account (any role). The bodies are refused (401, 422) or
        // harmless, so the development accounts keep their credentials.
        route(Method::GET, "/api/v1/admin/account", None, Staff),
        route(Method::GET, "/api/v1/admin/account/push", None, Staff),
        route(
            Method::POST,
            "/api/v1/admin/account/push",
            Some(json!({})),
            Staff,
        ),
        route(
            Method::POST,
            "/api/v1/admin/account/push/remove",
            Some(json!({})),
            Staff,
        ),
        route(Method::POST, "/api/v1/admin/account/push/test", None, Staff),
        route(
            Method::POST,
            "/api/v1/admin/account/passphrase",
            Some(json!({})),
            Staff,
        ),
        // Staff accounts (ADMIN).
        route(Method::GET, "/api/v1/admin/staff", None, Admin),
        route(
            Method::POST,
            "/api/v1/admin/staff",
            Some(json!({"loginId": "rbac.probe", "displayName": "RBAC", "role": "MODERATOR"})),
            Admin,
        ),
        route(
            Method::PATCH,
            &format!("/api/v1/admin/staff/{MISSING}"),
            Some(json!({"displayName": "Renamed"})),
            Admin,
        ),
        route(
            Method::POST,
            &format!("/api/v1/admin/staff/{MISSING}/reset"),
            None,
            Admin,
        ),
        route(
            Method::GET,
            &format!("/api/v1/admin/staff/{MISSING}/events"),
            None,
            Admin,
        ),
        // Connections banned from signing in with the code alone (ADMIN).
        route(Method::GET, "/api/v1/admin/code-bans", None, Admin),
        route(
            Method::POST,
            "/api/v1/admin/code-bans/lift",
            Some(json!({})),
            Admin,
        ),
        route(Method::GET, "/api/v1/admin/access-log", None, Admin),
        route(
            Method::POST,
            "/api/v1/admin/access-log/reviews",
            Some(json!({})),
            Admin,
        ),
    ]
}

#[derive(Debug, Clone, Copy)]
enum Caller {
    Anonymous,
    UserBearer,
    UserCookie,
    Moderator,
    Admin,
}

async fn call(app: &TestApp, r: &Route, caller: Caller, user: &TestUser) -> TestResponse {
    // A fresh client address per call: the credential checks of My account
    // share the login limiter.
    let mut req = app.request(r.method.clone(), &r.path).ip(&app.next_ip());
    if let Some(body) = &r.body {
        req = req.json(body);
    }
    req = match caller {
        Caller::Anonymous => req,
        Caller::UserBearer => req.user(user),
        Caller::UserCookie => req.user_cookie(user),
        Caller::Moderator => req.moderator(),
        Caller::Admin => req.admin(),
    };
    req.send().await
}

#[tokio::test]
async fn rbac_matrix_covers_every_admin_route() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        for r in admin_routes() {
            let what = format!("{} {}", r.method, r.path);
            for caller in [Caller::Anonymous, Caller::UserBearer, Caller::UserCookie] {
                let res = call(&app, &r, caller, &user).await;
                assert_eq!(
                    res.status.as_u16(),
                    401,
                    "{what} as {caller:?}: {}",
                    res.text()
                );
                assert_eq!(
                    res.error_code().as_deref(),
                    Some("UNAUTHENTICATED"),
                    "{what}"
                );
            }
            let res = call(&app, &r, Caller::Moderator, &user).await;
            match r.guard {
                Guard::Admin | Guard::Disabled => {
                    res.assert_error(403, "FORBIDDEN");
                }
                Guard::Staff => assert!(
                    ![401, 403].contains(&res.status.as_u16()),
                    "{what} as moderator: {} {}",
                    res.status,
                    res.text()
                ),
            }
            let res = call(&app, &r, Caller::Admin, &user).await;
            if r.guard == Guard::Disabled {
                res.assert_error(403, "FORBIDDEN");
            } else {
                assert!(
                    ![401, 403].contains(&res.status.as_u16()),
                    "{what} as admin: {} {}",
                    res.status,
                    res.text()
                );
            }
        }

        // Every staff carrier works; forged and expired tokens do not.
        let token = app.admin_token();
        for res in [
            app.get("/api/v1/admin/users").staff(&token).send().await,
            app.get("/api/v1/admin/users").bearer(&token).send().await,
            app.get("/api/v1/admin/users")
                .cookie(&format!("46hz_admin={token}"))
                .send()
                .await,
        ] {
            res.assert_status(200);
        }
        app.get("/api/v1/admin/users")
            .staff("forged.token")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.get("/api/v1/admin/dashboard")
            .cookie("46hz_admin=1")
            .cookie("46hz_admin_role=ADMIN")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.advance(Duration::hours(13));
        app.get("/api/v1/admin/users")
            .staff(&token)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.close().await;
    }
}

// ───────────────────────────── staff sessions ─────────────────────────────

const DEV_ADMIN_WORDS: &str = "local dev admin";
const DEV_MODERATOR_WORDS: &str = "local dev moderator";
const NOBODY_WORDS: &str = "nobody knows these";

fn words_body(words: &str) -> Value {
    json!({"passphrase": words})
}

async fn login(app: &TestApp, ip: &str, body: Value) -> TestResponse {
    app.post("/api/v1/admin/login")
        .ip(ip)
        .json(&body)
        .send()
        .await
}

#[tokio::test]
async fn staff_login_rate_limit_session_and_logout() {
    for app in TestApp::engines().await {
        let res = login(&app, "203.0.113.10", words_body(DEV_ADMIN_WORDS)).await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["role"], "ADMIN");
        assert_eq!(body["capabilities"]["canManageSettings"], true);
        assert_eq!(body["account"]["loginId"], "admin");
        assert_eq!(body["account"]["displayName"], "Dev admin");
        assert_eq!(body["account"]["role"], "ADMIN");
        assert!(body["account"].get("totpEnabled").is_none());
        assert_eq!(
            body["account"]["id"],
            app.dev_staff(StaffRole::Admin).id.as_str()
        );
        assert_eq!(
            body["expiresAt"],
            rfc3339(app.now() + Duration::hours(12)).as_str()
        );
        let token = body["staffToken"].as_str().unwrap().to_owned();
        assert_eq!(token.matches('.').count(), 1);
        let cookie = res.set_cookie("46hz_admin").unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        assert!(cookie.contains("Max-Age=43200"));
        assert_eq!(res.cookie_value("46hz_admin").unwrap(), token);

        let session = app
            .get("/api/v1/admin/session")
            .staff(&token)
            .send()
            .await
            .json();
        assert_eq!(session["role"], "ADMIN");
        assert_eq!(session["account"]["loginId"], "admin");
        // The compliance export is disabled for every role.
        assert_eq!(session["capabilities"]["canExportCompliancePacket"], false);

        let res = login(&app, "203.0.113.11", words_body(DEV_MODERATOR_WORDS)).await;
        res.assert_status(200);
        assert_eq!(res.json()["role"], "MODERATOR");
        assert_eq!(res.json()["capabilities"]["canManageUsers"], false);
        assert_eq!(res.json()["capabilities"]["canModerateContent"], true);

        for (bad, status, code) in [
            (words_body(NOBODY_WORDS), 401, "INVALID_CREDENTIALS"),
            (json!({"credential": {}}), 422, "CLIENT_UPDATE_REQUIRED"),
            (json!({"passphrase": 7}), 422, "VALIDATION_FAILED"),
            (json!({}), 422, "VALIDATION_FAILED"),
        ] {
            login(&app, "203.0.113.12", bad)
                .await
                .assert_error(status, code);
        }
        // A retired passcode login (an outdated app or page) is told so.
        // Five attempts per window: the sixth is refused even with good words.
        login(&app, "203.0.113.12", json!({"passcode": "local-admin"}))
            .await
            .assert_error(401, "INVALID_PASSCODE");
        let limited = login(&app, "203.0.113.12", words_body(DEV_ADMIN_WORDS)).await;
        limited.assert_error(429, "RATE_LIMITED");
        assert!(limited.header("retry-after").is_some());
        // Other clients are unaffected. Right words do not count, and never
        // take the wrong ones away: the sixth try after five wrong ones is
        // limited, whatever came in between.
        let ip = "203.0.113.13";
        for _ in 0..4 {
            login(&app, ip, words_body(NOBODY_WORDS))
                .await
                .assert_status(401);
        }
        for _ in 0..3 {
            login(&app, ip, words_body(DEV_ADMIN_WORDS))
                .await
                .assert_status(200);
        }
        login(&app, ip, words_body(NOBODY_WORDS))
            .await
            .assert_status(401);
        login(&app, ip, words_body(NOBODY_WORDS))
            .await
            .assert_error(429, "RATE_LIMITED");
        login(&app, ip, words_body(DEV_ADMIN_WORDS))
            .await
            .assert_error(429, "RATE_LIMITED");
        // IPv6 clients share one budget per /64.
        for i in 0..5 {
            login(
                &app,
                &format!("2001:db8:46:1::{i:x}"),
                words_body(NOBODY_WORDS),
            )
            .await
            .assert_status(401);
        }
        login(&app, "2001:db8:46:1:ffff::9", words_body(DEV_ADMIN_WORDS))
            .await
            .assert_error(429, "RATE_LIMITED");
        login(&app, "2001:db8:46:2::1", words_body(DEV_ADMIN_WORDS))
            .await
            .assert_status(200);

        let anon = app.get("/api/v1/admin/session").send().await;
        anon.assert_status(200);
        assert_eq!(anon.json()["role"], Value::Null);
        assert_eq!(anon.json()["expiresAt"], Value::Null);
        assert_eq!(anon.json()["capabilities"]["canModerateContent"], false);
        assert_eq!(anon.json()["account"], Value::Null);
        // Legacy forgeable cookies are cleared and never honored.
        let legacy = app
            .get("/api/v1/admin/session")
            .cookie("46hz_admin_role=ADMIN")
            .send()
            .await;
        assert_eq!(legacy.json()["role"], Value::Null);
        assert_eq!(legacy.cookie_value("46hz_admin_role").as_deref(), Some(""));

        let other = app.admin_token();
        let out = app
            .post("/api/v1/admin/logout")
            .cookie(&format!("46hz_admin={token}"))
            .send()
            .await;
        out.assert_status(204);
        assert_eq!(
            out.header("clear-site-data"),
            Some("\"storage\", \"cache\""),
            "the letterbox of the same browser stays open"
        );
        assert!(
            out.set_cookie("46hz_admin")
                .unwrap()
                .starts_with("46hz_admin=; Path=/; Max-Age=0")
        );
        // The logged-out token is dead server-side, on every carrier and for
        // MCP; other tokens of the same role keep working.
        for res in [
            app.get("/api/v1/admin/session").staff(&token).send().await,
            app.get("/api/v1/admin/session").bearer(&token).send().await,
            app.get("/api/v1/admin/session")
                .cookie(&format!("46hz_admin={token}"))
                .send()
                .await,
        ] {
            assert_eq!(res.json()["role"], Value::Null, "revoked");
        }
        app.get("/api/v1/admin/users")
            .staff(&token)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.post("/api/v1/mcp")
            .peer("203.0.113.70:5000".parse().unwrap())
            .staff(&token)
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
            .send()
            .await
            .assert_status(401);
        app.get("/api/v1/admin/users")
            .staff(&other)
            .send()
            .await
            .assert_status(200);
        assert_eq!(app.state.staff_tokens.revoked_count(), 1);
        // Logging out with the X-Hz-Staff-Token header revokes that token.
        app.post("/api/v1/admin/logout")
            .staff(&other)
            .send()
            .await
            .assert_status(204);
        app.get("/api/v1/admin/users")
            .staff(&other)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.close().await;
    }
}

#[tokio::test]
async fn staff_logout_ends_the_streams_of_that_token() {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    let app = TestApp::new().await;
    let token = app.admin_token();
    let other = app.admin_token();
    let mut ended = app
        .get("/api/v1/events/stream")
        .staff(&token)
        .stream()
        .await;
    assert_eq!(ended.status, 200);
    assert_eq!(
        ended.next_frame(WAIT).await.as_deref(),
        Some(": connected\n\n")
    );
    let mut kept = app
        .get("/api/v1/events/stream")
        .staff(&other)
        .stream()
        .await;
    assert_eq!(
        kept.next_frame(WAIT).await.as_deref(),
        Some(": connected\n\n")
    );
    app.post("/api/v1/admin/logout")
        .bearer(&token)
        .send()
        .await
        .assert_status(204);
    assert!(
        ended.ends_within(WAIT).await,
        "the revoked token's stream ended"
    );
    assert!(
        !kept
            .ends_within(std::time::Duration::from_millis(300))
            .await
    );
    // The revoked token cannot open a new one.
    assert_eq!(
        app.get("/api/v1/events/stream")
            .staff(&token)
            .stream()
            .await
            .status,
        401
    );
    app.close().await;
}

/// A successful login that presents a staff token (the `46hz_admin` cookie
/// it overwrites, or a header) revokes that token and ends its streams; a
/// refused login revokes nothing and other tokens are not touched.
#[tokio::test]
async fn relogin_revokes_the_token_it_replaces() {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const BROWSER: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) Safari/605.1.15";
    for app in TestApp::engines().await {
        async fn browser_login(
            app: &TestApp,
            cookie: Option<&str>,
            ip: &str,
            words: &str,
        ) -> TestResponse {
            let mut request = app
                .post("/api/v1/admin/login")
                .ip(ip)
                .header("user-agent", BROWSER)
                .json(&words_body(words));
            if let Some(cookie) = cookie {
                request = request.cookie(&format!("46hz_admin={cookie}"));
            }
            request.send().await
        }
        let role_of = |token: &str| {
            let request = app.get("/api/v1/admin/session").staff(token);
            async move { request.send().await.json()["role"].clone() }
        };

        let first = browser_login(&app, None, "203.0.113.30", DEV_ADMIN_WORDS).await;
        first.assert_status(200);
        let t1 = first.cookie_value("46hz_admin").unwrap();
        let bystander = app.admin_token();
        let mut stream = app
            .get("/api/v1/events/stream")
            .cookie(&format!("46hz_admin={t1}"))
            .stream()
            .await;
        assert_eq!(stream.status, 200);
        assert_eq!(
            stream.next_frame(WAIT).await.as_deref(),
            Some(": connected\n\n")
        );

        // A refused login (unknown words) revokes nothing.
        browser_login(&app, Some(&t1), "203.0.113.31", NOBODY_WORDS)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        assert_eq!(role_of(&t1).await, "ADMIN");
        assert_eq!(app.state.staff_tokens.revoked_count(), 0);

        // The browser logs in again: the cookie it carried is replaced...
        let second = browser_login(&app, Some(&t1), "203.0.113.32", DEV_ADMIN_WORDS).await;
        second.assert_status(200);
        let t2 = second.cookie_value("46hz_admin").unwrap();
        assert_ne!(t1, t2);
        // ...and the old token is dead server-side, on every carrier.
        assert_eq!(role_of(&t1).await, serde_json::Value::Null, "revoked");
        app.get("/api/v1/admin/users")
            .cookie(&format!("46hz_admin={t1}"))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        assert_eq!(role_of(&t2).await, "ADMIN");
        assert_eq!(role_of(&bystander).await, "ADMIN", "other tokens live");
        assert!(
            stream.ends_within(WAIT).await,
            "the replaced token's stream ended"
        );
        assert_eq!(app.state.staff_tokens.revoked_count(), 1);

        // A header-presented token is replaced the same way (here by another
        // account's login).
        let third = app
            .post("/api/v1/admin/login")
            .ip("203.0.113.33")
            .staff(&t2)
            .json(&words_body(DEV_MODERATOR_WORDS))
            .send()
            .await;
        third.assert_status(200);
        assert_eq!(role_of(&t2).await, serde_json::Value::Null);
        let t3 = third.json()["staffToken"].as_str().unwrap().to_owned();
        assert_eq!(role_of(&t3).await, "MODERATOR");
        app.close().await;
    }
}

/// A logout is durable: after a restart (a deploy, a crash) the logged-out
/// token is still refused until it expires, and its row is then purged.
#[tokio::test]
async fn staff_logout_survives_a_server_restart() {
    for mut app in TestApp::engines().await {
        async fn role_of(app: &TestApp, token: &str) -> Value {
            let session = app.get("/api/v1/admin/session").staff(token).send().await;
            session.json()["role"].clone()
        }
        let logged_in = login(&app, "203.0.113.60", words_body(DEV_ADMIN_WORDS)).await;
        logged_in.assert_status(200);
        let token = logged_in.json()["staffToken"].as_str().unwrap().to_owned();
        let bystander = app.admin_token();
        assert_eq!(role_of(&app, &token).await, "ADMIN");

        app.post("/api/v1/admin/logout")
            .staff(&token)
            .send()
            .await
            .assert_status(204);
        assert_eq!(role_of(&app, &token).await, Value::Null);
        let stored = app
            .storage()
            .list_staff_token_revocations(app.now())
            .await
            .unwrap();
        assert_eq!(stored.len(), 1, "the logout is persisted");

        // The process restarts: the set is rebuilt from storage.
        app.restart().await;
        assert_eq!(app.state.staff_tokens.revoked_count(), 1);
        assert_eq!(
            role_of(&app, &token).await,
            Value::Null,
            "still revoked after a restart"
        );
        app.get("/api/v1/admin/users")
            .staff(&token)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        assert_eq!(
            role_of(&app, &bystander).await,
            "ADMIN",
            "other tokens live"
        );
        // The sign-in words survive the restart (same session secret).
        login(&app, "203.0.113.61", words_body(DEV_ADMIN_WORDS))
            .await
            .assert_status(200);

        // Past the token's expiry the row is dead weight: not reloaded, purged.
        app.advance(Duration::hours(13));
        app.restart().await;
        assert_eq!(app.state.staff_tokens.revoked_count(), 0);
        assert_eq!(
            app.storage()
                .purge_staff_token_revocations(app.now())
                .await
                .unwrap(),
            1
        );
        app.close().await;
    }
}

#[tokio::test]
async fn staff_tokens_reach_non_web_clients_only() {
    let app = TestApp::new().await;
    const BROWSER: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) Safari/605.1.15";
    let web = app
        .post("/api/v1/admin/login")
        .ip("203.0.113.20")
        .header("user-agent", BROWSER)
        .json(&words_body(DEV_ADMIN_WORDS))
        .send()
        .await;
    web.assert_status(200);
    let body = web.json();
    assert!(body.get("staffToken").is_none(), "{body}");
    assert_eq!(body["role"], "ADMIN");
    let cookie = web.cookie_value("46hz_admin").unwrap();
    app.get("/api/v1/admin/users")
        .cookie(&format!("46hz_admin={cookie}"))
        .send()
        .await
        .assert_status(200);
    // Explicit web hint, even without a browser user agent.
    let hinted = app
        .post("/api/v1/admin/login")
        .ip("203.0.113.21")
        .header("x-hz-client", "web")
        .json(&words_body(DEV_MODERATOR_WORDS))
        .send()
        .await;
    hinted.assert_status(200);
    assert!(hinted.json().get("staffToken").is_none());
    // MAUI (even with a browser-like UA) and other clients get the token.
    let maui = app
        .post("/api/v1/admin/login")
        .ip("203.0.113.22")
        .header("user-agent", BROWSER)
        .header("x-hz-client", "maui")
        .json(&words_body(DEV_ADMIN_WORDS))
        .send()
        .await;
    let token = maui.json()["staffToken"].as_str().unwrap().to_owned();
    assert_eq!(
        maui.cookie_value("46hz_admin").as_deref(),
        Some(token.as_str())
    );
    app.get("/api/v1/admin/users")
        .staff(&token)
        .send()
        .await
        .assert_status(200);
    app.close().await;
}

// ───────────────────────────── dashboard ─────────────────────────────

/// FakeAi tags `anxious` letters.
const ANXIOUS_LETTER: &str =
    "I feel anxious every evening and my thoughts keep racing until very late at night.";
/// No FakeAi tags.
const NEUTRAL_LETTER: &str =
    "Today was a quiet day and I wanted to write down a few calm thoughts before bed.";
const HIGH_LETTER: &str =
    "[HIGH] Tonight I am scared to be alone and I do not feel safe with myself at all.";

async fn feedback(app: &TestApp, author: &TestUser, reply_id: &str, body: Value) {
    app.post(&format!("/api/v1/replies/{reply_id}/feedback"))
        .user(author)
        .json(&body)
        .send()
        .await
        .assert_status(201);
}

#[tokio::test]
async fn operations_report_counts_and_privacy() {
    const PATH: &str = "/api/v1/admin/operations-report";
    async fn report(app: &TestApp) -> Value {
        let res = app.get(&format!("{PATH}?tz=UTC")).moderator().send().await;
        res.assert_status(200);
        res.json()
    }

    for app in TestApp::engines().await {
        for invalid in [
            "from=wrong",
            "to=2026-02-29",
            "from=2026-03-02&to=2026-03-01",
            "from=2024-01-01&to=2025-01-01",
            "tz=Mars/Base",
        ] {
            app.get(&format!("{PATH}?{invalid}"))
                .admin()
                .send()
                .await
                .assert_status(422);
        }
        app.get(&format!("{PATH}?from=2024-01-01&to=2024-12-31"))
            .admin()
            .send()
            .await
            .assert_status(200);
        let writer = app.onboard().await;
        preview(&app, &writer, NEUTRAL_LETTER).await;
        let empty = report(&app).await;
        assert_eq!(empty["submittedLetters"], 0);
        assert_eq!(empty["activeParticipants"], 0);
        assert_eq!(empty["participantsSuppressed"], false);
        let peer = approved_letter(&app, &writer).await;
        for n in 1..=4 {
            let r = report(&app).await;
            assert_eq!(r["participantsSuppressed"], true, "{n}");
            assert_eq!(r.get("activeParticipants"), Some(&Value::Null));
            assert_eq!(r["participantSuppressionFloor"], 5);
            match n {
                1 => {
                    let reply = replied(&app, &app.onboard().await, &peer).await;
                    approve_reply(&app, &reply).await;
                }
                2 => {
                    let minor = app.onboard_minor().await;
                    let id = submitted_letter(&app, &minor, ANXIOUS_LETTER).await;
                    app.post("/api/v1/admin/counsel/replies")
                        .moderator()
                        .json(&json!({"letterId":id,"text":REPLY}))
                        .send()
                        .await
                        .assert_status(201);
                }
                _ => {
                    submitted_letter(&app, &app.onboard().await, NEUTRAL_LETTER).await;
                }
            }
        }
        let r = report(&app).await;
        assert_eq!(r["submittedLetters"], 4, "{r}");
        assert_eq!(r["peerPoolLetters"], 3);
        assert_eq!(r["counselorPoolLetters"], 1);
        assert_eq!(r["answeredLetters"], 2);
        assert_eq!(r["submittedReplies"], 2);
        assert_eq!(r["approvedPeerReplies"], 1);
        assert_eq!(r["counselorReplies"], 1);
        assert_eq!(r["deliveredReplies"], 2);
        assert_eq!(r["createdMailboxes"], 5);
        assert_eq!(r["activeParticipants"], 5);
        assert_eq!(r["participantsSuppressed"], false);
        // Five submission events, two peer approvals and two counselor events.
        assert_eq!(r["moderationActions"], 9, "{r}");
        assert_eq!(r["fromDate"], "2026-03-01");
        assert_eq!(r["toDate"], "2026-03-01");
        for (key, value) in r.as_object().unwrap() {
            if !matches!(
                key.as_str(),
                "brandName"
                    | "timeZone"
                    | "generatedAt"
                    | "fromDate"
                    | "toDate"
                    | "participantsSuppressed"
                    | "satisfaction"
                    | "firstReplyLatency"
                    | "auditSummary"
            ) {
                assert!(value.is_u64(), "{key}");
            }
        }
        assert_eq!(r["satisfaction"]["responseCount"], 0);
        assert_eq!(r["satisfaction"]["suppressed"], false);
        assert_eq!(r["satisfaction"]["scoreCounts"], json!([0, 0, 0, 0, 0]));
        assert_eq!(r["firstReplyLatency"]["suppressed"], true);
        assert_eq!(r["firstReplyLatency"]["sampleCount"], Value::Null);
        assert_eq!(r["auditSummary"]["moderationTotal"], 9);
        assert!(r["auditSummary"]["accessLogTotal"].as_u64().unwrap() >= 1);
        for secret in [LETTER, REPLY, "anxious", "lonely", "work", &writer.id] {
            assert!(!r.to_string().contains(secret));
        }
    }
}

#[tokio::test]
async fn anonymous_satisfaction_and_audit_latency_report() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let stranger = app.onboard().await;

        let letter_0 = approved_letter(&app, &writer).await;
        let pending_reply = replied(&app, &responder, &letter_0).await;

        // Auth, ownership, undelivered, and validation guards.
        app.post(&format!("/api/v1/replies/{pending_reply}/satisfaction"))
            .json(&json!({"score": 5}))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.post(&format!("/api/v1/replies/{pending_reply}/satisfaction"))
            .user(&stranger)
            .json(&json!({"score": 5}))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.post(&format!("/api/v1/replies/{pending_reply}/satisfaction"))
            .user(&responder)
            .json(&json!({"score": 5}))
            .send()
            .await
            .assert_error(403, "FORBIDDEN");
        app.post(&format!("/api/v1/replies/{pending_reply}/satisfaction"))
            .user(&writer)
            .json(&json!({"score": 5}))
            .send()
            .await
            .assert_error(409, "CONFLICT");

        for bad in [
            json!({}),
            json!({"score": 0}),
            json!({"score": 6}),
            json!({"score": "5"}),
            json!({"score": 3.5}),
        ] {
            app.post(&format!("/api/v1/replies/{pending_reply}/satisfaction"))
                .user(&writer)
                .json(&bad)
                .send()
                .await
                .assert_error(422, "VALIDATION_FAILED");
        }

        // Create 5 answered letters with deterministic first-reply latencies:
        // 10m, 20m, 30m, 40m, 50m -> avg 30m, median 30m.
        // Scores: 5, 4, 5, 3, 4 -> total 5, avg 4.2, counts [0, 0, 1, 2, 2].
        let scores = [5_i64, 4, 5, 3, 4];
        let delays_min = [10_i64, 20, 30, 40, 50];

        // Use the first letter with a 10m delay.
        app.advance(Duration::minutes(delays_min[0]));
        approve_reply(&app, &pending_reply).await;

        let mut pairs = vec![(letter_0.clone(), pending_reply.clone())];
        for delay in &delays_min[1..] {
            let l = approved_letter(&app, &writer).await;
            let r = replied(&app, &responder, &l).await;
            app.advance(Duration::minutes(*delay));
            approve_reply(&app, &r).await;
            pairs.push((l, r));
        }

        // Rate the first 4 replies -> suppressed (1..=4).
        for i in 0..4 {
            let (ref lid, ref rid) = pairs[i];
            let res = app
                .post(&format!("/api/v1/replies/{rid}/satisfaction"))
                .user(&writer)
                .json(&json!({"score": scores[i]}))
                .send()
                .await;
            res.assert_status(201);
            assert_eq!(res.json()["recorded"], true);

            // Duplicate vote refused without modifying buckets.
            app.post(&format!("/api/v1/replies/{rid}/satisfaction"))
                .user(&writer)
                .json(&json!({"score": 1}))
                .send()
                .await
                .assert_error(409, "FEEDBACK_EXISTS");

            // Author sees satisfactionGiven = true; responder sees false.
            let author_detail = app
                .get(&format!("/api/v1/letters/{lid}"))
                .user(&writer)
                .send()
                .await
                .json();
            assert_eq!(author_detail["replies"][0]["satisfactionGiven"], true);
            let resp_detail = app
                .get(&format!("/api/v1/letters/{lid}"))
                .user(&responder)
                .send()
                .await
                .json();
            assert_eq!(resp_detail["replies"][0]["satisfactionGiven"], false);
        }

        let suppressed = app
            .get("/api/v1/admin/operations-report?tz=UTC")
            .moderator()
            .send()
            .await
            .json();
        assert_eq!(suppressed["satisfaction"]["suppressed"], true);
        assert_eq!(suppressed["satisfaction"]["responseCount"], Value::Null);
        assert_eq!(suppressed["satisfaction"]["averageScore"], Value::Null);
        assert_eq!(suppressed["satisfaction"]["scoreCounts"], Value::Null);
        // 5 answered letters already cross floor = 5 for latency!
        assert_eq!(suppressed["firstReplyLatency"]["suppressed"], false);
        assert_eq!(suppressed["firstReplyLatency"]["sampleCount"], 5);
        assert_eq!(suppressed["firstReplyLatency"]["averageMinutes"], 30);
        assert_eq!(suppressed["firstReplyLatency"]["medianMinutes"], 30);

        // 5th rating un-suppresses satisfaction KPIs.
        app.post(&format!("/api/v1/replies/{}/satisfaction", pairs[4].1))
            .user(&writer)
            .json(&json!({"score": scores[4]}))
            .send()
            .await
            .assert_status(201);

        // Record an access-log review and a denied moderator request to verify audit summary.
        app.post("/api/v1/admin/access-log/reviews")
            .admin()
            .json(&json!({"note": "Monthly audit check"}))
            .send()
            .await
            .assert_status(201);
        app.get("/api/v1/admin/access-log")
            .moderator()
            .send()
            .await
            .assert_error(403, "FORBIDDEN");

        let full = app
            .get("/api/v1/admin/operations-report?tz=UTC")
            .moderator()
            .send()
            .await
            .json();
        assert_eq!(full["satisfaction"]["suppressed"], false);
        assert_eq!(full["satisfaction"]["responseCount"], 5);
        assert_eq!(full["satisfaction"]["averageScore"], 4.2);
        assert_eq!(full["satisfaction"]["scoreCounts"], json!([0, 0, 1, 2, 2]));
        assert_eq!(full["auditSummary"]["accessLogReviews"], 1);
        assert!(full["auditSummary"]["accessLogDenied"].as_u64().unwrap() >= 1);
        assert!(full["auditSummary"]["accessLogAllowed"].as_u64().unwrap() >= 1);
        assert!(
            full["auditSummary"]["moderationStaffActions"]
                .as_u64()
                .unwrap()
                >= 5
        );
        assert!(
            full["auditSummary"]["moderationSystemActions"]
                .as_u64()
                .unwrap()
                >= 5
        );
        assert!(!full.to_string().contains("Monthly audit check"));
        assert!(!full.to_string().contains(&writer.id));
        assert!(!full.to_string().contains(&pairs[0].1));
        app.close().await;
    }
}

#[tokio::test]
async fn dashboard_metrics_radar_and_calendar() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let approved = approved_letter(&app, &writer).await;
        submitted_letter(&app, &writer, ANXIOUS_LETTER).await;
        submitted_letter(&app, &writer, HIGH_LETTER).await;
        let reply = replied(&app, &responder, &approved).await;
        approve_reply(&app, &reply).await;
        feedback(
            &app,
            &writer,
            &reply,
            json!({"feltUnderstood": true, "helpful": true}),
        )
        .await;

        let res = app
            .get("/api/v1/admin/dashboard?tz=UTC")
            .moderator()
            .send()
            .await;
        res.assert_status(200);
        let d = res.json();
        assert_eq!(d["role"], "MODERATOR");
        assert_eq!(d["timeZone"], "UTC");
        assert_eq!(d["todayStart"], "2026-03-01T00:00:00.000Z");
        assert_eq!(d["letters"]["lettersToday"], 3);
        assert_eq!(d["letters"]["pendingLetters"], 1);
        assert_eq!(d["letters"]["highRisk"], 1);
        assert_eq!(
            d["letters"]["unreviewed"], 1,
            "nobody has decided on it yet"
        );
        assert_eq!(d["letters"]["withheld"], 0);
        assert_eq!(d["replies"]["replyCount"], 1);
        assert_eq!(d["replies"]["repliesToday"], 1);
        assert_eq!(d["replies"]["pendingReplies"], 0);
        assert_eq!(d["replies"]["rejectedReplyCount"], 0);
        assert_eq!(d["feedback"]["feedbackCount"], 1);
        assert_eq!(d["feedback"]["understoodCount"], 1);
        assert_eq!(d["rates"]["understoodPercent"], 100);
        assert_eq!(d["rates"]["rejectedPercent"], 0);
        assert_eq!(d["pendingModeration"], 1);
        assert_eq!(d["totalUsers"], 2);
        let radar = &d["emotionRadar"];
        assert_eq!(radar["sampleSize"], 0);
        assert_eq!(radar["items"], json!([]));
        let calendar = &d["calendar"];
        assert_eq!(calendar["key"], "2026-03");
        assert_eq!(calendar["daysInMonth"], 31);
        assert_eq!(calendar["firstWeekday"], 0, "2026-03-01 is a Sunday");
        let day = &calendar["statsByDate"]["2026-03-01"];
        assert_eq!(day["total"], 3, "{calendar}");
        assert_eq!(day["approved"], 1);
        assert_eq!(day["pending"], 1);
        assert_eq!(day["routed"], 1);

        // Seoul: 09:00 UTC is 18:00 KST, "today" began at 15:00 UTC.
        let seoul = app
            .get("/api/v1/admin/dashboard")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(seoul["timeZone"], "Asia/Seoul");
        assert_eq!(seoul["todayStart"], "2026-02-28T15:00:00.000Z");
        let feb = app
            .get("/api/v1/admin/dashboard?month=2026-02&tz=UTC")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(feb["calendar"]["key"], "2026-02");
        assert_eq!(feb["calendar"]["statsByDate"], json!({}));
        let bad = app
            .get("/api/v1/admin/dashboard?tz=Mars/Base")
            .admin()
            .send()
            .await;
        bad.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&bad, "tz", "timezone"));

        // A new local day: nothing "today" any more.
        app.advance(Duration::days(1));
        let later = app
            .get("/api/v1/admin/dashboard?tz=UTC")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(later["letters"]["lettersToday"], 0);
        assert_eq!(later["replies"]["repliesToday"], 0);
        app.close().await;
    }
}

// ───────────────────────────── queues ─────────────────────────────

fn item_ids(body: &Value) -> Vec<String> {
    ids(&body["items"])
}

#[tokio::test]
async fn admin_letter_queue_filters_pages_and_details() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let lonely = approved_letter(&app, &writer).await;
        app.advance(Duration::seconds(1));
        let anxious = submitted_letter(&app, &writer, ANXIOUS_LETTER).await;
        app.advance(Duration::seconds(1));
        let high = submitted_letter(&app, &writer, HIGH_LETTER).await;
        app.advance(Duration::seconds(1));
        let draft = preview(&app, &writer, NEUTRAL_LETTER).await["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let get = |q: &str| app.get(&format!("/api/v1/admin/letters{q}")).admin().send();
        let all = get("?tz=UTC").await;
        all.assert_status(200);
        let all = all.json();
        assert_eq!(all["statusCounts"]["ALL"], 3, "not the one never sent");
        assert_eq!(all["statusCounts"]["DRAFT"], 0);
        assert_eq!(all["statusCounts"]["PENDING"], 1);
        assert_eq!(all["statusCounts"]["APPROVED"], 1);
        assert_eq!(all["statusCounts"]["ROUTED_TO_SUPPORT"], 1);
        assert_eq!(all["statusCounts"]["REJECTED"], 0);
        assert_eq!(
            (all["totalCount"].clone(), all["filteredCount"].clone()),
            (json!(3), json!(3))
        );
        assert_eq!(
            item_ids(&all),
            [high.as_str(), anxious.as_str(), lonely.as_str()]
        );
        let first = &all["items"][2];
        assert_eq!(first["authorHandle"], writer.handle.as_str());
        assert_eq!(first["emotionTags"], json!(["lonely"]));
        assert!(
            first.get("rawText").is_none(),
            "lists carry processed text only"
        );
        assert_eq!(all["appliedFilters"]["sort"], "desc");
        assert_eq!(all["calendar"]["statsByDate"]["2026-03-01"]["total"], 3);

        assert_eq!(
            item_ids(&get("?status=pending").await.json()),
            [anxious.as_str()]
        );
        assert_eq!(get("?status=DRAFT").await.json()["filteredCount"], 0);
        // By its id, too, the unsent letter is unknown to staff.
        app.get(&format!("/api/v1/admin/letters/{draft}"))
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        for (path, body) in [
            (
                "/api/v1/admin/moderate".to_owned(),
                json!({"targetType": "LETTER", "targetId": draft, "status": "PENDING", "riskLevel": "NORMAL"}),
            ),
            (
                format!("/api/v1/admin/letters/{draft}/risk"),
                json!({"riskLevel": "NORMAL"}),
            ),
            (
                "/api/v1/admin/translations".to_owned(),
                json!({"targetType": "LETTER", "targetId": draft}),
            ),
            (
                "/api/v1/admin/trust-score".to_owned(),
                json!({"targetType": "LETTER", "targetId": draft, "trustScore": 50, "reason": "checked"}),
            ),
        ] {
            app.post(&path)
                .admin()
                .json(&body)
                .send()
                .await
                .assert_error(404, "NOT_FOUND");
        }
        assert_eq!(
            item_ids(&get("?risk=HIGH&status=ALL").await.json()),
            [high.as_str()]
        );
        assert_eq!(
            item_ids(&get("?tag=LONELY").await.json()),
            [lonely.as_str()]
        );
        let asc = get("?sort=asc&pageSize=2").await.json();
        assert_eq!(item_ids(&asc), [lonely.as_str(), anxious.as_str()]);
        assert_eq!(
            (asc["totalPages"].clone(), asc["pageSize"].clone()),
            (json!(2), json!(2))
        );
        let page2 = get("?sort=asc&pageSize=2&page=2").await.json();
        assert_eq!(item_ids(&page2), [high.as_str()]);
        assert_eq!(page2["page"], 2);
        assert_eq!(
            get("?date=2026-03-01&tz=UTC").await.json()["filteredCount"],
            3
        );
        assert_eq!(
            get("?date=2026-03-02&tz=UTC").await.json()["filteredCount"],
            0
        );
        let ignored = get("?date=yesterday&page=zero&month=13").await.json();
        assert_eq!(ignored["filteredCount"], 3);
        assert_eq!(ignored["appliedFilters"]["date"], Value::Null);
        assert_eq!(ignored["page"], 1);
        assert_eq!(get("?filter=today&tz=UTC").await.json()["filteredCount"], 3);

        let bad = get("?status=NOPE&risk=MEH&pageSize=0").await;
        bad.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&bad, "status", "enum"));
        assert!(has_field(&bad, "risk", "enum"));
        assert!(has_field(&bad, "pageSize", "range_1_100"));

        let detail = app
            .get(&format!("/api/v1/admin/letters/{lonely}"))
            .moderator()
            .send()
            .await;
        detail.assert_status(200);
        let detail = detail.json();
        assert_eq!(detail["rawText"], LETTER);
        assert_eq!(detail["authorHandle"], writer.handle.as_str());
        assert_eq!(detail["authorTrustScore"], 50);
        assert_eq!(detail["allowedStatusTransitions"], json!(["REJECTED"]));
        assert_eq!(detail["dispatchedAt"], Value::Null);
        let pending = app
            .get(&format!("/api/v1/admin/letters/{anxious}"))
            .admin()
            .send()
            .await
            .json();
        assert_eq!(
            pending["allowedStatusTransitions"],
            json!(["APPROVED", "REJECTED", "ROUTED_TO_SUPPORT"])
        );
        app.get(&format!("/api/v1/admin/letters/{MISSING}"))
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");

        app.advance(Duration::days(1));
        assert_eq!(get("?filter=today&tz=UTC").await.json()["filteredCount"], 0);
        app.close().await;
    }
}

#[tokio::test]
async fn admin_reply_queue_and_details() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let r2 = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let first = replied(&app, &r1, &letter).await;
        app.advance(Duration::seconds(1));
        let second = replied(&app, &r2, &letter).await;
        approve_reply(&app, &second).await;

        let list = app
            .get("/api/v1/admin/replies?tz=UTC")
            .moderator()
            .send()
            .await;
        list.assert_status(200);
        let list = list.json();
        assert_eq!(
            list["statusCounts"],
            json!({"ALL": 2, "PENDING": 1, "APPROVED": 1, "REJECTED": 0})
        );
        assert_eq!(item_ids(&list), [second.as_str(), first.as_str()]);
        let row = &list["items"][1];
        assert_eq!(row["letterId"], letter.as_str());
        assert_eq!(row["responderHandle"], r1.handle.as_str());
        assert_eq!(row["responderTrustScore"], 50);
        assert_eq!(row["deliveredAt"], Value::Null);
        assert!(
            row["letterProcessedText"]
                .as_str()
                .unwrap()
                .contains("lonely")
        );
        let day = &list["calendar"]["statsByDate"]["2026-03-01"];
        assert_eq!(
            (day["total"].clone(), day["approved"].clone()),
            (json!(2), json!(1))
        );
        assert!(day.get("routed").is_none());
        let approved = app
            .get("/api/v1/admin/replies?status=APPROVED")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(item_ids(&approved), [second.as_str()]);
        let bad = app
            .get("/api/v1/admin/replies?status=ROUTED_TO_SUPPORT")
            .admin()
            .send()
            .await;
        assert!(has_field(&bad, "status", "enum"));

        let detail = app
            .get(&format!("/api/v1/admin/replies/{first}"))
            .admin()
            .send()
            .await
            .json();
        assert_eq!(detail["rawText"], REPLY);
        assert_eq!(detail["status"], "PENDING");
        assert_eq!(
            detail["allowedStatusTransitions"],
            json!(["APPROVED", "REJECTED"])
        );
        app.get(&format!("/api/v1/admin/replies/{MISSING}"))
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.close().await;
    }
}

// ───────────────────────────── moderation ─────────────────────────────

async fn moderate(app: &TestApp, staff: &str, body: Value) -> TestResponse {
    app.post("/api/v1/admin/moderate")
        .staff(staff)
        .json(&body)
        .send()
        .await
}

#[tokio::test]
async fn moderation_transitions_delays_events_and_audit() {
    for app in TestApp::engines().await {
        let admin = app.admin_token();
        let moderator = app.moderator_token();
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let letter = submitted_letter(&app, &writer, LETTER).await;
        app.set_settings(|s| s.delivery_delay_seconds = 600);
        let mut staff_stream = app.get("/api/v1/events/stream").admin().stream().await;
        assert_eq!(staff_stream.status, 200);

        let res = moderate(
            &app,
            &moderator,
            json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED", "riskLevel": "NORMAL", "reason": "  looks kind  "}),
        )
        .await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["targetType"], "LETTER");
        assert_eq!(body["status"], "APPROVED");
        assert_eq!(body["riskLevel"], "NORMAL");
        assert_eq!(
            body["availableAt"],
            rfc3339(app.now() + Duration::seconds(600)).as_str(),
            "live deliveryDelaySeconds"
        );
        let event = &body["event"];
        assert_eq!(event["action"], "MODERATOR_MODERATED");
        assert_eq!(event["actorRole"], "MODERATOR");
        assert_eq!(event["reason"], "looks kind");
        assert_eq!(event["previousStatus"], "PENDING/NORMAL");
        assert_eq!(event["newStatus"], "APPROVED/NORMAL");
        assert!(
            staff_stream
                .next_event("letter.available", std::time::Duration::from_millis(300))
                .await
                .is_none(),
            "only the scheduler announces matured letters"
        );
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert!(!pool.to_string().contains(&letter), "Schumann buffer");
        app.advance(Duration::seconds(600));
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert!(pool.to_string().contains(&letter));

        // Same status, new risk (alias `newStatus`, lower-case enums): leaves the pool.
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "letter", "targetId": letter, "newStatus": "approved", "riskLevel": "SENSITIVE"}),
        )
        .await;
        res.assert_status(200);
        assert_eq!(res.json()["event"]["action"], "ADMIN_MODERATED");
        assert_eq!(res.json()["event"]["newStatus"], "APPROVED/SENSITIVE");
        let frame = staff_stream
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .expect("pool drop event");
        assert!(
            frame.contains(&letter) && frame.contains("\"EXPIRED\""),
            "{frame}"
        );

        // Risk override through /moderate escalates to HIGH: staff alert.
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "LETTER", "targetId": letter, "action": "RISK_OVERRIDE", "riskLevel": "HIGH"}),
        )
        .await;
        res.assert_status(200);
        let event = &res.json()["event"];
        assert_eq!(event["action"], "RISK_OVERRIDDEN");
        assert_eq!(event["reason"], "Risk override");
        assert_eq!(
            (event["previousStatus"].clone(), event["newStatus"].clone()),
            (json!("SENSITIVE"), json!("HIGH"))
        );
        let alert = staff_stream
            .next_event("moderation.alert", FRAME_WAIT)
            .await
            .expect("staff alert");
        assert!(
            alert.contains(&letter) && alert.contains("RISK_OVERRIDDEN"),
            "{alert}"
        );
        assert!(!alert.contains(&writer.id), "no user ids in payloads");

        let res = app
            .post(&format!("/api/v1/admin/letters/{letter}/risk"))
            .staff(&moderator)
            .json(&json!({"riskLevel": "BLOCKED", "reason": "threat"}))
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(res.json()["event"]["action"], "MODERATOR_RISK_OVERRIDDEN");
        assert_eq!(res.json()["status"], "APPROVED", "risk only");
        app.post(&format!("/api/v1/admin/letters/{MISSING}/risk"))
            .staff(&moderator)
            .json(&json!({"riskLevel": "HIGH"}))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");

        moderate(
            &app,
            &admin,
            json!({"targetType": "LETTER", "targetId": letter, "status": "REJECTED"}),
        )
        .await
        .assert_status(200);
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED"}),
        )
        .await;
        res.assert_error(409, "INVALID_TRANSITION");
        assert!(has_field(&res, "status", "invalid_transition"));
        let detail = app
            .get(&format!("/api/v1/admin/letters/{letter}"))
            .admin()
            .send()
            .await
            .json();
        assert_eq!(
            detail["riskLevel"], "BLOCKED",
            "missing riskLevel keeps the current one"
        );
        assert_eq!(detail["allowedStatusTransitions"], json!([]));

        assert_eq!(
            audit_actions(&app, &letter).await,
            [
                "ADMIN_MODERATED",
                "MODERATOR_RISK_OVERRIDDEN",
                "RISK_OVERRIDDEN",
                "ADMIN_MODERATED",
                "MODERATOR_MODERATED",
                "SUBMITTED"
            ]
        );

        // Validation (no audit rows written).
        let res = moderate(&app, &admin, json!({})).await;
        res.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&res, "targetType", "type") && has_field(&res, "targetId", "type"));
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "USER", "targetId": letter}),
        )
        .await;
        assert!(has_field(&res, "targetType", "enum"));
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "LETTER", "targetId": letter}),
        )
        .await;
        assert!(has_field(&res, "status", "type"));
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "REPLY", "targetId": letter, "action": "RISK_OVERRIDE"}),
        )
        .await;
        assert!(has_field(&res, "action", "enum"));
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "LETTER", "targetId": letter, "status": "NOPE", "reason": "x".repeat(801)}),
        )
        .await;
        assert!(has_field(&res, "status", "enum") && has_field(&res, "reason", "length_0_800"));
        moderate(
            &app,
            &admin,
            json!({"targetType": "LETTER", "targetId": MISSING, "status": "APPROVED"}),
        )
        .await
        .assert_error(404, "NOT_FOUND");
        assert_eq!(audit_actions(&app, &letter).await.len(), 6);

        // Replies: approval stamps the live delay, rejection clears it.
        app.set_settings(|s| s.delivery_delay_seconds = 0);
        let open = approved_letter(&app, &writer).await;
        let reply = replied(&app, &responder, &open).await;
        app.set_settings(|s| s.delivery_delay_seconds = 120);
        let res = moderate(
            &app,
            &moderator,
            json!({"targetType": "REPLY", "targetId": reply, "status": "APPROVED"}),
        )
        .await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["targetType"], "REPLY");
        assert_eq!(body["status"], "APPROVED");
        // A reply's answer carries the risk the screen gave it.
        assert_eq!(body["riskLevel"], "NORMAL");
        assert_eq!(
            body["deliveredAt"],
            rfc3339(app.now() + Duration::seconds(120)).as_str()
        );
        assert_eq!(body["event"]["previousStatus"], "PENDING");
        assert_eq!(body["event"]["newStatus"], "APPROVED");
        let res = moderate(
            &app,
            &admin,
            json!({"targetType": "REPLY", "targetId": reply, "status": "REJECTED", "reason": "harsh"}),
        )
        .await;
        res.assert_status(200);
        assert!(res.json().get("deliveredAt").is_none());
        assert_eq!(res.json()["event"]["action"], "ADMIN_MODERATED");
        moderate(
            &app,
            &admin,
            json!({"targetType": "REPLY", "targetId": reply, "status": "APPROVED"}),
        )
        .await
        .assert_error(409, "INVALID_TRANSITION");
        moderate(
            &app,
            &admin,
            json!({"targetType": "REPLY", "targetId": MISSING, "status": "APPROVED"}),
        )
        .await
        .assert_error(404, "NOT_FOUND");
        assert_eq!(
            audit_actions(&app, &reply).await,
            ["ADMIN_MODERATED", "MODERATOR_MODERATED", "SUBMITTED"]
        );
        app.close().await;
    }
}

/// spec-api §7.25: a letter that becomes APPROVED ∧ NORMAL again — through a
/// risk override (B) or a same-status moderation (A) — gets a fresh Schumann
/// buffer from the live `deliveryDelaySeconds` instead of entering the pool
/// at once.
/// Without an AI every letter is held at SENSITIVE. Approving one there used to
/// answer 200 and leave it approved, seen by nobody; the server now says what is
/// missing, and the lists show what waits for a person.
#[tokio::test]
async fn an_approval_that_peers_would_never_see_is_refused() {
    for app in TestApp::engines().await {
        let admin = app.admin_token();
        let writer = app.onboard().await;
        app.set_settings(|s| s.delivery_delay_seconds = 0);
        let held = submitted_letter(&app, &writer, &format!("{LETTER} [SENSITIVE]")).await;
        let crisis = submitted_letter(&app, &writer, HIGH_LETTER).await;
        let list = |query: &str| {
            let request = app
                .get(&format!("/api/v1/admin/letters{query}"))
                .moderator();
            async move {
                let res = request.send().await;
                res.assert_status(200);
                res.json()
            }
        };

        for body in [
            // As the letter page used to send it, and without naming a risk.
            json!({"targetType": "LETTER", "targetId": held, "status": "APPROVED", "riskLevel": "SENSITIVE"}),
            json!({"targetType": "LETTER", "targetId": held, "status": "APPROVED"}),
            json!({"targetType": "LETTER", "targetId": crisis, "status": "APPROVED", "riskLevel": "HIGH"}),
        ] {
            let res = moderate(&app, &admin, body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert!(has_field(&res, "riskLevel", "required"));
        }

        // The crisis letter waits on top, though it came last and is not PENDING.
        let queue = list("?sort=attention").await;
        assert_eq!(item_ids(&queue), [crisis.as_str(), held.as_str()]);
        assert_eq!(queue["appliedFilters"]["sort"], "attention");
        assert!(queue["appliedFilters"].get("attention").is_none());
        assert_eq!(queue["items"][0]["needsReview"], true);
        assert_eq!(queue["items"][1]["needsReview"], false);
        let unreviewed = list("?filter=Unreviewed").await;
        assert_eq!(item_ids(&unreviewed), [crisis.as_str()]);
        assert_eq!(unreviewed["appliedFilters"]["attention"], "unreviewed");
        assert_eq!(unreviewed["appliedFilters"]["today"], false);

        let approve = |letter: &str, risk: &str| json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED", "riskLevel": risk});
        moderate(&app, &admin, approve(&held, "NORMAL"))
            .await
            .assert_status(200);
        assert_eq!(list("?filter=withheld").await["filteredCount"], 0);
        // Taken back out of the pool on purpose, it is listed as withheld.
        moderate(&app, &admin, approve(&held, "SENSITIVE"))
            .await
            .assert_status(200);
        assert_eq!(item_ids(&list("?filter=withheld").await), [held.as_str()]);
        let detail = app
            .get(&format!("/api/v1/admin/letters/{crisis}"))
            .moderator()
            .send()
            .await
            .json();
        assert_eq!(
            (&detail["pool"], &detail["needsReview"]),
            (&json!("PEER"), &json!(true))
        );
        let dashboard = app
            .get("/api/v1/admin/dashboard?tz=UTC")
            .moderator()
            .send()
            .await
            .json();
        assert_eq!(dashboard["letters"]["unreviewed"], 1);
        assert_eq!(dashboard["letters"]["withheld"], 1);
        app.close().await;
    }
}

#[tokio::test]
async fn clearing_risk_restarts_the_schumann_buffer() {
    for app in TestApp::engines().await {
        let admin = app.admin_token();
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        app.set_settings(|s| s.delivery_delay_seconds = 600);
        let in_pool = |letter: String| {
            let request = app.get("/api/v1/reply-pool").user(&responder);
            async move {
                let pool = request.send().await;
                pool.assert_status(200);
                pool.json()["letters"].to_string().contains(&letter)
            }
        };

        for variant in ["RISK_OVERRIDE", "MODERATE"] {
            let letter = submitted_letter(&app, &writer, LETTER).await;
            // Approved, taken back out of the pool, then left alone for two hours.
            for risk in ["NORMAL", "SENSITIVE"] {
                moderate(
                    &app,
                    &admin,
                    json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED", "riskLevel": risk}),
                )
                .await
                .assert_status(200);
            }
            app.advance(Duration::hours(2));
            assert!(!in_pool(letter.clone()).await);

            let body = if variant == "RISK_OVERRIDE" {
                json!({"targetType": "LETTER", "targetId": letter, "action": "RISK_OVERRIDE", "riskLevel": "NORMAL"})
            } else {
                json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED", "riskLevel": "NORMAL"})
            };
            let res = moderate(&app, &admin, body).await;
            res.assert_status(200);
            assert_eq!(
                res.json()["availableAt"],
                rfc3339(app.now() + Duration::seconds(600)).as_str(),
                "{variant}: a fresh buffer"
            );
            assert!(
                !in_pool(letter.clone()).await,
                "{variant}: not peer-visible at once"
            );
            app.advance(Duration::seconds(599));
            assert!(!in_pool(letter.clone()).await);
            app.advance(Duration::seconds(1));
            assert!(
                in_pool(letter.clone()).await,
                "{variant}: buffered, then delivered"
            );

            // Answer it so the next variant's letter is the only pool candidate.
            replied(&app, &responder, &letter).await;
        }

        // The dedicated risk route behaves the same.
        let letter = submitted_letter(&app, &writer, LETTER).await;
        for risk in ["NORMAL", "HIGH"] {
            moderate(
                &app,
                &admin,
                json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED", "riskLevel": risk}),
            )
            .await
            .assert_status(200);
        }
        app.advance(Duration::hours(1));
        let res = app
            .post(&format!("/api/v1/admin/letters/{letter}/risk"))
            .staff(&admin)
            .json(&json!({"riskLevel": "NORMAL"}))
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(
            res.json()["availableAt"],
            rfc3339(app.now() + Duration::seconds(600)).as_str()
        );
        app.close().await;
    }
}

// ───────────────────────────── users, reports, log ─────────────────────────────

fn log_path(target_type: &str, target_id: &str) -> String {
    format!("/api/v1/admin/moderation-log?targetType={target_type}&targetId={target_id}")
}

#[tokio::test]
async fn users_suspension_reports_and_moderation_log() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        app.advance(Duration::seconds(1));
        let responder = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let reply = replied(&app, &responder, &letter).await;
        approve_reply(&app, &reply).await;
        feedback(
            &app,
            &writer,
            &reply,
            json!({"tooJudgmental": true, "reportReason": "  too harsh  "}),
        )
        .await;

        let users = app.get("/api/v1/admin/users").admin().send().await;
        users.assert_status(200);
        let users = users.json();
        let items = users["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], responder.id.as_str(), "newest first");
        assert_eq!(items[0]["replyCount"], 1);
        assert_eq!(items[0]["trustScore"], 37, "50 - 5 judgmental - 8 reported");
        assert_eq!(items[1]["letterCount"], 1);
        assert_eq!(items[1]["suspended"], false);
        // Each user's newest origin record (the reply, the letter), summary only.
        for item in items {
            assert_eq!(item["latestOrigin"]["client"], "maui", "{item}");
            assert_eq!(item["latestOrigin"]["sealState"], "NO_KEY", "{item}");
        }
        assert!(!users.to_string().contains("migrationCode"));
        assert!(!users.to_string().contains("127.0.0.1"), "no address");
        assert_eq!(
            app.get("/api/v1/admin/users?limit=1")
                .admin()
                .send()
                .await
                .json()["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let bad = app.get("/api/v1/admin/users?limit=0").admin().send().await;
        assert!(has_field(&bad, "limit", "range_1_200"));

        let path = format!("/api/v1/admin/users/{}/suspend", writer.id);
        let res = app
            .post(&path)
            .admin()
            .json(&json!({"reason": "Suspended from admin user list"}))
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(res.json()["suspended"], true);
        assert_eq!(res.json()["suspendedAt"], rfc3339(app.now()).as_str());
        app.get("/api/v1/letters/inbox")
            .user(&writer)
            .send()
            .await
            .assert_error(403, "SUSPENDED");
        app.post(&path)
            .admin()
            .send()
            .await
            .assert_error(409, "CONFLICT");
        app.post(&format!("/api/v1/admin/users/{MISSING}/suspend"))
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let long = app
            .post(&format!("/api/v1/admin/users/{}/suspend", responder.id))
            .admin()
            .json(&json!({"reason": "y".repeat(801)}))
            .send()
            .await;
        assert!(has_field(&long, "reason", "length_0_800"));

        let unsuspend = format!("/api/v1/admin/users/{}/unsuspend", writer.id);
        let res = app
            .post(&unsuspend)
            .admin()
            .json(&json!({"reason": " "}))
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(
            res.json(),
            json!({"id": writer.id.as_str(), "suspended": false, "suspendedAt": null})
        );
        app.get("/api/v1/letters/inbox")
            .user(&writer)
            .send()
            .await
            .assert_status(200);
        app.post(&unsuspend)
            .admin()
            .send()
            .await
            .assert_error(409, "CONFLICT");
        app.post(&format!("/api/v1/admin/users/{}/suspend", responder.id))
            .admin()
            .send()
            .await
            .assert_status(200);

        let log = app
            .get(&log_path("USER", &writer.id))
            .moderator()
            .send()
            .await
            .json();
        let events = log["items"].as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["action"], "UNSUSPENDED");
        assert_eq!(events[0]["reason"], "Admin unsuspension");
        assert_eq!(
            (
                events[0]["previousStatus"].clone(),
                events[0]["newStatus"].clone()
            ),
            (json!("SUSPENDED"), json!("ACTIVE"))
        );
        assert_eq!(events[1]["action"], "SUSPENDED");
        assert_eq!(events[1]["reason"], "Suspended from admin user list");
        assert_eq!(events[1]["actorRole"], "ADMIN");
        let default_reason = app
            .get(&log_path("USER", &responder.id))
            .admin()
            .send()
            .await
            .json();
        assert_eq!(default_reason["items"][0]["reason"], "Admin suspension");

        let reports = app.get("/api/v1/admin/reports").moderator().send().await;
        reports.assert_status(200);
        let report = &reports.json()["items"][0];
        assert_eq!(report["replyId"], reply.as_str());
        assert_eq!(report["reportReason"], "too harsh");
        assert_eq!(report["reporterHandle"], writer.handle.as_str());
        assert_eq!(report["responderHandle"], responder.handle.as_str());
        assert_eq!(report["responderTrustScore"], 37);
        assert_eq!(report["replyStatus"], "APPROVED");
        assert!(has_field(
            &app.get("/api/v1/admin/reports?limit=999")
                .admin()
                .send()
                .await,
            "limit",
            "range_1_200"
        ));

        let limited = app
            .get("/api/v1/admin/moderation-log?limit=2")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(limited["items"].as_array().unwrap().len(), 2);
        let bad = app
            .get("/api/v1/admin/moderation-log?limit=501&targetType=PLANET")
            .admin()
            .send()
            .await;
        bad.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&bad, "limit", "range_1_500") && has_field(&bad, "targetType", "enum"));
        app.close().await;
    }
}

// ───────────────────────────── support directory ─────────────────────────────

#[tokio::test]
async fn support_directory_crud_is_admin_only_and_kr_cn_bounded() {
    for app in TestApp::engines().await {
        let kr = json!({
            "id": "client-chosen",
            "title": "청소년 상담전화 (1388)",
            "description": "청소년과 보호자를 위한 24시간 상담",
            "region": "kr",
            "language": "ko",
            "phone": " 1388 ",
            "url": ""
        });
        let res = app
            .post("/api/v1/admin/support-resources")
            .admin()
            .json(&kr)
            .send()
            .await;
        res.assert_status(201);
        let created = res.json();
        let id = created["id"].as_str().unwrap().to_owned();
        assert_ne!(id, "client-chosen");
        assert_eq!(created["region"], "KR");
        assert_eq!(created["phone"], "1388");
        assert_eq!(created["url"], Value::Null);
        assert_eq!(created["active"], true);
        let cn = app
            .post("/api/v1/admin/support-resources")
            .admin()
            .json(&json!({
                "title": "全国心理危机干预热线",
                "description": "24小时心理危机干预",
                "region": "CN",
                "language": "zh",
                "phone": "400-161-9995",
                "active": false
            }))
            .send()
            .await;
        cn.assert_status(201);
        let cn_id = cn.json()["id"].as_str().unwrap().to_owned();

        let bad = app
            .post("/api/v1/admin/support-resources")
            .admin()
            .json(&json!({"title": "x", "description": "ok ok", "region": "US", "language": "en", "url": "javascript:alert(1)"}))
            .send()
            .await;
        bad.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&bad, "title", "length_2_120"));
        assert!(has_field(&bad, "region", "region"));
        assert!(has_field(&bad, "url", "url"));
        app.post("/api/v1/admin/support-resources")
            .moderator()
            .json(&kr)
            .send()
            .await
            .assert_error(403, "FORBIDDEN");

        let list = app
            .get("/api/v1/admin/support-resources")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(
            ids(&list["items"]),
            [id.as_str(), cn_id.as_str()],
            "active first"
        );
        assert_eq!(
            list["limits"],
            serde_json::to_value(hz_server::routes::admin::resources::limits()).unwrap(),
            "the form rules are the enforced ones"
        );
        assert_eq!(list["limits"]["title"], json!({"min": 2, "max": 120}));
        let public = app.get("/api/v1/support-resources").send().await.json();
        assert!(public.to_string().contains(&id));

        let path = format!("/api/v1/admin/support-resources/{id}");
        let missing_active = app.put(&path).admin().json(&kr).send().await;
        assert!(has_field(&missing_active, "active", "type"));
        let res = app
            .put(&path)
            .admin()
            .json(&json!({
                "title": "청소년 상담전화 (1388)",
                "description": "청소년 상담",
                "region": "KR",
                "language": "ko",
                "url": "https://www.cyber1388.kr",
                "active": false
            }))
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(res.json()["url"], "https://www.cyber1388.kr");
        assert_eq!(res.json()["phone"], Value::Null, "replaced, not merged");
        assert_eq!(res.json()["active"], false);
        app.put(&format!("/api/v1/admin/support-resources/{MISSING}"))
            .admin()
            .json(&json!({"title": "ok", "description": "ok", "region": "KR", "language": "ko", "active": true}))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let public = app.get("/api/v1/support-resources").send().await.json();
        assert!(
            !public.to_string().contains(&id),
            "inactive rows are hidden"
        );

        app.delete(&path).admin().send().await.assert_status(204);
        app.delete(&path)
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let log = app
            .get(&log_path("SUPPORT_RESOURCE", &id))
            .admin()
            .send()
            .await
            .json();
        let trail: Vec<_> = log["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["action"].as_str().unwrap().to_owned(),
                    e["previousStatus"].clone(),
                    e["newStatus"].clone(),
                )
            })
            .collect();
        assert_eq!(
            trail,
            [
                (
                    "RESOURCE_DELETED".to_owned(),
                    json!("INACTIVE"),
                    json!("DELETED")
                ),
                (
                    "RESOURCE_SAVED".to_owned(),
                    json!("ACTIVE"),
                    json!("INACTIVE")
                ),
                ("RESOURCE_SAVED".to_owned(), Value::Null, json!("ACTIVE")),
            ]
        );
        app.close().await;
    }
}

// ───────────────────────────── settings ─────────────────────────────

const SECRET_KEY: &str = "AQ.secret-key-0123456789";

#[tokio::test]
async fn settings_validation_redaction_encryption_and_reset() {
    for app in TestApp::engines_with(|b| {
        b.config(|c| c.settings_encryption_key = Some(Secret::new(vec![7u8; 32])))
    })
    .await
    {
        let res = app.get("/api/v1/admin/settings").admin().send().await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["settings"]["aiApiKey"], "");
        assert_eq!(body["aiApiKeyConfigured"], false);
        assert_eq!(body["encryptsAtRest"], true);
        assert_eq!(body["canEdit"], true);
        assert_eq!(body["factoryDefaults"]["brandName"], "46Hz");
        assert_eq!(body["factoryDefaults"]["brandReading"], "");
        assert_eq!(body["factoryDefaults"]["deliveryDelaySeconds"], 2760);
        assert_eq!(
            body["options"]["aiProviders"],
            json!(["gemini", "openai", "bedrock"])
        );
        assert_eq!(
            body["options"]["locales"],
            json!(["ko_KR", "en_US", "zh_CN"])
        );
        assert!(
            body["options"]["geminiModels"]
                .as_array()
                .unwrap()
                .contains(&json!("gemini-3.8-flash"))
        );
        assert_eq!(
            body["bounds"],
            serde_json::to_value(hz_core::EditableSystemSettings::bounds()).unwrap(),
            "the form bounds are the validated ones"
        );
        assert_eq!(body["bounds"]["brandName"], json!({"min": 1, "max": 40}));
        assert_eq!(body["bounds"]["aiTemperature"], json!({"min": 0, "max": 2}));
        assert_eq!(
            body["bounds"]["troublingRetentionMonths"],
            json!({"min": 12, "max": 36})
        );
        assert_eq!(
            body["bounds"]["retentionAppealContact"],
            json!({"min": 0, "max": 200})
        );
        assert_eq!(body["factoryDefaults"]["troublingRetentionMonths"], 12);
        assert_eq!(body["factoryDefaults"]["retentionAppealContact"], "");
        assert!(
            body["bounds"].get("enableAi").is_none(),
            "no bounds for booleans"
        );
        app.get("/api/v1/admin/settings")
            .moderator()
            .send()
            .await
            .assert_error(403, "FORBIDDEN");

        let res = app
            .put("/api/v1/admin/settings")
            .admin()
            .json(&json!({
                "aiApiKey": SECRET_KEY,
                "brandName": "46Hz Studio",
                "defaultMaxReplies": 9,
                "expandedMaxReplies": 18,
                "leaseDurationMinutes": 20,
                "enableChinaSupportInfo": true,
                "troublingRetentionMonths": 24,
                "retentionAppealContact": "  legal@46hz.example  "
            }))
            .send()
            .await;
        res.assert_status(200);
        assert!(!res.text().contains(SECRET_KEY));
        let saved = res.json();
        assert_eq!(saved["settings"]["aiApiKey"], "********");
        assert_eq!(saved["settings"]["defaultMaxReplies"], 9);
        assert_eq!(saved["settings"]["troublingRetentionMonths"], 24);
        assert_eq!(
            saved["settings"]["retentionAppealContact"],
            "legal@46hz.example"
        );
        assert_eq!(saved["aiApiKeyConfigured"], true);
        let live = app.state.settings();
        assert_eq!(live.ai_api_key, SECRET_KEY);
        assert_eq!(live.brand_name, "46Hz Studio");
        assert_eq!(live.lease_duration_minutes, 20);
        assert_eq!(live.troubling_retention_months, 24);
        assert_eq!(live.retention_appeal_contact, "legal@46hz.example");
        let row = app.storage().load_settings_json().await.unwrap().unwrap();
        assert!(row["aiApiKey"].as_str().unwrap().starts_with("enc:v1:"));
        assert!(!row.to_string().contains(SECRET_KEY));
        let read = app.get("/api/v1/admin/settings").admin().send().await;
        assert!(!read.text().contains(SECRET_KEY));
        assert_eq!(read.json()["settings"]["aiApiKey"], "********");

        // The mask keeps the stored key.
        app.put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"aiApiKey": "********", "brandName": "Kept"}))
            .send()
            .await
            .assert_status(200);
        assert_eq!(app.state.settings().ai_api_key, SECRET_KEY);
        assert_eq!(app.state.settings().brand_name, "Kept");

        for (patch, name, code) in [
            (json!({"notASetting": 1}), "notASetting", "unknown_field"),
            (
                json!({"defaultMaxReplies": "7"}),
                "defaultMaxReplies",
                "type",
            ),
            (json!({"enableAi": 1}), "enableAi", "type"),
            (
                json!({"defaultMaxReplies": 20, "expandedMaxReplies": 10}),
                "expandedMaxReplies",
                "below_default_max_replies",
            ),
            (
                json!({"troublingRetentionMonths": 11}),
                "troublingRetentionMonths",
                "range_12_36",
            ),
            (
                json!({"troublingRetentionMonths": 37}),
                "troublingRetentionMonths",
                "range_12_36",
            ),
            (
                json!({"retentionAppealContact": "a".repeat(201)}),
                "retentionAppealContact",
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
            assert!(has_field(&res, name, code), "{patch}: {}", res.text());
        }
        let res = app
            .put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"leaseDurationMinutes": 0, "aiDefaultProvider": "anthropic"}))
            .send()
            .await;
        res.assert_error(422, "VALIDATION_FAILED");
        let fields: Vec<_> = codes(&res).into_iter().map(|(f, _)| f).collect();
        assert!(
            fields.contains(&"leaseDurationMinutes".to_owned()),
            "{fields:?}"
        );
        assert!(
            fields.contains(&"aiDefaultProvider".to_owned()),
            "{fields:?}"
        );
        assert_eq!(
            app.state.settings().brand_name,
            "Kept",
            "rejected patches change nothing"
        );

        // Six 8000-character Korean prompts (~144 KiB) fit the raised limit…
        let prompt = "마".repeat(8000);
        let big = json!({
            "aiSystemPrompt": prompt,
            "aiPromptRiskSafety": prompt,
            "aiPromptAnonymization": prompt,
            "aiPromptReplyCoach": prompt,
            "aiPromptWritingSparks": prompt,
            "aiPromptResonanceMatch": prompt
        });
        assert!(serde_json::to_vec(&big).unwrap().len() > 64 * 1024);
        app.put("/api/v1/admin/settings")
            .admin()
            .json(&big)
            .send()
            .await
            .assert_status(200);
        // …but not 256 KiB, and other routes keep 64 KiB.
        app.put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"aiSystemPrompt": "a".repeat(300 * 1024)}))
            .send()
            .await
            .assert_error(400, "BAD_REQUEST");
        app.post("/api/v1/admin/moderate")
            .admin()
            .json(&json!({"targetType": "LETTER", "targetId": MISSING, "reason": "a".repeat(100 * 1024)}))
            .send()
            .await
            .assert_error(400, "BAD_REQUEST");

        let log = app
            .get("/api/v1/admin/moderation-log?targetType=SYSTEM_SETTINGS")
            .admin()
            .send()
            .await
            .json();
        let first_save = log["items"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(first_save["action"], "SYSTEM_SETTINGS_UPDATED");
        assert_eq!(first_save["targetType"], "SYSTEM_SETTINGS");
        assert_eq!(
            first_save["targetId"], "singleton",
            "storage's settings row id"
        );
        assert_eq!(first_save["actorRole"], "ADMIN");
        assert_eq!(
            first_save["reason"],
            "Updated system settings (Replies: 9->18, Lease: 20m, AI: gemini/gemini-3.8-flash, CN Support: ON, Origin retention: 3m, Troubling retention: 24m, Appeal contact: updated)"
        );
        assert_eq!(first_save["previousStatus"], "LIVE");
        assert_eq!(first_save["newStatus"], "PERSISTED");
        assert!(!log.to_string().contains(SECRET_KEY));

        let reset = app
            .post("/api/v1/admin/settings/reset")
            .admin()
            .send()
            .await;
        reset.assert_status(200);
        let reset = reset.json();
        assert_eq!(reset["settings"]["brandName"], "46Hz");
        assert_eq!(reset["settings"]["defaultMaxReplies"], 7);
        assert_eq!(reset["settings"]["troublingRetentionMonths"], 12);
        assert_eq!(reset["settings"]["retentionAppealContact"], "");
        assert_eq!(
            reset["settings"]["aiApiKey"], "",
            "reset clears an entered key"
        );
        assert_eq!(reset["aiApiKeyConfigured"], false);
        assert_eq!(app.state.settings().delivery_delay_seconds, 2760);
        let log = app
            .get("/api/v1/admin/moderation-log?targetType=SYSTEM_SETTINGS&limit=1")
            .admin()
            .send()
            .await
            .json();
        assert_eq!(log["items"][0]["action"], "SYSTEM_SETTINGS_RESET");
        assert_eq!(log["items"][0]["newStatus"], "FACTORY_DEFAULT");
        app.close().await;
    }
}

// ───────────────────────────── AI probe ─────────────────────────────

/// FakeAi that records connection probes and fails without a key.
#[derive(Default)]
struct ProbeAi {
    fake: FakeAi,
    probes: Mutex<Vec<AiConnectionOverrides>>,
}

#[async_trait]
impl AiMiddleware for ProbeAi {
    async fn process_letter(&self, input: ProcessLetterInput) -> ProcessedLetterResult {
        self.fake.process_letter(input).await
    }
    async fn classify_risk(&self, input: RiskClassificationInput) -> RiskClassificationResult {
        self.fake.classify_risk(input).await
    }
    async fn anonymize(&self, input: AnonymizationInput) -> AnonymizationResult {
        self.fake.anonymize(input).await
    }
    async fn coach_reply(&self, input: CoachReplyInput) -> CoachedReplyResult {
        self.fake.coach_reply(input).await
    }
    async fn generate_writing_sparks(&self, input: WritingSparksInput) -> WritingSparksResult {
        self.fake.generate_writing_sparks(input).await
    }
    async fn match_resonant_letters(&self, input: ResonanceMatchInput) -> ResonanceMatchResult {
        self.fake.match_resonant_letters(input).await
    }
    async fn test_connection(&self, overrides: AiConnectionOverrides) -> AiConnectionTestResult {
        let ok = overrides.api_key.is_some();
        self.probes.lock().unwrap().push(overrides.clone());
        AiConnectionTestResult {
            ok,
            provider: overrides.provider.unwrap_or_default(),
            model: overrides.model.unwrap_or_else(|| "default-model".into()),
            endpoint: "fake://probe".into(),
            thinking_level: overrides.thinking_level.unwrap_or_default(),
            store_interactions: overrides.store_interactions.unwrap_or(false),
            latency_ms: 1,
            message: if ok { "OK" } else { "UNCONFIGURED" }.into(),
            error: None,
            reason: None,
        }
    }
}

#[tokio::test]
async fn ai_test_connection_applies_v022_override_rules() {
    let ai = Arc::new(ProbeAi::default());
    let shared: Arc<dyn AiMiddleware> = ai.clone();
    let app = TestApp::builder().ai(shared).build().await;
    let probe = |body: Value| {
        app.post("/api/v1/admin/ai/test-connection")
            .admin()
            .json(&body)
            .send()
    };

    let res = probe(json!({"provider": "anthropic", "apiKey": "   "})).await;
    res.assert_status(400);
    assert_eq!(res.json()["ok"], false);
    assert_eq!(res.json()["provider"], "gemini");
    let res = probe(json!({
        "provider": "gemini",
        "apiKey": "AIzaSy-test",
        "model": "gemini-3.8-flash",
        "thinkingLevel": "high",
        "storeInteractions": true,
        "maxTokens": 99999
    }))
    .await;
    res.assert_status(200);
    assert_eq!(res.json()["ok"], true);
    assert_eq!(res.json()["model"], "gemini-3.8-flash");
    probe(json!({"apiKey": "********", "thinkingLevel": "ultra"}))
        .await
        .assert_status(400);
    let malformed = app
        .post("/api/v1/admin/ai/test-connection")
        .admin()
        .raw_body("application/json", "{oops")
        .send()
        .await;
    malformed.assert_status(400);
    assert_eq!(malformed.json()["ok"], false, "probed with defaults");
    let res = probe(json!({
        "provider": "bedrock",
        "apiKey": "ABSK-test",
        "baseUrl": "https://bedrock-runtime.ap-southeast-2.amazonaws.com",
        "model": "amazon.nova-lite-v1:0"
    }))
    .await;
    res.assert_status(200);
    assert_eq!(res.json()["ok"], true);
    assert_eq!(res.json()["provider"], "bedrock");
    assert_eq!(res.json()["model"], "amazon.nova-lite-v1:0");
    app.post("/api/v1/admin/ai/test-connection")
        .moderator()
        .json(&json!({"apiKey": "x"}))
        .send()
        .await
        .assert_error(403, "FORBIDDEN");

    let probes = ai.probes.lock().unwrap().clone();
    assert_eq!(probes.len(), 5, "the moderator never reached the provider");
    assert_eq!(probes[0].api_key, None);
    assert_eq!(probes[0].store_interactions, Some(false));
    assert_eq!(
        probes[0].thinking_level.as_deref(),
        Some("low"),
        "live level"
    );
    assert_eq!(probes[1].api_key.as_deref(), Some("AIzaSy-test"));
    assert_eq!(probes[1].thinking_level.as_deref(), Some("high"));
    assert_eq!(probes[1].store_interactions, Some(true));
    assert_eq!(probes[2].api_key, None, "******** means the stored key");
    assert_eq!(probes[2].thinking_level.as_deref(), Some("low"));
    assert_eq!(probes[3].provider, None, "none stated: the one in use");
    assert_eq!(probes[4].provider.as_deref(), Some("bedrock"));
    assert_eq!(probes[4].api_key.as_deref(), Some("ABSK-test"));
    assert_eq!(probes[4].model.as_deref(), Some("amazon.nova-lite-v1:0"));
    app.close().await;
}

// ───────────────────────────── compliance ─────────────────────────────

#[tokio::test]
async fn compliance_overview_and_packets() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let flagged = submitted_letter(&app, &writer, HIGH_LETTER).await;
        let open = approved_letter(&app, &writer).await;
        let reply = replied(&app, &responder, &open).await;
        moderate(
            &app,
            &app.admin_token(),
            json!({"targetType": "REPLY", "targetId": reply, "status": "REJECTED"}),
        )
        .await
        .assert_status(200);

        let res = app.get("/api/v1/admin/compliance").moderator().send().await;
        res.assert_status(200);
        let text = res.text();
        assert!(!text.contains(&writer.ip) && !text.contains(&responder.ip));
        assert!(!text.contains("127.0.0.1"), "raw IPs never appear");
        let body = res.json();
        assert_eq!(body["disabled"], true);
        assert_eq!(body["originRetentionMonths"], 3);
        assert_eq!(body["troublingRetentionMonths"], 12);
        assert!(body.get("ipRetentionDays").is_none() && body.get("maxRecentIps").is_none());
        let letter = &body["flaggedLetters"][0];
        assert_eq!(letter["id"], flagged.as_str());
        assert_eq!(letter["riskLevel"], "HIGH");
        assert_eq!(letter["status"], "ROUTED_TO_SUPPORT");
        assert_eq!(letter["rawText"], HIGH_LETTER);
        assert_eq!(letter["authorHandle"], writer.handle.as_str());
        // Only the origin summary: no keys in the test server, so NO_KEY.
        assert_eq!(letter["origin"]["client"], "maui");
        assert_eq!(letter["origin"]["sealState"], "NO_KEY");
        assert_eq!(letter["origin"]["tier"], "TROUBLING");
        assert_eq!(
            letter["origin"]["troublingReason"],
            "LETTER_CONFIRMED_HIGH_RISK"
        );
        assert!(
            letter["origin"]["troublingSince"]
                .as_str()
                .unwrap()
                .ends_with('Z')
        );
        assert!(
            letter["origin"]["keepUntil"]
                .as_str()
                .unwrap()
                .ends_with('Z')
        );
        assert!(
            letter["origin"]["collectedAt"]
                .as_str()
                .unwrap()
                .ends_with('Z')
        );
        // Exactly these keys: nothing from the seal leaks into the summary.
        let mut keys: Vec<&str> = letter["origin"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "client",
                "collectedAt",
                "keepUntil",
                "osFamily",
                "sealState",
                "tier",
                "troublingReason",
                "troublingSince"
            ],
            "{}",
            letter["origin"]
        );
        assert!(letter.get("latestMaskedIp").is_none() && letter.get("latestClientInfo").is_none());
        assert_eq!(body["flaggedLetters"].as_array().unwrap().len(), 1);
        let rejected = &body["flaggedReplies"][0];
        assert_eq!(rejected["id"], reply.as_str());
        assert_eq!(rejected["letterId"], open.as_str());
        assert_eq!(rejected["status"], "REJECTED");
        assert_eq!(rejected["responderHandle"], responder.handle.as_str());
        assert_eq!(rejected["origin"]["sealState"], "NO_KEY");
        assert_eq!(rejected["origin"]["tier"], "TROUBLING");
        assert_eq!(rejected["origin"]["troublingReason"], "REPLY_REJECTED");

        let troubling_records = body["troublingRecords"].as_array().unwrap();
        assert!(
            troubling_records.iter().any(|r| {
                r["targetType"] == "LETTER"
                    && r["targetId"] == flagged.as_str()
                    && r["origin"]["tier"] == "TROUBLING"
                    && r["origin"]["troublingReason"] == "LETTER_CONFIRMED_HIGH_RISK"
            }),
            "{troubling_records:?}"
        );
        assert!(
            troubling_records.iter().any(|r| {
                r["targetType"] == "REPLY"
                    && r["targetId"] == reply.as_str()
                    && r["origin"]["tier"] == "TROUBLING"
                    && r["origin"]["troublingReason"] == "REPLY_REJECTED"
            }),
            "{troubling_records:?}"
        );

        // The packet export is disabled for every caller until the sealed-record procedure lands:
        // refused before the body or the database is read, so a warrant flag, an existing target,
        // a missing one and a malformed body all get the same 403 and nothing about the writer.
        let export = |body: Value, admin: bool| {
            let req = app.post("/api/v1/admin/compliance-packet").json(&body);
            let req = if admin { req.admin() } else { req.moderator() };
            req.send()
        };
        for (body, admin) in [
            (json!({"targetId": flagged}), false),
            (json!({"targetId": flagged}), true),
            (
                json!({"targetId": flagged, "includeUnmaskedForWarrant": true}),
                true,
            ),
            (json!({"targetId": reply, "targetType": "reply"}), true),
            (json!({"targetId": MISSING}), true),
            (
                json!({"targetType": "USER", "includeUnmaskedForWarrant": "yes"}),
                true,
            ),
        ] {
            let res = export(body.clone(), admin).await;
            res.assert_error(403, "FORBIDDEN");
            let text = res.text();
            assert!(
                !text.contains(&writer.ip) && !text.contains(HIGH_LETTER),
                "{body}: {text}"
            );
        }

        // The overview states the live retention.
        let old_keep = letter["origin"]["keepUntil"].as_str().unwrap().to_owned();
        app.set_settings(|s| {
            s.origin_retention_months = 12;
            s.troubling_retention_months = 24;
        });
        let live = app.get("/api/v1/admin/compliance").moderator().send().await;
        live.assert_status(200);
        let live_json = live.json();
        assert_eq!(live_json["originRetentionMonths"], 12);
        assert_eq!(live_json["troublingRetentionMonths"], 24);
        assert_ne!(
            live_json["flaggedLetters"][0]["origin"]["keepUntil"],
            old_keep
        );
        app.close().await;
    }
}

// ───────────────────────────── staff access log (P6) ─────────────────────────────

#[tokio::test]
async fn access_log_viewer_filters_paging_and_append_only_reviews() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let t0 = app.now();

        app.get("/api/v1/admin/access-log")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.get("/api/v1/admin/access-log")
            .user(&user)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.get("/api/v1/admin/access-log")
            .ip("198.51.100.77")
            .moderator()
            .send()
            .await
            .assert_error(403, "FORBIDDEN");
        app.post("/api/v1/admin/access-log/reviews")
            .ip("198.51.100.77")
            .moderator()
            .json(&json!({"note": "nope"}))
            .send()
            .await
            .assert_error(403, "FORBIDDEN");

        let alpha = app
            .create_staff("Alpha.Mod", StaffRole::Moderator, "amber falcon window")
            .await;
        let beta = app
            .create_staff("Beta.Admin", StaffRole::Admin, "coral river stone")
            .await;
        let alpha_token = app.token_for(&alpha).await;
        let beta_token = app.token_for(&beta).await;

        app.advance(Duration::minutes(10));
        let t1 = app.now();
        let letter_id = submitted_letter(&app, &user, HIGH_LETTER).await;
        app.get("/api/v1/admin/letters")
            .ip("198.51.100.10")
            .staff(&alpha_token)
            .send()
            .await
            .assert_status(200);
        app.get(&format!("/api/v1/admin/letters/{letter_id}"))
            .ip("198.51.100.10")
            .staff(&alpha_token)
            .send()
            .await
            .assert_status(200);

        app.advance(Duration::minutes(10));
        let t2 = app.now();
        app.get("/api/v1/admin/users")
            .ip("2001:db8::42")
            .staff(&beta_token)
            .send()
            .await
            .assert_status(200);
        app.post(&format!("/api/v1/admin/users/{}/suspend", user.id))
            .ip("2001:db8::42")
            .staff(&beta_token)
            .json(&json!({"reason": "review"}))
            .send()
            .await
            .assert_status(200);

        // Query using dev admin token so Alpha/Beta entries stay frozen across filters.
        let list = app
            .get("/api/v1/admin/access-log")
            .ip("198.51.100.200")
            .admin()
            .send()
            .await;
        list.assert_status(200);
        let body = list.json();
        assert_eq!(body["page"], 1);
        assert_eq!(body["pageSize"], 50);
        assert_eq!(body["totalCount"], 6, "{body}");
        assert_eq!(body["totalPages"], 1);
        assert_eq!(body["retentionMonths"], 24);
        assert_eq!(body["reviews"], json!([]));

        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 6);
        assert_eq!(items[0]["task"], "POST /api/v1/admin/users/{id}/suspend");
        assert_eq!(items[0]["staffId"], beta.id.as_str());
        assert_eq!(items[0]["loginId"], "Beta.Admin");
        assert_eq!(items[0]["clientIp"], "2001:db8::42");
        assert_eq!(items[0]["targetKind"], "USER");
        assert_eq!(items[0]["targetId"], user.id.as_str());
        assert_eq!(items[0]["targetUserId"], user.id.as_str());
        assert_eq!(items[0]["outcome"], "ALLOWED");
        assert_eq!(items[0]["accessedAt"], rfc3339(t2));

        assert_eq!(items[2]["task"], "GET /api/v1/admin/letters/{id}");
        assert_eq!(items[2]["staffId"], alpha.id.as_str());
        assert_eq!(items[2]["clientIp"], "198.51.100.10");
        assert_eq!(items[2]["targetKind"], "LETTER");
        assert_eq!(items[2]["targetId"], letter_id.as_str());
        assert_eq!(items[2]["targetUserId"], user.id.as_str());
        assert_eq!(items[2]["outcome"], "ALLOWED");

        assert_eq!(items[4]["task"], "POST /api/v1/admin/access-log/reviews");
        assert_eq!(items[4]["clientIp"], "198.51.100.77");
        assert_eq!(items[4]["outcome"], "DENIED");
        assert_eq!(items[4]["accessedAt"], rfc3339(t0));

        // Filter by loginId (case-insensitive), staffId and from/to time window.
        let by_login = app
            .get("/api/v1/admin/access-log?loginId=alpha.mod")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(by_login["totalCount"], 2, "{by_login}");
        for item in by_login["items"].as_array().unwrap() {
            assert_eq!(item["staffId"], alpha.id.as_str());
        }

        let by_staff = app
            .get(&format!("/api/v1/admin/access-log?staffId={}", beta.id))
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(by_staff["totalCount"], 2, "{by_staff}");

        let t1_enc = urlencoding_rfc3339(t1);
        let windowed = app
            .get(&format!(
                "/api/v1/admin/access-log?from={t1_enc}&to={t1_enc}"
            ))
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(windowed["totalCount"], 2, "{windowed}");
        for item in windowed["items"].as_array().unwrap() {
            assert_eq!(item["accessedAt"], rfc3339(t1));
        }

        // Paging with disjoint slices.
        let p1 = app
            .get(&format!(
                "/api/v1/admin/access-log?from={t1_enc}&page=1&pageSize=2"
            ))
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(p1["page"], 1);
        assert_eq!(p1["pageSize"], 2);
        // Reading the log is itself logged, so every query above added a row
        // after t1: derive the page count from the total the page reports.
        let total = p1["totalCount"].as_u64().unwrap();
        assert!(total >= 4, "{p1}");
        assert_eq!(
            p1["totalPages"].as_u64().unwrap(),
            total.div_ceil(2),
            "{p1}"
        );
        let p2 = app
            .get(&format!(
                "/api/v1/admin/access-log?from={t1_enc}&page=2&pageSize=2"
            ))
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_ne!(p1["items"][0]["id"], p2["items"][0]["id"]);

        // Validation on query parameters & review note length.
        let bad_from = app
            .get("/api/v1/admin/access-log?from=not-a-date")
            .admin()
            .send()
            .await;
        bad_from.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&bad_from, "from", "datetime"));

        let bad_to = app
            .get("/api/v1/admin/access-log?to=not-a-date")
            .admin()
            .send()
            .await;
        bad_to.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&bad_to, "to", "datetime"));

        for bad_size in ["0", "101"] {
            let res = app
                .get(&format!("/api/v1/admin/access-log?pageSize={bad_size}"))
                .admin()
                .send()
                .await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert!(has_field(&res, "pageSize", "range_1_100"), "{bad_size}");
        }

        let long_note = app
            .post("/api/v1/admin/access-log/reviews")
            .admin()
            .json(&json!({"note": "n".repeat(801)}))
            .send()
            .await;
        long_note.assert_error(422, "VALIDATION_FAILED");
        assert!(has_field(&long_note, "note", "length_0_800"));

        // Live setting bounds (`24..=60`) and live reflection on access-log responses.
        for bad_months in [23, 61] {
            let res = app
                .put("/api/v1/admin/settings")
                .admin()
                .json(&json!({"staffAccessLogRetentionMonths": bad_months}))
                .send()
                .await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert!(
                has_field(&res, "staffAccessLogRetentionMonths", "range_24_60"),
                "{}: {}",
                bad_months,
                res.text()
            );
        }
        app.put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"staffAccessLogRetentionMonths": 36}))
            .send()
            .await
            .assert_status(200);
        let updated_log = app
            .get("/api/v1/admin/access-log")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(updated_log["retentionMonths"], 36);

        // Append-only dated review marks: neither overwrites the other.
        let r1 = app
            .post("/api/v1/admin/access-log/reviews")
            .admin()
            .json(&json!({"note": "Monthly review complete"}))
            .send()
            .await;
        r1.assert_status(201);
        let r1_body = r1.json();
        assert_eq!(r1_body["loginId"], "admin");
        assert_eq!(r1_body["reviewedAt"], rfc3339(t2));
        assert_eq!(r1_body["note"], "Monthly review complete");

        app.advance(Duration::days(30));
        let t3 = app.now();
        // Staff tokens last 12 hours: sign Beta in again after the jump.
        let beta_token = app.token_for(&beta).await;
        let r2 = app
            .post("/api/v1/admin/access-log/reviews")
            .staff(&beta_token)
            .json(&json!({}))
            .send()
            .await;
        r2.assert_status(201);
        let r2_body = r2.json();
        assert_eq!(r2_body["staffId"], beta.id.as_str());
        assert_eq!(r2_body["loginId"], "Beta.Admin");
        assert_eq!(r2_body["reviewedAt"], rfc3339(t3));
        assert!(r2_body["note"].is_null(), "{r2_body}");

        let after_reviews = app
            .get("/api/v1/admin/access-log")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        let reviews = after_reviews["reviews"].as_array().unwrap();
        assert_eq!(reviews.len(), 2, "{reviews:?}");
        assert_eq!(reviews[0]["id"], r2_body["id"]);
        assert_eq!(reviews[1]["id"], r1_body["id"]);

        app.close().await;
    }
}

fn urlencoding_rfc3339(dt: chrono::DateTime<chrono::Utc>) -> String {
    rfc3339(dt).replace(':', "%3A")
}

#[tokio::test]
async fn access_log_fails_closed_for_staff_and_leaves_user_routes_untouched() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let letter_id = approved_letter(&app, &user).await;
        let words = "failclosed alpha bravo";
        let staff = app
            .create_staff("failclosed.admin", StaffRole::Admin, words)
            .await;
        let admin_token = app.token_for(&staff).await;

        app.passphrase_login(words).await.assert_status(200);

        hz_storage::testing::drop_staff_access_log_table(&app.sql)
            .await
            .unwrap();

        // User routes and user SSE streams never touch staff_access_log.
        app.get("/api/v1/letters/inbox")
            .user(&user)
            .send()
            .await
            .assert_status(200);
        app.get("/api/v1/support-resources")
            .send()
            .await
            .assert_status(200);
        let user_sse = app.get("/api/v1/events/stream").user(&user).stream().await;
        assert_eq!(user_sse.status, 200);
        drop(user_sse);

        // Staff REST endpoints refuse with 500 and emit no data or credentials.
        app.get("/api/v1/admin/dashboard")
            .staff(&admin_token)
            .send()
            .await
            .assert_error(500, "INTERNAL");
        let detail = app
            .get(&format!("/api/v1/admin/letters/{letter_id}"))
            .staff(&admin_token)
            .send()
            .await;
        detail.assert_error(500, "INTERNAL");
        assert!(!detail.text().contains(LETTER));

        let login = app.passphrase_login(words).await;
        login.assert_error(500, "INTERNAL");
        assert!(login.json().get("staffToken").is_none());
        assert!(login.set_cookie("46hz_admin").is_none());

        // Staff SSE streams refuse with 500.
        let staff_sse = app
            .get("/api/v1/events/stream")
            .staff(&admin_token)
            .stream()
            .await;
        assert_eq!(staff_sse.status, 500);
        let letter_sse = app
            .get(&format!("/api/v1/events/letters/{letter_id}"))
            .staff(&admin_token)
            .stream()
            .await;
        assert_eq!(letter_sse.status, 500);

        // MCP endpoints refuse with 500 and emit no RPC result or stream.
        app.get("/api/v1/mcp")
            .staff(&admin_token)
            .send()
            .await
            .assert_status(500);
        let mcp_sse = app
            .get("/api/v1/mcp")
            .staff(&admin_token)
            .header("accept", "text/event-stream")
            .stream()
            .await;
        assert_eq!(mcp_sse.status, 500);
        let mcp_post = app
            .post("/api/v1/mcp")
            .staff(&admin_token)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "get_runtime_settings", "arguments": {}}
            }))
            .send()
            .await;
        mcp_post.assert_status(500);
        assert!(mcp_post.json().get("result").is_none());
        app.delete("/api/v1/mcp")
            .staff(&admin_token)
            .send()
            .await
            .assert_status(500);

        app.close().await;
    }
}
