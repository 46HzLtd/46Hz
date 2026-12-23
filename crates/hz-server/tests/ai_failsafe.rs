//! The production AI engine (`hz_ai::LlmMiddleware`) behind the real
//! router with NO API key anywhere: the offline safety net must hold every
//! letter for a moderator (`SENSITIVE`, never peer-visible), scrub personal
//! details before anything is stored or shown to peers, and never fabricate
//! coaching or writing sparks. Runs on the embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, on Postgres.

mod flow;

use std::sync::Arc;

use flow::*;
use hz_ai::{AiEnv, LlmMiddleware};
use hz_core::ai::AiMiddleware;
use hz_core::{OriginTargetType, OriginTier};
use hz_server::testing::TestApp;
use serde_json::{Value, json};

const PHONE: &str = "010-1234-5678";
const EMAIL: &str = "minji.private@example.com";

/// The real engine over the app's live settings, with an empty provider env.
async fn unconfigured_engines() -> Vec<TestApp> {
    TestApp::engines_with(|builder| {
        builder.ai_from_settings(|settings| {
            let engine = LlmMiddleware::new(settings, AiEnv::new());
            assert!(!engine.is_configured(), "no key may leak into this test");
            Arc::new(engine) as Arc<dyn AiMiddleware>
        })
    })
    .await
}

fn letter_text() -> String {
    format!(
        "I have been feeling lonely at work lately and I keep it all inside. \
         Please call me at {PHONE} or write to {EMAIL} tonight."
    )
}

fn assert_scrubbed(text: &str) {
    assert!(!text.contains(PHONE), "phone survived: {text}");
    assert!(!text.contains("1234-5678"), "phone digits survived: {text}");
    assert!(!text.contains(EMAIL), "email survived: {text}");
    assert!(
        !text.contains("example.com"),
        "email domain survived: {text}"
    );
}

