//! MCP server (`/api/v1/mcp`): the 15 v0.2.2 protocol assertions
//! (`tests/api/mcp.test.ts`), the remaining dispatch rules of spec-api §8.4
//! and the new authentication (ADMIN token, `HZ_MCP_TOKEN`, loopback).

mod flow;

use std::net::SocketAddr;
use std::time::Duration;

use flow::*;
use hz_server::auth::token_digest;
use hz_server::config::Secret;
use hz_server::testing::{TestApp, TestRequest, TestResponse, TestStream};
use serde_json::{Value, json};

const MCP: &str = "/api/v1/mcp";
const MCP_TOKEN: &str = "mcp-test-token-0123456789-abcdefghij";
const REAL_KEY: &str = "AQ.real-provider-key";
const EVENTS: &str = "/api/v1/events/stream";

fn remote() -> SocketAddr {
    SocketAddr::from(([203, 0, 113, 50], 51_000))
}

async fn rpc_as(req: TestRequest<'_>, body: Value) -> TestResponse {
    req.json(&body).send().await
}

/// A loopback call (authorized by `HZ_MCP_ALLOW_LOOPBACK`, on in development).
async fn rpc(app: &TestApp, body: Value) -> TestResponse {
    rpc_as(app.post(MCP), body).await
}

async fn call_tool(app: &TestApp, name: &str, arguments: Value) -> Value {
    let res = rpc(
        app,
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
    )
    .await;
    res.assert_status(200);
    res.json()["result"].clone()
}

/// The pretty JSON text of a tool result.
fn tool_json(result: &Value) -> Value {
    assert_eq!(result["content"][0]["type"], "text");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\n  "), "pretty-printed (2 spaces)");
    serde_json::from_str(text).unwrap()
}

