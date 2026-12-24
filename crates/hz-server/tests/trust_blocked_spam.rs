//! End-to-end integration tests for:
//! - 3-stage spam protection (offline heuristics, duplicate guard, AI spam flag,
//!   crisis override, and moderator spam rejection)
//! - no automatic rejection of a letter; a person's rejection and its `RESTORE_FALSE_POSITIVE`
//! - putting an automatic decision right: a reply the screen blocked comes back, a trust score is set
//! - Internal safety trust score thresholds (caution lease narrowing, reply-pool
//!   restriction while preserving own letters/inbox/EXIT, and below-50 approval recovery)

mod flow;

use chrono::Duration;
use flow::*;
use hz_core::{LetterStatus, RiskLevel, StaffRole};
use hz_server::testing::TestApp;
use hz_storage::ModerateLetter;
use serde_json::json;

#[tokio::test]
async fn spam_protection_stages_preserve_crisis_routing_and_avoid_false_drafts() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let calls_before = app.fake_ai.calls();

        // 1. Offline repetitive flood -> 422 SPAM_DETECTED (spam_repetitive), 0 AI calls.
        let rep = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .json(&json!({ "rawText": "ㅋ".repeat(45) }))
            .send()
            .await;
        rep.assert_error(422, "SPAM_DETECTED");
        assert_eq!(fields(&rep), vec![field("rawText", "spam_repetitive")]);
        assert_eq!(app.fake_ai.calls(), calls_before);

        // 2. Offline invite/promotional link -> 422 SPAM_DETECTED (spam_links), 0 AI calls.
        let link = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .json(&json!({
                "rawText": "외로우신 분들 지금 바로 들어오세요 open.kakao.com/o/gSpamRoom 무료 대화방입니다"
            }))
            .send()
            .await;
        link.assert_error(422, "SPAM_DETECTED");
        assert_eq!(fields(&link), vec![field("rawText", "spam_links")]);
        assert_eq!(app.fake_ai.calls(), calls_before);

        // 3. Crisis ALWAYS overrides spam (offline HIGH + spam link -> 201 HIGH draft, NOT spam).
        let crisis = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .json(&json!({
                "rawText": "죽고 싶어요 너무 힘들어서 견딜 수가 없어요 open.kakao.com/o/somechat 여기라도 찾고 있어요"
            }))
            .send()
            .await;
        crisis.assert_status(201);
        assert_eq!(crisis.json()["riskLevel"], "HIGH");

        // 4. Cancelled draft is NOT recorded as a duplicate.
        let genuine = "오늘 하루가 너무 길고 외로웠어요. 누군가에게 조용히 기대고 싶은 밤이에요.";
        let first_draft = preview(&app, &user, genuine).await;
        let first_id = first_draft["id"].as_str().unwrap();
        app.delete(&format!("/api/v1/letters/{first_id}/draft"))
            .user(&user)
            .send()
            .await
            .assert_status(204);
        // Re-previewing and confirming succeeds cleanly.
        let confirmed_id = submitted_letter(&app, &user, genuine).await;
        assert!(!confirmed_id.is_empty());

        // 5. Same user re-submitting identical confirmed text within 30m -> spam_duplicate.
        let dup = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .json(&json!({ "rawText": genuine }))
            .send()
            .await;
        dup.assert_error(422, "SPAM_DETECTED");
        assert_eq!(fields(&dup), vec![field("rawText", "spam_duplicate")]);

        // After 31 minutes, the same user may submit again.
        app.advance(Duration::minutes(31));
        let later = app
            .post("/api/v1/letters/preview")
            .user(&user)
            .json(&json!({ "rawText": genuine }))
            .send()
            .await;
        later.assert_status(201);

        // 6. Global 3-account copy-paste flood within 10m -> 4th account blocked as spam_duplicate.
        let flood = "특별한 무료 이벤트 참여 안내드립니다. 지금 바로 확인하시고 혜택을 받아가세요.";
        for _ in 0..3 {
            let u = app.onboard().await;
            submitted_letter(&app, &u, flood).await;
        }
        let fourth = app.onboard().await;
        let global_dup = app
            .post("/api/v1/letters/preview")
            .user(&fourth)
            .json(&json!({ "rawText": flood }))
            .send()
            .await;
        global_dup.assert_error(422, "SPAM_DETECTED");
        assert_eq!(
            fields(&global_dup),
            vec![field("rawText", "spam_duplicate")]
        );

        // 7. Stage 2 AI spam signal (`[SPAM]`) -> 422 SPAM_DETECTED (spam_ai), 0 draft stored.
        let ai_spam = app
            .post("/api/v1/letters/preview")
            .user(&fourth)
            .json(&json!({
                "rawText": "[SPAM] 오늘만 특별 할인 중입니다 지금 바로 문의하시면 혜택을 드립니다."
            }))
            .send()
            .await;
        ai_spam.assert_error(422, "SPAM_DETECTED");
        assert_eq!(fields(&ai_spam), vec![field("rawText", "spam_ai")]);

        // AI `[HIGH] [SPAM]` MUST NEVER be dropped as spam — routes to crisis support.
        let ai_high_spam = app
            .post("/api/v1/letters/preview")
            .user(&fourth)
            .json(&json!({
                "rawText": "[HIGH] [SPAM] 오늘 하루가 너무 버겁고 무너질 것 같아 이야기를 남깁니다."
            }))
            .send()
            .await;
        ai_high_spam.assert_status(201);
        assert_eq!(ai_high_spam.json()["riskLevel"], "HIGH");

        app.close().await;
    }
}

