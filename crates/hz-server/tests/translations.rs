//! End-to-end tests for multilingual translation:
//! - Non-Korean drafts auto-translate to Korean (`ko_KR`) on preview, reuse DB cache on confirm,
//!   refresh when edited, and never block submission if AI translation fails.
//! - Korean drafts skip translation (0 translation calls).
//! - Approved peer replies and counselor replies auto-translate to the letter author's language
//!   and hydrate `/letters/{id}` and `/letters/inbox` for the author only.
//! - Other people's letters & replies require explicit `POST /api/v1/translations` and reuse the
//!   persistent DB cache across viewers.
//! - Staff `POST /api/v1/admin/translations` caches and records `staff_access_log`.

use std::sync::Arc;

use hz_ai::pii_local::{LocalPiiClient, LocalPiiConfig};
use hz_core::{StaffRole, TranslationTargetType};
use hz_server::testing::{TestApp, TestResponse};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const EN_LETTER: &str = "Tonight feels unusually heavy after a long week at work and I just need a quiet place to breathe.";
const EN_LETTER_SECOND: &str =
    "I stayed up listening to the rain outside my window hoping tomorrow brings a gentler rhythm.";
const EN_LETTER_EDITED: &str = "I stayed up listening to the rain outside my window and edited this draft before sending it out.";
const KO_LETTER: &str =
    "오늘 하루가 유난히 길고 무거워서 조용히 숨을 고르고 싶어서 편지를 써 보아요.";
const KO_REPLY: &str =
    "오늘 하루 정말 고생 많으셨어요. 무거운 마음을 여기 잠시 내려놓고 천천히 쉬어가셔도 괜찮아요.";