fn rpc_error(res: &TestResponse) -> (i64, String) {
    let body = res.json();
    (
        body["error"]["code"].as_i64().unwrap(),
        body["error"]["message"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn protocol_parity_with_v022() {
    for app in TestApp::engines().await {
        // 1. discovery
        let res = app.get(MCP).send().await;
        res.assert_status(200);
        let d = res.json();
        assert_eq!(d["jsonrpc"], "2.0");
        assert_eq!(d["server"]["name"], "46hz-mcp-server");
        assert_eq!(d["server"]["protocolVersion"], "2024-11-05");
        assert_eq!(
            d["server"]["version"],
            app.state.settings().brand_version.as_str()
        );
        assert_eq!(d["prompts"], json!([]));
        assert_eq!(d["capabilities"]["tools"]["listChanged"], false);
        let names: Vec<_> = d["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        for name in [
            "get_runtime_settings",
            "query_resonance_status",
            "inspect_moderation_queue",
            "diagnose_letter_pipeline",
            "verify_data_contract",
        ] {
            assert!(names.contains(&name.to_owned()), "{name}");
        }
        assert!(res.header("mcp-session-id").is_some());
        assert_eq!(res.header("access-control-allow-origin"), Some("*"));

        // 2. initialize (+ 11. session header)
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        )
        .await;
        res.assert_status(200);
        let init = res.json();
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["serverInfo"]["name"], "46hz-mcp-server");
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(res.header("content-type"), Some("application/json"));
        let session = res.header("mcp-session-id").unwrap().to_owned();
        assert_eq!(session.len(), 36, "UUID v4");
        let echoed = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": " 2025-03-26 "}}),
        )
        .await;
        assert_eq!(echoed.json()["result"]["protocolVersion"], "2025-03-26");

        // 3. ping
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": "ping-1", "method": "ping"}),
        )
        .await;
        assert_eq!(
            res.json(),
            json!({"jsonrpc": "2.0", "id": "ping-1", "result": {}})
        );

        // 4. tools/list
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
        )
        .await;
        let tools = res.json()["result"]["tools"].as_array().unwrap().clone();
        assert_eq!(tools.len(), 5);
        let diagnose = tools
            .iter()
            .find(|t| t["name"] == "diagnose_letter_pipeline")
            .unwrap();
        assert_eq!(diagnose["inputSchema"]["required"], json!(["text"]));

        // 5. get_runtime_settings never reveals the key
        app.set_settings(|s| s.ai_api_key = REAL_KEY.into());
        let result = call_tool(&app, "get_runtime_settings", json!({})).await;
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("AQ."), "{text}");
        let settings = tool_json(&result);
        assert_eq!(settings["brandName"], "46Hz");
        assert_eq!(settings["aiApiKey"], "********");
        assert!(result.get("isError").is_none());

        // 6. verify_data_contract
        let result = call_tool(&app, "verify_data_contract", json!({})).await;
        let report = tool_json(&result);
        assert_eq!(report["ok"], true, "{report}");
        assert!(report["models"].as_array().unwrap().len() >= 8);
        assert_eq!(result["isError"], false);

        // 7. inspect_moderation_queue: metadata only, both pools (each
        // letter names its pool: a minor's letter is the counselors')
        let writer = app.onboard().await;
        let pending = submitted_letter(&app, &writer, LETTER).await;
        let young = app.onboard_minor().await;
        let minors = submitted_letter(&app, &young, LETTER).await;
        let result = call_tool(&app, "inspect_moderation_queue", json!({"limit": 5})).await;
        let queue = tool_json(&result);
        let letters = queue["pendingLetters"].as_array().unwrap();
        assert_eq!(letters.len(), 2);
        assert_eq!(queue["pendingQueueCount"], 2);
        let pool_of = |id: &str| {
            letters
                .iter()
                .find(|item| item["id"] == id)
                .map(|item| item["pool"].clone())
        };
        assert_eq!(pool_of(&pending), Some(json!("PEER")));
        assert_eq!(pool_of(&minors), Some(json!("COUNSELOR")));
        for item in letters {
            for secret in ["rawText", "processedText", "authorId"] {
                assert!(item.get(secret).is_none(), "{secret}");
            }
            assert!(item["_count"]["replies"].is_number());
        }
        assert!(
            !result.to_string().contains("lonely at work"),
            "no letter text"
        );
        for author in [&writer.id, &young.id] {
            assert!(!result.to_string().contains(author), "no author ids");
        }
        assert_eq!(queue["recentModerationEvents"][0]["action"], "SUBMITTED");

        // What a person wrote in a report is theirs, and never masked: the
        // event is listed without it.
        let reporter = app.onboard().await;
        let responder = app.onboard().await;
        let answered = approved_letter(&app, &reporter).await;
        let reply = replied(&app, &responder, &answered).await;
        approve_reply(&app, &reply).await;
        app.advance(chrono::Duration::seconds(1));
        app.post(&format!("/api/v1/replies/{reply}/feedback"))
            .user(&reporter)
            .json(&json!({"tooJudgmental": true, "reportReason": "저를 비웃었어요 010-5555-6666"}))
            .send()
            .await
            .assert_status(201);
        let result = call_tool(&app, "inspect_moderation_queue", json!({"limit": 5})).await;
        let queue = tool_json(&result);
        let reported = &queue["recentModerationEvents"][0];
        assert_eq!(reported["action"], "REPORTED");
        assert!(reported["reason"].is_null(), "{reported}");
        assert!(!result.to_string().contains("비웃었어요"));
        // 8. diagnose_letter_pipeline (no persistence)
        let result = call_tool(
            &app,
            "diagnose_letter_pipeline",
            json!({"text": "요즘 직장 때문에 너무 불안하고 외로워요. 매일 밤 잠을 이루지 못해요.", "language": "ko_KR", "preferredReplyType": "COMFORT"}),
        )
        .await;
        let diagnosis = tool_json(&result);
        assert!(diagnosis["processedText"].is_string());
        assert!(diagnosis["risk"]["level"].is_string());
        assert!(diagnosis["emotionTags"].is_array());
        assert!(diagnosis["durationMs"].is_number());
        assert_eq!(diagnosis["desiredReplyType"], "COMFORT");
        let missing = call_tool(&app, "diagnose_letter_pipeline", json!({"text": "   "})).await;
        assert_eq!(missing["isError"], true);
        assert_eq!(
            missing["content"][0]["text"],
            "Missing required argument 'text'"
        );
        let unknown = call_tool(&app, "no_such_tool", json!({})).await;
        assert_eq!(unknown["isError"], true);
        assert_eq!(unknown["content"][0]["text"], "Unknown tool: no_such_tool");

        // 9. unknown method → HTTP 404 -32601
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 99, "method": "unsupported/method"}),
        )
        .await;
        res.assert_status(404);
        assert_eq!(
            rpc_error(&res),
            (
                -32601,
                "Method not found: 'unsupported/method' is not supported.".to_owned()
            )
        );
        assert_eq!(res.json()["id"], 99);

        // 10. resources
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 4, "method": "resources/list"}),
        )
        .await;
        let resources = res.json()["result"]["resources"]
            .as_array()
            .unwrap()
            .clone();
        assert!(!resources.is_empty());
        assert!(
            resources
                .iter()
                .all(|r| r["mimeType"] == "application/json")
        );
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": {"uri": "46hz://system/resonance"}}),
        )
        .await;
        res.assert_status(200);
        let content = &res.json()["result"]["contents"][0];
        assert_eq!(content["uri"], "46hz://system/resonance");
        let resonance: Value = serde_json::from_str(content["text"].as_str().unwrap()).unwrap();
        assert_eq!(resonance["baseFrequencyHz"], 7.83);
        assert_eq!(resonance["seventhHarmonicHz"], 45.9);
        assert_eq!(resonance["defaultMaxReplies"], 7);
        assert_eq!(resonance["leaseDurationMinutes"], 15);
        for uri in ["46hz://system/settings", "46hz://system/contract"] {
            let res = rpc(
                &app,
                json!({"jsonrpc": "2.0", "id": 6, "method": "resources/read", "params": {"uri": uri}}),
            )
            .await;
            res.assert_status(200);
            assert!(!res.text().contains(REAL_KEY));
        }

        // 11. notifications/initialized with the session header → 202, echoed
        let res = app
            .post(MCP)
            .header("mcp-session-id", &session)
            .json(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .send()
            .await;
        res.assert_status(202);
        assert!(res.body.is_empty());
        assert_eq!(res.header("mcp-session-id"), Some(session.as_str()));
        assert!(res.header("content-type").is_none());

        // 12. prompts/list
        let res = rpc(
            &app,
            json!({"jsonrpc": "2.0", "id": 8, "method": "prompts/list"}),
        )
        .await;
        assert_eq!(res.json()["result"]["prompts"], json!([]));

        // 13. DELETE echoes the session
        let res = app
            .delete(MCP)
            .header("Mcp-Session-Id", "test-session-id")
            .send()
            .await;
        res.assert_status(204);
        assert_eq!(res.header("mcp-session-id"), Some("test-session-id"));

        // 14. OPTIONS (never authenticated)
        let res = app
            .request(axum::http::Method::OPTIONS, MCP)
            .peer(remote())
            .send()
            .await;
        res.assert_status(204);
        assert!(
            res.header("access-control-allow-methods")
                .unwrap()
                .contains("POST")
        );
        assert_eq!(
            res.header("access-control-allow-headers"),
            Some("Content-Type, Mcp-Session-Id, Authorization, Accept")
        );
        assert!(
            res.header("access-control-expose-headers")
                .unwrap()
                .contains("Mcp-Session-Id")
        );
        assert_eq!(res.header("access-control-max-age"), Some("86400"));
        assert_eq!(res.header("access-control-allow-origin"), Some("*"));
        assert!(res.header("mcp-session-id").is_none());

        // 15. GET with Accept: text/event-stream
        let mut stream = app
            .get(MCP)
            .header("accept", "text/event-stream")
            .stream()
            .await;
        assert_eq!(stream.status, 200);
        assert_eq!(
            stream.headers.get("content-type").unwrap(),
            "text/event-stream"
        );
        assert_eq!(
            stream.headers.get("cache-control").unwrap(),
            "no-cache, no-transform"
        );
        assert!(stream.headers.get("mcp-session-id").is_some());
        assert_eq!(
            stream.next_frame(Duration::from_secs(5)).await.as_deref(),
            Some(": connection established\n\n")
        );
        app.close().await;
    }
}