#[tokio::test]
async fn only_a_person_rejects_a_letter_and_the_restore_gives_back_the_trust() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.delivery_delay_seconds = 120);
        let writer = app.onboard().await;
        let admin = app.staff_token(StaffRole::Admin);

        // The model says BLOCKED: the letter is held as HIGH and costs no trust.
        let blocked_text = format!("{LETTER} [BLOCKED] figurative frustration test");
        let id = submitted_letter(&app, &writer, &blocked_text).await;
        let held = app.storage().get_letter(&id).await.unwrap().unwrap();
        assert_eq!(held.status, LetterStatus::RoutedToSupport);
        assert_eq!(held.risk_level, RiskLevel::High);
        let after_hold = app.storage().get_user(&writer.id).await.unwrap().unwrap();
        assert_eq!(after_hold.trust_score, 50, "no automatic trust deduction");

        // A person reads it and rejects it as a threat (50 -> 45).
        app.post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": id,
                "status": "REJECTED",
                "riskLevel": "BLOCKED"
            }))
            .send()
            .await
            .assert_status(200);
        let after_reject = app.storage().get_user(&writer.id).await.unwrap().unwrap();
        assert_eq!(after_reject.trust_score, 45, "50 - 5 for a rejection");

        // Normal MODERATE Rejected -> Approved is STILL refused with 409 INVALID_TRANSITION.
        app.post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": id,
                "status": "APPROVED",
                "riskLevel": "NORMAL"
            }))
            .send()
            .await
            .assert_error(409, "INVALID_TRANSITION");

        // RESTORE_FALSE_POSITIVE requires a reason and a safe risk level (NORMAL/SENSITIVE).
        let no_reason = app
            .post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": id,
                "action": "RESTORE_FALSE_POSITIVE",
                "riskLevel": "NORMAL"
            }))
            .send()
            .await;
        no_reason.assert_error(422, "VALIDATION_FAILED");

        let bad_risk = app
            .post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": id,
                "action": "RESTORE_FALSE_POSITIVE",
                "riskLevel": "HIGH",
                "reason": "Testing invalid risk"
            }))
            .send()
            .await;
        bad_risk.assert_error(422, "VALIDATION_FAILED");

        // Valid RESTORE_FALSE_POSITIVE approves, restarts Schumann buffer, audits FALSE_POSITIVE_RESTORED,
        // and gives back what the rejection took (45 -> 50).
        let restored = app
            .post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": id,
                "action": "RESTORE_FALSE_POSITIVE",
                "riskLevel": "NORMAL",
                "reason": "Figurative venting, not a real threat"
            }))
            .send()
            .await;
        restored.assert_status(200);
        let body = restored.json();
        assert_eq!(body["status"], "APPROVED");
        assert_eq!(body["riskLevel"], "NORMAL");
        assert_eq!(body["event"]["action"], "FALSE_POSITIVE_RESTORED");
        assert_eq!(body["event"]["previousStatus"], "REJECTED/BLOCKED");
        assert_eq!(body["event"]["newStatus"], "APPROVED/NORMAL");

        let after_restore = app.storage().get_user(&writer.id).await.unwrap().unwrap();
        assert_eq!(after_restore.trust_score, 50, "45 + 5 restored");

        // Stage 3 moderator spam rejection deducts -8 and keeps ordinary origin retention (not troubling).
        let spam_letter = submitted_letter(
            &app,
            &writer,
            "조용한 편지인 척 보냈지만 실제로는 수동 스팸으로 확인된 홍보성 테스트 문구입니다.",
        )
        .await;
        let spam_res = app
            .post("/api/v1/admin/moderate")
            .staff(&admin)
            .json(&json!({
                "targetType": "LETTER",
                "targetId": spam_letter,
                "status": "REJECTED",
                "spam": true
            }))
            .send()
            .await;
        spam_res.assert_status(200);
        assert_eq!(spam_res.json()["event"]["reason"], "Rejected as spam");
        let after_spam = app.storage().get_user(&writer.id).await.unwrap().unwrap();
        assert_eq!(after_spam.trust_score, 42, "50 - 8 for spam rejection");
        let author_view = get_json(&app, &writer, &format!("/api/v1/letters/{spam_letter}")).await;
        assert_eq!(
            author_view["retainedOnDelete"], false,
            "spam rejection does not pollute TROUBLING retention"
        );

        // Gentle below-50 approval recovery (+1: 42 -> 43).
        let good_letter = submitted_letter(
            &app,
            &writer,
            "이번에는 정말 진심을 담아 제 마음을 적어 보냈어요. 따뜻한 답장을 기다려요.",
        )
        .await;
        approve_letter(&app, &good_letter).await;
        let after_recovery = app.storage().get_user(&writer.id).await.unwrap().unwrap();
        assert_eq!(after_recovery.trust_score, 43, "42 + 1 gentle recovery");

        app.close().await;
    }
}

