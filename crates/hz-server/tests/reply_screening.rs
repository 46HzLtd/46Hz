//! Replies are screened automatically (schema 15): `POST /api/v1/replies`
//! checks the caller's lease before any AI call, runs the offline lexicon (a
//! named hotline or support service is not a signal) on what was written and
//! on what will be delivered, takes the higher of that and the AI
//! classification (SENSITIVE when AI is off), masks the delivered text and
//! routes by `hz_core::routing::reply_routing`. HIGH and BLOCKED answer
//! `routedToSupport`, alert staff and make the origin troubling; a HIGH reply
//! is approved only with a lower risk. Embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, Postgres.

mod flow;

use std::sync::Arc;

use flow::*;
use hz_ai::{AiEnv, LlmMiddleware};
use hz_core::OriginTargetType;
use hz_core::OriginTier;
use hz_core::ai::AiMiddleware;
use hz_core::crypto::sha256_hex;
use hz_core::moderation::troubling_reason;
use hz_server::testing::{TestApp, TestResponse, TestUser};
use serde_json::{Value, json};

/// Kind, and free of the lexicon.
const KIND: &str = "읽는 내내 마음이 쓰였어요. 오늘 하루도 정말 잘 버텨주셨어요.";
/// Names a crisis line: support, not a signal.
const HOTLINE: &str = "많이 힘드셨겠어요. 자살예방상담전화 109에 언제든 전화해 보셔도 괜찮아요.";
/// A crisis signal in the reply itself (HIGH lexicon).
const CRISIS: &str = "저도 요즘 너무 힘들어서 죽고 싶다는 생각이 자꾸 들어요.";
/// A threat (BLOCKED lexicon).
const THREAT: &str = "Stop complaining or I will hurt you, you hear me?";

async fn submit(
    app: &TestApp,
    user: &TestUser,
    letter: &str,
    raw: &str,
    coached: &str,
) -> TestResponse {
    app.post("/api/v1/replies")
        .user(user)
        .json(&json!({ "letterId": letter, "rawText": raw, "coachedText": coached }))
        .send()
        .await
}

/// Claim + submit; returns the 201 body.
async fn screened(app: &TestApp, letter: &str, raw: &str, coached: &str) -> (TestUser, Value) {
    let responder = app.onboard().await;
    claim(app, &responder, letter).await.assert_status(200);
    let res = submit(app, &responder, letter, raw, coached).await;
    res.assert_status(201);
    (responder, res.json())
}

async fn reply_origin(app: &TestApp, reply_id: &str) -> hz_storage::OriginRecord {
    let mut records = app
        .storage()
        .list_origin_records(OriginTargetType::Reply, reply_id)
        .await
        .unwrap();
    assert_eq!(records.len(), 1, "one origin record per reply");
    records.remove(0)
}