#[tokio::test]
async fn dispatch_edge_cases() {
    let app = TestApp::new().await;
    let parse = app
        .post(MCP)
        .raw_body("application/json", "{not json")
        .send()
        .await;
    parse.assert_status(400);
    assert_eq!(
        rpc_error(&parse),
        (
            -32700,
            "Parse error: Invalid JSON was received by the server.".to_owned()
        )
    );
    assert_eq!(parse.json()["id"], Value::Null);
    let empty = app.post(MCP).send().await;
    assert_eq!(rpc_error(&empty).0, -32700);

    let res = rpc(&app, json!({"jsonrpc": "2.0", "id": 1})).await;
    res.assert_status(400);
    assert_eq!(
        rpc_error(&res),
        (
            -32600,
            "Invalid Request: 'method' field is required.".to_owned()
        )
    );
    assert_eq!(res.json()["id"], 1);
    let batch = rpc(&app, json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}])).await;
    assert_eq!(batch.status, 400);
    assert_eq!(rpc_error(&batch).0, -32600);

    let res = rpc(&app, json!({"id": 2, "method": "tools/call", "params": {}})).await;
    res.assert_status(400);
    assert_eq!(
        rpc_error(&res),
        (
            -32602,
            "Invalid params: 'name' is required for tools/call.".to_owned()
        )
    );
    let res = rpc(
        &app,
        json!({"id": 3, "method": "resources/read", "params": {"uri": ""}}),
    )
    .await;
    res.assert_status(400);
    assert_eq!(rpc_error(&res).0, -32602);
    let res = rpc(
        &app,
        json!({"id": 4, "method": "resources/read", "params": {"uri": "46hz://nope"}}),
    )
    .await;
    res.assert_status(200);
    assert_eq!(
        rpc_error(&res),
        (-32000, "Resource not found: 46hz://nope".to_owned())
    );
    let res = rpc(&app, json!({"id": 5, "method": "prompts/get"})).await;
    res.assert_status(200);
    assert_eq!(rpc_error(&res), (-32602, "Prompt not found".to_owned()));
    let res = rpc(&app, json!({"id": 6, "method": "resources/templates/list"})).await;
    assert_eq!(res.json()["result"], json!({"resourceTemplates": []}));
    let res = rpc(
        &app,
        json!({"id": 7, "method": "logging/setLevel", "params": {"level": "info"}}),
    )
    .await;
    assert_eq!(res.json()["result"], json!({}));
    let res = rpc(&app, json!({"id": 8, "method": "completion/complete"})).await;
    assert_eq!(res.json()["result"], json!({"completion": {"values": []}}));

    // Notifications: `notifications/*`, `$/…`, and id-less unknown methods.
    for body in [
        json!({"method": "notifications/cancelled"}),
        json!({"id": 9, "method": "$/progress"}),
        json!({"method": "unknown/thing"}),
        json!({"method": "logging/setLevel"}),
    ] {
        let res = rpc(&app, body.clone()).await;
        assert_eq!(res.status.as_u16(), 202, "{body}");
        assert!(res.body.is_empty());
    }
    // Implemented methods without an id still answer (id null).
    let res = rpc(&app, json!({"method": "ping"})).await;
    assert_eq!(
        res.json(),
        json!({"jsonrpc": "2.0", "id": null, "result": {}})
    );

    // Non-object arguments are treated as `{}`; limits follow JS Number().
    let result = call_tool(&app, "inspect_moderation_queue", json!("x")).await;
    assert!(tool_json(&result)["pendingLetters"].is_array());
    let status = tool_json(&call_tool(&app, "query_resonance_status", json!({})).await);
    assert_eq!(status["schumannHarmonics"]["baseFrequencyHz"], 7.83);
    assert_eq!(status["claimingLease"]["leaseDurationMinutes"], 15);
    assert_eq!(status["letterPool"]["totalApprovedLetters"], 0);
    // A client-supplied session id is reused.
    let res = app
        .post(MCP)
        .header("mcp-session-id", "  agent-7  ")
        .json(&json!({"id": 1, "method": "ping"}))
        .send()
        .await;
    assert_eq!(res.header("mcp-session-id"), Some("agent-7"));
    app.close().await;
}