#[tokio::test]
async fn letters_are_scrubbed_and_held_for_review_without_an_ai_key() {
    for app in unconfigured_engines().await {
        let writer = app.onboard().await;
        let peer = app.onboard().await;

        // Preview: offline fallback, SENSITIVE hold, PII redacted.
        let res = app
            .post("/api/v1/letters/preview")
            .user(&writer)
            .json(&json!({ "rawText": letter_text(), "language": "en_US" }))
            .send()
            .await;
        res.assert_status(201);
        let draft = res.json();
        let analysis = &draft["analysis"];
        assert_eq!(analysis["aiMode"], "OFFLINE_FALLBACK", "{draft}");
        assert_eq!(analysis["risk"]["level"], "SENSITIVE", "{draft}");
        assert_eq!(analysis["risk"]["peerSafe"], false);
        assert!(
            !analysis["risk"]["reasons"].as_array().unwrap().is_empty(),
            "the hold carries a reason"
        );
        assert_eq!(draft["riskLevel"], "SENSITIVE");
        assert_eq!(draft["safetyRouted"], false, "a hold is not a crisis route");
        assert_eq!(draft["emotionTags"], json!([]), "no fabricated tags");
        let processed = draft["processedText"].as_str().unwrap().to_owned();
        assert_scrubbed(&processed);
        assert!(processed.contains("[phone removed]"), "{processed}");
        assert!(processed.contains("[email removed]"), "{processed}");
        assert!(
            processed.starts_with("I have been feeling lonely at work lately"),
            "text outside the redactions is kept: {processed}"
        );
        let raw = draft["rawText"].as_str().unwrap();
        assert_scrubbed(raw);
        assert!(
            raw.contains("[phone removed]") && raw.contains("[email removed]"),
            "stored rawText is masked too: {raw}"
        );
        let flagged: Vec<&str> = analysis["anonymization"]["flaggedTerms"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        // Offline flags name the categories, never echo the values.
        assert!(
            flagged.contains(&"phone number") && flagged.contains(&"email address"),
            "{flagged:?}"
        );
        assert!(
            flagged
                .iter()
                .all(|t| !t.contains("1234") && !t.contains('@')),
            "{flagged:?}"
        );

        // Confirm (unchanged text): PENDING + SENSITIVE, waiting for a human.
        let id = draft["id"].as_str().unwrap().to_owned();
        let res = confirm(&app, &writer, &id, &processed).await;
        res.assert_status(200);
        let confirmed = res.json();
        assert_eq!(confirmed["letter"]["status"], "PENDING", "{confirmed}");
        assert_eq!(confirmed["letter"]["riskLevel"], "SENSITIVE");
        assert_eq!(confirmed["routedToSupport"], false);
        assert_scrubbed(confirmed["letter"]["processedText"].as_str().unwrap());

        // Editing the text re-runs the offline net: still scrubbed, still held.
        let draft2 = preview(&app, &writer, &letter_text()).await;
        let id2 = draft2["id"].as_str().unwrap().to_owned();
        let edited = format!("{} My other number is 010-9876-5432.", processed);
        let res = confirm(&app, &writer, &id2, &edited).await;
        res.assert_status(200);
        let reconfirmed = res.json();
        assert_eq!(reconfirmed["reprocessed"], true);
        assert_eq!(reconfirmed["letter"]["riskLevel"], "SENSITIVE");
        let text2 = reconfirmed["letter"]["processedText"].as_str().unwrap();
        assert!(!text2.contains("9876-5432"), "{text2}");

        // Never peer-visible until a moderator approves it.
        let pool = get_json(&app, &peer, "/api/v1/reply-pool").await;
        let pool_ids = ids(&pool["letters"]);
        assert!(!pool_ids.contains(&id) && !pool_ids.contains(&id2));
        claim(&app, &peer, &id)
            .await
            .assert_error(409, "INELIGIBLE_LETTER");

        // SENSITIVE from AI failsafe/off never escalates to TROUBLING and writes no sealed backup on delete.
        let origins = app
            .storage()
            .list_origin_records(OriginTargetType::Letter, &id)
            .await
            .unwrap();
        assert_eq!(origins.len(), 1);
        assert_eq!(origins[0].tier, OriginTier::Ordinary);
        assert!(origins[0].troubling_since.is_none());
        assert!(origins[0].troubling_reason.is_none());
        let writer_detail = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(writer_detail["retainedOnDelete"], false);
        assert!(writer_detail.get("retainedUntil").is_none());
        let deleted_origins = app
            .storage()
            .list_origin_records(OriginTargetType::Letter, &id2)
            .await
            .unwrap();
        assert_eq!(deleted_origins[0].tier, OriginTier::Ordinary);
        app.delete(&format!("/api/v1/letters/{id2}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        assert!(
            app.storage()
                .list_sealed_items_for_letter(&id2)
                .await
                .unwrap()
                .is_empty()
        );

        // The moderator sees the hold and the scrubbed text in the queue.
        let res = app
            .get(&format!("/api/v1/admin/letters/{id}"))
            .moderator()
            .send()
            .await;
        res.assert_status(200);
        let admin_view = res.json();
        let letter = admin_view.get("letter").unwrap_or(&admin_view);
        assert_eq!(letter["riskLevel"], "SENSITIVE", "{admin_view}");
        assert_eq!(letter["status"], "PENDING");
        assert_scrubbed(letter["processedText"].as_str().unwrap());

        // Korean default locale: Korean placeholders.
        let ko = preview(
            &app,
            &writer,
            &format!("요즘 직장에서 너무 외롭고 지쳐서 아무에게도 말을 못 했어요. 제 번호는 {PHONE} 이고 메일은 {EMAIL} 이에요."),
        )
        .await;
        let ko_text = ko["processedText"].as_str().unwrap();
        assert_scrubbed(ko_text);
        assert!(ko_text.contains("[연락처 비공개]"), "{ko_text}");
        assert!(ko_text.contains("[이메일 비공개]"), "{ko_text}");
        assert_eq!(ko["riskLevel"], "SENSITIVE");
        assert_eq!(ko["analysis"]["aiMode"], "OFFLINE_FALLBACK");

        app.close().await;
    }
}

#[tokio::test]
async fn crisis_language_still_routes_to_support_offline() {
    for app in unconfigured_engines().await {
        let writer = app.onboard().await;
        let draft = preview(
            &app,
            &writer,
            "I can't do this anymore and I want to kill myself tonight, nobody would even notice.",
        )
        .await;
        assert_eq!(draft["analysis"]["aiMode"], "OFFLINE_FALLBACK");
        assert_eq!(draft["riskLevel"], "HIGH", "{draft}");
        assert_eq!(draft["safetyRouted"], true);
        let id = draft["id"].as_str().unwrap();
        let res = confirm(&app, &writer, id, draft["processedText"].as_str().unwrap()).await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["routedToSupport"], true, "{body}");
        assert_ne!(body["letter"]["status"], "APPROVED");
        app.close().await;
    }
}

/// Despair and a cry for help once read as threats: the letter was rejected,
/// cost trust and reached nobody. Now staff hear of it at once, its writer sees
/// where to get help, and a counselor finds it first when the writer is 14 to
/// 17. A plain threat is still rejected.
#[tokio::test]
async fn a_person_at_risk_is_routed_to_help_and_never_rejected() {
    for app in unconfigured_engines().await {
        let mut alerts = app.get("/api/v1/events/stream").moderator().stream().await;
        assert_eq!(alerts.status, 200);
        for text in [
            "요즘 너무 지쳤어요. 그냥 자살해 버리고 싶어요. 아무한테도 말 못 했어요.",
            "제 자신을 해치고 싶어요. 어떻게 해야 할지 모르겠어서 여기에 적어요.",
            "아빠가 저를 죽이겠다고 협박해요. 집에 들어가기가 너무 무서워요.",
            "He said he will kill you if you tell anyone, that is what my sister heard.",
            "我想过自杀。人生没有意义，每天都很累，回到家也不想说话，我真的不知道该跟谁说这些事情。",
        ] {
            // Long enough for the API; the added words say nothing about risk.
            let text = &format!("{text} 누군가에게 꼭 털어놓고 싶었어요. 읽어 주셔서 고마워요.");
            let young = app.onboard_minor().await;
            let trust = app.storage().get_user(&young.id).await.unwrap().unwrap();
            let draft = preview(&app, &young, text).await;
            assert_eq!(draft["riskLevel"], "HIGH", "{text}");
            let id = draft["id"].as_str().unwrap().to_owned();
            let res = confirm(&app, &young, &id, draft["processedText"].as_str().unwrap()).await;
            res.assert_status(200);
            let body = res.json();
            assert_eq!(body["letter"]["status"], "ROUTED_TO_SUPPORT", "{text}");
            assert_eq!(body["routedToSupport"], true, "{text}");
            let alert = alerts
                .next_event("moderation.alert", FRAME_WAIT)
                .await
                .expect("staff are alerted");
            assert!(alert.contains(&id) && alert.contains("HIGH"), "{alert}");
            let after = app.storage().get_user(&young.id).await.unwrap().unwrap();
            assert_eq!(after.trust_score, trust.trust_score, "{text}");
            let queue = app
                .get("/api/v1/admin/counsel/letters")
                .moderator()
                .send()
                .await;
            queue.assert_status(200);
            assert!(ids(&queue.json()["items"]).contains(&id), "{text}");
        }

        let writer = app.onboard().await;
        let draft = preview(
            &app,
            &writer,
            "그 사람을 죽여 버리겠어요. 더는 참지 않을 거예요. 내일 꼭 찾아갈 거라고 마음먹었어요.",
        )
        .await;
        assert_eq!(draft["riskLevel"], "BLOCKED", "{draft}");

        // Its writer adds what is behind it before sending: no longer rejected.
        let id = draft["id"].as_str().unwrap().to_owned();
        let edited = "그 사람을 죽여 버리겠어요. 더는 참지 않을 거예요. 사실은 제가 죽고 싶어요. 아무도 몰라요.";
        let res = confirm(&app, &writer, &id, edited).await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["letter"]["riskLevel"], "HIGH", "{body}");
        assert_eq!(body["letter"]["status"], "ROUTED_TO_SUPPORT", "{body}");
        let user = app.storage().get_user(&writer.id).await.unwrap().unwrap();
        assert_eq!(user.trust_score, 50, "no trust is lost");
        app.close().await;
    }
}

