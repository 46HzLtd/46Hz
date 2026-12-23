//! The peer side: reply pool + AI ranking, the exclusive lease over HTTP
//! (contention, refresh, release, expiry), coaching, submission, delayed
//! delivery, author feedback, passage comments, SSE lease events and the full
//! letter lifecycle. Scenarios run on the embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, on Postgres.

mod flow;

use std::sync::Arc;
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::Duration;
use flow::*;
use hz_core::MatchStatus;
use hz_core::ai::{
    AiConnectionOverrides, AiConnectionTestResult, AiMiddleware, AnonymizationInput,
    AnonymizationResult, CoachReplyInput, CoachedReplyResult, ProcessLetterInput,
    ProcessedLetterResult, ResonanceMatchInput, ResonanceMatchResult, RiskClassificationInput,
    RiskClassificationResult, WritingSparksInput, WritingSparksResult,
};
use hz_server::api::rfc3339;
use hz_server::testing::{FakeAi, TestApp};
use serde_json::json;

fn status_pair(a: u16, b: u16) -> (u16, u16) {
    (a.min(b), a.max(b))
}

#[tokio::test]
async fn full_letter_lifecycle() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let responder = app
            .onboard_with(json!({"ageRange": "ADULT", "preferredReplyType": "JUST_BEING_HEARD"}))
            .await;

        // Write → review → confirm: PENDING, invisible to peers.
        let draft = preview(&app, &writer, LETTER).await;
        let id = draft["id"].as_str().unwrap().to_owned();
        confirm(&app, &writer, &id, draft["processedText"].as_str().unwrap())
            .await
            .assert_status(200);
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(pool["letters"], json!([]));

        // A moderator approves (delay 0): it enters the pool, AI-ranked.
        approve_letter(&app, &id).await;
        let pool = app.get("/api/v1/reply-pool").user(&responder).send().await;
        pool.assert_status(200);
        assert!(
            !pool.text().contains(&writer.id),
            "no author id in the pool"
        );
        let pool = pool.json();
        assert_eq!(ids(&pool["letters"]), vec![id.clone()]);
        let card = &pool["letters"][0];
        assert_eq!(card["status"], "APPROVED");
        assert_eq!(card["riskLevel"], "NORMAL");
        assert_eq!(card["replyCount"], 0);
        assert_eq!(card["heldByMe"], false);
        assert_eq!(card["recommended"], true);
        assert_eq!(card["matchReason"], "fake-match");
        assert!(card.get("rawText").is_none() && card.get("authorId").is_none());
        assert_eq!(pool["aiRanked"], true);
        assert_eq!(pool["recommendedIds"], json!([id]));
        assert_eq!(pool["matchReasons"], json!({ id.clone(): "fake-match" }));
        assert_eq!(pool["leaseDurationMinutes"], 15);
        let own = get_json(&app, &writer, "/api/v1/reply-pool").await;
        assert_eq!(
            own["letters"],
            json!([]),
            "authors never see their own letter"
        );
        assert_eq!(own["aiRanked"], false);

        // Claim the 15-minute lease.
        let res = claim(&app, &responder, &id).await;
        res.assert_status(200);
        let body = res.json();
        let lease = &body["lease"];
        assert_eq!(lease["letterId"], id);
        assert_eq!(lease["status"], "OFFERED");
        assert_eq!(lease["remainingSeconds"], 900);
        assert_eq!(lease["leaseDurationMinutes"], 15);
        assert_eq!(lease["refreshed"], false);
        assert_eq!(lease["leaseStartedAt"], rfc3339(app.now()));
        assert_eq!(
            lease["leaseExpiresAt"],
            rfc3339(app.now() + Duration::minutes(15))
        );
        assert_eq!(body["letter"]["id"], id);
        assert!(body["letter"]["processedText"].is_string());
        assert!(!res.text().contains(&writer.id));
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(pool["letters"][0]["heldByMe"], true);

        // The composer snapshot does not touch the lease.
        app.advance(Duration::seconds(60));
        let context = get_json(
            &app,
            &responder,
            &format!("/api/v1/letters/{id}/reply-context"),
        )
        .await;
        assert_eq!(context["lease"]["remainingSeconds"], 840);
        assert_eq!(context["lease"]["refreshed"], false);
        assert_eq!(context["replyCount"], 0);
        assert_eq!(context["letter"]["desiredReplyType"], "COMFORT");

        // Coach, then submit within the lease.
        let draft_reply = format!("  {REPLY} You should rest.  ");
        let coach = app
            .post("/api/v1/replies/coach")
            .user(&responder)
            .json(&json!({ "letterId": id, "replyText": draft_reply }))
            .send()
            .await;
        coach.assert_status(200);
        let coach = coach.json();
        assert_eq!(coach["letterId"], id);
        assert_eq!(coach["rawText"], draft_reply.trim());
        assert_eq!(coach["coachedText"], draft_reply.trim());
        assert_eq!(coach["flags"], json!(["advice"]));
        assert_eq!(
            coach["metrics"],
            json!({"empathy": 85, "gentleness": 85, "nonJudgmental": 85})
        );
        // The draft is masked before it reaches the AI (the fake coach echoes
        // what it was given): a phone number never leaves, a crisis hotline
        // number the replier points to is kept, and rawText stays as typed.
        let with_number =
            format!("{REPLY} 제 번호는 010-9876-5432예요. 힘들면 400-161-9995에 전화해요.");
        let masked = app
            .post("/api/v1/replies/coach")
            .user(&responder)
            .json(&json!({ "letterId": id, "replyText": with_number }))
            .send()
            .await;
        masked.assert_status(200);
        let masked = masked.json();
        let coached = masked["coachedText"].as_str().unwrap();
        assert!(
            !coached.contains("010-9876-5432"),
            "the AI never sees the number: {coached}"
        );
        assert!(
            coached.contains("400-161-9995"),
            "a hotline number is kept: {coached}"
        );
        assert!(
            masked["rawText"]
                .as_str()
                .unwrap()
                .contains("010-9876-5432")
        );
        let res = submit_reply(&app, &responder, &id).await;
        res.assert_status(201);
        let reply = res.json()["reply"].clone();
        assert_eq!(reply["status"], "PENDING");
        assert_eq!(reply["letterId"], id);
        let reply_id = reply["id"].as_str().unwrap().to_owned();
        let matched = app
            .storage()
            .get_match(&id, &responder.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(matched.status, MatchStatus::Responded);
        assert_eq!(audit_actions(&app, &reply_id).await, vec!["SUBMITTED"]);

        // Pending replies are invisible to the author.
        let inbox = get_json(&app, &writer, "/api/v1/letters/inbox").await;
        assert_eq!(inbox["letters"][0]["replyCount"], 0);
        assert_eq!(inbox["receivedReplies"], json!([]));
        let sent = get_json(&app, &responder, "/api/v1/letters/inbox").await;
        assert_eq!(sent["sentReplies"][0]["id"], reply_id);
        assert_eq!(sent["sentReplies"][0]["status"], "PENDING");
        assert_eq!(sent["sentReplies"][0]["letterDesiredReplyType"], "COMFORT");
        let responder_view = app
            .get(&format!("/api/v1/letters/{id}"))
            .user(&responder)
            .send()
            .await;
        responder_view.assert_status(200);
        assert!(!responder_view.text().contains(&writer.id));
        let view = responder_view.json();
        assert_eq!(view["isAuthor"], false);
        assert!(view["rawText"].is_null(), "raw text is author-only");
        assert!(view["processedText"].is_string());
        assert_eq!(view["replies"][0]["isMine"], true);
        assert_eq!(view["replies"][0]["status"], "PENDING");
        assert_eq!(view["resonance"]["current"], 1);
        assert_eq!(view["resonance"]["canExpand"], false);
        let writer_view = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(writer_view["replies"], json!([]));

        // Approved (delay 0) ⇒ delivered.
        approve_reply(&app, &reply_id).await;
        let inbox = get_json(&app, &writer, "/api/v1/letters/inbox").await;
        assert_eq!(inbox["letters"][0]["replyCount"], 1);
        assert_eq!(inbox["receivedReplies"][0]["id"], reply_id);
        assert_eq!(inbox["receivedReplies"][0]["feedbackGiven"], false);
        let writer_view = app
            .get(&format!("/api/v1/letters/{id}"))
            .user(&writer)
            .send()
            .await;
        assert!(
            !writer_view.text().contains(&responder.id),
            "no responder id"
        );
        let writer_view = writer_view.json();
        assert_eq!(writer_view["replies"][0]["isMine"], false);
        assert_eq!(writer_view["replies"][0]["status"], "APPROVED");
        assert!(writer_view["replies"][0]["deliveredAt"].is_string());
        assert_eq!(writer_view["resonance"]["current"], 1);

        // Feedback moves the responder's trust once (+4 +3).
        let res = app
            .post(&format!("/api/v1/replies/{reply_id}/feedback"))
            .user(&writer)
            .json(&json!({ "feltUnderstood": true, "helpful": true }))
            .send()
            .await;
        res.assert_status(201);
        let body = res.json();
        assert_eq!(body["replyId"], reply_id);
        assert_eq!(body["reported"], false);
        assert!(body.get("trustScore").is_none());
        let trust = |app: &TestApp| {
            let id = responder.id.clone();
            let storage = app.state.storage.clone();
            async move { storage.get_user(&id).await.unwrap().unwrap().trust_score }
        };
        assert_eq!(trust(&app).await, 57);
        app.post(&format!("/api/v1/replies/{reply_id}/feedback"))
            .user(&writer)
            .json(&json!({ "feltUnderstood": true, "helpful": true }))
            .send()
            .await
            .assert_error(409, "FEEDBACK_EXISTS");
        assert_eq!(trust(&app).await, 57, "insert-once");
        let writer_view = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(writer_view["replies"][0]["feedbackGiven"], true);
        let inbox = get_json(&app, &writer, "/api/v1/letters/inbox").await;
        assert_eq!(inbox["receivedReplies"][0]["feedbackGiven"], true);
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(pool["letters"], json!([]), "already replied");

        // Passage comments from both sides.
        let res = app
            .post(&format!("/api/v1/letters/{id}/comments"))
            .user(&writer)
            .json(&json!({ "selectedText": " lonely at work ", "content": " This line matters to me. " }))
            .send()
            .await;
        res.assert_status(201);
        let comment = res.json();
        assert_eq!(comment["isMine"], true);
        assert_eq!(comment["canDelete"], true);
        assert_eq!(comment["selectedText"], "lonely at work");
        assert_eq!(comment["content"], "This line matters to me.");
        app.advance(Duration::seconds(1));
        let res = app
            .post(&format!("/api/v1/letters/{id}/comments"))
            .user(&responder)
            .json(&json!({ "content": "Thank you for trusting us." }))
            .send()
            .await;
        res.assert_status(201);
        let responder_comment = res.json()["id"].as_str().unwrap().to_owned();
        assert_eq!(res.json()["selectedText"], "");
        let writer_view = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        let comments = writer_view["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 2);
        assert_eq!(
            (
                comments[0]["isMine"].clone(),
                comments[0]["canDelete"].clone()
            ),
            (json!(true), json!(true))
        );
        assert_eq!(
            (
                comments[1]["isMine"].clone(),
                comments[1]["canDelete"].clone()
            ),
            (json!(false), json!(true))
        );
        let view = get_json(&app, &responder, &format!("/api/v1/letters/{id}")).await;
        let comments = view["comments"].as_array().unwrap();
        assert_eq!(
            (
                comments[0]["isMine"].clone(),
                comments[0]["canDelete"].clone()
            ),
            (json!(false), json!(false))
        );
        assert_eq!(comments[1]["isMine"], true);
        app.delete(&format!("/api/v1/comments/{responder_comment}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        let view = get_json(&app, &responder, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(view["comments"].as_array().unwrap().len(), 1);
        app.close().await;
    }
}

#[tokio::test]
async fn lease_contention_over_http() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let r2 = app.onboard().await;
        let id = approved_letter(&app, &writer).await;

        let (a, b) = tokio::join!(claim(&app, &r1, &id), claim(&app, &r2, &id));
        assert_eq!(
            status_pair(a.status.as_u16(), b.status.as_u16()),
            (200, 423),
            "exactly one lease: {} / {}",
            a.text(),
            b.text()
        );
        let (winner, loser) = if a.status == 200 {
            (&r1, &r2)
        } else {
            (&r2, &r1)
        };
        claim(&app, loser, &id)
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");
        let pool = get_json(&app, loser, "/api/v1/reply-pool").await;
        assert_eq!(
            pool["letters"],
            json!([]),
            "locked letters leave other pools"
        );
        app.get(&format!("/api/v1/letters/{id}/reply-context"))
            .user(loser)
            .send()
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");
        app.post("/api/v1/replies/coach")
            .user(loser)
            .json(&json!({ "letterId": id, "replyText": REPLY }))
            .send()
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");
        submit_reply(&app, loser, &id)
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");

        // Refresh, release (idempotent), hand-over.
        let refreshed = claim(&app, winner, &id).await;
        refreshed.assert_status(200);
        assert_eq!(refreshed.json()["lease"]["refreshed"], true);
        for _ in 0..2 {
            app.post(&format!("/api/v1/letters/{id}/release"))
                .user(winner)
                .send()
                .await
                .assert_status(204);
        }
        assert_eq!(
            app.storage()
                .get_match(&id, &winner.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            MatchStatus::Skipped
        );
        let pool = get_json(&app, loser, "/api/v1/reply-pool").await;
        assert_eq!(ids(&pool["letters"]), vec![id.clone()]);
        claim(&app, loser, &id).await.assert_status(200);
        claim(&app, winner, &id)
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");

        // The lease window is live and exact.
        app.advance(Duration::minutes(15) - Duration::seconds(1));
        claim(&app, winner, &id)
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");
        app.advance(Duration::seconds(1));
        let reclaimed = claim(&app, winner, &id).await;
        reclaimed.assert_status(200);
        assert_eq!(reclaimed.json()["lease"]["refreshed"], true);

        // Live lease duration.
        app.set_settings(|s| s.lease_duration_minutes = 5);
        let short = claim(&app, winner, &id).await.json();
        assert_eq!(short["lease"]["remainingSeconds"], 300);
        assert_eq!(short["lease"]["leaseDurationMinutes"], 5);
        app.close().await;
    }
}

#[tokio::test]
async fn claim_coach_and_submit_refusals() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let r2 = app.onboard().await;
        let pending = submitted_letter(&app, &writer, LETTER).await;
        claim(&app, &r1, &pending)
            .await
            .assert_error(409, "INELIGIBLE_LETTER");
        let id = approved_letter(&app, &writer).await;
        claim(&app, &writer, &id)
            .await
            .assert_error(403, "CANNOT_REPLY_OWN_LETTER");
        claim(&app, &r1, "no-such-letter")
            .await
            .assert_error(404, "NOT_FOUND");
        app.post(&format!("/api/v1/letters/{id}/claim"))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");

        // Coaching: validation first, then eligibility.
        let coach = |user, letter: &str, text: &str| {
            app.post("/api/v1/replies/coach")
                .user(user)
                .json(&json!({ "letterId": letter, "replyText": text }))
                .send()
        };
        let short = coach(&r1, &id, "too short").await;
        assert_eq!(fields(&short), vec![field("replyText", "length_20_3000")]);
        let long = coach(&r1, &id, &"x".repeat(3001)).await;
        assert_eq!(fields(&long), vec![field("replyText", "length_20_3000")]);
        coach(&writer, &id, REPLY)
            .await
            .assert_error(403, "CANNOT_REPLY_OWN_LETTER");
        coach(&r1, "no-such-letter", REPLY)
            .await
            .assert_error(404, "NOT_FOUND");
        coach(&r1, &pending, REPLY)
            .await
            .assert_error(409, "INELIGIBLE_LETTER");
        coach(&r1, &id, REPLY).await.assert_status(200);

        // Submitting needs the caller's own active lease.
        submit_reply(&app, &r1, &id)
            .await
            .assert_error(409, "LEASE_REQUIRED");
        claim(&app, &r1, &id).await.assert_status(200);
        app.post(&format!("/api/v1/letters/{id}/release"))
            .user(&r1)
            .send()
            .await
            .assert_status(204);
        submit_reply(&app, &r1, &id)
            .await
            .assert_error(409, "LEASE_REQUIRED");
        claim(&app, &r1, &id).await.assert_status(200);
        app.advance(Duration::minutes(15));
        submit_reply(&app, &r1, &id)
            .await
            .assert_error(409, "LEASE_REQUIRED");
        claim(&app, &r1, &id).await.assert_status(200);
        let bad = app
            .post("/api/v1/replies")
            .user(&r1)
            .json(&json!({ "letterId": id, "rawText": "short" }))
            .send()
            .await;
        assert_eq!(
            fields(&bad),
            vec![
                field("rawText", "length_20_3000"),
                field("coachedText", "type")
            ]
        );
        submit_reply(&app, &r1, &id).await.assert_status(201);
        submit_reply(&app, &r1, &id)
            .await
            .assert_error(409, "ALREADY_REPLIED");
        claim(&app, &r1, &id)
            .await
            .assert_error(409, "ALREADY_REPLIED");
        coach(&r1, &id, REPLY)
            .await
            .assert_error(409, "ALREADY_REPLIED");
        app.get(&format!("/api/v1/letters/{id}/reply-context"))
            .user(&r1)
            .send()
            .await
            .assert_error(409, "ALREADY_REPLIED");

        // The harmonic cap counts pending replies; expansion reopens it.
        app.set_settings(|s| s.default_max_replies = 1);
        let capped = approved_letter(&app, &writer).await;
        replied(&app, &r1, &capped).await;
        claim(&app, &r2, &capped)
            .await
            .assert_error(409, "RESONANCE_LIMIT_REACHED");
        coach(&r2, &capped, REPLY)
            .await
            .assert_error(409, "RESONANCE_LIMIT_REACHED");
        app.post(&format!("/api/v1/letters/{capped}/expand"))
            .user(&writer)
            .send()
            .await
            .assert_status(200);
        claim(&app, &r2, &capped).await.assert_status(200);
        app.close().await;
    }
}

