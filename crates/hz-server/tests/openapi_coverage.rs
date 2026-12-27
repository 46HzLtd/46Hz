//! OpenAPI completeness: every route mounted in `src/routes/**` and
//! `src/mcp/**` is documented (and vice versa), every documented operation
//! is really served by the router, and the spec-api §3.4 route list is
//! complete. Legacy aliases (`/api/health`, `/api/mcp`) are intentionally
//! undocumented.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use axum::http::Method;
use hz_core::{AccessLogOutcome, StaffRole};
use hz_server::access_log::ACTIVITY_ROUTE;
use hz_server::staff::authenticator::TicketPurpose;
use hz_server::testing::TestApp;
use hz_storage::StaffAccessLogQuery;
use serde_json::{Value, json};

type Operation = (String, String);

const ALIASES: &[&str] = &["/api/health", "/api/mcp"];
const METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "options", "head"];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The argument list of the call whose `(` is at `open`.
fn call_args(text: &str, open: usize) -> &str {
    let mut depth = 0usize;
    for (i, c) in text[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[open + 1..open + i];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced .route( call");
}

/// Method-router constructors in a `.route(path, …)` expression.
fn methods_in(expr: &str) -> Vec<String> {
    let bytes = expr.as_bytes();
    let mut found = Vec::new();
    for method in METHODS {
        let needle = format!("{method}(");
        let mut start = 0;
        while let Some(pos) = expr[start..].find(&needle) {
            let at = start + pos;
            let boundary =
                at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
            if boundary {
                found.push(method.to_uppercase());
            }
            start = at + needle.len();
        }
    }
    found
}

/// `(METHOD, path)` of every `.route("…", …)` in the server sources.
fn mounted_operations() -> BTreeSet<Operation> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root.join("routes"), &mut files);
    rust_files(&root.join("mcp"), &mut files);
    let mut ops = BTreeSet::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        let code: String = source
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut start = 0;
        while let Some(pos) = code[start..].find(".route(") {
            let open = start + pos + ".route".len();
            let args = call_args(&code, open);
            let path = args
                .split('"')
                .nth(1)
                .unwrap_or_else(|| panic!("route without a literal path in {}", file.display()))
                .to_owned();
            let methods = methods_in(&args[args.find(',').unwrap()..]);
            assert!(
                !methods.is_empty(),
                "no methods for {path} in {}",
                file.display()
            );
            if !ALIASES.contains(&path.as_str()) {
                for method in methods {
                    ops.insert((method, path.clone()));
                }
            }
            start = open + args.len();
        }
    }
    ops
}

fn documented_operations() -> BTreeSet<Operation> {
    let doc: serde_json::Value = serde_json::from_str(&hz_server::openapi::to_json()).unwrap();
    let mut ops = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            if METHODS.contains(&method.as_str()) {
                assert!(
                    operation.get("operationId").is_some(),
                    "{method} {path} has no operationId"
                );
                assert!(
                    operation.get("tags").is_some(),
                    "{method} {path} has no tag"
                );
                ops.insert((method.to_uppercase(), path.clone()));
            }
        }
    }
    ops
}

fn op(method: &str, path: &str) -> Operation {
    (method.to_owned(), format!("/api/v1{path}"))
}