#[tokio::test]
async fn helpers_never_fabricate_without_an_ai_key() {
    for app in unconfigured_engines().await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        claim(&app, &responder, &id).await.assert_status(200);

        // Coaching returns the draft unchanged and flags nothing.
        let reply = "You must just get over it. It is not a big deal. I felt the exact same way.";
        let res = app
            .post("/api/v1/replies/coach")
            .user(&responder)
            .json(&json!({ "letterId": id, "replyText": reply }))
            .send()
            .await;
        res.assert_status(200);
        let coach = res.json();
        assert_eq!(coach["aiMode"], "OFFLINE_FALLBACK", "{coach}");
        assert_eq!(coach["coachedText"], reply);
        assert_eq!(coach["flags"], json!([]));

        // Writing sparks are never invented.
        let res = app
            .post("/api/v1/ai/writing-sparks")
            .user(&writer)
            .json(&json!({ "mood": "lonely" }))
            .send()
            .await;
        res.assert_status(200);
        let sparks = res.json();
        assert_eq!(sparks["sparks"], json!([]), "{sparks}");
        assert_eq!(sparks["aiMode"], "OFFLINE_FALLBACK");

        // The privacy preview still redacts offline.
        let res = app
            .post("/api/v1/ai/anonymize")
            .user(&writer)
            .json(&json!({ "text": format!("call {PHONE}"), "language": "en_US" }))
            .send()
            .await;
        res.assert_status(200);
        assert_scrubbed(res.json()["text"].as_str().unwrap());

        // The pool is served in its natural order (no AI ranking).
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(pool["aiRanked"], false);

        // The admin connection probe reports the missing key, without a network call.
        let res = app
            .post("/api/v1/admin/ai/test-connection")
            .admin()
            .json(&json!({}))
            .send()
            .await;
        res.assert_status(400);
        let probe = res.json();
        assert_eq!(probe["ok"], false);
        assert_eq!(probe["message"], "UNCONFIGURED", "{probe}");
        app.close().await;
    }
}