#[tokio::test]
async fn resonance_status_counts_pool_and_leases() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let first = approved_letter(&app, &writer).await;
        approved_letter(&app, &writer).await;
        submitted_letter(&app, &writer, &format!("{LETTER} Pending MCP check.")).await;
        // A letter of someone aged 14 to 17 is counselors', never in the peer counts.
        let young = app.onboard_minor().await;
        let theirs = submitted_letter(&app, &young, LETTER).await;
        approve_letter(&app, &theirs).await;
        claim(&app, &responder, &first).await.assert_status(200);
        let status = tool_json(&call_tool(&app, "query_resonance_status", json!({})).await);
        assert_eq!(status["letterPool"]["totalApprovedLetters"], 2);
        assert_eq!(status["letterPool"]["availableNowLetters"], 2);
        assert_eq!(status["letterPool"]["claimableNowLetters"], 2);
        assert_eq!(status["claimingLease"]["activeClaims"], 1);
        assert_eq!(
            status["claimingLease"]["expiredOrSkippedMatches"],
            Value::Null
        );
        assert_eq!(status["delivery"]["deliveryDelaySeconds"], 0);
        app.advance(chrono::Duration::minutes(16));
        let status = tool_json(&call_tool(&app, "query_resonance_status", json!({})).await);
        assert_eq!(
            status["claimingLease"]["activeClaims"], 0,
            "the lease elapsed"
        );
        app.close().await;
    }
}