#[tokio::test]
async fn staff_restore_a_wrongly_blocked_reply() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.delivery_delay_seconds = 120);
        let author = app.onboard().await;
        let letter = approved_letter(&app, &author).await;
        app.advance(Duration::minutes(3));
        let responder = app.onboard().await;
        claim(&app, &responder, &letter).await.assert_status(200);
        let threat = "Stop complaining or I will hurt you, you hear me?";
        let sent = app
            .post("/api/v1/replies")
            .user(&responder)
            .json(&json!({ "letterId": letter, "rawText": threat, "coachedText": threat }))
            .send()
            .await;
        sent.assert_status(201);
        assert_eq!(sent.json()["reply"]["riskLevel"], "BLOCKED");
        let id = sent.json()["reply"]["id"].as_str().unwrap().to_owned();
        let trust = async || {
            let user = app.storage().get_user(&responder.id).await.unwrap();
            user.unwrap().trust_score
        };
        assert_eq!(trust().await, 35);

        let restore = |mut extra: serde_json::Value| {
            extra["targetType"] = json!("REPLY");
            extra["targetId"] = json!(id);
            let request = app.post("/api/v1/admin/moderate").moderator().json(&extra);
            async move { request.send().await }
        };
        for (body, wrong) in [
            (
                json!({"action": "RESTORE_FALSE_POSITIVE", "riskLevel": "NORMAL"}),
                field("reason", "type"),
            ),
            (
                json!({"action": "RESTORE_FALSE_POSITIVE", "riskLevel": "NORMAL", "reason": "x"}),
                field("reason", "length_2_800"),
            ),
            (
                json!({"action": "RESTORE_FALSE_POSITIVE", "reason": "a joke"}),
                field("riskLevel", "type"),
            ),
            (
                json!({"action": "RESTORE_FALSE_POSITIVE", "riskLevel": "HIGH", "reason": "a joke"}),
                field("riskLevel", "invalid"),
            ),
            (
                json!({"action": "RISK_OVERRIDE", "riskLevel": "NORMAL", "reason": "a joke"}),
                field("action", "enum"),
            ),
        ] {
            let refused = restore(body).await;
            refused.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&refused), vec![wrong]);
        }

        let body = json!({
            "action": "RESTORE_FALSE_POSITIVE",
            "riskLevel": "NORMAL",
            "reason": "Quotes a film, checked by two people"
        });
        let restored = restore(body.clone()).await;
        restored.assert_status(200);
        let done = restored.json();
        assert_eq!(done["status"], "APPROVED", "{done}");
        assert_eq!(done["riskLevel"], "NORMAL", "{done}");
        assert_eq!(done["event"]["action"], "FALSE_POSITIVE_RESTORED");
        assert_eq!(done["event"]["previousStatus"], "REJECTED/BLOCKED");
        assert_eq!(done["event"]["newStatus"], "APPROVED/NORMAL");
        assert_eq!(trust().await, 50);
        restore(body).await.assert_error(409, "INVALID_TRANSITION");

        // Delivered like any approved reply, after the usual delay.
        let received = async || {
            let inbox = get_json(&app, &author, "/api/v1/letters/inbox").await;
            inbox["receivedReplies"].as_array().unwrap().len()
        };
        assert_eq!(received().await, 0);
        app.advance(Duration::minutes(3));
        assert_eq!(received().await, 1);
        app.close().await;
    }
}