#[tokio::test]
async fn preview_confirm_and_admin_translation_flow() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.delivery_delay_seconds = 0);
        let author = app
            .onboard_with(
                json!({"language": "en_US", "ageRange": "ADULT", "preferredReplyType": "COMFORT"}),
            )
            .await;
        let peer1 = app
            .onboard_with(
                json!({"language": "zh_CN", "ageRange": "ADULT", "preferredReplyType": "COMFORT"}),
            )
            .await;
        let peer2 = app
            .onboard_with(
                json!({"language": "ko_KR", "ageRange": "ADULT", "preferredReplyType": "COMFORT"}),
            )
            .await;
        let admin = app.staff_token(StaffRole::Admin);

        // 1. Korean letter skips auto-translation completely (0 translate calls).
        let ko_draft = app
            .post("/api/v1/letters/preview")
            .user(&peer2)
            .json(&json!({ "rawText": KO_LETTER, "language": "ko_KR" }))
            .send()
            .await
            .assert_status(201)
            .json();
        assert!(ko_draft.get("koreanTranslation").is_none());
        assert_eq!(app.fake_ai.translate_calls(), 0);

        // 2. English letter auto-translates to ko_KR right after Stage 1+2 masking.
        let en_draft = app
            .post("/api/v1/letters/preview")
            .user(&author)
            .json(&json!({ "rawText": EN_LETTER, "language": "en_US" }))
            .send()
            .await
            .assert_status(201)
            .json();
        let letter_id = en_draft["id"].as_str().unwrap().to_owned();
        assert_eq!(app.fake_ai.translate_calls(), 1);
        assert_eq!(en_draft["koreanTranslation"]["targetLocale"], "ko_KR");
        assert_eq!(en_draft["koreanTranslation"]["sourceLocale"], "en_US");
        assert_eq!(
            en_draft["koreanTranslation"]["translatedText"],
            format!("[KO] {EN_LETTER}")
        );

        // Refreshing GET /draft returns the DB-cached Korean translation (0 extra AI calls).
        let fetched_draft = app
            .get(&format!("/api/v1/letters/{letter_id}/draft"))
            .user(&author)
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(
            fetched_draft["koreanTranslation"],
            en_draft["koreanTranslation"]
        );
        assert_eq!(app.fake_ai.translate_calls(), 1);

        // Confirming without edits reuses the cached translation (0 extra AI calls).
        app.post("/api/v1/letters")
            .user(&author)
            .json(&json!({
                "letterId": letter_id,
                "processedText": en_draft["processedText"].as_str().unwrap(),
            }))
            .send()
            .await
            .assert_status(200);
        assert_eq!(app.fake_ai.translate_calls(), 1);

        // Staff immediately see the cached Korean translation on /admin/letters/{id}.
        let admin_letter = app
            .get(&format!("/api/v1/admin/letters/{letter_id}"))
            .staff(&admin)
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(
            admin_letter["koreanTranslation"]["translatedText"],
            format!("[KO] {EN_LETTER}")
        );

        // Approve the English letter so peers can read it in the reply pool.
        app.post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": letter_id,
                "status": "APPROVED",
                "riskLevel": "NORMAL",
            }))
            .send()
            .await
            .assert_status(200);

        // 3. Other people's letters: NOT auto-translated; click-to-translate caches in DB.
        let before_peer_tr = app.fake_ai.translate_calls();
        let tr1 = app
            .post("/api/v1/translations")
            .user(&peer1)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": letter_id,
                "targetLocale": "zh_CN",
            }))
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(tr1["cached"], false);
        assert_eq!(tr1["translation"]["targetLocale"], "zh_CN");
        assert_eq!(
            tr1["translation"]["translatedText"],
            format!("[ZH] {EN_LETTER}")
        );
        assert_eq!(app.fake_ai.translate_calls(), before_peer_tr + 1);

        // Second peer asking for zh_CN gets an instant DB cache hit (0 AI calls).
        let tr2 = app
            .post("/api/v1/translations")
            .user(&peer2)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": letter_id,
                "targetLocale": "zh_CN",
            }))
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(tr2["cached"], true);
        assert_eq!(tr2["translation"], tr1["translation"]);
        assert_eq!(app.fake_ai.translate_calls(), before_peer_tr + 1);

        // 4. Korean peer replies to the English letter -> approved -> auto-translated to en_US!
        app.post(&format!("/api/v1/letters/{letter_id}/claim"))
            .user(&peer2)
            .send()
            .await
            .assert_status(200);
        let reply_res = app
            .post("/api/v1/replies")
            .user(&peer2)
            .json(&json!({
                "letterId": letter_id,
                "rawText": KO_REPLY,
                "coachedText": KO_REPLY,
            }))
            .send()
            .await
            .assert_status(201)
            .json();
        let reply_id = reply_res["reply"]["id"].as_str().unwrap().to_owned();
        let calls_before_approve = app.fake_ai.translate_calls();

        // Approve the reply -> auto-translates into author's language (en_US).
        app.post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "REPLY",
                "targetId": reply_id,
                "status": "APPROVED",
            }))
            .send()
            .await
            .assert_status(200);
        assert_eq!(app.fake_ai.translate_calls(), calls_before_approve + 1);

        // Author sees autoTranslation in BOTH /letters/{id} and /letters/inbox.
        let author_detail = app
            .get(&format!("/api/v1/letters/{letter_id}"))
            .user(&author)
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(
            author_detail["replies"][0]["autoTranslation"]["targetLocale"],
            "en_US"
        );
        assert_eq!(
            author_detail["replies"][0]["autoTranslation"]["translatedText"],
            format!("[EN] {KO_REPLY}")
        );

        let inbox = app
            .get("/api/v1/letters/inbox")
            .user(&author)
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(
            inbox["receivedReplies"][0]["autoTranslation"]["translatedText"],
            format!("[EN] {KO_REPLY}")
        );

        // Non-author (responder) does NOT receive autoTranslation on /letters/{id}.
        let responder_detail = app
            .get(&format!("/api/v1/letters/{letter_id}"))
            .user(&peer2)
            .send()
            .await
            .assert_status(200)
            .json();
        assert!(
            responder_detail["replies"][0]
                .get("autoTranslation")
                .is_none()
        );

        // 5. Editing a draft refreshes the cached Korean translation on confirm.
        let edit_draft = app
            .post("/api/v1/letters/preview")
            .user(&author)
            .json(&json!({ "rawText": EN_LETTER_SECOND, "language": "en_US" }))
            .send()
            .await
            .assert_status(201)
            .json();
        let edit_id = edit_draft["id"].as_str().unwrap().to_owned();
        app.post("/api/v1/letters")
            .user(&author)
            .json(&json!({
                "letterId": edit_id,
                "processedText": EN_LETTER_EDITED,
            }))
            .send()
            .await
            .assert_status(200);
        let admin_edited = app
            .get(&format!("/api/v1/admin/letters/{edit_id}"))
            .staff(&admin)
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(
            admin_edited["koreanTranslation"]["translatedText"],
            format!("[KO] {EN_LETTER_EDITED}")
        );

        // 6. Staff on-demand translation endpoint caches & serves DB hits.
        let admin_tr1 = app
            .post("/api/v1/admin/translations")
            .staff(&admin)
            .json(&json!({
                "targetType": "REPLY",
                "targetId": reply_id,
                "targetLocale": "zh_CN",
            }))
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(admin_tr1["cached"], false);
        let admin_tr2 = app
            .post("/api/v1/admin/translations")
            .staff(&admin)
            .json(&json!({
                "targetType": "REPLY",
                "targetId": reply_id,
                "targetLocale": "zh_CN",
            }))
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(admin_tr2["cached"], true);

        // 7. Deleting the letter cascades all letter + reply translations.
        app.delete(&format!("/api/v1/letters/{letter_id}"))
            .user(&author)
            .send()
            .await
            .assert_status(204);
        assert!(
            app.storage()
                .get_translation(TranslationTargetType::Letter, &letter_id, "ko_KR")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            app.storage()
                .get_translation(TranslationTargetType::Reply, &reply_id, "en_US")
                .await
                .unwrap()
                .is_none()
        );

        app.close().await;
    }
}

