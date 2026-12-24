//! The counselor pool over HTTP: people who said they are 14 to 17 see no
//! peer letter and are refused every peer reply route (`403
//! MINOR_PEER_REPLY`, with a localized message); their letters go to the
//! counselor queue (never to peers or the moderation queue by default), a
//! counselor reads the masked text only and answers once, and the reply
//! reaches the minor's inbox after the delay, marked as a counselor's.
//! Scenarios run on the embedded engine and, with `HZ_TEST_DATABASE_URL`, on
//! Postgres.

mod flow;

use chrono::Duration;
use flow::*;
use hz_core::i18n;
use hz_core::{ActorRole, LetterPool, LetterStatus, ModerationTargetType, OriginTargetType};
use hz_server::testing::TestApp;
use hz_storage::{StaffAccessLogEntry, StaffAccessLogQuery};
use serde_json::{Value, json};

const COUNSEL_REPLY: &str =
    "Thank you for writing to us. It sounds like a heavy day; take your time.";

/// Letters a calendar month counts, over all its days.
fn calendar_total(calendar: &Value) -> i64 {
    calendar["statsByDate"]
        .as_object()
        .unwrap()
        .values()
        .map(|day| day["total"].as_i64().unwrap())
        .sum()
}

/// The newest staff access log row.
async fn latest_access(app: &TestApp) -> StaffAccessLogEntry {
    app.storage()
        .list_staff_access_logs(StaffAccessLogQuery {
            page: 0,
            page_size: 1,
            ..Default::default()
        })
        .await
        .unwrap()
        .rows
        .remove(0)
}

/// The id of a minor's letter never reaches a peer's event stream: not when
/// a moderator rejects it after approval, nor when its writer deletes it (the
/// expired-mailbox purge is tested with the scheduler). A peer letter's
/// removal still is announced after them, and it is the first lease event the
/// stream gets, so the stream would have shown the others.
#[tokio::test]
async fn a_minors_letter_never_reaches_a_peer_stream() {
    for app in TestApp::engines().await {
        let young = app.onboard_minor().await;
        let adult = app.onboard().await;
        let reader = app.onboard().await;
        let mut stream = app
            .get("/api/v1/events/stream")
            .user(&reader)
            .stream()
            .await;
        assert_eq!(stream.status, 200);

        let rejected = approved_letter(&app, &young).await;
        let deleted = approved_letter(&app, &young).await;
        let peer = approved_letter(&app, &adult).await;
        for id in [&rejected, &deleted] {
            let letter = app.storage().get_letter(id).await.unwrap().unwrap();
            assert_eq!(
                (letter.pool, letter.status),
                (LetterPool::Counselor, LetterStatus::Approved)
            );
        }
        app.post("/api/v1/admin/moderate")
            .moderator()
            .json(&json!({"targetType": "LETTER", "targetId": rejected, "status": "REJECTED"}))
            .send()
            .await
            .assert_status(200);
        app.delete(&format!("/api/v1/letters/{deleted}"))
            .user(&young)
            .send()
            .await
            .assert_status(204);
        app.delete(&format!("/api/v1/letters/{peer}"))
            .user(&adult)
            .send()
            .await
            .assert_status(204);

        let event = stream
            .next_event("lease.updated", FRAME_WAIT)
            .await
            .expect("the peer letter's removal is announced");
        assert!(
            event.contains(&format!("\"letterId\":\"{peer}\"")),
            "{event}"
        );
        assert!(
            stream
                .next_event("lease.updated", std::time::Duration::from_millis(300))
                .await
                .is_none(),
            "nothing about the minor's letters"
        );
        app.close().await;
    }
}