#[tokio::test]
async fn replies_are_screened_and_routed_by_risk() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let mut staff = app.get("/api/v1/events/stream").admin().stream().await;
        assert_eq!(
            staff.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );

        // NORMAL: waiting for a moderator, as before.
        let (_, normal) = screened(&app, &letter, KIND, KIND).await;
        let reply = &normal["reply"];
        assert_eq!(reply["status"], "PENDING", "{normal}");
        assert_eq!(reply["riskLevel"], "NORMAL", "{normal}");
        assert_eq!(normal["routedToSupport"], false, "{normal}");
        let mut keys: Vec<&str> = reply
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "coachedText",
                "createdAt",
                "id",
                "letterId",
                "maskState",
                "riskLevel",
                "status"
            ]
        );
        let normal_id = reply["id"].as_str().unwrap().to_owned();
        assert_eq!(audit_actions(&app, &normal_id).await, vec!["SUBMITTED"]);
        assert_eq!(
            reply_origin(&app, &normal_id).await.tier,
            OriginTier::Ordinary
        );

        // A named hotline is support: NORMAL, not HIGH.
        let (_, hotline) = screened(&app, &letter, HOTLINE, HOTLINE).await;
        assert_eq!(hotline["reply"]["riskLevel"], "NORMAL", "{hotline}");
        assert_eq!(hotline["routedToSupport"], false);

        // SENSITIVE (here from the AI): held like NORMAL, no alert.
        let sensitive_text = format!("{KIND} [SENSITIVE]");
        let (_, sensitive) = screened(&app, &letter, KIND, &sensitive_text).await;
        assert_eq!(sensitive["reply"]["status"], "PENDING");
        assert_eq!(sensitive["reply"]["riskLevel"], "SENSITIVE");
        assert_eq!(sensitive["routedToSupport"], false);

        // HIGH from what was written, even when the delivered text is clean.
        let (_, high) = screened(&app, &letter, CRISIS, KIND).await;
        let high_id = high["reply"]["id"].as_str().unwrap().to_owned();
        assert_eq!(high["reply"]["status"], "PENDING", "{high}");
        assert_eq!(high["reply"]["riskLevel"], "HIGH", "{high}");
        assert_eq!(high["routedToSupport"], true, "{high}");
        assert_eq!(audit_actions(&app, &high_id).await, vec!["SAFETY_ROUTED"]);
        let origin = reply_origin(&app, &high_id).await;
        assert_eq!(origin.tier, OriginTier::Troubling);
        assert_eq!(
            origin.troubling_reason.as_deref(),
            Some(troubling_reason::REPLY_SUBMITTED_HIGH_RISK)
        );
        // The first alert is this one: NORMAL and SENSITIVE replies alert nobody.
        let alert = staff
            .next_event("moderation.alert", FRAME_WAIT)
            .await
            .expect("staff alert for the HIGH reply");
        assert!(alert.contains("\"targetType\":\"REPLY\""), "{alert}");
        assert!(
            alert.contains(&format!("\"targetId\":\"{high_id}\"")),
            "{alert}"
        );
        assert!(alert.contains("\"riskLevel\":\"HIGH\"") && alert.contains("SAFETY_ROUTED"));
        assert!(
            !alert.contains("죽고"),
            "no reply text in the alert: {alert}"
        );

        // BLOCKED: rejected outright, never delivered.
        let (_, blocked) = screened(&app, &letter, THREAT, THREAT).await;
        let blocked_id = blocked["reply"]["id"].as_str().unwrap().to_owned();
        assert_eq!(blocked["reply"]["status"], "REJECTED", "{blocked}");
        assert_eq!(blocked["reply"]["riskLevel"], "BLOCKED");
        assert_eq!(blocked["routedToSupport"], true);
        let origin = reply_origin(&app, &blocked_id).await;
        assert_eq!(origin.tier, OriginTier::Troubling);
        assert_eq!(
            origin.troubling_reason.as_deref(),
            Some(troubling_reason::REPLY_SUBMITTED_BLOCKED)
        );
        let alert = staff
            .next_event("moderation.alert", FRAME_WAIT)
            .await
            .expect("staff alert for the BLOCKED reply");
        assert!(
            alert.contains(&format!("\"targetId\":\"{blocked_id}\"")),
            "{alert}"
        );
        assert!(alert.contains("\"riskLevel\":\"BLOCKED\""), "{alert}");

        // Staff see the risk on the list (with a risk filter) and the detail.
        let list = app
            .get("/api/v1/admin/replies?risk=HIGH")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(ids(&list["items"]), vec![high_id.clone()], "{list}");
        assert_eq!(list["items"][0]["riskLevel"], "HIGH");
        assert_eq!(list["appliedFilters"]["risk"], "HIGH");
        assert_eq!(list["filteredCount"], 1);
        let all = app
            .get("/api/v1/admin/replies")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(all["filteredCount"], 5);
        assert!(all["appliedFilters"].get("risk").is_none(), "{all}");
        app.get("/api/v1/admin/replies?risk=SOMETIMES")
            .admin()
            .send()
            .await
            .assert_error(422, "VALIDATION_FAILED");
        let detail = app
            .get(&format!("/api/v1/admin/replies/{high_id}"))
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(detail["riskLevel"], "HIGH");
        assert_eq!(detail["rawText"], CRISIS, "staff review what was written");

        // The compliance overview lists the held and the blocked reply.
        let overview = app
            .get("/api/v1/admin/compliance")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        let mut flagged = ids(&overview["flaggedReplies"]);
        flagged.sort_unstable();
        let mut expected = vec![high_id.clone(), blocked_id.clone()];
        expected.sort_unstable();
        assert_eq!(flagged, expected, "{overview}");

        // The letter's author never sees a held or blocked reply.
        approve_reply(&app, &normal_id).await;
        let author_view = get_json(&app, &writer, &format!("/api/v1/letters/{letter}")).await;
        let shown = ids(&author_view["replies"]);
        assert!(!shown.contains(&high_id) && !shown.contains(&blocked_id));
        app.close().await;
    }
}