#[tokio::test]
async fn counselor_flow_access_controls_and_fail_safe_translation() {
    let app = TestApp::new().await;
    app.set_settings(|s| s.delivery_delay_seconds = 0);
    let minor = app
        .onboard_with(
            json!({"language": "en_US", "ageRange": "UNDER_18", "preferredReplyType": "COMFORT"}),
        )
        .await;
    let stranger = app
        .onboard_with(
            json!({"language": "ko_KR", "ageRange": "ADULT", "preferredReplyType": "COMFORT"}),
        )
        .await;
    let admin = app.staff_token(StaffRole::Admin);

    // Minor writes an English letter -> goes to COUNSELOR pool with cached ko_KR translation.
    let draft = app
        .post("/api/v1/letters/preview")
        .user(&minor)
        .json(&json!({ "rawText": EN_LETTER, "language": "en_US" }))
        .send()
        .await
        .assert_status(201)
        .json();
    let letter_id = draft["id"].as_str().unwrap().to_owned();
    app.post("/api/v1/letters")
        .user(&minor)
        .json(&json!({
            "letterId": letter_id,
            "processedText": draft["processedText"].as_str().unwrap(),
        }))
        .send()
        .await
        .assert_status(200);

    // Stranger CANNOT translate a counselor-pool letter (404, 0 AI calls).
    let calls_before = app.fake_ai.translate_calls();
    app.post("/api/v1/translations")
        .user(&stranger)
        .json(&json!({
            "targetType": "LETTER",
            "targetId": letter_id,
            "targetLocale": "ko_KR",
        }))
        .send()
        .await
        .assert_error(404, "NOT_FOUND");
    assert_eq!(app.fake_ai.translate_calls(), calls_before);

    // Counselor sees cached Korean translation on /admin/counsel/letters/{id}.
    let counsel_detail = app
        .get(&format!("/api/v1/admin/counsel/letters/{letter_id}"))
        .staff(&admin)
        .send()
        .await
        .assert_status(200)
        .json();
    assert_eq!(
        counsel_detail["koreanTranslation"]["translatedText"],
        format!("[KO] {EN_LETTER}")
    );

    // Counselor replies in Korean -> auto-translated to en_US for the minor author.
    app.post("/api/v1/admin/counsel/replies")
        .staff(&admin)
        .json(&json!({
            "letterId": letter_id,
            "text": KO_REPLY,
        }))
        .send()
        .await
        .assert_status(201);
    let minor_detail = app
        .get(&format!("/api/v1/letters/{letter_id}"))
        .user(&minor)
        .send()
        .await
        .assert_status(200)
        .json();
    assert_eq!(
        minor_detail["replies"][0]["autoTranslation"]["translatedText"],
        format!("[EN] {KO_REPLY}")
    );

    // Fail-safe: when translation fails, preview still succeeds (without koreanTranslation),
    // while explicit POST /api/v1/translations returns 503 AI_UNAVAILABLE on a cache miss.
    app.fake_ai.set_fail_translations(true);
    let fallback_draft = app
        .post("/api/v1/letters/preview")
        .user(&stranger)
        .json(&json!({ "rawText": EN_LETTER, "language": "en_US" }))
        .send()
        .await
        .assert_status(201)
        .json();
    assert!(fallback_draft.get("koreanTranslation").is_none());

    app.post("/api/v1/translations")
        .user(&stranger)
        .json(&json!({
            "targetType": "LETTER",
            "targetId": fallback_draft["id"].as_str().unwrap(),
            "targetLocale": "ko_KR",
        }))
        .send()
        .await
        .assert_error(503, "AI_UNAVAILABLE");

    app.close().await;
}

