//! Author-side letter routes, AI helpers, the public support directory and
//! the stage-B OpenAPI surface. Scenarios run on the embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, on Postgres.

mod flow;

use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Duration, Months, Utc};
use flow::*;
use hz_core::crypto::sha256_hex;
use hz_core::{ReplyStatus, SealedCopyTargetType, StaffRole};
use hz_seal::{
    SEALED_COPY_FORMAT, SealKeys, SealSigner, SealedCopy, SignerKey, verify_unwrapped_copy,
};
use hz_server::origin::OriginSeal;
use hz_server::testing::TestApp;
use hz_storage::{ModerateReply, SupportResourceInput};
use serde_json::json;

#[tokio::test]
async fn preview_creates_a_screened_draft() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let other = app.onboard().await;
        let text = format!("{LETTER} Write to me@example.com please.");
        let res = app
            .post("/api/v1/letters/preview")
            .user_cookie(&user)
            .json(&json!({ "rawText": format!("  {text}  "), "language": "en_US" }))
            .send()
            .await;
        res.assert_status(201);
        let draft = res.json();
        assert_eq!(draft["status"], "DRAFT");
        let raw = draft["rawText"].as_str().unwrap();
        assert!(
            raw.contains("[email removed]") && !raw.contains("me@example.com"),
            "rawText is masked before storage: {raw}"
        );
        let processed = draft["processedText"].as_str().unwrap();
        assert!(
            processed.contains("[email removed]") && !processed.contains("me@example.com"),
            "processedText stays masked: {processed}"
        );
        assert_eq!(draft["emotionTags"], json!(["lonely"]));
        assert_eq!(draft["situationTags"], json!(["work"]));
        assert_eq!(draft["desiredReplyType"], "COMFORT");
        assert_eq!(draft["riskLevel"], "NORMAL");
        assert_eq!(draft["language"], "en_US");
        assert_eq!(draft["maxReplies"], 7);
        assert_eq!(draft["safetyRouted"], false);
        assert!(draft["createdAt"].as_str().unwrap().ends_with('Z'));
        let analysis = &draft["analysis"];
        assert_eq!(
            analysis["anonymization"]["flaggedTerms"],
            json!(["email address"])
        );
        assert_eq!(analysis["risk"]["level"], "NORMAL");
        assert_eq!(analysis["risk"]["peerSafe"], true);
        assert_eq!(analysis["aiMode"], "ONLINE");
        assert!(draft.get("authorId").is_none());

        let id = draft["id"].as_str().unwrap();
        let fetched = get_json(&app, &user, &format!("/api/v1/letters/{id}/draft")).await;
        assert_eq!(fetched["processedText"], processed);
        assert!(
            fetched.get("analysis").is_none(),
            "analysis is not persisted"
        );
        app.get(&format!("/api/v1/letters/{id}/draft"))
            .user(&other)
            .send()
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");
        app.get("/api/v1/letters/unknown/draft")
            .user(&user)
            .send()
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");

        // Locale from the request when the body has none; risky drafts are flagged.
        let high = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .header("x-hz-locale", "zh_CN")
            .json(&json!({ "rawText": format!("{LETTER} [HIGH]") }))
            .send()
            .await;
        high.assert_status(201);
        let high = high.json();
        assert_eq!(high["language"], "zh_CN");
        assert_eq!(high["riskLevel"], "HIGH");
        assert_eq!(high["safetyRouted"], true);
        assert_eq!(high["analysis"]["risk"]["peerSafe"], false);

        // Admin staff may use the debug display locale; drafts store the default.
        let debug = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .admin()
            .json(&json!({ "rawText": LETTER, "language": "debug" }))
            .send()
            .await;
        debug.assert_status(201);
        assert_eq!(debug.json()["language"], "ko_KR");
        app.close().await;
    }
}

/// A Windows text box ends its lines with `\r` alone, a browser with `\n`.
/// Whichever came, the letter is stored, screened and read the same.
#[tokio::test]
async fn a_letter_keeps_its_lines_whichever_client_wrote_it() {
    for app in TestApp::engines().await {
        // `떠나 … 날짜를 정했` in one sentence is a crisis phrase; on two lines it
        // is a job and a day out.
        let lines = [
            "오래 다닌 회사를 떠나요",
            "날짜를 정했어요, 친구들과 바다를 보러 가는 날이에요. 그래도 혼자 있는 저녁은 아직 많이 낯설어요.",
        ];
        let mut seen = Vec::new();
        for end in ["\n", "\r", "\r\n"] {
            let user = app.onboard().await;
            let draft = preview(&app, &user, &lines.join(end)).await;
            assert_eq!(draft["rawText"], lines.join("\n"), "sent with {end:?}");
            let id = draft["id"].as_str().unwrap().to_owned();
            // The check page of the Windows app sends the text back as its box holds it.
            let confirmed = confirm(&app, &user, &id, &lines.join(end)).await;
            confirmed.assert_status(200);
            assert_eq!(confirmed.json()["reprocessed"], false, "not an edit");
            approve_letter(&app, &id).await;
            let letter = get_json(&app, &user, &format!("/api/v1/letters/{id}")).await;
            assert_eq!(letter["processedText"], lines.join("\n"));
            seen.push(draft["riskLevel"].clone());
        }
        assert_eq!(seen[0], seen[1], "the screen reads the same lines");
        assert_eq!(seen[0], seen[2]);
        app.close().await;
    }
}