/// spec-api §3.4 (plus the stage B / C additions).
fn spec_route_list() -> Vec<Operation> {
    vec![
        op("GET", "/health"),
        op("GET", "/config/public"),
        op("GET", "/diagnosis"),
        op("GET", "/diagnosis/ping"),
        op("GET", "/diagnosis/stream"),
        op("POST", "/session/onboard"),
        op("POST", "/session/recover"),
        op("GET", "/session/me"),
        op("POST", "/session/logout"),
        op("POST", "/session/rotate-code"),
        op("PATCH", "/session/preferences"),
        op("POST", "/session/consent"),
        // "My records" (compliance P11).
        op("GET", "/session/records"),
        op("GET", "/session/mailbox"),
        op("POST", "/session/mailbox/delete"),
        op("POST", "/letters/preview"),
        op("GET", "/letters/{id}/draft"),
        op("DELETE", "/letters/{id}/draft"),
        op("POST", "/letters"),
        op("GET", "/letters/inbox"),
        op("GET", "/letters/{id}"),
        op("POST", "/letters/{id}/expand"),
        op("PATCH", "/letters/{id}/reply-type"),
        op("DELETE", "/letters/{id}"),
        op("GET", "/reply-pool"),
        op("POST", "/letters/{id}/claim"),
        op("POST", "/letters/{id}/release"),
        op("GET", "/letters/{id}/reply-context"),
        op("POST", "/replies/coach"),
        op("POST", "/replies"),
        op("DELETE", "/replies/{id}"),
        op("POST", "/replies/{id}/feedback"),
        op("POST", "/replies/{id}/satisfaction"),
        op("POST", "/letters/{id}/comments"),
        op("DELETE", "/comments/{id}"),
        op("POST", "/ai/writing-sparks"),
        op("POST", "/ai/anonymize"),
        op("POST", "/translations"),
        op("GET", "/support-resources"),
        op("GET", "/events/stream"),
        op("GET", "/events/letters/{id}"),
        // Staff sign in with three generated words and the code of their
        // authenticator app, or with the code alone (no login id).
        op("POST", "/admin/login"),
        op("POST", "/admin/login/code"),
        op("POST", "/admin/logout"),
        op("GET", "/admin/session"),
        op("POST", "/admin/session/activity"),
        op("POST", "/admin/session/lock"),
        op("POST", "/admin/session/unlock"),
        // Personal staff accounts (compliance P5).
        op("GET", "/admin/account"),
        op("POST", "/admin/account/passphrase"),
        op("POST", "/admin/account/authenticator"),
        op("POST", "/admin/account/authenticator/confirm"),
        op("GET", "/admin/account/push"),
        op("POST", "/admin/account/push"),
        op("POST", "/admin/account/push/remove"),
        op("POST", "/admin/account/push/test"),
        op("GET", "/admin/staff"),
        op("POST", "/admin/staff"),
        op("PATCH", "/admin/staff/{id}"),
        op("POST", "/admin/staff/{id}/reset"),
        op("GET", "/admin/staff/{id}/events"),
        op("GET", "/admin/code-bans"),
        op("POST", "/admin/code-bans/lift"),
        op("GET", "/admin/dashboard"),
        op("GET", "/admin/operations-report"),
        op("GET", "/admin/letters"),
        op("GET", "/admin/letters/{id}"),
        op("POST", "/admin/letters/{id}/risk"),
        op("GET", "/admin/replies"),
        op("GET", "/admin/replies/{id}"),
        op("POST", "/admin/moderate"),
        op("POST", "/admin/trust-score"),
        op("GET", "/admin/reports"),
        op("GET", "/admin/users"),
        op("POST", "/admin/users/{id}/suspend"),
        op("POST", "/admin/users/{id}/unsuspend"),
        op("POST", "/admin/users/{id}/delete"),
        op("GET", "/admin/support-resources"),
        op("POST", "/admin/support-resources"),
        op("PUT", "/admin/support-resources/{id}"),
        op("DELETE", "/admin/support-resources/{id}"),
        op("GET", "/admin/moderation-log"),
        op("GET", "/admin/compliance"),
        op("POST", "/admin/compliance-packet"),
        // The counselor console (the letters of people aged 14 to 17).
        op("GET", "/admin/counsel/letters"),
        op("GET", "/admin/counsel/letters/{id}"),
        op("POST", "/admin/counsel/replies"),
        op("GET", "/admin/settings"),
        op("PUT", "/admin/settings"),
        op("POST", "/admin/settings/reset"),
        op("POST", "/admin/ai/test-connection"),
        op("POST", "/admin/ai/models"),
        op("GET", "/admin/ai/usage"),
        op("POST", "/admin/translations"),
        op("GET", "/admin/access-log"),
        op("POST", "/admin/access-log/reviews"),
        // Requests from authorities (compliance P9): the representative only.
        op("GET", "/admin/requests"),
        op("POST", "/admin/requests/holds"),
        op("POST", "/admin/requests/holds/{id}/extend"),
        op("POST", "/admin/requests/holds/{id}/release"),
        op("POST", "/admin/requests/provisions"),
        op("POST", "/admin/requests/own-records"),
        op("GET", "/admin/requests/provisions/{id}"),
        op("POST", "/admin/requests/provisions/{id}/receipt"),
        op("PUT", "/admin/requests/provisions/{id}/notice"),
        op("GET", "/admin/requests/register"),
        op("GET", "/admin/requests/report"),
        op("GET", "/mcp"),
        op("POST", "/mcp"),
        op("DELETE", "/mcp"),
        op("OPTIONS", "/mcp"),
    ]
}