/// Words only the local model knows for a name, and a number the rules know.
const NAME: &str = "김가명";
const PHONE: &str = "010-5555-6666";

/// The local PII model: finds the name, or answers 503.
async fn mount_local_model(server: &MockServer, works: bool) {
    server.reset().await;
    let answer = if works {
        let content = json!({
            "spans": [{ "text": NAME, "type": "PERSON" }],
            "riskHint": "NONE"
        });
        ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "finish_reason": "stop",
                "message": { "content": content.to_string() }
            }]
        }))
    } else {
        ResponseTemplate::new(503)
    };
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(answer)
        .mount(server)
        .await;
}

/// A counselor's reply is stored and delivered as written, but whatever is sent
/// to the external translator is masked first, on every path; while the local
/// model does not answer, nothing is sent at all.
#[tokio::test]
async fn a_counselors_reply_leaves_the_server_only_masked() {
    let local = MockServer::start().await;
    mount_local_model(&local, true).await;
    let client = Arc::new(
        LocalPiiClient::new(LocalPiiConfig::for_endpoint(local.uri(), "test-local-pii")).unwrap(),
    );
    for app in TestApp::engines_with(|b| b.local_pii(client.clone())).await {
        mount_local_model(&local, true).await;
        app.set_settings(|s| s.delivery_delay_seconds = 0);
        let admin = app.staff_token(StaffRole::Admin);
        let moderator = app.staff_token(StaffRole::Moderator);
        let minor = app
            .onboard_with(json!({"language": "en_US", "ageRange": "UNDER_18", "preferredReplyType": "COMFORT"}))
            .await;
        let written = format!(
            "저는 {NAME} 선생님이에요. 힘들면 언제든 109에 전화해요. 제 번호는 {PHONE}이고, 오늘도 정말 고생 많았어요."
        );
        let sent = async |text: &str, by: &str| -> (String, String) {
            let draft = app
                .post("/api/v1/letters/preview")
                .user(&minor)
                .json(&json!({ "rawText": text, "language": "en_US" }))
                .send()
                .await
                .assert_status(201)
                .json();
            let letter_id = draft["id"].as_str().unwrap().to_owned();
            app.post("/api/v1/letters")
                .user(&minor)
                .json(&json!({ "letterId": letter_id, "processedText": draft["processedText"] }))
                .send()
                .await
                .assert_status(200);
            let reply = app
                .post("/api/v1/admin/counsel/replies")
                .staff(by)
                .json(&json!({ "letterId": letter_id, "text": written }))
                .send()
                .await
                .assert_status(201)
                .json();
            (letter_id, reply["reply"]["id"].as_str().unwrap().to_owned())
        };
        let assert_masked = |label: &str| {
            let (_, text) = app.fake_ai.translation_requests().pop().unwrap();
            assert!(
                !text.contains(NAME) && !text.contains(PHONE),
                "{label}: {text}"
            );
            assert!(text.contains("109"), "{label}: a crisis line stays: {text}");
        };
        let translate = async |reply_id: &str, locale: &str| -> TestResponse {
            app.post("/api/v1/translations")
                .user(&minor)
                .json(
                    &json!({ "targetType": "REPLY", "targetId": reply_id, "targetLocale": locale }),
                )
                .send()
                .await
        };

        // 1. By itself, when the reply is sent.
        let (letter_id, reply_id) = sent(EN_LETTER, &admin).await;
        assert_masked("on submit");
        let detail = app
            .get(&format!("/api/v1/letters/{letter_id}"))
            .user(&minor)
            .send()
            .await
            .assert_status(200)
            .json();
        assert_eq!(
            detail["replies"][0]["coachedText"], written,
            "delivered as written"
        );
        let shown = detail["replies"][0]["autoTranslation"]["translatedText"]
            .as_str()
            .unwrap();
        assert!(
            shown.starts_with("[EN] ") && !shown.contains(NAME),
            "{shown}"
        );

        // The cache is found by the stored text: no second call to anybody.
        let external = app.fake_ai.translate_calls();
        let internal = local.received_requests().await.unwrap().len();
        let again = translate(&reply_id, "en_US")
            .await
            .assert_status(200)
            .json();
        assert_eq!(again["cached"], true);
        assert_eq!(app.fake_ai.translate_calls(), external);
        assert_eq!(local.received_requests().await.unwrap().len(), internal);

        // 2. When its reader asks for another language, 3. when staff do.
        translate(&reply_id, "zh_CN").await.assert_status(200);
        assert_eq!(app.fake_ai.translate_calls(), external + 1);
        assert_masked("on request");
        let (_, second) = sent(EN_LETTER_SECOND, &admin).await;
        app.post("/api/v1/admin/translations")
            .staff(&admin)
            .json(&json!({ "targetType": "REPLY", "targetId": second, "targetLocale": "zh_CN" }))
            .send()
            .await
            .assert_status(200);
        assert_masked("by staff");

        // The model is down: the reply is delivered, nothing leaves the server.
        mount_local_model(&local, false).await;
        let calls = app.fake_ai.translate_calls();
        let third = app
            .post("/api/v1/admin/counsel/replies")
            .staff(&moderator)
            .json(&json!({ "letterId": letter_id, "text": written }))
            .send()
            .await
            .assert_status(201)
            .json();
        let third = third["reply"]["id"].as_str().unwrap();
        translate(third, "en_US")
            .await
            .assert_error(503, "AI_UNAVAILABLE");
        // 4. A staff decision that keeps it approved translates it too.
        let keep = async || {
            app.post("/api/v1/admin/moderate")
                .staff(&admin)
                .json(&json!({ "targetType": "REPLY", "targetId": third, "status": "APPROVED" }))
                .send()
                .await
                .assert_status(200);
        };
        keep().await;
        assert_eq!(app.fake_ai.translate_calls(), calls, "nothing was sent");

        mount_local_model(&local, true).await;
        keep().await;
        assert_eq!(app.fake_ai.translate_calls(), calls + 1);
        assert_masked("on a staff decision");
        app.close().await;
    }
}