#[tokio::test]
async fn coaching_is_rate_limited_per_user() {
    let app = TestApp::builder()
        .settings(|s| s.coach_reply_max_requests = 1)
        .build()
        .await;
    let writer = app.onboard().await;
    let responder = app.onboard().await;
    let id = approved_letter(&app, &writer).await;
    let coach = || {
        app.post("/api/v1/replies/coach")
            .user(&responder)
            .json(&json!({ "letterId": id, "replyText": REPLY }))
            .send()
    };
    coach().await.assert_status(200);
    let limited = coach().await;
    limited.assert_error(429, "RATE_LIMITED");
    assert!(limited.header("retry-after").is_some());
    app.close().await;
}

/// `claimMaxActivePerResponder` (live, default 2): a third lease on another
/// letter is `409 CONFLICT` `claim/too_many_active`; refreshing a held lease
/// never counts; releasing frees a slot.
#[tokio::test]
async fn one_responder_cannot_lock_the_whole_pool() {
    for app in TestApp::engines().await {
        assert_eq!(app.state.settings().claim_max_active_per_responder, 2);
        let writer = app.onboard().await;
        let hoarder = app.onboard().await;
        let peer = app.onboard().await;
        let mut letters = Vec::new();
        for _ in 0..4 {
            letters.push(approved_letter(&app, &writer).await);
        }
        claim(&app, &hoarder, &letters[0]).await.assert_status(200);
        claim(&app, &hoarder, &letters[1]).await.assert_status(200);
        let refused = claim(&app, &hoarder, &letters[2]).await;
        refused.assert_error(409, "CONFLICT");
        assert_eq!(fields(&refused), vec![field("claim", "too_many_active")]);
        // The refused letter stays in the pool for everyone else.
        claim(&app, &peer, &letters[2]).await.assert_status(200);
        // Re-claiming (refreshing) a held letter is fine.
        let refreshed = claim(&app, &hoarder, &letters[0]).await;
        refreshed.assert_status(200);
        assert_eq!(refreshed.json()["lease"]["refreshed"], true);
        // Releasing one makes room for another.
        app.post(&format!("/api/v1/letters/{}/release", letters[1]))
            .user(&hoarder)
            .send()
            .await
            .assert_status(204);
        claim(&app, &hoarder, &letters[3]).await.assert_status(200);
        // The cap is a live setting.
        app.set_settings(|s| s.claim_max_active_per_responder = 3);
        claim(&app, &hoarder, &letters[1]).await.assert_status(200);
        app.close().await;
    }
}