#[test]
fn every_mounted_route_is_documented_and_vice_versa() {
    let mounted = mounted_operations();
    let documented = documented_operations();
    let undocumented: Vec<_> = mounted.difference(&documented).collect();
    assert!(
        undocumented.is_empty(),
        "mounted but undocumented: {undocumented:?}"
    );
    let phantom: Vec<_> = documented.difference(&mounted).collect();
    assert!(
        phantom.is_empty(),
        "documented but not mounted: {phantom:?}"
    );
    let missing: Vec<_> = spec_route_list()
        .into_iter()
        .filter(|o| !documented.contains(o))
        .collect();
    assert!(missing.is_empty(), "spec-api routes missing: {missing:?}");
    assert_eq!(documented.len(), spec_route_list().len(), "{documented:?}");
}

/// A documented path with its parameters filled in.
fn concrete_path(path: &str) -> String {
    path.replace("{id}", "probe-id")
}

#[tokio::test]
async fn every_documented_operation_is_served() {
    let app = TestApp::new().await;
    for (method, path) in documented_operations() {
        let concrete = concrete_path(&path);
        let res = app
            .request(Method::from_bytes(method.as_bytes()).unwrap(), &concrete)
            .send()
            .await;
        assert!(
            ![404, 405].contains(&res.status.as_u16()),
            "{method} {path} is not served: {} {}",
            res.status,
            res.text()
        );
    }
    app.close().await;
}

fn admin_request_body(method: &str, path: &str) -> Option<Value> {
    match (method, path) {
        ("POST", "/api/v1/admin/moderate") => {
            Some(json!({"targetType": "LETTER", "targetId": "probe-id", "status": "APPROVED"}))
        }
        ("POST", "/api/v1/admin/letters/{id}/risk") => Some(json!({"riskLevel": "HIGH"})),
        ("POST", "/api/v1/admin/trust-score") => Some(json!({
            "targetType": "USER", "targetId": "probe-id", "trustScore": 50, "reason": "checked"
        })),
        ("POST", "/api/v1/admin/users/{id}/suspend")
        | ("POST", "/api/v1/admin/users/{id}/unsuspend") => Some(json!({})),
        ("POST", "/api/v1/admin/users/{id}/delete") => {
            Some(json!({"anonymousHandle": "Letter AAAAA", "reason": "on request"}))
        }
        ("POST", "/api/v1/admin/support-resources")
        | ("PUT", "/api/v1/admin/support-resources/{id}") => Some(json!({
            "title": "청소년 상담전화 (1388)",
            "description": "24시간 청소년 상담",
            "region": "KR",
            "language": "ko",
            "phone": "1388",
            "active": true
        })),
        ("PUT", "/api/v1/admin/settings") => Some(json!({"brandName": "46Hz"})),
        ("POST", "/api/v1/admin/ai/test-connection") => Some(json!({})),
        ("POST", "/api/v1/admin/ai/models") => Some(json!({})),
        ("POST", "/api/v1/admin/compliance-packet") => Some(json!({"targetId": "probe-id"})),
        ("POST", "/api/v1/admin/account/passphrase") => {
            Some(json!({"currentPassphrase": "not their words"}))
        }
        ("POST", "/api/v1/admin/staff") => Some(json!({
            "loginId": "coverage.created",
            "displayName": "Coverage Created",
            "role": "MODERATOR"
        })),
        ("PATCH", "/api/v1/admin/staff/{id}") => Some(json!({"displayName": "Renamed"})),
        ("POST", "/api/v1/admin/access-log/reviews") => Some(json!({})),
        ("POST" | "PUT" | "PATCH", _)
            if path != "/api/v1/admin/settings/reset"
                && path != "/api/v1/admin/staff/{id}/reset" =>
        {
            Some(json!({}))
        }
        _ => None,
    }
}