#[tokio::test]
async fn the_delivered_text_is_masked_and_the_origin_hashes_it() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let phone = "010-1234-5678";
        let coached = format!("{KIND} 언제든 {phone} 로 연락 주세요.");
        let (_, body) = screened(&app, &letter, &coached, &coached).await;
        let delivered = body["reply"]["coachedText"].as_str().unwrap().to_owned();
        assert!(!delivered.contains(phone), "{delivered}");
        assert!(!delivered.contains("1234-5678"), "{delivered}");
        let reply_id = body["reply"]["id"].as_str().unwrap().to_owned();
        let stored = app.storage().get_reply(&reply_id).await.unwrap().unwrap();
        assert_eq!(stored.coached_text, delivered);
        assert!(
            !stored.raw_text.contains(phone) && !stored.raw_text.contains("1234-5678"),
            "stored raw_text is also masked: {}",
            stored.raw_text
        );
        assert_eq!(stored.raw_text, delivered);
        assert_eq!(
            reply_origin(&app, &reply_id).await.content_sha256,
            sha256_hex(&delivered),
            "the origin binds the stored delivered text"
        );
        // The AI classification is sent the masked text, never the number.
        let classified = app.fake_ai.reply_risk_texts();
        assert_eq!(
            classified.last(),
            Some(&delivered),
            "the masked text is classified"
        );
        assert!(
            classified.iter().all(|text| !text.contains(phone)),
            "{classified:?}"
        );
        app.close().await;
    }
}

#[tokio::test]
async fn a_reply_keeps_the_crisis_hotline_numbers_it_names() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let private = "010-1234-5678";
        let coached = format!(
            "{KIND} 可以打心理援助热线 400-161-9995，北京心理危机研究与干预中心 010-82951332 也在。我的电话是 {private}。"
        );
        let (_, body) = screened(&app, &letter, &coached, &coached).await;
        // Supportive: not routed, and both hotline numbers reach the author.
        assert_eq!(body["reply"]["riskLevel"], "NORMAL", "{body}");
        assert_eq!(body["routedToSupport"], false, "{body}");
        let delivered = body["reply"]["coachedText"].as_str().unwrap().to_owned();
        assert!(delivered.contains("400-161-9995"), "{delivered}");
        assert!(delivered.contains("010-82951332"), "{delivered}");
        assert!(!delivered.contains(private), "{delivered}");
        assert!(!delivered.contains("1234-5678"), "{delivered}");
        let reply_id = body["reply"]["id"].as_str().unwrap().to_owned();
        let stored = app.storage().get_reply(&reply_id).await.unwrap().unwrap();
        assert_eq!(stored.coached_text, delivered);
        assert_eq!(app.fake_ai.reply_risk_texts().last(), Some(&delivered));
        app.close().await;
    }
}

#[tokio::test]
async fn no_ai_call_is_made_without_a_lease() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let calls = app.fake_ai.calls();
        submit(&app, &responder, &letter, KIND, KIND)
            .await
            .assert_error(409, "LEASE_REQUIRED");
        submit(&app, &responder, "no-such-letter", KIND, KIND)
            .await
            .assert_error(404, "NOT_FOUND");
        submit(&app, &writer, &letter, KIND, KIND)
            .await
            .assert_error(403, "CANNOT_REPLY_OWN_LETTER");
        assert_eq!(
            app.fake_ai.calls(),
            calls,
            "nothing is classified without a lease"
        );

        claim(&app, &responder, &letter).await.assert_status(200);
        submit(&app, &responder, &letter, KIND, KIND)
            .await
            .assert_status(201);
        assert_eq!(
            app.fake_ai.calls(),
            calls + 1,
            "one classification per reply"
        );
        app.close().await;
    }
}