/// `claimMaxPerClient` (live): the claim and refresh calls of one client
/// address inside a lease window bound the leases it can hold, however many
/// accounts sit behind it (each account alone is far below its own limits).
#[tokio::test]
async fn accounts_behind_one_address_share_one_claim_budget() {
    const SHARED: &str = "203.0.113.90";
    for app in TestApp::engines_with(|b| b.settings(|s| s.claim_max_per_client = 4)).await {
        let writer = app.onboard().await;
        let mut letters = Vec::new();
        for _ in 0..6 {
            letters.push(approved_letter(&app, &writer).await);
        }
        let accounts = [
            app.onboard().await,
            app.onboard().await,
            app.onboard().await,
        ];
        let claim_from = |user: &hz_server::testing::TestUser, letter: &str, ip: &str| {
            let request = app
                .post(&format!("/api/v1/letters/{letter}/claim"))
                .user(user)
                .ip(ip);
            async move { request.send().await }
        };
        // Three accounts take a letter each, and one refreshes: four calls.
        for (account, letter) in accounts.iter().zip(&letters) {
            claim_from(account, letter, SHARED).await.assert_status(200);
        }
        let refreshed = claim_from(&accounts[0], &letters[0], SHARED).await;
        refreshed.assert_status(200);
        assert_eq!(refreshed.json()["lease"]["refreshed"], true);

        // The fifth call of the address is refused whichever account makes it
        // and whatever it is for: nothing more can be locked from here.
        for (account, letter) in [(&accounts[1], &letters[1]), (&accounts[2], &letters[3])] {
            let limited = claim_from(account, letter, SHARED).await;
            limited.assert_error(429, "RATE_LIMITED");
            assert!(limited.header("retry-after").is_some());
        }
        assert!(
            app.storage()
                .get_match(&letters[3], &accounts[2].id)
                .await
                .unwrap()
                .is_none(),
            "a refused claim leases nothing"
        );
        // Another address is unaffected; the budget is live.
        let peer = app.onboard().await;
        claim_from(&peer, &letters[3], "203.0.113.91")
            .await
            .assert_status(200);
        app.set_settings(|s| s.claim_max_per_client = 6);
        claim_from(&accounts[2], &letters[4], SHARED)
            .await
            .assert_status(200);
        // IPv6 clients of one /64 are one address.
        let (first, second) = (app.onboard().await, app.onboard().await);
        app.set_settings(|s| s.claim_max_per_client = 1);
        claim_from(&first, &letters[5], "2001:db8:77:1::1")
            .await
            .assert_status(200);
        claim_from(&second, &letters[5], "2001:db8:77:1:aaaa::2")
            .await
            .assert_error(429, "RATE_LIMITED");
        app.close().await;
    }
}