/// Routes a MODERATOR reaches: moderation, the counselor console, its own
/// account, and the public sign-in routes (any caller). ADMIN-only and
/// representative-only routes (`users`, `staff`, `code-bans`, `settings`,
/// `resources`, `access-log`, `requests`, `compliance-packet`) stay
/// `403 FORBIDDEN`.
fn moderator_may(path: &str) -> bool {
    !(path.starts_with("/api/v1/admin/users")
        || path.starts_with("/api/v1/admin/staff")
        || path.starts_with("/api/v1/admin/code-bans")
        || path.starts_with("/api/v1/admin/settings")
        || path.starts_with("/api/v1/admin/ai/")
        || path.starts_with("/api/v1/admin/support-resources")
        || path.starts_with("/api/v1/admin/access-log")
        || path.starts_with("/api/v1/admin/requests")
        || path == "/api/v1/admin/compliance-packet")
}

/// The role matrix for MODERATOR on every mounted admin route: reaches
/// moderation, the counselor console and its own account; `403 FORBIDDEN` on
/// every ADMIN-only and representative-only route.
#[tokio::test]
async fn a_moderator_reaches_moderation_and_counsel_and_no_admin_route() {
    let app = TestApp::new().await;
    let moderator = app.moderator_token();
    let mut reached_counsel = BTreeSet::new();
    for (method, path) in mounted_operations()
        .into_iter()
        .filter(|(_, p)| p.starts_with("/api/v1/admin/"))
    {
        // Signing out would end the token the rest of the matrix uses.
        if path == "/api/v1/admin/logout" {
            continue;
        }
        let mut req = app
            .request(
                Method::from_bytes(method.as_bytes()).unwrap(),
                &concrete_path(&path),
            )
            .ip(&app.next_ip())
            .staff(&moderator);
        if let Some(body) = admin_request_body(&method, &path) {
            req = req.json(&body);
        }
        let res = req.send().await;
        if moderator_may(&path) {
            assert_ne!(res.status, 403, "{method} {path}: {}", res.text());
            if path.starts_with("/api/v1/admin/counsel/") {
                reached_counsel.insert(format!("{method} {path}"));
            }
        } else {
            res.assert_error(403, "FORBIDDEN");
        }
    }
    assert_eq!(
        reached_counsel.into_iter().collect::<Vec<_>>(),
        [
            "GET /api/v1/admin/counsel/letters",
            "GET /api/v1/admin/counsel/letters/{id}",
            "POST /api/v1/admin/counsel/replies"
        ]
    );
    app.close().await;
}