#[tokio::test]
async fn preview_validates_and_requires_an_active_user() {
    let app = TestApp::new().await;
    app.post("/api/v1/letters/preview")
        .json(&json!({ "rawText": LETTER }))
        .send()
        .await
        .assert_error(401, "UNAUTHENTICATED");
    let user = app.onboard().await;
    let send = |body: serde_json::Value| {
        app.post("/api/v1/letters/preview")
            .user(&user)
            .json(&body)
            .send()
    };
    let short = send(json!({ "rawText": "   too short   " })).await;
    short.assert_error(422, "VALIDATION_FAILED");
    assert_eq!(fields(&short), vec![field("rawText", "length_40_4000")]);
    let long = send(json!({ "rawText": "가".repeat(4001) })).await;
    assert_eq!(fields(&long), vec![field("rawText", "length_40_4000")]);
    let astral = send(json!({ "rawText": "😀".repeat(20) })).await;
    astral.assert_status(201);
    let missing = send(json!({})).await;
    assert_eq!(fields(&missing), vec![field("rawText", "type")]);
    let typed = send(json!({ "rawText": 5, "language": "fr_FR" })).await;
    assert_eq!(
        fields(&typed),
        vec![field("rawText", "type"), field("language", "enum")]
    );
    let debug = send(json!({ "rawText": LETTER, "language": "debug" })).await;
    assert_eq!(
        fields(&debug),
        vec![field("language", "debug_requires_admin")]
    );
    app.post("/api/v1/letters/preview")
        .user(&user)
        .raw_body("text/plain", LETTER)
        .send()
        .await
        .assert_error(400, "BAD_REQUEST");

    app.storage()
        .suspend_user(
            &user.id,
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            app.now(),
        )
        .await
        .unwrap();
    send(json!({ "rawText": LETTER }))
        .await
        .assert_error(403, "SUSPENDED");
    app.close().await;
}

#[tokio::test]
async fn preview_is_rate_limited_per_user_before_validation() {
    let app = TestApp::builder()
        .settings(|s| s.write_letter_max_requests = 2)
        .build()
        .await;
    let user = app.onboard().await;
    let other = app.onboard().await;
    preview(&app, &user, LETTER).await;
    app.post("/api/v1/letters/preview")
        .user(&user)
        .json(&json!({ "rawText": "short" }))
        .send()
        .await
        .assert_error(422, "VALIDATION_FAILED");
    let limited = app
        .post("/api/v1/letters/preview")
        .user(&user)
        .json(&json!({ "rawText": "short" }))
        .send()
        .await;
    limited.assert_error(429, "RATE_LIMITED");
    let retry: u64 = limited.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry), "{retry}");
    preview(&app, &other, LETTER).await;
    app.close().await;
}

#[tokio::test]
async fn cancel_draft_is_idempotent_and_author_only() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let other = app.onboard().await;
        let id = preview(&app, &user, LETTER).await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = format!("/api/v1/letters/{id}/draft");
        app.delete(&path)
            .user(&other)
            .send()
            .await
            .assert_status(204);
        get_json(&app, &user, &path).await;
        app.delete(&path)
            .user(&user)
            .send()
            .await
            .assert_status(204);
        app.get(&path)
            .user(&user)
            .send()
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");
        app.delete(&path)
            .user(&user)
            .send()
            .await
            .assert_status(204);
        assert!(audit_actions(&app, &id).await.is_empty(), "no audit row");

        // A submitted letter is not a draft any more.
        let submitted = submitted_letter(&app, &user, LETTER).await;
        app.delete(&format!("/api/v1/letters/{submitted}/draft"))
            .user(&user)
            .send()
            .await
            .assert_status(204);
        get_json(&app, &user, &format!("/api/v1/letters/{submitted}")).await;
        app.close().await;
    }
}