#[tokio::test]
async fn claims_comments_and_confirms_are_rate_limited_per_user() {
    let app = TestApp::builder()
        .settings(|s| {
            s.claim_max_requests = 2;
            s.write_letter_max_requests = 3;
        })
        .build()
        .await;
    let writer = app.onboard().await;
    let responder = app.onboard().await;
    let id = approved_letter(&app, &writer).await; // preview + confirm #1
    // claim:<userId> (claimMaxRequests): every attempt counts.
    claim(&app, &responder, &id).await.assert_status(200);
    claim(&app, &responder, "missing-letter")
        .await
        .assert_error(404, "NOT_FOUND");
    let limited = claim(&app, &responder, &id).await;
    limited.assert_error(429, "RATE_LIMITED");
    assert!(limited.header("retry-after").is_some());
    claim(&app, &writer, "missing-letter")
        .await
        .assert_error(404, "NOT_FOUND");

    // comment:<userId> (writeLetter limits, separate from write_letter).
    let comment = || {
        app.post(&format!("/api/v1/letters/{id}/comments"))
            .user(&writer)
            .json(&json!({"content": "This line matters to me."}))
            .send()
    };
    for _ in 0..3 {
        comment().await.assert_status(201);
    }
    comment().await.assert_error(429, "RATE_LIMITED");

    // confirm_letter:<userId>: #1 was used above; the limit is checked first.
    for _ in 0..2 {
        confirm(&app, &writer, "missing-draft", LETTER)
            .await
            .assert_error(404, "DRAFT_NOT_FOUND");
    }
    confirm(&app, &writer, "missing-draft", LETTER)
        .await
        .assert_error(429, "RATE_LIMITED");
    app.close().await;
}