/// A counselor-pool letter belongs to its writer alone. Migration 0016 keeps
/// the replies peers wrote to a minor's letter before the upgrade: such an
/// adult gets `404` for the letter page and for a comment, so neither the
/// letter nor the counselors' answers reach them, and only a letter's writer
/// gets `pool`. The minor may no longer comment on a peer letter they
/// answered before (`403 MINOR_PEER_REPLY`, localized).
#[tokio::test]
async fn a_counselor_pool_letter_belongs_to_its_writer_alone() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.delivery_delay_seconds = 0);
        // Before the upgrade the writer was an adult like everyone else.
        let writer = app.onboard().await;
        let adult = app.onboard().await;
        let theirs = approved_letter(&app, &writer).await;
        let peer = approved_letter(&app, &adult).await;
        let on_theirs = replied(&app, &adult, &theirs).await;
        approve_reply(&app, &on_theirs).await;
        let on_peer = replied(&app, &writer, &peer).await;
        approve_reply(&app, &on_peer).await;
        hz_storage::testing::backfill_minor(&app.sql, &writer.id).await;

        let sent = app
            .post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({"letterId": theirs, "text": COUNSEL_REPLY}))
            .send()
            .await;
        sent.assert_status(201);
        let answer = sent.json()["reply"]["id"].as_str().unwrap().to_owned();
        app.advance(Duration::seconds(1));

        // The writer reads the letter, its pool and the counselor's answer.
        let page = get_json(&app, &writer, &format!("/api/v1/letters/{theirs}")).await;
        assert_eq!(page["pool"], "COUNSELOR");
        assert!(ids(&page["replies"]).contains(&answer), "{page}");
        // The adult who answered it before the upgrade: a stranger now.
        app.get(&format!("/api/v1/letters/{theirs}"))
            .user(&adult)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let comment = json!({"selectedText": "", "content": "This line stays with me."});
        app.post(&format!("/api/v1/letters/{theirs}/comments"))
            .user(&adult)
            .json(&comment)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.post(&format!("/api/v1/letters/{theirs}/comments"))
            .user(&writer)
            .json(&comment)
            .send()
            .await
            .assert_status(201);

        // The minor keeps no channel to the peer letter they answered.
        let refused = app
            .post(&format!("/api/v1/letters/{peer}/comments"))
            .user(&writer)
            .json(&comment)
            .send()
            .await;
        refused.assert_error(403, "MINOR_PEER_REPLY");
        assert_eq!(
            refused.json()["error"]["message"],
            i18n::t("ko_KR", "error.MINOR_PEER_REPLY")
        );
        // `pool` is the writer's: the peer letter's writer gets it, its
        // responder does not.
        let as_author = get_json(&app, &adult, &format!("/api/v1/letters/{peer}")).await;
        assert_eq!(as_author["pool"], "PEER");
        let as_responder = get_json(&app, &writer, &format!("/api/v1/letters/{peer}")).await;
        assert!(as_responder.get("pool").is_none(), "{as_responder}");
        app.close().await;
    }
}

/// The staff access log names whose letter a counselor read or answered (the
/// data subject), as the moderator routes do; the counselor's own responses
/// never carry it.
#[tokio::test]
async fn the_access_log_names_the_writer_whose_letter_a_counselor_handled() {
    for app in TestApp::engines().await {
        let young = app.onboard_minor().await;
        let id = submitted_letter(&app, &young, LETTER).await;

        let detail = app
            .get(&format!("/api/v1/admin/counsel/letters/{id}"))
            .moderator()
            .send()
            .await;
        detail.assert_status(200);
        assert!(!detail.text().contains(&young.id));
        let row = latest_access(&app).await;
        assert_eq!(row.task, "GET /api/v1/admin/counsel/letters/{id}");
        assert_eq!(
            (
                row.target_kind.as_deref(),
                row.target_id.as_deref(),
                row.target_user_id.as_deref()
            ),
            (Some("LETTER"), Some(id.as_str()), Some(young.id.as_str()))
        );

        let sent = app
            .post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({"letterId": id, "text": COUNSEL_REPLY}))
            .send()
            .await;
        sent.assert_status(201);
        assert!(!sent.text().contains(&young.id));
        let reply_id = sent.json()["reply"]["id"].as_str().unwrap().to_owned();
        let row = latest_access(&app).await;
        assert_eq!(row.task, "POST /api/v1/admin/counsel/replies");
        assert_eq!(
            (
                row.target_kind.as_deref(),
                row.target_id.as_deref(),
                row.target_user_id.as_deref()
            ),
            (
                Some("REPLY"),
                Some(reply_id.as_str()),
                Some(young.id.as_str())
            )
        );
        app.close().await;
    }
}