#[tokio::test]
async fn confirm_routes_by_the_final_risk() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let other = app.onboard().await;
        let mut staff = app.get("/api/v1/events/stream").admin().stream().await;
        assert_eq!(
            staff.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );

        // Unchanged text: PENDING, no re-screening.
        let draft = preview(&app, &user, LETTER).await;
        let id = draft["id"].as_str().unwrap();
        let calls = app.fake_ai.calls();
        let res = confirm(&app, &user, id, draft["processedText"].as_str().unwrap()).await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["letter"]["status"], "PENDING");
        assert_eq!(body["letter"]["riskLevel"], "NORMAL");
        assert_eq!(body["letter"]["masked"], false);
        assert_eq!(body["routedToSupport"], false);
        assert_eq!(body["reprocessed"], false);
        assert_eq!(
            app.fake_ai.calls(),
            calls,
            "unchanged text is not re-screened"
        );
        assert_eq!(audit_actions(&app, id).await, vec!["SUBMITTED"]);
        confirm(&app, &user, id, draft["processedText"].as_str().unwrap())
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");

        // Edited text is anonymized again and may escalate to crisis routing.
        let draft = preview(&app, &user, &format!("{LETTER} First follow-up note.")).await;
        let id = draft["id"].as_str().unwrap();
        let edited = format!("{LETTER} Mail me at a@b.example [HIGH]");
        let res = confirm(&app, &user, id, &edited).await;
        res.assert_status(200);
        let body = res.json();
        assert_eq!(body["letter"]["status"], "ROUTED_TO_SUPPORT");
        assert_eq!(body["letter"]["riskLevel"], "HIGH");
        assert_eq!(body["letter"]["masked"], true);
        assert_eq!(body["routedToSupport"], true);
        assert_eq!(body["reprocessed"], true);
        let text = body["letter"]["processedText"].as_str().unwrap();
        assert!(
            text.contains("[이메일 비공개]") && !text.contains("a@b.example"),
            "{text}"
        );
        assert_eq!(audit_actions(&app, id).await, vec!["SAFETY_ROUTED"]);
        let alert = staff
            .next_event("moderation.alert", FRAME_WAIT)
            .await
            .unwrap();
        assert!(alert.contains(&format!("\"targetId\":\"{id}\"")), "{alert}");
        assert!(alert.contains("\"riskLevel\":\"HIGH\"") && alert.contains("SAFETY_ROUTED"));

        // Only a person rejects a letter: BLOCKED is held like HIGH.
        let draft = preview(&app, &user, &format!("{LETTER} Second follow-up note.")).await;
        let body = confirm(
            &app,
            &user,
            draft["id"].as_str().unwrap(),
            &format!("{LETTER} [BLOCKED]"),
        )
        .await
        .json();
        assert_eq!(body["letter"]["status"], "ROUTED_TO_SUPPORT");
        assert_eq!(body["letter"]["riskLevel"], "HIGH");
        assert_eq!(body["letter"]["masked"], true);
        assert_eq!(body["routedToSupport"], true);

        // A re-screen never downgrades: a HIGH draft stays HIGH.
        let draft = preview(&app, &user, &format!("{LETTER} [HIGH]")).await;
        let body = confirm(&app, &user, draft["id"].as_str().unwrap(), LETTER)
            .await
            .json();
        assert_eq!(body["letter"]["riskLevel"], "HIGH");
        assert_eq!(body["letter"]["status"], "ROUTED_TO_SUPPORT");

        // SENSITIVE waits for a moderator like NORMAL, without crisis routing.
        let draft = preview(&app, &user, &format!("{LETTER} [SENSITIVE]")).await;
        let body = confirm(
            &app,
            &user,
            draft["id"].as_str().unwrap(),
            draft["processedText"].as_str().unwrap(),
        )
        .await
        .json();
        assert_eq!(body["letter"]["status"], "PENDING");
        assert_eq!(body["letter"]["riskLevel"], "SENSITIVE");
        assert_eq!(
            body["letter"]["masked"], true,
            "held for review: its text is hidden"
        );
        assert_eq!(body["routedToSupport"], false);

        // Validation and ownership.
        let draft = preview(&app, &user, &format!("{LETTER} Validation draft.")).await;
        let id = draft["id"].as_str().unwrap();
        let short = confirm(&app, &user, id, "  short  ").await;
        assert_eq!(
            fields(&short),
            vec![field("processedText", "length_20_4000")]
        );
        let missing = app
            .post("/api/v1/letters")
            .user(&user)
            .json(&json!({ "processedText": LETTER }))
            .send()
            .await;
        assert_eq!(fields(&missing), vec![field("letterId", "type")]);
        confirm(&app, &other, id, LETTER)
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");
        app.close().await;
    }
}