/// What the author sees of replies: (inbox replyCount, received, detail replies).
async fn writer_view_of(
    app: &TestApp,
    writer: &hz_server::testing::TestUser,
    id: &str,
) -> (serde_json::Value, usize, usize) {
    let inbox = get_json(app, writer, "/api/v1/letters/inbox").await;
    let detail = get_json(app, writer, &format!("/api/v1/letters/{id}")).await;
    (
        inbox["letters"][0]["replyCount"].clone(),
        inbox["receivedReplies"].as_array().unwrap().len(),
        detail["replies"].as_array().unwrap().len(),
    )
}

#[tokio::test]
async fn delayed_delivery_hides_content_until_due() {
    for app in TestApp::engines_with(|b| b.settings(|s| s.delivery_delay_seconds = 120)).await {
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        let detail = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(detail["status"], "APPROVED");
        assert_eq!(
            detail["availableAt"],
            rfc3339(app.now() + Duration::seconds(120))
        );
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(
            pool["letters"],
            json!([]),
            "still inside the Schumann buffer"
        );
        claim(&app, &responder, &id)
            .await
            .assert_error(409, "INELIGIBLE_LETTER");

        app.advance(Duration::seconds(120));
        let pool = get_json(&app, &responder, "/api/v1/reply-pool").await;
        assert_eq!(ids(&pool["letters"]), vec![id.clone()]);
        let reply_id = replied(&app, &responder, &id).await;
        approve_reply(&app, &reply_id).await;

        assert_eq!(writer_view_of(&app, &writer, &id).await, (json!(0), 0, 0));
        app.post(&format!("/api/v1/replies/{reply_id}/feedback"))
            .user(&writer)
            .json(&json!({ "helpful": true }))
            .send()
            .await
            .assert_error(409, "CONFLICT");
        let own = get_json(&app, &responder, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(
            own["replies"][0]["status"], "APPROVED",
            "responders see their own"
        );

        app.advance(Duration::seconds(119));
        assert_eq!(writer_view_of(&app, &writer, &id).await, (json!(0), 0, 0));
        app.advance(Duration::seconds(1));
        assert_eq!(writer_view_of(&app, &writer, &id).await, (json!(1), 1, 1));
        app.post(&format!("/api/v1/replies/{reply_id}/feedback"))
            .user(&writer)
            .json(&json!({ "helpful": true }))
            .send()
            .await
            .assert_status(201);
        app.close().await;
    }
}

#[tokio::test]
async fn feedback_refusals_and_reports() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let r2 = app.onboard().await;
        let stranger = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        let reply_id = replied(&app, &r1, &id).await;
        replied(&app, &r2, &id).await;
        let path = format!("/api/v1/replies/{reply_id}/feedback");
        let send = |user, body: serde_json::Value| app.post(&path).user(user).json(&body).send();

        send(&writer, json!({ "helpful": true }))
            .await
            .assert_error(409, "CONFLICT");
        approve_reply(&app, &reply_id).await;
        send(&r2, json!({ "helpful": true }))
            .await
            .assert_error(403, "FORBIDDEN");
        send(&r1, json!({ "helpful": true }))
            .await
            .assert_error(403, "FORBIDDEN");
        send(&stranger, json!({ "helpful": true }))
            .await
            .assert_error(404, "NOT_FOUND");
        app.post("/api/v1/replies/nope/feedback")
            .user(&writer)
            .json(&json!({}))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let bad = send(
            &writer,
            json!({ "feltUnderstood": "yes", "reportReason": "r".repeat(801) }),
        )
        .await;
        assert_eq!(
            fields(&bad),
            vec![
                field("feltUnderstood", "type"),
                field("reportReason", "length_0_800")
            ]
        );

        let res = send(
            &writer,
            json!({ "tooJudgmental": true, "reportReason": "  felt dismissive  " }),
        )
        .await;
        res.assert_status(201);
        assert_eq!(res.json()["reported"], true);
        let trust = app
            .storage()
            .get_user(&r1.id)
            .await
            .unwrap()
            .unwrap()
            .trust_score;
        assert_eq!(trust, 50 - 5 - 8);
        assert_eq!(audit_actions(&app, &reply_id).await[0], "REPORTED");
        app.close().await;
    }
}