#[tokio::test]
async fn minors_are_refused_every_peer_route_with_a_localized_message() {
    for app in TestApp::engines().await {
        let adult = app.onboard().await;
        let young = app.onboard_minor().await;
        assert_eq!(young.body["user"]["counselorOnly"], true);
        assert_eq!(adult.body["user"]["counselorOnly"], false);
        let me = get_json(&app, &young, "/api/v1/session/me").await;
        assert_eq!(me["user"]["counselorOnly"], true);
        let config = app.get("/api/v1/config/public").send().await;
        config.assert_status(200);
        assert_eq!(config.json()["counselorPool"], true);

        let letter = approved_letter(&app, &adult).await;
        let pool = get_json(&app, &young, "/api/v1/reply-pool").await;
        assert_eq!(pool["letters"], json!([]));
        assert_eq!(pool["counselorOnly"], true);
        let peers = get_json(&app, &app.onboard().await, "/api/v1/reply-pool").await;
        assert_eq!(peers["counselorOnly"], false);
        assert_eq!(ids(&peers["letters"]), vec![letter.clone()]);

        let refusals = [
            claim(&app, &young, &letter).await,
            app.get(&format!("/api/v1/letters/{letter}/reply-context"))
                .user(&young)
                .send()
                .await,
            app.post("/api/v1/replies/coach")
                .user(&young)
                .json(&json!({"letterId": letter, "replyText": REPLY}))
                .send()
                .await,
            submit_reply(&app, &young, &letter).await,
        ];
        for res in &refusals {
            res.assert_error(403, "MINOR_PEER_REPLY");
            assert_eq!(
                res.json()["error"]["message"],
                i18n::t("ko_KR", "error.MINOR_PEER_REPLY"),
                "the localized words for apps that do not know the code"
            );
        }
        assert!(
            app.storage()
                .get_match(&letter, &young.id)
                .await
                .unwrap()
                .is_none(),
            "nothing was claimed"
        );
        app.close().await;
    }
}