#[tokio::test]
async fn every_staff_route_sse_and_mcp_writes_an_access_log_row() {
    let app = TestApp::new().await;
    let mounted = mounted_operations();
    let admin_ops: BTreeSet<Operation> = mounted
        .iter()
        .filter(|(_, p)| p.starts_with("/api/v1/admin/"))
        .cloned()
        .collect();
    let mut visited = BTreeSet::new();

    let list_all = || async {
        app.storage()
            .list_staff_access_logs(StaffAccessLogQuery {
                page: 0,
                page_size: 200,
                ..Default::default()
            })
            .await
            .unwrap()
    };

    // 1. Login, session and logout with a temporary staff account so the main admin token stays active.
    let words = "alpha bravo charlie";
    let login_actor = app
        .create_staff("coverage.actor", StaffRole::Admin, words)
        .await;
    let before = list_all().await.total_count;
    let login_res = app
        .post("/api/v1/admin/login")
        .ip(&app.next_ip())
        .header("x-hz-client", "maui")
        .json(&json!({"passphrase": words}))
        .send()
        .await;
    login_res.assert_status(202);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1, "POST /api/v1/admin/login");
    assert_eq!(after.rows[0].task, "POST /api/v1/admin/login");
    assert_eq!(after.rows[0].staff_id, login_actor.id);
    assert_eq!(after.rows[0].outcome, AccessLogOutcome::Allowed);
    visited.insert(("POST".to_owned(), "/api/v1/admin/login".to_owned()));

    // A wrong code of somebody who knows the words is an entry of the account.
    let code_step = |code: String| {
        let request = app
            .post("/api/v1/admin/login/code")
            .ip(&app.next_ip())
            .header("x-hz-client", "maui")
            .json(&json!({"ticket": login_res.json()["ticket"], "code": code}));
        async move { request.send().await }
    };
    let before = after.total_count;
    code_step("no code".to_owned())
        .await
        .assert_error(401, "STAFF_CODE_INVALID");
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1, "a refused code");
    assert_eq!(after.rows[0].task, "POST /api/v1/admin/login/code");
    assert_eq!(after.rows[0].staff_id, login_actor.id);
    assert_eq!(after.rows[0].outcome, AccessLogOutcome::Denied);
    let secret = app
        .state
        .staff_crypto
        .open_ticket(
            login_res.json()["ticket"].as_str().unwrap(),
            TicketPurpose::SignIn,
            app.now(),
        )
        .and_then(|ticket| ticket.new_app)
        .expect("an app to register");
    let signed_in = code_step(app.code_now(&secret)).await;
    signed_in.assert_status(200);
    let temp_token = signed_in.json()["staffToken"].as_str().unwrap().to_owned();
    let after = list_all().await;
    assert_eq!(
        after.total_count,
        before + 2,
        "POST /api/v1/admin/login/code"
    );
    assert_eq!(after.rows[0].task, "POST /api/v1/admin/login/code");
    assert_eq!(after.rows[0].outcome, AccessLogOutcome::Allowed);
    visited.insert(("POST".to_owned(), "/api/v1/admin/login/code".to_owned()));

    // The activity ping of an open console is the one call without an entry.
    let before = after.total_count;
    app.post(ACTIVITY_ROUTE)
        .ip(&app.next_ip())
        .staff(&temp_token)
        .json(&json!({}))
        .send()
        .await
        .assert_status(200);
    let after = list_all().await;
    assert_eq!(after.total_count, before, "{ACTIVITY_ROUTE}");
    visited.insert(("POST".to_owned(), ACTIVITY_ROUTE.to_owned()));

    let before = after.total_count;
    app.get("/api/v1/admin/session")
        .ip(&app.next_ip())
        .staff(&temp_token)
        .send()
        .await
        .assert_status(200);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1, "GET /api/v1/admin/session");
    assert_eq!(after.rows[0].task, "GET /api/v1/admin/session");
    visited.insert(("GET".to_owned(), "/api/v1/admin/session".to_owned()));

    let before = after.total_count;
    app.post("/api/v1/admin/logout")
        .ip(&app.next_ip())
        .staff(&temp_token)
        .send()
        .await
        .assert_status(204);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1, "POST /api/v1/admin/logout");
    assert_eq!(after.rows[0].task, "POST /api/v1/admin/logout");
    visited.insert(("POST".to_owned(), "/api/v1/admin/logout".to_owned()));

    // 2. Every other mounted `/api/v1/admin/*` operation.
    let admin_token = app.admin_token();
    for (method, path) in &admin_ops {
        if visited.contains(&(method.clone(), path.clone())) {
            continue;
        }
        let concrete = concrete_path(path);
        let before = list_all().await.total_count;
        let mut req = app
            .request(Method::from_bytes(method.as_bytes()).unwrap(), &concrete)
            .ip(&app.next_ip())
            .staff(&admin_token);
        if let Some(body) = admin_request_body(method, path) {
            req = req.json(&body);
        }
        let _res = req.send().await;
        let after = list_all().await;
        assert_eq!(
            after.total_count,
            before + 1,
            "missing staff_access_log row for {method} {path}"
        );
        assert_eq!(after.rows[0].task, format!("{method} {path}"));
        visited.insert((method.clone(), path.clone()));
    }
    assert_eq!(visited, admin_ops);

    // 3. Staff SSE streams (`/api/v1/events/stream` and `/api/v1/events/letters/{id}`).
    for (path, expected_task, expected_target_id) in [
        ("/api/v1/events/stream", "SSE /api/v1/events/stream", None),
        (
            "/api/v1/events/letters/probe-id",
            "SSE /api/v1/events/letters/{id}",
            Some("probe-id"),
        ),
    ] {
        let before = list_all().await.total_count;
        let stream = app
            .get(path)
            .ip(&app.next_ip())
            .staff(&admin_token)
            .stream()
            .await;
        assert_eq!(stream.status, 200, "{path}");
        drop(stream);
        let after = list_all().await;
        assert_eq!(after.total_count, before + 1, "{expected_task}");
        assert_eq!(after.rows[0].task, expected_task);
        assert_eq!(after.rows[0].target_id.as_deref(), expected_target_id);
        assert_eq!(after.rows[0].outcome, AccessLogOutcome::Allowed);
    }

    // 4. MCP operations (`GET` JSON, `GET` SSE, `POST` tool/resource/denied, `DELETE`).
    let before = list_all().await.total_count;
    app.get("/api/v1/mcp")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .send()
        .await
        .assert_status(200);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1);
    assert_eq!(after.rows[0].task, "GET /api/v1/mcp");

    let before = after.total_count;
    let mcp_stream = app
        .get("/api/v1/mcp")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .header("accept", "text/event-stream")
        .stream()
        .await;
    assert_eq!(mcp_stream.status, 200);
    drop(mcp_stream);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1);
    assert_eq!(after.rows[0].task, "SSE /api/v1/mcp");

    let before = after.total_count;
    app.post("/api/v1/mcp")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "get_runtime_settings", "arguments": {}}
        }))
        .send()
        .await
        .assert_status(200);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1);
    assert_eq!(after.rows[0].task, "MCP tools/call:get_runtime_settings");
    assert_eq!(after.rows[0].target_kind.as_deref(), Some("MCP_TOOL"));

    let before = after.total_count;
    app.post("/api/v1/mcp")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "resources/read",
            "params": {"uri": "46hz://system/settings"}
        }))
        .send()
        .await
        .assert_status(200);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1);
    assert_eq!(
        after.rows[0].task,
        "MCP resources/read:46hz://system/settings"
    );
    assert_eq!(after.rows[0].target_kind.as_deref(), Some("MCP_RESOURCE"));

    let before = after.total_count;
    app.post("/api/v1/mcp")
        .ip(&app.next_ip())
        .moderator()
        .json(&json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}))
        .send()
        .await
        .assert_status(403);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1);
    assert_eq!(after.rows[0].outcome, AccessLogOutcome::Denied);

    let before = after.total_count;
    app.delete("/api/v1/mcp")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .send()
        .await
        .assert_status(204);
    let after = list_all().await;
    assert_eq!(after.total_count, before + 1);
    assert_eq!(after.rows[0].task, "DELETE /api/v1/mcp");

    // 5. User routes and user SSE streams write ZERO `staff_access_log` rows.
    let user = app.onboard().await;
    let before_user = list_all().await.total_count;
    app.get("/api/v1/letters/inbox")
        .user(&user)
        .send()
        .await
        .assert_status(200);
    app.get("/api/v1/support-resources")
        .send()
        .await
        .assert_status(200);
    let user_stream = app.get("/api/v1/events/stream").user(&user).stream().await;
    assert_eq!(user_stream.status, 200);
    drop(user_stream);
    let user_letter_stream = app
        .get("/api/v1/events/letters/probe-id")
        .user(&user)
        .stream()
        .await;
    assert_eq!(user_letter_stream.status, 200);
    drop(user_letter_stream);
    app.get("/api/v1/diagnosis")
        .ip(&app.next_ip())
        .send()
        .await
        .assert_status(200);
    app.get("/api/v1/diagnosis")
        .ip(&app.next_ip())
        .user(&user)
        .send()
        .await
        .assert_status(200);
    app.get("/api/v1/diagnosis")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .send()
        .await
        .assert_status(200);
    app.get("/api/v1/diagnosis/ping")
        .ip(&app.next_ip())
        .send()
        .await
        .assert_status(200);
    app.get("/api/v1/diagnosis/ping")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .send()
        .await
        .assert_status(200);
    let diag_stream = app
        .get("/api/v1/diagnosis/stream")
        .ip(&app.next_ip())
        .stream()
        .await;
    assert_eq!(diag_stream.status, 200);
    drop(diag_stream);
    let diag_admin_stream = app
        .get("/api/v1/diagnosis/stream")
        .ip(&app.next_ip())
        .staff(&admin_token)
        .stream()
        .await;
    assert_eq!(diag_admin_stream.status, 200);
    drop(diag_admin_stream);
    let after_user = list_all().await.total_count;
    assert_eq!(
        after_user, before_user,
        "user endpoints must never write to staff_access_log"
    );

    app.close().await;
}