#[tokio::test]
async fn staff_set_a_trust_score_from_the_writing_in_front_of_them() {
    for app in TestApp::engines().await {
        app.set_settings(|s| {
            s.delivery_delay_seconds = 0;
            s.trust_reply_block_threshold = 15;
        });
        let author = app.onboard().await;
        let responder = app.onboard().await;
        let answered = approved_letter(&app, &author).await;
        let open = approved_letter(&app, &author).await;
        let reply = replied(&app, &responder, &answered).await;
        let own = submitted_letter(&app, &responder, LETTER).await;
        let correct = |body: serde_json::Value| {
            let request = app
                .post("/api/v1/admin/trust-score")
                .moderator()
                .json(&body);
            async move { request.send().await }
        };

        // Too low to answer anybody, set by the letter they wrote.
        let lowered = correct(json!({
            "targetType": "LETTER", "targetId": own, "trustScore": 5, "reason": "three spam letters"
        }))
        .await;
        lowered.assert_status(200);
        assert_eq!(
            lowered.json(),
            json!({"previousTrustScore": 50, "trustScore": 5}),
            "the scores, and nobody's id"
        );
        claim(&app, &responder, &open)
            .await
            .assert_error(403, "TRUST_RESTRICTED");
        // Put right by the reply they wrote: it counts from the next request on.
        let raised = correct(json!({
            "targetType": "reply", "targetId": reply, "trustScore": 50, "reason": "taken by mistake"
        }))
        .await;
        raised.assert_status(200);
        assert_eq!(
            raised.json(),
            json!({"previousTrustScore": 5, "trustScore": 50})
        );
        claim(&app, &responder, &open).await.assert_status(200);
        correct(json!({
            "targetType": "USER", "targetId": responder.id, "trustScore": 50, "reason": "kept"
        }))
        .await
        .assert_status(200);
        assert_eq!(
            audit_actions(&app, &responder.id).await,
            vec!["TRUST_SCORE_CORRECTED"; 3]
        );

        // The access log names the person each time.
        let log = app
            .get("/api/v1/admin/access-log?pageSize=50")
            .admin()
            .send()
            .await;
        log.assert_status(200);
        let log = log.json();
        let named = log["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["targetKind"] == "USER" && row["targetId"] == responder.id.as_str())
            .count();
        assert_eq!(named, 3, "{log}");

        for (body, wrong) in [
            (
                json!({"targetType": "LETTER", "targetId": own, "reason": "why"}),
                field("trustScore", "type"),
            ),
            (
                json!({"targetType": "LETTER", "targetId": own, "trustScore": 101, "reason": "why"}),
                field("trustScore", "range_0_100"),
            ),
            (
                json!({"targetType": "LETTER", "targetId": own, "trustScore": 50.5, "reason": "why"}),
                field("trustScore", "type"),
            ),
            (
                json!({"targetType": "LETTER", "targetId": own, "trustScore": 50}),
                field("reason", "type"),
            ),
            (
                json!({"targetType": "COMMENT", "targetId": own, "trustScore": 50, "reason": "why"}),
                field("targetType", "enum"),
            ),
        ] {
            let refused = correct(body).await;
            refused.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&refused), vec![wrong]);
        }
        for (target_type, id) in [("LETTER", "nope"), ("REPLY", "nope"), ("USER", "nope")] {
            correct(json!({
                "targetType": target_type, "targetId": id, "trustScore": 50, "reason": "why"
            }))
            .await
            .assert_error(404, "NOT_FOUND");
        }
        app.close().await;
    }
}