#[tokio::test]
async fn a_counselor_answers_a_minors_letter() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.delivery_delay_seconds = 120);
        let young = app.onboard_minor().await;
        let adult = app.onboard().await;
        let mut moderator_stream = app.get("/api/v1/events/stream").moderator().stream().await;
        assert_eq!(moderator_stream.status, 200);
        let mut admin_stream = app.get("/api/v1/events/stream").admin().stream().await;
        assert_eq!(admin_stream.status, 200);

        // The minor's letter goes to the counselor pool.
        let draft = preview(&app, &young, LETTER).await;
        let id = draft["id"].as_str().unwrap().to_owned();
        let res = confirm(&app, &young, &id, draft["processedText"].as_str().unwrap()).await;
        res.assert_status(200);
        let confirmed = res.json();
        assert_eq!(confirmed["letter"]["pool"], "COUNSELOR");
        assert_eq!(confirmed["letter"]["status"], "PENDING");
        for stream in [&mut moderator_stream, &mut admin_stream] {
            let event = stream
                .next_event("counsel.letter", FRAME_WAIT)
                .await
                .expect("staff hear of the letter");
            assert!(event.contains(&format!("\"letterId\":\"{id}\"")), "{event}");
            assert!(
                !event.contains(&young.id) && !event.contains("lonely"),
                "{event}"
            );
        }

        // Never a peer's, even approved; and not in the moderation queue by default.
        approve_letter(&app, &id).await;
        let pool = get_json(&app, &adult, "/api/v1/reply-pool").await;
        assert!(!ids(&pool["letters"]).contains(&id));
        claim(&app, &adult, &id)
            .await
            .assert_error(409, "INELIGIBLE_LETTER");
        let listed = app.get("/api/v1/admin/letters").admin().send().await;
        listed.assert_status(200);
        assert!(!ids(&listed.json()["items"]).contains(&id));
        assert_eq!(listed.json()["appliedFilters"]["pool"], "PEER");
        let counsel = app
            .get("/api/v1/admin/letters?pool=counselor")
            .admin()
            .send()
            .await;
        counsel.assert_status(200);
        assert_eq!(ids(&counsel.json()["items"]), vec![id.clone()]);
        assert_eq!(counsel.json()["items"][0]["pool"], "COUNSELOR");
        // Each list's calendar counts the pool it lists.
        assert_eq!(
            calendar_total(&listed.json()["calendar"]),
            0,
            "the peer list's calendar"
        );
        assert_eq!(
            calendar_total(&counsel.json()["calendar"]),
            1,
            "the counselor list's calendar"
        );
        app.get("/api/v1/admin/letters?pool=all")
            .admin()
            .send()
            .await
            .assert_error(422, "VALIDATION_FAILED");

        // The moderator reads the counselor queue: masked text only.
        let queue = app
            .get("/api/v1/admin/counsel/letters")
            .moderator()
            .send()
            .await;
        queue.assert_status(200);
        let items = queue.json()["items"].clone();
        assert_eq!(ids(&items), vec![id.clone()]);
        assert_eq!(items[0]["answeredByMe"], false);
        assert_eq!(items[0]["counselorReplyCount"], 0);
        assert_eq!(items[0]["preferredReplyType"], "COMFORT");
        for hidden in ["rawText", "authorHandle", "authorTrustScore", "authorId"] {
            assert!(items[0].get(hidden).is_none(), "{hidden}");
        }
        let detail = app
            .get(&format!("/api/v1/admin/counsel/letters/{id}"))
            .moderator()
            .send()
            .await;
        detail.assert_status(200);
        let detail = detail.json();
        assert_eq!(detail["processedText"], draft["processedText"]);
        assert!(detail.get("rawText").is_none() && !detail.to_string().contains(&young.id));
        app.get("/api/v1/admin/counsel/letters?state=open")
            .moderator()
            .send()
            .await
            .assert_error(422, "VALIDATION_FAILED");

        // A peer letter is not in the counselor queue.
        let peer = approved_letter(&app, &adult).await;
        app.get(&format!("/api/v1/admin/counsel/letters/{peer}"))
            .moderator()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({"letterId": peer, "text": COUNSEL_REPLY}))
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({"letterId": id, "text": "too short"}))
            .send()
            .await
            .assert_error(422, "VALIDATION_FAILED");

        // The reply: once per staff member.
        let sent = app
            .post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({"letterId": id, "text": COUNSEL_REPLY}))
            .send()
            .await;
        sent.assert_status(201);
        let reply = sent.json()["reply"].clone();
        let reply_id = reply["id"].as_str().unwrap().to_owned();
        assert_eq!(reply["status"], "APPROVED");
        assert_eq!(reply["mine"], true);
        assert_eq!(reply["text"], COUNSEL_REPLY);
        assert_eq!(reply["letterId"], id);
        app.post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({"letterId": id, "text": COUNSEL_REPLY}))
            .send()
            .await
            .assert_error(409, "ALREADY_REPLIED");
        let event = app
            .storage()
            .list_moderation_events(hz_storage::ModerationLogQuery {
                target_type: Some(ModerationTargetType::Reply),
                target_id: Some(reply_id.clone()),
                limit: 1,
            })
            .await
            .unwrap()
            .remove(0);
        assert_eq!(event.action, "COUNSELOR_REPLIED");
        assert_eq!(event.actor_role, ActorRole::Moderator);
        let origins = app
            .storage()
            .list_origin_records(OriginTargetType::Reply, &reply_id)
            .await
            .unwrap();
        assert_eq!(origins.len(), 1, "a sealed origin record, like any reply");
        // Staff wrote it: the review page says so, and there is no score.
        let review = app
            .get(&format!("/api/v1/admin/replies/{reply_id}"))
            .moderator()
            .send()
            .await;
        review.assert_status(200);
        assert_eq!(review.json()["fromCounselor"], true);
        let score = app
            .post("/api/v1/admin/trust-score")
            .moderator()
            .json(&json!({
                "targetType": "REPLY", "targetId": reply_id, "trustScore": 10, "reason": "checked"
            }))
            .send()
            .await;
        score.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&score), vec![field("trustScore", "not_applicable")]);
        let answered = app
            .get("/api/v1/admin/counsel/letters?state=answered")
            .moderator()
            .send()
            .await;
        assert_eq!(answered.json()["items"][0]["answeredByMe"], true);
        assert!(
            app.get("/api/v1/admin/counsel/letters")
                .moderator()
                .send()
                .await
                .json()["items"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        // Delivered to the minor's inbox after the delay, as a counselor's.
        let inbox = get_json(&app, &young, "/api/v1/letters/inbox").await;
        assert!(inbox["receivedReplies"].as_array().unwrap().is_empty());
        assert_eq!(inbox["letters"][0]["pool"], "COUNSELOR");
        app.advance(Duration::seconds(121));
        let inbox = get_json(&app, &young, "/api/v1/letters/inbox").await;
        assert_eq!(ids(&inbox["receivedReplies"]), vec![reply_id.clone()]);
        assert_eq!(inbox["receivedReplies"][0]["fromCounselor"], true);
        let page = get_json(&app, &young, &format!("/api/v1/letters/{id}")).await;
        assert_eq!(page["pool"], "COUNSELOR");
        assert_eq!(page["status"], "APPROVED");
        assert_eq!(page["replies"][0]["fromCounselor"], true);
        assert_eq!(page["resonance"]["canExpand"], false);
        app.post(&format!("/api/v1/letters/{id}/expand"))
            .user(&young)
            .send()
            .await
            .assert_error(409, "INELIGIBLE_LETTER");

        // The counselor's row is nobody: not a user, and no "no counselor".
        let users = app.get("/api/v1/admin/users").admin().send().await;
        users.assert_status(200);
        assert!(!users.text().contains("Counselor "), "{}", users.text());
        let dashboard = app.get("/api/v1/admin/dashboard").admin().send().await;
        dashboard.assert_status(200);
        let dashboard = dashboard.json();
        assert_eq!(dashboard["counselorQueue"], 0);
        assert_eq!(dashboard["activeCounselors"], 2, "dev admin and moderator");
        assert_eq!(dashboard["totalUsers"], 2, "the minor and the adult");
        app.close().await;
    }
}