#[tokio::test]
async fn comment_permissions_follow_moderation() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let stranger = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        replied(&app, &r1, &id).await;
        let path = format!("/api/v1/letters/{id}/comments");
        let post = |user, body: serde_json::Value| app.post(&path).user(user).json(&body).send();

        post(&stranger, json!({ "content": "hello" }))
            .await
            .assert_error(404, "NOT_FOUND");
        let bad = post(
            &writer,
            json!({ "selectedText": "s".repeat(501), "content": "   " }),
        )
        .await;
        assert_eq!(
            fields(&bad),
            vec![
                field("selectedText", "length_0_500"),
                field("content", "length_1_1000")
            ]
        );
        let writer_comment = post(&writer, json!({ "content": "From the writer." })).await;
        writer_comment.assert_status(201);
        let writer_comment = writer_comment.json()["id"].as_str().unwrap().to_owned();
        let pending_comment = post(&r1, json!({ "content": "From a pending responder." })).await;
        pending_comment.assert_status(201);
        let pending_comment = pending_comment.json()["id"].as_str().unwrap().to_owned();

        // A pending responder's comment stays private until their reply is delivered.
        let writer_view = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(ids(&writer_view["comments"]), vec![writer_comment.clone()]);
        let r1_view = get_json(&app, &r1, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(r1_view["comments"].as_array().unwrap().len(), 2);

        app.delete(&format!("/api/v1/comments/{writer_comment}"))
            .user(&r1)
            .send()
            .await
            .assert_error(403, "FORBIDDEN");
        app.delete(&format!("/api/v1/comments/{writer_comment}"))
            .user(&stranger)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.delete("/api/v1/comments/nope")
            .user(&writer)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.delete(&format!("/api/v1/comments/{pending_comment}"))
            .user(&r1)
            .send()
            .await
            .assert_status(204);
        app.delete(&format!("/api/v1/comments/{writer_comment}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        app.close().await;
    }
}

/// Comments get a letter's offline safety net: personal details are masked
/// before anyone else reads them (the comment and its quoted passage), and a
/// crisis signal or a threat of harm is not posted at all, leaving no comment
/// and no origin record.
#[tokio::test]
async fn comments_are_masked_and_crisis_comments_are_not_posted() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        let path = format!("/api/v1/letters/{id}/comments");
        let phone = hz_core::i18n::t("ko_KR", "ai.offline.redacted.phone");
        let email = hz_core::i18n::t("ko_KR", "ai.offline.redacted.email");

        let res = app
            .post(&path)
            .user(&writer)
            .json(&json!({
                "content": "이 문장이 오래 남아요. 제 번호는 010-1234-5678이에요.",
                "selectedText": "편지는 hello@example.com 으로 보내 주세요"
            }))
            .send()
            .await;
        res.assert_status(201);
        let created = res.json();
        let content = created["content"].as_str().unwrap();
        assert!(!content.contains("010-1234-5678"), "{content}");
        assert!(content.contains(&phone), "{content}");
        let quote = created["selectedText"].as_str().unwrap();
        assert!(
            !quote.contains("hello@example.com") && quote.contains(&email),
            "{quote}"
        );
        // What others read later is the stored, masked text, and the sealed origin binds that text.
        let detail = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(detail["comments"][0]["content"], created["content"]);
        let comment_id = created["id"].as_str().unwrap();
        let record = app
            .storage()
            .list_origin_records(hz_core::OriginTargetType::Comment, comment_id)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(record.content_sha256, hz_core::crypto::sha256_hex(content));
        let origins = hz_storage::testing::text_values(&app.sql, "origin_records", "target_type")
            .await
            .unwrap()
            .len();

        // The quoted passage is free text others read too: it is screened like the comment.
        for (body, code) in [
            (
                json!({ "content": "요즘은 정말 죽고 싶다는 생각만 들어요." }),
                "COMMENT_CRISIS_SIGNAL",
            ),
            (
                json!({ "content": "I keep thinking about ending my life." }),
                "COMMENT_CRISIS_SIGNAL",
            ),
            (
                json!({ "content": "그 사람을 죽여 버리고 싶어요." }),
                "COMMENT_BLOCKED",
            ),
            (
                json!({ "content": "좋은 구절이에요.", "selectedText": "죽고 싶어요" }),
                "COMMENT_CRISIS_SIGNAL",
            ),
            (
                json!({ "content": "좋은 구절이에요.", "selectedText": "그 사람을 죽여 버리고 싶어요" }),
                "COMMENT_BLOCKED",
            ),
            // No moderator reads a comment first: words aimed at the reader are refused.
            (
                json!({ "content": "그냥 죽어. 아무도 신경 안 써." }),
                "COMMENT_BLOCKED",
            ),
            (
                json!({ "content": "I could kill you for writing this." }),
                "COMMENT_BLOCKED",
            ),
            (
                json!({ "content": "I will hurt you, haha, just wait." }),
                "COMMENT_BLOCKED",
            ),
        ] {
            app.post(&path)
                .user(&writer)
                .json(&body)
                .send()
                .await
                .assert_error(422, code);
        }
        // Sympathy that names the same words is posted.
        app.post(&path)
            .user(&writer)
            .json(&json!({ "content": "I'm so sorry they hurt you." }))
            .send()
            .await
            .assert_status(201);
        let origins = origins + 1;
        let detail = get_json(&app, &writer, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(detail["comments"].as_array().unwrap().len(), 2);
        assert_eq!(
            hz_storage::testing::text_values(&app.sql, "origin_records", "target_type")
                .await
                .unwrap()
                .len(),
            origins
        );
        app.close().await;
    }
}