#[tokio::test]
async fn authentication_and_authorization() {
    for app in TestApp::engines_with(|b| {
        b.config(|c| c.mcp_token = Some(Secret::new(MCP_TOKEN.as_bytes().to_vec())))
    })
    .await
    {
        let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        let user = app.onboard().await;

        // Remote, unauthenticated.
        let res = rpc_as(app.post(MCP).peer(remote()), ping.clone()).await;
        res.assert_status(401);
        assert_eq!(
            res.json(),
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32001, "message": "Unauthorized"}})
        );
        assert_eq!(res.header("www-authenticate"), Some("Bearer"));
        assert_eq!(res.header("access-control-allow-origin"), Some("*"));
        app.get(MCP).peer(remote()).send().await.assert_status(401);
        app.delete(MCP)
            .peer(remote())
            .send()
            .await
            .assert_status(401);
        // Loopback behind a proxy is not local.
        rpc_as(app.post(MCP).ip("198.51.100.4"), ping.clone())
            .await
            .assert_status(401);
        // Users, wrong tokens and moderators.
        rpc_as(app.post(MCP).peer(remote()).user(&user), ping.clone())
            .await
            .assert_status(401);
        rpc_as(
            app.post(MCP).peer(remote()).bearer("wrong-token"),
            ping.clone(),
        )
        .await
        .assert_status(401);
        let res = rpc_as(app.post(MCP).peer(remote()).moderator(), ping.clone()).await;
        res.assert_status(403);
        assert_eq!(rpc_error(&res), (-32003, "Forbidden".to_owned()));

        // ADMIN token (header, Bearer, same-origin cookie) and the MCP token.
        rpc_as(app.post(MCP).peer(remote()).admin(), ping.clone())
            .await
            .assert_status(200);
        let admin = app.admin_token();
        rpc_as(app.post(MCP).peer(remote()).bearer(&admin), ping.clone())
            .await
            .assert_status(200);
        rpc_as(
            app.post(MCP)
                .peer(remote())
                .cookie(&format!("46hz_admin={admin}")),
            ping.clone(),
        )
        .await
        .assert_status(200);
        rpc_as(
            app.post(MCP)
                .peer(remote())
                .cookie(&format!("46hz_admin={admin}"))
                .header("origin", "https://evil.example")
                .header("host", "api.46hz.test"),
            ping.clone(),
        )
        .await
        .assert_status(401);
        rpc_as(app.post(MCP).peer(remote()).bearer(MCP_TOKEN), ping.clone())
            .await
            .assert_status(200);
        app.get(MCP)
            .peer(remote())
            .bearer(MCP_TOKEN)
            .send()
            .await
            .assert_status(200);
        // The legacy alias shares the policy.
        rpc_as(app.post("/api/mcp").peer(remote()), ping.clone())
            .await
            .assert_status(401);
        rpc_as(app.post("/api/mcp"), ping.clone())
            .await
            .assert_status(200);
        app.close().await;
    }

    // Loopback access can be switched off (the production default).
    let app = TestApp::builder()
        .config(|c| c.mcp_allow_loopback = false)
        .build()
        .await;
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    rpc(&app, ping.clone()).await.assert_status(401);
    rpc_as(app.post(MCP).admin(), ping).await.assert_status(200);
    app.close().await;
}