#[tokio::test]
async fn reply_submits_are_rate_limited_per_user() {
    let app = TestApp::builder()
        .settings(|s| s.write_letter_max_requests = 2)
        .build()
        .await;
    let writer = app.onboard().await;
    let responder = app.onboard().await;
    let other = app.onboard().await;
    let letter = approved_letter(&app, &writer).await;
    // Every attempt counts, refused ones too; the limit is checked first.
    for _ in 0..2 {
        submit(&app, &responder, &letter, KIND, KIND)
            .await
            .assert_error(409, "LEASE_REQUIRED");
    }
    let limited = submit(&app, &responder, &letter, KIND, KIND).await;
    limited.assert_error(429, "RATE_LIMITED");
    assert!(limited.header("retry-after").is_some());
    let bad = app
        .post("/api/v1/replies")
        .user(&responder)
        .json(&json!({ "letterId": letter }))
        .send()
        .await;
    bad.assert_error(429, "RATE_LIMITED");
    // Another person has their own budget.
    claim(&app, &other, &letter).await.assert_status(200);
    submit(&app, &other, &letter, KIND, KIND)
        .await
        .assert_status(201);
    app.close().await;
}

#[tokio::test]
async fn approving_a_high_reply_needs_a_lower_risk() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let (_, high) = screened(&app, &letter, CRISIS, CRISIS).await;
        let high_id = high["reply"]["id"].as_str().unwrap().to_owned();
        let (_, blocked) = screened(&app, &letter, THREAT, THREAT).await;
        let blocked_id = blocked["reply"]["id"].as_str().unwrap().to_owned();
        let (_, normal) = screened(&app, &letter, KIND, KIND).await;
        let normal_id = normal["reply"]["id"].as_str().unwrap().to_owned();
        let moderate = |body: Value| {
            let request = app.post("/api/v1/admin/moderate").moderator().json(&body);
            async move { request.send().await }
        };

        // No risk: required. A risk that is not lower: invalid.
        for (risk, code) in [
            (None, "required"),
            (Some("HIGH"), "invalid"),
            (Some("BLOCKED"), "invalid"),
        ] {
            let mut body =
                json!({"targetType": "REPLY", "targetId": high_id, "status": "APPROVED"});
            if let Some(risk) = risk {
                body["riskLevel"] = json!(risk);
            }
            let refused = moderate(body).await;
            refused.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&refused), vec![field("riskLevel", code)], "{risk:?}");
        }
        // A moderator never raises a reply's risk, whatever the status.
        for (target, status, risk) in [
            (&normal_id, "PENDING", "BLOCKED"),
            (&normal_id, "PENDING", "HIGH"),
            (&high_id, "REJECTED", "HIGH"),
        ] {
            let refused = moderate(json!({
                "targetType": "REPLY",
                "targetId": target,
                "status": status,
                "riskLevel": risk,
            }))
            .await;
            refused.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(
                fields(&refused),
                vec![field("riskLevel", "invalid")],
                "{status} {risk}"
            );
        }
        let still = app.storage().get_reply(&high_id).await.unwrap().unwrap();
        assert_eq!(still.status, hz_core::ReplyStatus::Pending);
        assert_eq!(still.risk_level, Some(hz_core::RiskLevel::High));
        let untouched = app.storage().get_reply(&normal_id).await.unwrap().unwrap();
        assert_eq!(untouched.risk_level, Some(hz_core::RiskLevel::Normal));

        let approved = moderate(json!({
            "targetType": "REPLY",
            "targetId": high_id,
            "status": "APPROVED",
            "riskLevel": "SENSITIVE",
        }))
        .await;
        approved.assert_status(200);
        let body = approved.json();
        assert_eq!(body["status"], "APPROVED", "{body}");
        assert_eq!(body["riskLevel"], "SENSITIVE", "{body}");
        assert!(body["deliveredAt"].is_string(), "{body}");
        assert_eq!(body["event"]["action"], "MODERATOR_MODERATED");
        assert_eq!(body["event"]["previousStatus"], "PENDING/HIGH");
        assert_eq!(body["event"]["newStatus"], "APPROVED/SENSITIVE");

        // A BLOCKED reply was rejected: an ordinary decision has no way back.
        moderate(json!({
            "targetType": "REPLY",
            "targetId": blocked_id,
            "status": "APPROVED",
            "riskLevel": "NORMAL",
        }))
        .await
        .assert_error(409, "INVALID_TRANSITION");

        // Other replies are approved exactly as before (no risk needed).
        let plain =
            moderate(json!({"targetType": "REPLY", "targetId": normal_id, "status": "APPROVED"}))
                .await;
        plain.assert_status(200);
        let plain = plain.json();
        assert_eq!(plain["riskLevel"], "NORMAL");
        assert_eq!(plain["event"]["previousStatus"], "PENDING");
        assert_eq!(plain["event"]["newStatus"], "APPROVED");
        app.close().await;
    }
}