#[tokio::test]
async fn inbox_masks_routed_letters_and_validates_limits() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let draft = preview(&app, &user, LETTER).await;
        let draft_id = draft["id"].as_str().unwrap().to_owned();
        app.advance(Duration::seconds(1));
        let pending = submitted_letter(&app, &user, LETTER).await;
        app.advance(Duration::seconds(1));
        let routed = submitted_letter(&app, &user, &format!("{LETTER} [HIGH]")).await;

        let inbox = get_json(&app, &user, "/api/v1/letters/inbox").await;
        let letters = inbox["letters"].as_array().unwrap();
        assert_eq!(
            ids(&inbox["letters"]),
            vec![routed.clone(), pending.clone()],
            "every confirmed status, newest first, never an unsent DRAFT"
        );
        app.get(&format!("/api/v1/letters/{draft_id}/draft"))
            .user(&user)
            .send()
            .await
            .assert_status(200);
        let by_id = |id: &str| letters.iter().find(|l| l["id"] == id).unwrap().clone();
        let routed_card = by_id(&routed);
        assert_eq!(routed_card["masked"], true);
        assert!(routed_card["processedText"].is_null());
        assert_eq!(routed_card["status"], "ROUTED_TO_SUPPORT");
        let pending_card = by_id(&pending);
        assert_eq!(pending_card["masked"], false);
        assert!(
            pending_card["processedText"]
                .as_str()
                .unwrap()
                .contains("lonely")
        );
        assert_eq!(pending_card["replyCount"], 0);
        assert_eq!(inbox["sentReplies"], json!([]));
        assert_eq!(inbox["receivedReplies"], json!([]));

        let bad = app
            .get("/api/v1/letters/inbox?sentLimit=501&receivedLimit=abc")
            .user(&user)
            .send()
            .await;
        bad.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(
            fields(&bad),
            vec![
                field("sentLimit", "range_1_500"),
                field("receivedLimit", "type")
            ]
        );
        app.get("/api/v1/letters/inbox?sentLimit=500&receivedLimit=50")
            .user(&user)
            .send()
            .await
            .assert_status(200);
        app.get("/api/v1/letters/inbox")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.close().await;
    }
}

#[tokio::test]
async fn letter_detail_masks_and_reports_the_resonance_meter() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let stranger = app.onboard().await;
        let id = submitted_letter(&app, &user, LETTER).await;
        let detail = get_json(&app, &user, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(detail["isAuthor"], true);
        assert_eq!(detail["status"], "PENDING");
        assert_eq!(detail["masked"], false);
        assert_eq!(detail["rawText"], LETTER);
        assert!(detail["processedText"].is_string());
        assert_eq!(detail["language"], "ko_KR");
        assert!(detail["availableAt"].as_str().unwrap().ends_with('Z'));
        assert_eq!(
            detail["resonance"],
            json!({
                "current": 0, "max": 7, "expanded": false, "fulfilled": false, "canExpand": true,
                "defaultMaxReplies": 7, "expandedMaxReplies": 15,
                "nodeLabels": ["7.8Hz", "14.3Hz", "20.8Hz", "27.3Hz", "33.8Hz", "39.0Hz", "45.9Hz"]
            })
        );
        assert_eq!(detail["replies"], json!([]));
        assert_eq!(detail["comments"], json!([]));
        assert!(detail.get("authorId").is_none());
        app.get(&format!("/api/v1/letters/{id}"))
            .user(&stranger)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.get("/api/v1/letters/does-not-exist")
            .user(&user)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");

        // Masking applies to the author too.
        let routed = submitted_letter(&app, &user, &format!("{LETTER} [HIGH]")).await;
        let masked = get_json(&app, &user, &format!("/api/v1/letters/{routed}")).await;
        assert_eq!(masked["masked"], true);
        assert!(masked["processedText"].is_null() && masked["rawText"].is_null());
        assert_eq!(masked["riskLevel"], "HIGH");
        app.close().await;
    }
}

/// spec-api §7.6: a masked letter has `replies: []` and `resonance.current
/// = replies.length`, so the meter never reveals delivered replies. It takes
/// no passage comments and no expansion either (`409 LETTER_MASKED`).
#[tokio::test]
async fn masked_letter_detail_reports_no_delivered_replies() {
    for app in TestApp::engines_with(|b| b.settings(|s| s.default_max_replies = 1)).await {
        let author = app.onboard().await;
        let responder = app.onboard().await;
        let id = approved_letter(&app, &author).await;
        let reply = replied(&app, &responder, &id).await;
        approve_reply(&app, &reply).await;
        let path = format!("/api/v1/letters/{id}");
        let open = get_json(&app, &author, &path).await;
        assert_eq!(open["masked"], false);
        assert_eq!(open["replies"].as_array().unwrap().len(), 1);
        assert_eq!(open["resonance"]["current"], 1);
        assert_eq!(open["resonance"]["fulfilled"], true);
        assert_eq!(open["resonance"]["canExpand"], true);

        app.storage()
            .override_letter_risk(
                hz_storage::OverrideLetterRisk {
                    letter_id: id.clone(),
                    risk_level: hz_core::RiskLevel::Sensitive,
                    reason: None,
                    actor: hz_storage::testing::test_actor(StaffRole::Moderator),
                },
                app.now(),
            )
            .await
            .unwrap();
        for viewer in [&author, &responder] {
            let masked = get_json(&app, viewer, &path).await;
            assert_eq!(masked["masked"], true);
            assert_eq!(masked["replies"], json!([]));
            assert_eq!(masked["comments"], json!([]));
            assert_eq!(masked["resonance"]["current"], 0, "no count leaks");
            assert_eq!(masked["resonance"]["fulfilled"], false);
            assert_eq!(masked["resonance"]["canExpand"], false);
            app.post(&format!("{path}/comments"))
                .user(viewer)
                .json(&json!({ "content": "This line matters to me." }))
                .send()
                .await
                .assert_error(409, "LETTER_MASKED");
        }
        app.post(&format!("{path}/expand"))
            .user(&author)
            .send()
            .await
            .assert_error(409, "LETTER_MASKED");
        app.close().await;
    }
}