/// A masked counselor-pool letter (SENSITIVE: every letter while no AI is set
/// up; HIGH: routed to support) still shows its writer the counselors'
/// delivered answers on the letter page, marked as theirs, while the letter's
/// own text stays masked. Peers' replies keep the masking rule (unit-tested
/// with `ReplyView::visible`: a minor's letter never gets a peer reply).
#[tokio::test]
async fn a_masked_letter_still_shows_its_writer_the_counselors_answers() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.delivery_delay_seconds = 60);
        let young = app.onboard_minor().await;
        for (marker, risk, status) in [
            ("[SENSITIVE]", "SENSITIVE", "APPROVED"),
            ("[HIGH]", "HIGH", "ROUTED_TO_SUPPORT"),
        ] {
            let id = submitted_letter(&app, &young, &format!("{LETTER} {marker}")).await;
            let path = format!("/api/v1/letters/{id}");
            let waiting = get_json(&app, &young, &path).await;
            assert_eq!(waiting["pool"], "COUNSELOR", "{marker}");
            assert_eq!(waiting["masked"], true, "{marker}");
            assert_eq!(waiting["replies"], json!([]), "{marker}");

            let sent = app
                .post("/api/v1/admin/counsel/replies")
                .moderator()
                .json(&json!({"letterId": id, "text": COUNSEL_REPLY}))
                .send()
                .await;
            sent.assert_status(201);
            let reply_id = sent.json()["reply"]["id"].as_str().unwrap().to_owned();
            let early = get_json(&app, &young, &path).await;
            assert_eq!(
                early["replies"],
                json!([]),
                "{marker}: not before the delay"
            );

            app.advance(Duration::seconds(61));
            let page = get_json(&app, &young, &path).await;
            assert_eq!(
                [&page["riskLevel"], &page["status"], &page["masked"]],
                [&json!(risk), &json!(status), &json!(true)],
                "{marker}"
            );
            assert!(
                page["processedText"].is_null() && page["rawText"].is_null(),
                "{marker}: the letter's text stays masked"
            );
            assert_eq!(page["comments"], json!([]), "{marker}");
            assert_eq!(ids(&page["replies"]), vec![reply_id.clone()], "{marker}");
            let shown = &page["replies"][0];
            assert_eq!(shown["fromCounselor"], true, "{marker}");
            assert_eq!(shown["isMine"], false, "{marker}");
            assert_eq!(shown["status"], "APPROVED", "{marker}");
            assert_eq!(shown["coachedText"], COUNSEL_REPLY, "{marker}");
            assert_eq!(page["resonance"]["current"], 1, "{marker}");
            assert_eq!(page["resonance"]["canExpand"], false, "{marker}");
            assert!(
                !page.to_string().contains("Counselor "),
                "{marker}: no counselor is named"
            );

            // The writer may thank (or report) the counselor from that page.
            app.post(&format!("/api/v1/replies/{reply_id}/feedback"))
                .user(&young)
                .json(&json!({"feltUnderstood": true}))
                .send()
                .await
                .assert_status(201);
            let thanked = get_json(&app, &young, &path).await;
            assert_eq!(thanked["replies"][0]["feedbackGiven"], true, "{marker}");
        }
        app.close().await;
    }
}