async fn open_idle(request: TestRequest<'_>) -> TestStream {
    request.header("accept", "text/event-stream").stream().await
}

/// An idle stream that answered `200` and sent its first comment.
async fn open_ready(request: TestRequest<'_>) -> TestStream {
    let mut stream = open_idle(request).await;
    assert_eq!(stream.status, 200);
    assert_eq!(
        stream
            .next_frame(std::time::Duration::from_secs(5))
            .await
            .as_deref(),
        Some(": connection established\n\n")
    );
    stream
}

fn staff_slot(token: &str) -> String {
    let digest: String = token_digest(token)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("staff:{digest}")
}

/// The idle SSE stream takes a slot under the same caps as `/events/stream`:
/// four per staff token (shared with the event streams) or per `HZ_MCP_TOKEN`,
/// `sseMaxStreamsPerIp` per client IP key for the credential-less loopback
/// grant (staff and `HZ_MCP_TOKEN` streams are exempt); beyond either `429`
/// before the stream starts, and a slot frees as soon as a stream goes away.
#[tokio::test]
async fn idle_streams_share_the_sse_caps() {
    for app in TestApp::engines_with(|b| {
        b.config(|c| c.mcp_token = Some(Secret::new(MCP_TOKEN.as_bytes().to_vec())))
    })
    .await
    {
        // Per staff token (each stream from its own IP, so only the token caps).
        let token = app.admin_token();
        let mut held = Vec::new();
        for i in 0..4 {
            let stream = open_idle(
                app.get(MCP)
                    .staff(&token)
                    .ip(&format!("198.51.100.{}", 10 + i)),
            )
            .await;
            assert_eq!(stream.status, 200);
            held.push(stream);
        }
        assert_eq!(app.state.stream_slots.count(&staff_slot(&token)), 4);
        let refused = open_idle(app.get(MCP).staff(&token).ip("198.51.100.20")).await;
        assert_eq!(refused.status, 429);
        assert!(refused.headers.get("retry-after").is_some());
        // The /api/mcp alias and the event streams count against the same four.
        let alias = open_idle(app.get("/api/mcp").staff(&token).ip("198.51.100.21")).await;
        assert_eq!(alias.status, 429);
        let events = app
            .get(EVENTS)
            .staff(&token)
            .ip("198.51.100.22")
            .stream()
            .await;
        assert_eq!(events.status, 429, "one pool of four per token");
        // Discovery and RPC calls are not streams.
        app.get(MCP)
            .staff(&token)
            .ip("198.51.100.23")
            .send()
            .await
            .assert_status(200);
        // Other tokens have their own four; closing a stream frees a slot.
        let other = app.admin_token();
        let elsewhere = open_idle(app.get(MCP).staff(&other).ip("198.51.100.24")).await;
        assert_eq!(elsewhere.status, 200);
        drop(held.pop());
        let again = open_idle(app.get(MCP).staff(&token).ip("198.51.100.25")).await;
        assert_eq!(again.status, 200);
        held.push(again);
        drop((held, elsewhere));
        assert!(app.state.stream_slots.is_empty(), "every slot was released");

        // Per HZ_MCP_TOKEN.
        let mut held = Vec::new();
        for i in 0..4 {
            let stream = open_idle(
                app.get(MCP)
                    .bearer(MCP_TOKEN)
                    .ip(&format!("198.51.100.{}", 40 + i)),
            )
            .await;
            assert_eq!(stream.status, 200);
            held.push(stream);
        }
        let refused = open_idle(app.get(MCP).bearer(MCP_TOKEN).ip("198.51.100.50")).await;
        assert_eq!(refused.status, 429);
        drop((held, refused));

        // Per client IP key: the loopback grant has no credential, so only the
        // `sseMaxStreamsPerIp` (16 here) of the IP apply (shared with the user
        // event streams).
        app.set_settings(|s| s.sse_max_streams_per_ip = 16);
        let mut held = Vec::new();
        for _ in 0..16 {
            let stream = open_idle(app.get(MCP)).await;
            assert_eq!(stream.status, 200);
            held.push(stream);
        }
        assert_eq!(open_idle(app.get(MCP)).await.status, 429, "the IP is full");
        assert_eq!(
            open_idle(app.get("/api/mcp")).await.status,
            429,
            "the alias too"
        );
        let user = app.onboard().await;
        assert_eq!(
            app.get(EVENTS).user(&user).stream().await.status,
            429,
            "event streams from that IP are refused as well"
        );
        // A staff token or HZ_MCP_TOKEN behind the full address is not locked out.
        let staff = open_idle(app.get(MCP).staff(&app.admin_token())).await;
        assert_eq!(
            staff.status, 200,
            "staff streams are exempt from the IP cap"
        );
        let by_token = open_idle(app.get(MCP).bearer(MCP_TOKEN)).await;
        assert_eq!(by_token.status, 200, "so are HZ_MCP_TOKEN streams");
        drop((staff, by_token));
        // A refused browser page never gets this far.
        let browser = open_idle(app.get(MCP).header("sec-fetch-site", "cross-site")).await;
        assert_eq!(browser.status, 401);
        drop(held.pop());
        assert_eq!(open_idle(app.get(MCP)).await.status, 200);
        drop(held);
        assert!(app.state.stream_slots.is_empty());
        app.close().await;
    }
}