/// The live `commentMaxPerUser` caps what one person leaves on one letter
/// (`409 COMMENT_LIMIT_REACHED`). Per person: a pending responder's hidden
/// comments never use up the writer's room. Strangers still get `404`, deleting
/// your own frees a place and an admin change applies to the next comment.
#[tokio::test]
async fn comments_stop_at_the_live_per_person_cap() {
    for app in TestApp::engines().await {
        assert_eq!(
            hz_core::EditableSystemSettings::factory().comment_max_per_user,
            20
        );
        app.set_settings(|s| s.comment_max_per_user = 2);
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let stranger = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        replied(&app, &r1, &id).await;
        let path = format!("/api/v1/letters/{id}/comments");
        let post = |user, content: &str| {
            app.post(&path)
                .user(user)
                .json(&json!({ "content": content }))
                .send()
        };

        for _ in 0..2 {
            post(&r1, "From a pending responder.")
                .await
                .assert_status(201);
        }
        post(&r1, "One too many.")
            .await
            .assert_error(409, "COMMENT_LIMIT_REACHED");
        let first = post(&writer, "From the writer.").await;
        first.assert_status(201);
        let first = first.json()["id"].as_str().unwrap().to_owned();
        post(&writer, "Still room: the hidden ones are not mine.")
            .await
            .assert_status(201);
        post(&writer, "One too many.")
            .await
            .assert_error(409, "COMMENT_LIMIT_REACHED");
        post(&stranger, "Is anyone there?")
            .await
            .assert_error(404, "NOT_FOUND");

        app.delete(&format!("/api/v1/comments/{first}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        post(&writer, "Room again.").await.assert_status(201);

        app.set_settings(|s| s.comment_max_per_user = 3);
        post(&r1, "The cap went up.").await.assert_status(201);
        post(&writer, "For me too.").await.assert_status(201);
        post(&writer, "And full again.")
            .await
            .assert_error(409, "COMMENT_LIMIT_REACHED");
        app.close().await;
    }
}

#[tokio::test]
async fn sse_carries_lease_updates_without_identities() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let r1 = app.onboard().await;
        let peer = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        let mut letter = app
            .get(&format!("/api/v1/events/letters/{id}"))
            .user_cookie(&writer)
            .stream()
            .await;
        assert_eq!(
            letter.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );
        let mut global = app.get("/api/v1/events/stream").user(&peer).stream().await;
        assert_eq!(
            global.next_frame(FRAME_WAIT).await.as_deref(),
            Some(": connected\n\n")
        );

        claim(&app, &r1, &id).await.assert_status(200);
        let offered = letter
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .unwrap();
        assert!(offered.contains("\"status\":\"OFFERED\""), "{offered}");
        assert!(offered.contains(&format!("\"letterId\":\"{id}\"")));
        assert!(offered.contains("\"expiresAt\":\""));
        assert!(!offered.contains(&r1.id), "no responder identity");
        let seen = global
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .unwrap();
        assert!(seen.contains("OFFERED"), "peers learn the letter is locked");

        app.post(&format!("/api/v1/letters/{id}/release"))
            .user(&r1)
            .send()
            .await
            .assert_status(204);
        let skipped = letter
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .unwrap();
        assert!(skipped.contains("\"status\":\"SKIPPED\""), "{skipped}");

        replied(&app, &r1, &id).await;
        let offered = letter
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .unwrap();
        assert!(offered.contains("OFFERED"));
        let responded = letter
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .unwrap();
        assert!(
            responded.contains("\"status\":\"RESPONDED\""),
            "{responded}"
        );
        assert!(responded.contains("\"expiresAt\":null"));

        app.delete(&format!("/api/v1/letters/{id}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        let gone = letter
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .unwrap();
        assert!(gone.contains("\"status\":\"EXPIRED\""), "{gone}");
        app.close().await;
    }
}

fn lease_frame(frame: &str) -> (String, bool) {
    let data = frame
        .strip_prefix("event: lease.updated\ndata: ")
        .and_then(|f| f.strip_suffix("\n\n"))
        .unwrap_or_else(|| panic!("not a lease frame: {frame}"));
    let json: serde_json::Value = serde_json::from_str(data).unwrap();
    (
        json["status"].as_str().unwrap().to_owned(),
        json["mine"].as_bool().unwrap(),
    )
}

/// `(status, mine)` of the next `lease.updated` frame.
async fn lease_event(stream: &mut hz_server::testing::TestStream) -> (String, bool) {
    lease_frame(
        &stream
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .expect("a lease.updated frame"),
    )
}

/// Hand-over after an elapsed lease: the previous holder's expiry is
/// announced before the new lease, a late release by the previous holder
/// announces nothing, and a longer lease window cannot revive the old lease
/// (the new holder can still submit).
#[tokio::test]
async fn lease_hand_over_announces_the_old_lease_end_first() {
    for app in TestApp::engines().await {
        let writer = app.onboard().await;
        let previous = app.onboard().await;
        let next = app.onboard().await;
        let id = approved_letter(&app, &writer).await;
        let mut previous_events = app
            .get("/api/v1/events/stream")
            .user(&previous)
            .stream()
            .await;
        let mut next_events = app.get("/api/v1/events/stream").user(&next).stream().await;
        for stream in [&mut previous_events, &mut next_events] {
            assert_eq!(
                stream.next_frame(FRAME_WAIT).await.as_deref(),
                Some(": connected\n\n")
            );
        }

        claim(&app, &previous, &id).await.assert_status(200);
        assert_eq!(
            lease_event(&mut previous_events).await,
            ("OFFERED".into(), true)
        );
        assert_eq!(
            lease_event(&mut next_events).await,
            ("OFFERED".into(), false)
        );

        app.advance(Duration::minutes(16));
        claim(&app, &next, &id).await.assert_status(200);
        assert_eq!(
            lease_event(&mut next_events).await,
            ("EXPIRED".into(), false),
            "someone else's lease ended first"
        );
        assert_eq!(
            lease_event(&mut next_events).await,
            ("OFFERED".into(), true),
            "then ours"
        );
        assert_eq!(
            lease_event(&mut previous_events).await,
            ("EXPIRED".into(), true),
            "the previous holder learns its lease ended"
        );
        assert_eq!(
            lease_event(&mut previous_events).await,
            ("OFFERED".into(), false)
        );
        assert_eq!(
            app.storage()
                .get_match(&id, &previous.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            MatchStatus::Expired
        );
        assert!(
            app.storage()
                .expire_stale_claims(app.now(), 15)
                .await
                .unwrap()
                .is_empty(),
            "reported once: nothing left for the expiry daemon"
        );

        // A late release by the previous holder changes and announces nothing.
        app.post(&format!("/api/v1/letters/{id}/release"))
            .user(&previous)
            .send()
            .await
            .assert_status(204);
        // A longer window cannot bring the old lease back.
        app.set_settings(|s| s.lease_duration_minutes = 60);
        claim(&app, &previous, &id)
            .await
            .assert_error(423, "LOCKED_BY_ANOTHER");
        submit_reply(&app, &next, &id).await.assert_status(201);
        assert_eq!(
            lease_event(&mut next_events).await,
            ("RESPONDED".into(), true),
            "no SKIPPED from the late release"
        );
        app.close().await;
    }
}

/// FakeAi with a slow and/or hallucinating resonance ranker.
struct RankerAi {
    inner: FakeAi,
    delay: StdDuration,
    ghost: Option<String>,
}

impl RankerAi {
    fn shared(delay: StdDuration, ghost: Option<&str>) -> Arc<dyn AiMiddleware> {
        Arc::new(Self {
            inner: FakeAi::default(),
            delay,
            ghost: ghost.map(str::to_owned),
        })
    }
}

#[async_trait]
impl AiMiddleware for RankerAi {
    async fn process_letter(&self, input: ProcessLetterInput) -> ProcessedLetterResult {
        self.inner.process_letter(input).await
    }
    async fn classify_risk(&self, input: RiskClassificationInput) -> RiskClassificationResult {
        self.inner.classify_risk(input).await
    }
    async fn anonymize(&self, input: AnonymizationInput) -> AnonymizationResult {
        self.inner.anonymize(input).await
    }
    async fn coach_reply(&self, input: CoachReplyInput) -> CoachedReplyResult {
        self.inner.coach_reply(input).await
    }
    async fn generate_writing_sparks(&self, input: WritingSparksInput) -> WritingSparksResult {
        self.inner.generate_writing_sparks(input).await
    }
    async fn match_resonant_letters(&self, input: ResonanceMatchInput) -> ResonanceMatchResult {
        tokio::time::sleep(self.delay).await;
        let mut result = self.inner.match_resonant_letters(input).await;
        if let Some(ghost) = &self.ghost {
            result.recommended_letter_ids.insert(0, ghost.clone());
            result.match_reasons.insert(ghost.clone(), "ghost".into());
        }
        result
    }
    async fn test_connection(&self, overrides: AiConnectionOverrides) -> AiConnectionTestResult {
        self.inner.test_connection(overrides).await
    }
}

#[tokio::test]
async fn reply_pool_query_ordering_and_ai_fallbacks() {
    let app = TestApp::new().await;
    let writer = app.onboard().await;
    let responder = app.onboard().await;
    let mut letters = Vec::new();
    for _ in 0..3 {
        letters.push(approved_letter(&app, &writer).await);
        app.advance(Duration::seconds(1));
    }
    let pool = get_json(&app, &responder, "/api/v1/reply-pool?limit=2").await;
    assert_eq!(
        ids(&pool["letters"]),
        vec![letters[0].clone(), letters[1].clone()],
        "oldest first; the recommendation is already the first"
    );
    let bad = app
        .get("/api/v1/reply-pool?limit=0&language=fr_FR")
        .user(&responder)
        .send()
        .await;
    assert_eq!(
        fields(&bad),
        vec![field("limit", "range_1_20"), field("language", "enum")]
    );
    let bad = app
        .get("/api/v1/reply-pool?limit=x&language=debug")
        .user(&responder)
        .send()
        .await;
    assert_eq!(
        fields(&bad),
        vec![
            field("limit", "type"),
            field("language", "debug_requires_admin")
        ]
    );

    app.set_settings(|s| s.enable_ai_resonance_match = false);
    let calls = app.fake_ai.calls();
    let plain = get_json(&app, &responder, "/api/v1/reply-pool").await;
    assert_eq!(plain["aiRanked"], false);
    assert_eq!(plain["recommendedIds"], json!([]));
    assert_eq!(plain["letters"][0]["recommended"], false);
    assert!(plain["letters"][0]["matchReason"].is_null());
    assert_eq!(
        app.fake_ai.calls(),
        calls,
        "the ranker is not called when off"
    );
    app.close().await;

    // A ranker slower than 1200 ms never delays the pool.
    let slow = TestApp::builder()
        .ai(RankerAi::shared(StdDuration::from_secs(5), None))
        .build()
        .await;
    let writer = slow.onboard().await;
    let responder = slow.onboard().await;
    let id = approved_letter(&slow, &writer).await;
    let started = std::time::Instant::now();
    let pool = get_json(&slow, &responder, "/api/v1/reply-pool").await;
    assert!(started.elapsed() < StdDuration::from_secs(4));
    assert_eq!(pool["aiRanked"], false);
    assert_eq!(ids(&pool["letters"]), vec![id]);
    slow.close().await;

    // Hallucinated ids are dropped; real recommendations float to the top.
    let ghost = TestApp::builder()
        .ai(RankerAi::shared(StdDuration::ZERO, Some("ghost-letter")))
        .build()
        .await;
    let writer = ghost.onboard().await;
    let responder = ghost.onboard().await;
    let first = approved_letter(&ghost, &writer).await;
    let pool = get_json(&ghost, &responder, "/api/v1/reply-pool").await;
    assert_eq!(pool["aiRanked"], true);
    assert_eq!(pool["recommendedIds"], json!([first]));
    assert!(pool["matchReasons"].get("ghost-letter").is_none());
    ghost.close().await;
}