#[tokio::test]
async fn trust_thresholds_narrow_leases_and_pause_peer_pool_without_blocking_own_support() {
    for app in TestApp::engines().await {
        app.set_settings(|s| {
            s.delivery_delay_seconds = 0;
            s.claim_max_active_per_responder = 2;
            s.trust_caution_threshold = 30;
            s.trust_reply_block_threshold = 15;
        });

        let author = app.onboard().await;
        let responder = app.onboard().await;
        let l1 = approved_letter(&app, &author).await;
        let l2 = approved_letter(&app, &author).await;

        // Drop responder trust below caution threshold (50 -> 35 -> 20: 20 < 30, >= 15) with two
        // letters an older server rejected on its own.
        let drop_trust = async || {
            hz_storage::testing::create_automatically_rejected_letter(
                &app.sql,
                &responder.id,
                app.now(),
            )
            .await;
        };
        drop_trust().await;
        drop_trust().await;
        let u = app
            .storage()
            .get_user(&responder.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(u.trust_score, 20);

        // Caution band (20 < 30): first claim succeeds, second simultaneous claim is refused (narrowed to 1).
        claim(&app, &responder, &l1).await.assert_status(200);
        let second = claim(&app, &responder, &l2).await;
        second.assert_error(409, "CONFLICT");
        assert_eq!(fields(&second), vec![field("claim", "too_many_active")]);

        // Release l1, then drop trust below reply block threshold (20 -> 5: 5 < 15).
        app.post(&format!("/api/v1/letters/{l1}/release"))
            .user(&responder)
            .send()
            .await
            .assert_status(204);
        drop_trust().await;
        let u = app
            .storage()
            .get_user(&responder.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(u.trust_score, 5);

        // Restricted band (5 < 15): reply pool returns empty + trustRestricted: true.
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(pool["letters"], json!([]));
        assert_eq!(pool["trustRestricted"], true);
        assert_eq!(pool["counselorOnly"], false);

        // Claim, reply-context, coach, and submit all return 403 TRUST_RESTRICTED with localized message.
        for res in [
            claim(&app, &responder, &l1).await,
            app.get(&format!("/api/v1/letters/{l1}/reply-context"))
                .user(&responder)
                .send()
                .await,
            app.post("/api/v1/replies/coach")
                .user(&responder)
                .json(&json!({ "letterId": l1, "replyText": REPLY }))
                .send()
                .await,
            submit_reply(&app, &responder, &l1).await,
        ] {
            res.assert_error(403, "TRUST_RESTRICTED");
            assert!(
                res.json()["error"]["message"]
                    .as_str()
                    .is_some_and(|m| !m.is_empty()),
                "localized message present"
            );
        }

        // CRITICAL: Own letter writing, inbox, and EXIT support remain 100% open!
        let own_letter = submitted_letter(
            &app,
            &responder,
            "저도 지금 너무 힘들어서 제 이야기를 쓰고 싶어요. 도움을 받을 수 있을까요.",
        )
        .await;
        let stored = app
            .storage()
            .get_letter(&own_letter)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.status, LetterStatus::Pending);
        get_json(&app, &responder, "/api/v1/letters/inbox").await;
        app.get("/api/v1/support-resources")
            .user(&responder)
            .send()
            .await
            .assert_status(200);

        // Normal rejection (-5) on a normal letter from a moderator works cleanly too.
        let admin_actor = hz_storage::testing::test_actor(StaffRole::Admin);
        app.storage()
            .moderate_letter(
                ModerateLetter {
                    letter_id: own_letter,
                    status: LetterStatus::Rejected,
                    risk_level: hz_core::RiskLevel::Normal,
                    reason: Some("off-topic".into()),
                    actor: admin_actor,
                },
                app.now(),
                0,
            )
            .await
            .unwrap();
        let after_mod_reject = app
            .storage()
            .get_user(&responder.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after_mod_reject.trust_score, 0, "5 - 5 clamped to 0");

        app.close().await;
    }
}