#[tokio::test]
async fn expand_and_reply_type_are_author_only_and_live() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let stranger = app.onboard().await;
        let id = submitted_letter(&app, &user, LETTER).await;
        let expand = format!("/api/v1/letters/{id}/expand");
        app.post(&expand)
            .user(&stranger)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let res = app.post(&expand).user(&user).send().await;
        res.assert_status(200);
        assert_eq!(
            res.json(),
            json!({ "letterId": id, "maxReplies": 15, "changed": true })
        );
        app.post(&expand)
            .user(&user)
            .send()
            .await
            .assert_error(409, "ALREADY_EXPANDED");
        let detail = get_json(&app, &user, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(detail["resonance"]["expanded"], true);
        assert_eq!(detail["resonance"]["canExpand"], false);
        assert_eq!(
            detail["resonance"]["nodeLabels"].as_array().unwrap().len(),
            15
        );
        assert_eq!(audit_actions(&app, &id).await[0], "RESONANCE_EXPANDED");

        // The live setting decides the expanded harmonic.
        app.set_settings(|s| s.expanded_max_replies = 12);
        let other = submitted_letter(&app, &user, &format!("{LETTER} Expansion check.")).await;
        let res = app
            .post(&format!("/api/v1/letters/{other}/expand"))
            .user(&user)
            .send()
            .await;
        assert_eq!(res.json()["maxReplies"], 12);

        let reply_type = format!("/api/v1/letters/{id}/reply-type");
        let res = app
            .patch(&reply_type)
            .user(&user)
            .json(&json!({ "desiredReplyType": "ADVICE" }))
            .send()
            .await;
        res.assert_status(200);
        assert_eq!(
            res.json(),
            json!({ "letterId": id, "desiredReplyType": "ADVICE" })
        );
        assert_eq!(
            audit_actions(&app, &id).await[0],
            "DESIRED_REPLY_TYPE_UPDATED"
        );
        let bad = app
            .patch(&reply_type)
            .user(&user)
            .json(&json!({ "desiredReplyType": "HUGS" }))
            .send()
            .await;
        assert_eq!(fields(&bad), vec![field("desiredReplyType", "enum")]);
        let missing = app.patch(&reply_type).user(&user).send().await;
        assert_eq!(fields(&missing), vec![field("desiredReplyType", "type")]);
        app.patch(&reply_type)
            .user(&stranger)
            .json(&json!({ "desiredReplyType": "ADVICE" }))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.close().await;
    }
}

#[tokio::test]
async fn delete_letter_is_audited_and_author_only() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let stranger = app.onboard().await;
        let id = submitted_letter(&app, &user, LETTER).await;
        let path = format!("/api/v1/letters/{id}");
        app.delete(&path)
            .user(&stranger)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.delete(&path)
            .user(&user)
            .send()
            .await
            .assert_status(204);
        app.get(&path)
            .user(&user)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.delete(&path)
            .user(&user)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        assert_eq!(audit_actions(&app, &id).await[0], "DELETED_BY_AUTHOR");
        app.close().await;
    }
}

struct SealTestKeys {
    seal: Arc<OriginSeal>,
    recipient: TestRepresentativeKey,
    recipient_fingerprint: String,
    signer_public: String,
}