#[tokio::test]
async fn moderators_moderate_and_counsel_without_admin_powers() {
    let app = TestApp::new().await;
    let session = app.get("/api/v1/admin/session").moderator().send().await;
    session.assert_status(200);
    let capabilities = session.json()["capabilities"].clone();
    assert_eq!(capabilities["canCounsel"], true);
    assert_eq!(capabilities["canModerateContent"], true);
    assert_eq!(capabilities["canManageUsers"], false);
    assert_eq!(capabilities["canManageSettings"], false);
    for (method, path) in [
        ("GET", "/api/v1/admin/users"),
        ("GET", "/api/v1/admin/staff"),
        ("GET", "/api/v1/admin/settings"),
        ("GET", "/api/v1/admin/access-log"),
    ] {
        app.request(method.parse().unwrap(), path)
            .moderator()
            .json(&json!({}))
            .send()
            .await
            .assert_error(403, "FORBIDDEN");
    }
    for path in [
        "/api/v1/admin/account",
        "/api/v1/admin/dashboard",
        "/api/v1/admin/letters",
        "/api/v1/admin/replies",
        "/api/v1/admin/reports",
        "/api/v1/admin/moderation-log",
        "/api/v1/admin/compliance",
        "/api/v1/admin/counsel/letters",
    ] {
        app.get(path).moderator().send().await.assert_status(200);
    }
    // ADMIN may counsel too.
    app.get("/api/v1/admin/counsel/letters")
        .admin()
        .send()
        .await
        .assert_status(200);
    // MCP stays ADMIN-only (from an address that is not the loopback grant).
    app.post("/api/v1/mcp")
        .ip(&app.next_ip())
        .moderator()
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
        .send()
        .await
        .assert_status(403);
    app.close().await;
}