/// The idle stream ends with the staff token that opened it: logout, expiry
/// of the 12-hour token, and a token being replaced by a re-login. Streams
/// opened with `HZ_MCP_TOKEN` or the loopback grant have no staff token to
/// end with.
#[tokio::test]
async fn idle_streams_end_with_their_staff_token() {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const QUIET: std::time::Duration = std::time::Duration::from_millis(600);
    for app in TestApp::engines_with(|b| {
        b.config(|c| {
            c.sse_heartbeat = std::time::Duration::from_millis(150);
            c.mcp_token = Some(Secret::new(MCP_TOKEN.as_bytes().to_vec()));
        })
    })
    .await
    {
        let (revoked, replaced, kept) = (app.admin_token(), app.admin_token(), app.admin_token());

        let mut revoked_stream = open_ready(app.get(MCP).staff(&revoked).ip("198.51.100.1")).await;
        let mut replaced_stream =
            open_ready(app.get(MCP).bearer(&replaced).ip("198.51.100.2")).await;
        let mut kept_stream = open_ready(app.get(MCP).staff(&kept).ip("198.51.100.3")).await;
        let mut token_stream = open_ready(app.get(MCP).bearer(MCP_TOKEN).ip("198.51.100.4")).await;
        let mut local_stream = open_ready(app.get(MCP)).await;

        // Logout of one token ends only the streams opened with it.
        app.post("/api/v1/admin/logout")
            .staff(&revoked)
            .send()
            .await
            .assert_status(204);
        assert!(revoked_stream.ends_within(WAIT).await, "logged out");
        assert!(!kept_stream.ends_within(QUIET).await);
        assert_eq!(
            kept_stream.next_frame(WAIT).await.as_deref(),
            Some(": ping\n\n")
        );
        assert_eq!(app.state.stream_slots.count(&staff_slot(&revoked)), 0);
        assert_eq!(app.state.stream_slots.count(&staff_slot(&kept)), 1);

        // A re-login that replaces a token revokes it, streams included.
        app.post("/api/v1/admin/login")
            .ip("198.51.100.5")
            .staff(&replaced)
            .json(&json!({"passphrase": "local dev admin"}))
            .send()
            .await
            .assert_status(200);
        assert!(replaced_stream.ends_within(WAIT).await, "replaced");

        // Past the 12 hours the next ping finds the token expired.
        app.advance(chrono::Duration::hours(13));
        assert!(kept_stream.ends_within(WAIT).await, "expired");
        assert!(
            !token_stream.ends_within(QUIET).await,
            "HZ_MCP_TOKEN streams do not expire"
        );
        assert!(!local_stream.ends_within(QUIET).await);
        drop((token_stream, local_stream));
        assert!(app.state.stream_slots.is_empty());
        app.close().await;
    }
}