fn seal_test_keys() -> SealTestKeys {
    let recipient = representative_key("46Hz representative (P8 test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let recipient_fingerprint = seal_keys.recipients().next().unwrap().fingerprint.clone();
    let generated = SealSigner::generate("p8-test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    SealTestKeys {
        seal: Arc::new(OriginSeal::new(seal_keys, signer).unwrap()),
        recipient,
        recipient_fingerprint,
        signer_public: generated.public_armored,
    }
}

fn open_sealed_copy(armored: &str, keys: &SealTestKeys) -> SealedCopy {
    assert_post_quantum(armored);
    let inner = decrypt_v4_inner(armored, &keys.recipient);
    let signer = SignerKey::from_armored(&keys.signer_public).unwrap();
    verify_unwrapped_copy(&inner, &signer)
        .expect("signed by the server key")
        .copy
}

#[tokio::test]
async fn deleting_troubling_letter_seals_copy_for_author_only_and_skips_ordinary() {
    let keys = seal_test_keys();
    for app in TestApp::engines_with(|b| b.seal(Arc::clone(&keys.seal))).await {
        app.set_settings(|s| {
            s.troubling_retention_months = 24;
            s.retention_appeal_contact = "  appeal@46hz.example  ".into();
        });
        let author = app.onboard().await;
        let peer_responder = app.onboard().await;
        let bad_responder = app.onboard().await;

        // Ordinary letter: author sees retainedOnDelete=false and delete leaves 0 sealed_items.
        let ordinary_id =
            submitted_letter(&app, &author, &format!("{LETTER} Ordinary note.")).await;
        approve_letter(&app, &ordinary_id).await;
        let ord_detail = get_json(&app, &author, &format!("/api/v1/letters/{ordinary_id}")).await;
        assert_eq!(ord_detail["retainedOnDelete"], false);
        assert!(ord_detail.get("retainedUntil").is_none());
        assert!(ord_detail.get("appealContact").is_none());
        app.delete(&format!("/api/v1/letters/{ordinary_id}"))
            .user(&author)
            .send()
            .await
            .assert_status(204);
        assert!(
            app.storage()
                .list_sealed_items_for_letter(&ordinary_id)
                .await
                .unwrap()
                .is_empty()
        );

        // Masked HIGH-risk letter still surfaces retention metadata to the author.
        let high_id = submitted_letter(&app, &author, &format!("{LETTER} [HIGH]")).await;
        let high_detail = get_json(&app, &author, &format!("/api/v1/letters/{high_id}")).await;
        assert_eq!(high_detail["masked"], true);
        assert_eq!(high_detail["retainedOnDelete"], true);
        // Why it stays is the staff's judgement and never reaches the writer.
        assert!(high_detail.get("retainedReason").is_none());
        assert!(!high_detail.to_string().contains("HIGH_RISK"));
        assert_eq!(high_detail["appealContact"], "appeal@46hz.example");
        assert!(
            high_detail["retainedUntil"]
                .as_str()
                .unwrap()
                .ends_with('Z')
        );

        // Troubling letter via rejected reply: peer responder does not see retention notice, author does.
        let troubling_id = approved_letter(&app, &author).await;
        let approved_reply = replied(&app, &peer_responder, &troubling_id).await;
        approve_reply(&app, &approved_reply).await;
        let rejected_reply = replied(&app, &bad_responder, &troubling_id).await;
        let escalated_at = app.now();
        app.storage()
            .moderate_reply(
                ModerateReply {
                    reply_id: rejected_reply,
                    status: ReplyStatus::Rejected,
                    risk_level: None,
                    reason: None,
                    actor: hz_storage::testing::test_actor(StaffRole::Admin),
                },
                escalated_at,
                0,
            )
            .await
            .unwrap();

        let peer_view = get_json(
            &app,
            &peer_responder,
            &format!("/api/v1/letters/{troubling_id}"),
        )
        .await;
        assert_eq!(peer_view["isAuthor"], false);
        assert!(peer_view.get("retainedOnDelete").is_none());
        assert!(peer_view.get("retainedUntil").is_none());
        assert!(peer_view.get("appealContact").is_none());

        let author_view = get_json(&app, &author, &format!("/api/v1/letters/{troubling_id}")).await;
        assert_eq!(author_view["retainedOnDelete"], true);
        assert!(author_view.get("retainedReason").is_none());
        assert_eq!(author_view["appealContact"], "appeal@46hz.example");
        let until = DateTime::parse_from_rfc3339(author_view["retainedUntil"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);
        let expected_until = escalated_at.checked_add_months(Months::new(24)).unwrap();
        assert!((until - expected_until).num_seconds().abs() <= 1);

        // Clearing the setting omits `appealContact`.
        app.set_settings(|s| s.retention_appeal_contact.clear());
        let no_contact = get_json(&app, &author, &format!("/api/v1/letters/{troubling_id}")).await;
        assert_eq!(no_contact["retainedOnDelete"], true);
        assert!(no_contact.get("appealContact").is_none());

        // Author deletes the troubling letter -> 204, letter removed, decryptable `46hz-copy-v3` sealed item created.
        app.delete(&format!("/api/v1/letters/{troubling_id}"))
            .user(&author)
            .send()
            .await
            .assert_status(204);
        app.get(&format!("/api/v1/letters/{troubling_id}"))
            .user(&author)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");

        let items = app
            .storage()
            .list_sealed_items_for_letter(&troubling_id)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.target_type, SealedCopyTargetType::Letter);
        assert_eq!(item.letter_id, troubling_id);
        assert_eq!(item.user_id, author.id);
        assert_eq!(item.troubling_reason, "REPLY_REJECTED");
        assert_eq!(item.content_sha256, sha256_hex(LETTER));
        assert_eq!(
            item.seal_signer.as_deref(),
            Some(keys.seal.signer_fingerprint())
        );
        assert_eq!(
            item.seal_recipients,
            vec![keys.recipient_fingerprint.clone()]
        );
        assert!(
            item.sealed
                .starts_with("-----BEGIN 46HZ SEALED RECORD V4-----")
        );
        assert!(!item.sealed.contains(LETTER));

        let opened = open_sealed_copy(&item.sealed, &keys);
        assert_eq!(opened.format, SEALED_COPY_FORMAT);
        assert_eq!(opened.format, "46hz-copy-v4");
        assert!(item.raw_sealed.is_some());
        assert_eq!(opened.raw_sealed, item.raw_sealed);
        assert_eq!(opened.binding.item_id, item.id);
        assert_eq!(opened.binding.letter_id, troubling_id);
        assert_eq!(opened.binding.content_sha256, item.content_sha256);
        assert_eq!(opened.binding.troubling_reason, "REPLY_REJECTED");
        assert_eq!(opened.raw_text, LETTER);
        assert!(opened.processed_text.is_some());

        app.close().await;
    }
}

#[tokio::test]
async fn deleting_troubling_letter_without_seal_keys_deletes_without_copy() {
    for app in TestApp::engines().await {
        let author = app.onboard().await;
        let id = submitted_letter(&app, &author, &format!("{LETTER} [HIGH]")).await;
        let detail = get_json(&app, &author, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(detail["retainedOnDelete"], true);
        assert!(detail["retainedUntil"].is_string());

        app.delete(&format!("/api/v1/letters/{id}"))
            .user(&author)
            .send()
            .await
            .assert_status(204);
        app.get(&format!("/api/v1/letters/{id}"))
            .user(&author)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        assert!(
            app.storage()
                .list_sealed_items_for_letter(&id)
                .await
                .unwrap()
                .is_empty()
        );
        app.close().await;
    }
}

async fn add_resource(app: &TestApp, title: &str, region: &str, phone: &str, active: bool) {
    app.storage()
        .save_support_resource(
            SupportResourceInput {
                id: None,
                title: title.to_owned(),
                description: "A gentle place to talk.".to_owned(),
                region: region.to_owned(),
                language: if region == "CN" { "zh_CN" } else { "ko_KR" }.to_owned(),
                url: Some(String::new()),
                phone: Some(phone.to_owned()),
                active,
            },
            &hz_storage::testing::test_actor(StaffRole::Admin),
            app.now(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn support_resources_respect_the_china_flag_and_region_filter() {
    const WHITELIST: [&str; 9] = [
        "109",
        "1393",
        "1577-0199",
        "1388",
        "1588-9191",
        "1588-5644",
        "400-161-9995",
        "12355",
        "010-82951332",
    ];
    for app in TestApp::engines().await {
        add_resource(&app, "Seoul line", "KR", "1393", true).await;
        add_resource(&app, "Retired line", "KR", "1388", false).await;
        add_resource(&app, "Beijing line", "CN", "010-82951332", true).await;

        let res = app.get("/api/v1/support-resources").send().await;
        res.assert_status(200);
        assert_eq!(res.header("cache-control"), Some("no-store"));
        let body = res.json();
        assert_eq!(body["enableChinaSupportInfo"], false);
        assert_eq!(body["degraded"], false);
        assert!(body["region"].is_null());
        let resources = body["resources"].as_array().unwrap();
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0]["title"], "Seoul line");
        assert!(resources[0]["url"].is_null(), "blank URLs are null");
        let hotlines = body["hotlines"].as_array().unwrap();
        assert_eq!(hotlines.len(), 6);
        assert!(hotlines.iter().all(|h| h["region"] == "KR"));
        assert!(hotlines.iter().any(|h| h["number"] == "1588-9191"));
        assert_eq!(hotlines[0]["titleKey"], "resources.hotlineTitle109");

        let cn = app
            .get("/api/v1/support-resources?region=cn")
            .send()
            .await
            .json();
        assert_eq!(cn["region"], "CN");
        assert_eq!(cn["resources"], json!([]));
        assert_eq!(cn["hotlines"], json!([]), "CN stays hidden while disabled");

        app.set_settings(|s| s.enable_china_support_info = true);
        let all = app.get("/api/v1/support-resources").send().await.json();
        assert_eq!(all["resources"].as_array().unwrap().len(), 2);
        assert_eq!(all["hotlines"].as_array().unwrap().len(), 9);
        let cn = app
            .get("/api/v1/support-resources?region=CN")
            .send()
            .await
            .json();
        assert_eq!(cn["resources"][0]["title"], "Beijing line");
        assert_eq!(cn["hotlines"].as_array().unwrap().len(), 3);
        for phone in all["resources"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["phone"].as_str())
            .chain(
                all["hotlines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|h| h["number"].as_str()),
            )
        {
            assert!(
                WHITELIST.contains(&phone),
                "{phone} outside KR/CN whitelist"
            );
        }

        let bad = app.get("/api/v1/support-resources?region=JP").send().await;
        assert_eq!(fields(&bad), vec![field("region", "enum")]);
        app.close().await;
    }
}

#[tokio::test]
async fn ai_helpers_need_a_session_and_have_their_own_limits() {
    let app = TestApp::builder()
        .settings(|s| s.write_letter_max_requests = 1)
        .build()
        .await;
    app.post("/api/v1/ai/writing-sparks")
        .send()
        .await
        .assert_error(401, "UNAUTHENTICATED");
    app.post("/api/v1/ai/anonymize")
        .json(&json!({ "text": "x" }))
        .send()
        .await
        .assert_error(401, "UNAUTHENTICATED");
    let user = app.onboard().await;

    let res = app
        .post("/api/v1/ai/writing-sparks")
        .user(&user)
        .json(&json!({ "mood": " lonely ", "language": "en_US" }))
        .send()
        .await;
    res.assert_status(200);
    let body = res.json();
    assert_eq!(body["sparks"][0]["text"], "fake spark (en_US)");
    assert_eq!(body["sparks"][0]["prompt"], "lonely");
    assert_eq!(body["aiMode"], "ONLINE");
    app.post("/api/v1/ai/writing-sparks")
        .user(&user)
        .send()
        .await
        .assert_error(429, "RATE_LIMITED");

    // Anonymize runs locally only (never calls the external AI provider);
    // validation runs after the limiter.
    let ai_calls_before = app.fake_ai.calls();
    let res = app
        .post("/api/v1/ai/anonymize")
        .user(&user)
        .json(&json!({ "text": "  call 010-1234-5678 or mail x@y.example  ", "language": "en_US" }))
        .send()
        .await;
    res.assert_status(200);
    assert_eq!(
        app.fake_ai.calls(),
        ai_calls_before,
        "/api/v1/ai/anonymize must never call external AI"
    );
    let anon = res.json();
    let anon_text = anon["text"].as_str().unwrap();
    assert!(!anon_text.contains("010-1234-5678") && !anon_text.contains("x@y.example"));
    assert!(anon_text.contains("[phone removed]") && anon_text.contains("[email removed]"));
    let flagged = anon["flaggedTerms"].as_array().unwrap();
    assert!(flagged.contains(&json!("phone number")) && flagged.contains(&json!("email address")));

    let fresh = TestApp::new().await;
    let user = fresh.onboard().await;
    let long_mood = fresh
        .post("/api/v1/ai/writing-sparks")
        .user(&user)
        .json(&json!({ "mood": "m".repeat(101), "seedText": 3, "language": "xx" }))
        .send()
        .await;
    assert_eq!(
        fields(&long_mood),
        vec![
            field("mood", "length_0_100"),
            field("seedText", "type"),
            field("language", "enum")
        ]
    );
    let empty = fresh
        .post("/api/v1/ai/anonymize")
        .user(&user)
        .json(&json!({ "text": "   " }))
        .send()
        .await;
    assert_eq!(fields(&empty), vec![field("text", "length_1_5000")]);
    fresh.close().await;
    app.close().await;
}

#[test]
fn openapi_documents_the_letter_api() {
    let doc: serde_json::Value = serde_json::from_str(&hz_server::openapi::to_json()).unwrap();
    let paths = doc["paths"].as_object().unwrap();
    for (path, method) in [
        ("/api/v1/letters/preview", "post"),
        ("/api/v1/letters", "post"),
        ("/api/v1/letters/inbox", "get"),
        ("/api/v1/letters/{id}", "get"),
        ("/api/v1/letters/{id}", "delete"),
        ("/api/v1/letters/{id}/draft", "get"),
        ("/api/v1/letters/{id}/draft", "delete"),
        ("/api/v1/letters/{id}/expand", "post"),
        ("/api/v1/letters/{id}/reply-type", "patch"),
        ("/api/v1/reply-pool", "get"),
        ("/api/v1/letters/{id}/claim", "post"),
        ("/api/v1/letters/{id}/release", "post"),
        ("/api/v1/letters/{id}/reply-context", "get"),
        ("/api/v1/replies/coach", "post"),
        ("/api/v1/replies", "post"),
        ("/api/v1/replies/{id}", "delete"),
        ("/api/v1/replies/{id}/feedback", "post"),
        ("/api/v1/letters/{id}/comments", "post"),
        ("/api/v1/comments/{id}", "delete"),
        ("/api/v1/ai/writing-sparks", "post"),
        ("/api/v1/ai/anonymize", "post"),
        ("/api/v1/support-resources", "get"),
    ] {
        assert!(
            paths.get(path).and_then(|p| p.get(method)).is_some(),
            "missing {method} {path}"
        );
    }
    let schemas = doc["components"]["schemas"].as_object().unwrap();
    for name in [
        "LetterDraft",
        "ConfirmResponse",
        "InboxResponse",
        "LetterDetailResponse",
        "ResonanceState",
        "PoolResponse",
        "ClaimResponse",
        "LeaseState",
        "CoachResponse",
        "SubmitReplyResponse",
        "FeedbackResponse",
        "CommentView",
        "WritingSparksResponse",
        "AnonymizeResponse",
        "SupportResourcesResponse",
        "CrisisHotline",
        "ToneMetrics",
        "MatchStatus",
    ] {
        assert!(schemas.contains_key(name), "missing schema {name}");
    }
    for schema in ["InboxLetter", "PoolLetterDto", "ReplyView", "CommentView"] {
        let props = schemas[schema]["properties"].as_object().unwrap();
        for private in ["authorId", "responderId", "fromUserId", "recentIps"] {
            assert!(!props.contains_key(private), "{schema}.{private}");
        }
    }
    let tags: Vec<&str> = doc["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for tag in ["letters", "pool", "replies", "comments", "ai", "support"] {
        assert!(tags.contains(&tag), "missing tag {tag}");
    }
}