#[tokio::test]
async fn rejecting_a_reply_keeps_the_screens_risk() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let (_, high) = screened(&app, &letter, CRISIS, CRISIS).await;
        let high_id = high["reply"]["id"].as_str().unwrap().to_owned();
        // The select still on a lower risk while the moderator rejects.
        let rejected = app
            .post("/api/v1/admin/moderate")
            .moderator()
            .json(&json!({
                "targetType": "REPLY",
                "targetId": high_id,
                "status": "REJECTED",
                "riskLevel": "NORMAL",
            }))
            .send()
            .await;
        rejected.assert_status(200);
        let body = rejected.json();
        assert_eq!(body["status"], "REJECTED", "{body}");
        assert_eq!(body["riskLevel"], "HIGH", "{body}");
        assert_eq!(body["event"]["previousStatus"], "PENDING");
        assert_eq!(body["event"]["newStatus"], "REJECTED");
        let list = app
            .get("/api/v1/admin/replies?risk=HIGH")
            .admin()
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(ids(&list["items"]), vec![high_id.clone()], "{list}");
        // The moderator's rejection counts for the letter like any rejection.
        assert_eq!(
            reply_origin(&app, &high_id)
                .await
                .troubling_reason
                .as_deref(),
            Some(troubling_reason::REPLY_REJECTED)
        );
        app.close().await;
    }
}

/// With no AI key the fail-safe holds every reply as SENSITIVE (still
/// approvable as before); the offline screen still routes a crisis reply, and
/// a named hotline is not mistaken for one.
#[tokio::test]
async fn without_an_ai_key_replies_are_held_as_sensitive() {
    let apps = TestApp::engines_with(|builder| {
        builder.ai_from_settings(|settings| {
            let engine = LlmMiddleware::new(settings, AiEnv::new());
            assert!(!engine.is_configured(), "no key may leak into this test");
            Arc::new(engine) as Arc<dyn AiMiddleware>
        })
    })
    .await;
    for app in apps {
        let writer = app.onboard().await;
        let letter = approved_letter(&app, &writer).await;
        let (_, kind) = screened(&app, &letter, KIND, KIND).await;
        assert_eq!(kind["reply"]["riskLevel"], "SENSITIVE", "{kind}");
        assert_eq!(kind["routedToSupport"], false);
        let (_, hotline) = screened(&app, &letter, HOTLINE, HOTLINE).await;
        assert_eq!(hotline["reply"]["riskLevel"], "SENSITIVE", "{hotline}");
        assert_eq!(hotline["routedToSupport"], false);
        let (_, crisis) = screened(&app, &letter, CRISIS, CRISIS).await;
        assert_eq!(crisis["reply"]["riskLevel"], "HIGH", "{crisis}");
        assert_eq!(crisis["routedToSupport"], true);

        let kind_id = kind["reply"]["id"].as_str().unwrap().to_owned();
        approve_reply(&app, &kind_id).await;
        let stored = app.storage().get_reply(&kind_id).await.unwrap().unwrap();
        assert_eq!(stored.status, hz_core::ReplyStatus::Approved);
        app.close().await;
    }
}