/// The loopback grant is for local tools only: a page in the operator's
/// browser (it sends `Origin` / `Sec-Fetch-Site`) and DNS-rebound names
/// (foreign `Host`) are refused like any unauthenticated caller.
#[tokio::test]
async fn loopback_grant_refuses_browsers_and_rebound_hosts() {
    let app = TestApp::new().await;
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let unauthorized = |res: TestResponse| {
        res.assert_status(401);
        assert_eq!(rpc_error(&res), (-32001, "Unauthorized".to_owned()));
        assert_eq!(res.header("www-authenticate"), Some("Bearer"));
    };

    // Local tools: no Origin, Host localhost / 127.0.0.1 / [::1] (any port).
    for host in [
        "localhost",
        "localhost:4646",
        "127.0.0.1:4646",
        "[::1]:4646",
    ] {
        rpc_as(app.post(MCP).header("host", host), ping.clone())
            .await
            .assert_status(200);
    }
    rpc_as(
        app.post(MCP)
            .header("host", "127.0.0.1:4646")
            .header("sec-fetch-site", "none"),
        ping.clone(),
    )
    .await
    .assert_status(200);

    // Browser signals.
    for (name, value) in [
        ("origin", "http://localhost:4646"),
        ("origin", "https://evil.example"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-site", "same-site"),
        ("sec-fetch-site", "same-origin"),
    ] {
        unauthorized(rpc_as(app.post(MCP).header(name, value), ping.clone()).await);
    }
    // Proxy markers: a same-host proxy in front is not a local tool, however
    // it marks the requests it relays (RFC 7239, `Via`, `X-Forwarded-*`,
    // vendor client-IP headers), and whatever `Host` the remote client sent.
    for (name, value) in [
        ("x-forwarded-for", "203.0.113.9"),
        ("x-real-ip", "203.0.113.9"),
        ("cf-connecting-ip", "203.0.113.9"),
        ("forwarded", "for=203.0.113.9;proto=https;host=evil.example"),
        ("via", "1.1 edge-proxy"),
        ("x-forwarded-host", "evil.example"),
        ("x-forwarded-proto", "https"),
        ("x-forwarded-port", "443"),
        ("true-client-ip", "203.0.113.9"),
        ("x-client-ip", "203.0.113.9"),
        ("x-cluster-client-ip", "203.0.113.9"),
        ("fastly-client-ip", "203.0.113.9"),
        ("x-original-forwarded-for", "203.0.113.9"),
    ] {
        unauthorized(
            rpc_as(
                app.post(MCP)
                    .header("host", "localhost")
                    .header(name, value),
                ping.clone(),
            )
            .await,
        );
    }
    let stream = app
        .get(MCP)
        .header("forwarded", "for=203.0.113.9")
        .header("accept", "text/event-stream")
        .stream()
        .await;
    assert_eq!(stream.status, 401, "no idle SSE stream behind a proxy");
    // DNS rebinding and other non-loopback names.
    for host in [
        "rebind.attacker.example",
        "rebind.attacker.example:4646",
        "127.0.0.2:4646",
        "localhost.attacker.example",
        "0.0.0.0:4646",
    ] {
        unauthorized(rpc_as(app.post(MCP).header("host", host), ping.clone()).await);
    }
    // Every MCP verb applies the same rule.
    unauthorized(
        app.get(MCP)
            .header("origin", "https://evil.example")
            .send()
            .await,
    );
    unauthorized(
        app.delete(MCP)
            .header("host", "rebind.attacker.example")
            .send()
            .await,
    );
    let stream = app
        .get(MCP)
        .header("sec-fetch-site", "cross-site")
        .header("accept", "text/event-stream")
        .stream()
        .await;
    assert_eq!(stream.status, 401, "no idle SSE stream for a browser page");
    // Explicit credentials are unaffected: MODERATOR 403, ADMIN 200.
    let res = rpc_as(
        app.post(MCP)
            .header("origin", "https://evil.example")
            .moderator(),
        ping.clone(),
    )
    .await;
    res.assert_status(403);
    assert_eq!(rpc_error(&res), (-32003, "Forbidden".to_owned()));
    rpc_as(
        app.post(MCP)
            .header("origin", "https://evil.example")
            .header("host", "rebind.attacker.example")
            .admin(),
        ping,
    )
    .await
    .assert_status(200);
    app.close().await;
}
