//! End-to-end verification of P3 pending-masking persistence (`HZ_PENDING_TEXT_KEY`
//! AES-256-GCM encryption), staff/peer isolation, `/admin/dashboard` and
//! `origin stats` warning counts, automatic drain on local PII recovery, and
//! wrong-key resilience.
//!
//! Runs on the embedded SQLite engine and, when `HZ_TEST_DATABASE_URL` is set,
//! on PostgreSQL.

mod flow;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use flow::*;
use hz_ai::pii_local::{LocalPiiClient, LocalPiiConfig};
use hz_core::events::HzEvent;
use hz_core::{MaskState, RiskLevel};
use hz_seal::{SealKeys, SealSigner};
use hz_server::origin::OriginSeal;
use hz_server::origin_cli;
use hz_server::pending_drain::{DrainReport, MaskingRetries, drain_pending_once};
use hz_server::secrets::PendingTextCipher;
use hz_server::serve::{AiSource, StateOptions, build_state};
use hz_server::testing::{TestApp, TestUser};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn make_seal() -> Arc<OriginSeal> {
    let recipient =
        representative_key("46Hz representative (pending-masking) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let generated = SealSigner::generate("pending-masking-test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Arc::new(OriginSeal::new(seal_keys, signer).unwrap())
}

async fn mount_ok(server: &MockServer) {
    let body = json!({
        "choices": [{
            "finish_reason": "stop",
            "message": {
                "content": serde_json::to_string(&json!({
                    "spans": [
                        { "text": "김가명", "type": "PERSON" },
                        { "text": "박다른", "type": "PERSON" },
                        { "text": "푸른고", "type": "SCHOOL" },
                        { "text": "솔빛동", "type": "PLACE" }
                    ],
                    "riskHint": "NONE"
                })).unwrap()
            }
        }]
    });
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_503(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503).set_body_string("local model loading"))
        .mount(server)
        .await;
}

#[tokio::test]
async fn outage_parks_encrypted_pending_rows_isolates_them_and_drains_on_recovery() {
    let mock = MockServer::start().await;
    let pii_cfg = LocalPiiConfig::for_endpoint(mock.uri(), "test-local-pii");
    let pii_client = Arc::new(LocalPiiClient::new(pii_cfg).unwrap());
    let seal = make_seal();
    let cipher = Arc::new(PendingTextCipher::new(&[0x42; 32]).unwrap());

    let forbidden = [
        "김가명",
        "박다른",
        "푸른고",
        "솔빛동",
        "010-5555-6666",
        "010-7777-8888",
    ];
    let assert_no_pii = |haystack: &str, label: &str| {
        for needle in forbidden {
            assert!(
                !haystack.contains(needle),
                "{label} leaked PII `{needle}`: {haystack}"
            );
        }
    };

    for app in TestApp::engines_with(|b| {
        b.seal(seal.clone())
            .local_pii(pii_client.clone())
            .pending_cipher(cipher.clone())
    })
    .await
    {
        // Phase 0: Local PII healthy — create one approved anchor letter so we can
        // submit a pending reply and a pending passage comment against it later.
        mock.reset().await;
        mount_ok(&mock).await;

        let writer = app.onboard().await;
        let responder = app.onboard().await;

        let anchor_preview = app
            .post("/api/v1/letters/preview")
            .user(&writer)
            .json(&json!({
                "rawText": "오늘 하루가 조금 길었지만 그래도 누군가에게 조용히 안부를 전하고 싶어요.",
                "language": "ko_KR"
            }))
            .send()
            .await;
        anchor_preview.assert_status(201);
        let anchor_id = anchor_preview.json()["id"].as_str().unwrap().to_owned();
        confirm(
            &app,
            &writer,
            &anchor_id,
            anchor_preview.json()["processedText"].as_str().unwrap(),
        )
        .await
        .assert_status(200);
        approve_letter(&app, &anchor_id).await;
        claim(&app, &responder, &anchor_id).await.assert_status(200);

        let ai_calls_before_outage = app.fake_ai.letter_texts().len();

        // Phase 1: Local PII outage (HTTP 503).
        mock.reset().await;
        mount_503(&mock).await;

        // 1a. Letter preview + confirm while local PII is down.
        let raw_letter =
            "솔빛동에 사는 김가명이에요. 010-5555-6666 으로 연락하고 싶을 만큼 마음이 무거워요.";
        let preview_res = app
            .post("/api/v1/letters/preview")
            .user(&writer)
            .json(&json!({ "rawText": raw_letter, "language": "ko_KR" }))
            .send()
            .await;
        preview_res.assert_status(201);
        let draft = preview_res.json();
        let pending_letter_id = draft["id"].as_str().unwrap().to_owned();
        assert_eq!(draft["maskState"], "PENDING");

        let confirm_res = confirm(
            &app,
            &writer,
            &pending_letter_id,
            draft["processedText"].as_str().unwrap(),
        )
        .await;
        confirm_res.assert_status(200);
        assert_eq!(confirm_res.json()["letter"]["maskState"], "PENDING");

        // 1b. Peer reply while local PII is down (includes synthetic PII + crisis hotline 109).
        let raw_reply = "박다른 친구 이야기처럼 힘드셨겠어요. 010-7777-8888 대신 정말 버거울 땐 109 에 연락해 보세요.";
        let reply_res = app
            .post("/api/v1/replies")
            .user(&responder)
            .json(&json!({
                "letterId": anchor_id,
                "rawText": raw_reply,
                "coachedText": raw_reply,
            }))
            .send()
            .await;
        reply_res.assert_status(201);
        let pending_reply_id = reply_res.json()["reply"]["id"].as_str().unwrap().to_owned();
        assert_eq!(reply_res.json()["reply"]["maskState"], "PENDING");

        // 1c. Passage comment while local PII is down.
        let comment_res = app
            .post(&format!("/api/v1/letters/{anchor_id}/comments"))
            .user(&writer)
            .json(&json!({
                "content": "푸른고 다니던 시절이 떠올라서 오래 머물렀어요.",
                "selectedText": "조용히 안부를"
            }))
            .send()
            .await;
        comment_res.assert_status(201);
        let pending_comment_id = comment_res.json()["id"].as_str().unwrap().to_owned();
        assert_eq!(comment_res.json()["maskState"], "PENDING");

        // Zero external AI calls during the outage!
        assert_eq!(
            app.fake_ai.letter_texts().len(),
            ai_calls_before_outage,
            "external AI must not be called while local PII is failing"
        );

        // Storage assertions: counts, encrypted pending_text, empty visible columns, 46hz-raw-v1 sealed.
        let counts = app.storage().count_pending_masking().await.unwrap();
        assert_eq!(counts.letters, 1);
        assert_eq!(counts.replies, 1);
        assert_eq!(counts.comments, 1);
        assert_eq!(counts.total(), 3);

        let pending_letter = app
            .storage()
            .pending_masking_letter(&pending_letter_id)
            .await
            .unwrap()
            .unwrap();
        let pending_letter_ct = pending_letter.pending_text.as_deref().unwrap();
        assert!(pending_letter_ct.starts_with("enc:pending:v1:"));
        assert_no_pii(pending_letter_ct, "pending letter ciphertext");

        let pending_reply = app
            .storage()
            .pending_masking_reply(&pending_reply_id)
            .await
            .unwrap()
            .unwrap();
        let pending_reply_ct = pending_reply.pending_text.as_deref().unwrap();
        assert!(pending_reply_ct.starts_with("enc:pending:v1:"));
        assert_no_pii(pending_reply_ct, "pending reply ciphertext");

        let pending_comment = app
            .storage()
            .pending_masking_comment(&pending_comment_id)
            .await
            .unwrap()
            .unwrap();
        let pending_comment_ct = pending_comment.pending_text.as_deref().unwrap();
        assert!(pending_comment_ct.starts_with("enc:pending:v1:"));
        assert_no_pii(pending_comment_ct, "pending comment ciphertext");

        // Verify visible columns are empty while pending, and raw_text was sealed at receipt time
        // (zero unsealed raw rows across letters/replies/comments).
        let raw_letter_row = app
            .storage()
            .get_letter(&pending_letter_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(raw_letter_row.mask_state, MaskState::Pending);
        assert!(raw_letter_row.raw_text.is_empty());
        assert!(raw_letter_row.processed_text.is_empty());

        let raw_reply_row = app
            .storage()
            .get_reply(&pending_reply_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(raw_reply_row.mask_state, MaskState::Pending);
        assert!(raw_reply_row.raw_text.is_empty());
        assert!(raw_reply_row.coached_text.is_empty());

        assert!(
            app.storage()
                .list_unsealed_raw_letters(10)
                .await
                .unwrap()
                .is_empty(),
            "pending letter must already have its 46hz-raw-v1 seal"
        );
        assert!(
            app.storage()
                .list_unsealed_raw_replies(10)
                .await
                .unwrap()
                .is_empty(),
            "pending reply must already have its 46hz-raw-v1 seal"
        );
        assert!(
            app.storage()
                .list_unsealed_raw_comments(10)
                .await
                .unwrap()
                .is_empty(),
            "pending comment must already have its 46hz-raw-v1 seal"
        );

        // Author visibility: inbox & detail show PENDING with no text.
        let inbox_res = app.get("/api/v1/letters/inbox").user(&writer).send().await;
        inbox_res.assert_status(200);
        let inbox_letters = inbox_res.json()["letters"].as_array().unwrap().clone();
        let pending_card = inbox_letters
            .iter()
            .find(|l| l["id"] == pending_letter_id)
            .expect("author sees pending letter in inbox");
        assert_eq!(pending_card["maskState"], "PENDING");
        assert!(pending_card["processedText"].is_null());

        let detail_res = app
            .get(&format!("/api/v1/letters/{pending_letter_id}"))
            .user(&writer)
            .send()
            .await;
        detail_res.assert_status(200);
        assert_eq!(detail_res.json()["maskState"], "PENDING");
        assert!(detail_res.json()["processedText"].is_null());
        assert!(detail_res.json()["rawText"].is_null());

        // Responder sees own pending reply in inbox, while writer does not see pending reply on anchor letter.
        let responder_inbox = app
            .get("/api/v1/letters/inbox")
            .user(&responder)
            .send()
            .await;
        responder_inbox.assert_status(200);
        let sent_replies = responder_inbox.json()["sentReplies"]
            .as_array()
            .unwrap()
            .clone();
        let pending_reply_card = sent_replies
            .iter()
            .find(|r| r["id"] == pending_reply_id)
            .expect("responder sees own pending reply in inbox");
        assert_eq!(pending_reply_card["maskState"], "PENDING");

        let anchor_detail = app
            .get(&format!("/api/v1/letters/{anchor_id}"))
            .user(&writer)
            .send()
            .await;
        anchor_detail.assert_status(200);
        assert!(
            anchor_detail.json()["replies"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["id"] != pending_reply_id),
            "letter author must not see responder's pending reply before masking completes"
        );
        let pending_comment_view = anchor_detail.json()["comments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == pending_comment_id)
            .expect("comment author sees own pending comment")
            .clone();
        assert_eq!(pending_comment_view["maskState"], "PENDING");
        assert_eq!(pending_comment_view["content"], "");

        // Staff isolation: hidden from queues, detail, moderation; dashboard & origin stats show count=3.
        let admin_letters = app.get("/api/v1/admin/letters").admin().send().await;
        admin_letters.assert_status(200);
        assert!(
            admin_letters.json()["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|l| l["id"] != pending_letter_id)
        );
        app.get(&format!("/api/v1/admin/letters/{pending_letter_id}"))
            .admin()
            .send()
            .await
            .assert_status(404);
        app.post("/api/v1/admin/moderate")
            .admin()
            .json(&json!({
                "targetType": "LETTER",
                "targetId": pending_letter_id,
                "status": "APPROVED"
            }))
            .send()
            .await
            .assert_status(404);

        let admin_replies = app.get("/api/v1/admin/replies").admin().send().await;
        admin_replies.assert_status(200);
        assert!(
            admin_replies.json()["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["id"] != pending_reply_id)
        );
        app.get(&format!("/api/v1/admin/replies/{pending_reply_id}"))
            .admin()
            .send()
            .await
            .assert_status(404);

        // Staff cannot reach the writers through these texts either.
        for (target_type, id) in [("LETTER", &pending_letter_id), ("REPLY", &pending_reply_id)] {
            app.post("/api/v1/admin/trust-score")
                .admin()
                .json(&json!({
                    "targetType": target_type,
                    "targetId": id,
                    "trustScore": 1,
                    "reason": "checked"
                }))
                .send()
                .await
                .assert_error(404, "NOT_FOUND");
        }
        for user in [&writer, &responder] {
            let user = app.storage().get_user(&user.id).await.unwrap().unwrap();
            assert_eq!(user.trust_score, 50);
        }

        let dash = app.get("/api/v1/admin/dashboard").admin().send().await;
        dash.assert_status(200);
        assert_eq!(dash.json()["pendingMaskingCount"], 3);

        let stats = origin_cli::report(&app.state.config, app.state.storage.clone(), app.now())
            .await
            .unwrap();
        assert_eq!(stats.pending_masking.letters, 1);
        assert_eq!(stats.pending_masking.replies, 1);
        assert_eq!(stats.pending_masking.comments, 1);
        assert_eq!(stats.pending_masking.total, 3);

        // Drain while still 503 aborts immediately and keeps counts intact.
        let still_down = drain_pending_once(&app.state, &mut MaskingRetries::default()).await;
        assert!(still_down.aborted_model_unavailable);
        assert_eq!(still_down.letters_drained, 0);
        assert_eq!(
            app.storage().count_pending_masking().await.unwrap().total(),
            3
        );

        // Phase 2: Local PII recovers -> drain completes all 3 submissions.
        mock.reset().await;
        mount_ok(&mock).await;

        let report = drain_pending_once(&app.state, &mut MaskingRetries::default()).await;
        assert_eq!(
            report,
            DrainReport {
                letters_drained: 1,
                replies_drained: 1,
                comments_drained: 1,
                ..DrainReport::default()
            }
        );

        assert_eq!(
            app.storage().count_pending_masking().await.unwrap().total(),
            0
        );
        let dash_after = app.get("/api/v1/admin/dashboard").admin().send().await;
        dash_after.assert_status(200);
        assert_eq!(dash_after.json()["pendingMaskingCount"], 0);

        let stats_after =
            origin_cli::report(&app.state.config, app.state.storage.clone(), app.now())
                .await
                .unwrap();
        assert_eq!(stats_after.pending_masking.total, 0);

        // Drained letter & reply now visible in staff review, masked cleanly, hotline preserved.
        let staff_letter = app
            .get(&format!("/api/v1/admin/letters/{pending_letter_id}"))
            .admin()
            .send()
            .await;
        staff_letter.assert_status(200);
        assert_no_pii(&staff_letter.text(), "drained staff letter");

        let staff_reply = app
            .get(&format!("/api/v1/admin/replies/{pending_reply_id}"))
            .admin()
            .send()
            .await;
        staff_reply.assert_status(200);
        assert_no_pii(&staff_reply.text(), "drained staff reply");
        assert!(
            staff_reply.json()["coachedText"]
                .as_str()
                .unwrap()
                .contains("109"),
            "crisis hotline must be preserved after pending reply drain"
        );

        // Drained comment visible on anchor letter with PII masked and maskState FULL.
        let anchor_after = app
            .get(&format!("/api/v1/letters/{anchor_id}"))
            .user(&writer)
            .send()
            .await;
        anchor_after.assert_status(200);
        let drained_comment = anchor_after.json()["comments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == pending_comment_id)
            .expect("drained comment present")
            .clone();
        assert_eq!(drained_comment["maskState"], "FULL");
        assert_no_pii(
            drained_comment["content"].as_str().unwrap(),
            "drained comment",
        );
        assert!(!drained_comment["content"].as_str().unwrap().is_empty());
    }
}

#[tokio::test]
async fn wrong_pending_text_key_reports_decrypt_failure_without_crashing_or_leaking() {
    let mock = MockServer::start().await;
    let pii_cfg = LocalPiiConfig::for_endpoint(mock.uri(), "test-local-pii");
    let pii_client = Arc::new(LocalPiiClient::new(pii_cfg).unwrap());
    let seal = make_seal();
    let cipher_a = Arc::new(PendingTextCipher::new(&[0x11; 32]).unwrap());
    let cipher_b = Arc::new(PendingTextCipher::new(&[0x22; 32]).unwrap());

    for app in TestApp::engines_with(|b| {
        b.seal(seal.clone())
            .local_pii(pii_client.clone())
            .pending_cipher(cipher_a.clone())
    })
    .await
    {
        mock.reset().await;
        mount_503(&mock).await;
        let writer = app.onboard().await;
        let raw_letter =
            "김가명 이름과 010-5555-6666 번호가 들어 있는 편지예요. 오늘 너무 힘들어요.";
        let preview = app
            .post("/api/v1/letters/preview")
            .user(&writer)
            .json(&json!({ "rawText": raw_letter, "language": "ko_KR" }))
            .send()
            .await;
        preview.assert_status(201);
        let letter_id = preview.json()["id"].as_str().unwrap().to_owned();
        confirm(
            &app,
            &writer,
            &letter_id,
            preview.json()["processedText"].as_str().unwrap(),
        )
        .await
        .assert_status(200);

        // Local PII comes back online, but the server restarts with a different HZ_PENDING_TEXT_KEY.
        mock.reset().await;
        mount_ok(&mock).await;

        let rotated_state = build_state(
            app.state.config.as_ref().clone(),
            app.state.storage.clone(),
            AiSource::Ready(app.fake_ai.clone()),
            app.state.shutdown.clone(),
            StateOptions {
                clock: app.clock.clone(),
                web: None,
                seal: Some(seal.clone()),
                local_pii: Some(pii_client.clone()),
                pending_cipher: Some(cipher_b.clone()),
                push: None,
            },
        )
        .await
        .unwrap();

        let report = drain_pending_once(&rotated_state, &mut MaskingRetries::default()).await;
        assert_eq!(report.letters_drained, 0);
        assert_eq!(report.decrypt_failed, 1);
        assert!(!report.aborted_model_unavailable);

        // Row remains safely parked as PENDING (neither leaked nor dropped).
        assert_eq!(
            app.storage().count_pending_masking().await.unwrap().letters,
            1
        );
    }
}

/// What the model answers depends on the text it is asked about.
async fn mount_by_text(
    server: &MockServer,
    answer: impl Fn(&str) -> ResponseTemplate + Send + Sync + 'static,
) {
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |request: &Request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let message = body["messages"][1]["content"].as_str().unwrap();
            let text = message
                .trim_start_matches("<message>\n")
                .trim_end_matches("\n</message>");
            answer(text)
        })
        .mount(server)
        .await;
}

fn spans(found: &[(&str, &str)], hint: &str) -> ResponseTemplate {
    let spans: Vec<_> = found
        .iter()
        .map(|(text, kind)| json!({ "text": text, "type": kind }))
        .collect();
    let content = json!({ "spans": spans, "riskHint": hint }).to_string();
    ResponseTemplate::new(200).set_body_json(json!({
        "choices": [{ "finish_reason": "stop", "message": { "content": content } }]
    }))
}

/// The model ran out of room for its answer.
fn cut_off() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "choices": [{ "finish_reason": "length", "message": { "content": "{\"spans\":[" } }]
    }))
}

async fn apps(mock: &MockServer) -> Vec<TestApp> {
    let pii = Arc::new(
        LocalPiiClient::new(LocalPiiConfig::for_endpoint(mock.uri(), "test-local-pii")).unwrap(),
    );
    let seal = make_seal();
    let cipher = Arc::new(PendingTextCipher::new(&[0x42; 32]).unwrap());
    TestApp::engines_with(|b| {
        b.seal(seal.clone())
            .local_pii(pii.clone())
            .pending_cipher(cipher.clone())
    })
    .await
}

/// Writes and sends a letter; returns its id.
async fn sent(app: &TestApp, writer: &TestUser, text: &str) -> String {
    let draft = preview(app, writer, text).await;
    let id = draft["id"].as_str().unwrap().to_owned();
    confirm(app, writer, &id, draft["processedText"].as_str().unwrap())
        .await
        .assert_status(200);
    id
}

async fn mask_state(app: &TestApp, id: &str) -> MaskState {
    app.storage()
        .get_letter(id)
        .await
        .unwrap()
        .unwrap()
        .mask_state
}

fn alerts(rx: &mut tokio::sync::broadcast::Receiver<HzEvent>) -> Vec<(String, Option<bool>)> {
    let mut out = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let HzEvent::ModerationAlert(alert) = event {
            assert_eq!(alert.risk_level, RiskLevel::High);
            out.push((alert.target_id, alert.masking_pending));
        }
    }
    out
}

const STUCK: &str = "막힌글이라는 말이 든 편지예요. 요즘 회사 일로 마음이 무겁고 잠을 잘 못 자요.";
const PLAIN: &str = "요즘 회사 일로 마음이 무거워요. 이야기를 들어 줄 사람이 있으면 좋겠어요.";
const CRISIS: &str =
    "하루하루가 버겁고 아무도 제 마음을 몰라요. 이제 그만 죽고 싶어요. 너무 힘들어요.";

/// A text the model fails on every time goes to the back and is tried again
/// later; the letters behind it, a crisis first of all, are masked at once.
#[tokio::test]
async fn one_text_the_model_cannot_mask_never_stops_the_others() {
    let mock = MockServer::start().await;
    for app in apps(&mock).await {
        mock.reset().await;
        mount_503(&mock).await;
        let writer = app.onboard().await;
        let mut stuck = Vec::new();
        for n in 0..3 {
            stuck.push(sent(&app, &writer, &format!("{n}번째 {STUCK}")).await);
            app.advance(chrono::Duration::seconds(1));
        }
        let plain = sent(&app, &writer, PLAIN).await;
        app.advance(chrono::Duration::seconds(1));
        let crisis = sent(&app, &writer, CRISIS).await;

        mount_by_text(&mock, |text| {
            if text.contains("막힌글") {
                cut_off()
            } else {
                spans(&[], "NONE")
            }
        })
        .await;
        let mut events = app.state.bus.subscribe();
        let mut retries = MaskingRetries::default();
        // The crisis is the newest and still the first one done; then the three
        // oldest fail, which ends the pass: the next one follows at once.
        let first = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!((first.letters_drained, first.masking_failed), (1, 3));
        assert!(first.more && !first.aborted_model_unavailable);
        assert_eq!(mask_state(&app, &crisis).await, MaskState::Full);
        assert_eq!(alerts(&mut events), [(crisis.clone(), None)]);
        // The next pass begins with what has not failed yet.
        let second = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!((second.letters_drained, second.masking_failed), (1, 0));
        assert!(!second.more && !second.aborted_model_unavailable);
        assert_eq!(mask_state(&app, &plain).await, MaskState::Full);
        // Not tried again before its time, then once, then more rarely.
        assert_eq!(
            drain_pending_once(&app.state, &mut retries).await,
            DrainReport::default()
        );
        app.advance(chrono::Duration::seconds(31));
        let later = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!((later.letters_drained, later.masking_failed), (0, 3));
        app.advance(chrono::Duration::seconds(31));
        assert_eq!(
            drain_pending_once(&app.state, &mut retries).await,
            DrainReport::default()
        );
        // Still waiting, never shown unmasked and never dropped; masked as soon
        // as the model can.
        for id in &stuck {
            assert_eq!(mask_state(&app, id).await, MaskState::Pending);
        }
        mount_by_text(&mock, |_| spans(&[], "NONE")).await;
        app.advance(chrono::Duration::minutes(10));
        let fixed = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!((fixed.letters_drained, fixed.masking_failed), (3, 0));
        app.close().await;
    }
}

/// An outage says nothing about the texts: none loses its place by it. A text
/// that takes the model down with it does, or it would do so again each time.
#[tokio::test]
async fn an_outage_costs_no_text_its_place_and_a_text_that_causes_one_does() {
    let mock = MockServer::start().await;
    for app in apps(&mock).await {
        mock.reset().await;
        mount_503(&mock).await;
        let writer = app.onboard().await;
        let stuck = sent(&app, &writer, STUCK).await;
        app.advance(chrono::Duration::seconds(1));
        let plain = sent(&app, &writer, PLAIN).await;
        let mut retries = MaskingRetries::default();
        let down = DrainReport {
            aborted_model_unavailable: true,
            ..DrainReport::default()
        };
        // Loading, broken, answering nonsense: no text is even tried.
        for status in [503, 500, 200] {
            mount_by_text(&mock, move |_| ResponseTemplate::new(status)).await;
            for _ in 0..4 {
                assert_eq!(drain_pending_once(&app.state, &mut retries).await, down);
            }
        }

        // The first text takes the model down; somebody starts it again. Once may
        // be chance: a crisis read at that moment must not wait for the others.
        let dead = Arc::new(AtomicBool::new(false));
        let model = dead.clone();
        mount_by_text(&mock, move |text| {
            if text.contains("막힌글") {
                model.store(true, Ordering::SeqCst);
            }
            if model.load(Ordering::SeqCst) {
                ResponseTemplate::new(503)
            } else {
                spans(&[], "NONE")
            }
        })
        .await;
        assert_eq!(drain_pending_once(&app.state, &mut retries).await, down);
        dead.store(false, Ordering::SeqCst);
        let again = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!((again.letters_drained, again.masking_failed), (0, 1));
        assert!(again.aborted_model_unavailable && !again.more);
        dead.store(false, Ordering::SeqCst);
        let third = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!((third.letters_drained, third.masking_failed), (1, 0));
        assert_eq!(mask_state(&app, &plain).await, MaskState::Full);
        assert_eq!(mask_state(&app, &stuck).await, MaskState::Pending);
        app.close().await;
    }
}

/// The writer changes a draft and sends it while its old text is being masked:
/// what they sent is what is kept.
#[tokio::test]
async fn a_draft_changed_while_it_is_masked_keeps_the_change() {
    let mock = MockServer::start().await;
    for app in apps(&mock).await {
        // Too long as a whole; the parts take a while.
        mount_by_text(&mock, |text| {
            if text.chars().count() > 450 {
                cut_off()
            } else {
                spans(&[], "NONE").set_delay(std::time::Duration::from_millis(150))
            }
        })
        .await;
        let writer = app.onboard().await;
        let filler: String = (1..=30)
            .map(|day| format!("{day}일에는 회사 일이 많아서 늦게 집에 왔고 저녁도 걸렀어요. "))
            .collect();
        let old = format!("지우고 싶은 문장이에요. {filler}");
        let draft = preview(&app, &writer, &old).await;
        assert_eq!(draft["maskState"], "PENDING");
        let id = draft["id"].as_str().unwrap();
        let new = format!("새로 적은 문장이에요. {filler}");

        let mut retries = MaskingRetries::default();
        let (report, sent) = tokio::join!(drain_pending_once(&app.state, &mut retries), async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            confirm(&app, &writer, id, &new).await
        });
        sent.assert_status(200);
        assert_eq!(sent.json()["letter"]["maskState"], "PENDING");
        assert_eq!((report.letters_drained, report.masking_failed), (0, 0));
        assert_eq!(mask_state(&app, id).await, MaskState::Pending);

        let report = drain_pending_once(&app.state, &mut retries).await;
        assert_eq!(report.letters_drained, 1);
        let letter = app.storage().get_letter(id).await.unwrap().unwrap();
        assert_eq!(letter.mask_state, MaskState::Full);
        assert!(letter.processed_text.contains("새로 적은 문장"));
        assert!(!letter.processed_text.contains("지우고 싶은 문장"));
        app.close().await;
    }
}

/// Staff hear of a crisis when it is sent, not when the masking works again.
#[tokio::test]
async fn a_crisis_is_announced_while_it_waits_and_again_when_it_can_be_read() {
    let mock = MockServer::start().await;
    for app in apps(&mock).await {
        mount_by_text(&mock, |_| spans(&[], "NONE")).await;
        let (writer, responder) = (app.onboard().await, app.onboard().await);
        let anchor = sent(&app, &writer, PLAIN).await;
        approve_letter(&app, &anchor).await;
        claim(&app, &responder, &anchor).await.assert_status(200);

        mock.reset().await;
        mount_503(&mock).await;
        let mut events = app.state.bus.subscribe();
        // A draft is its writer's alone: no alert, no count.
        preview(&app, &writer, CRISIS).await;
        assert!(alerts(&mut events).is_empty());
        let letter = sent(&app, &writer, CRISIS).await;
        assert_eq!(alerts(&mut events), [(letter.clone(), Some(true))]);
        app.advance(chrono::Duration::seconds(1));
        let text = "저도 요즘 너무 힘들어서 죽고 싶어요. 그래도 편지 읽어 주셔서 고마워요.";
        let reply = app
            .post("/api/v1/replies")
            .user(&responder)
            .json(&json!({ "letterId": anchor, "rawText": text, "coachedText": text }))
            .send()
            .await;
        reply.assert_status(201);
        let reply = reply.json()["reply"]["id"].as_str().unwrap().to_owned();
        assert_eq!(alerts(&mut events), [(reply.clone(), Some(true))]);

        let dashboard = async || {
            app.get("/api/v1/admin/dashboard")
                .admin()
                .send()
                .await
                .json()
        };
        let waiting = dashboard().await;
        assert_eq!(waiting["pendingMaskingCount"], 3);
        assert_eq!(waiting["pendingMaskingCrisis"], 2, "not the draft");
        let page = format!("/api/v1/admin/letters/{letter}");
        app.get(&page).admin().send().await.assert_status(404);

        mount_by_text(&mock, |_| spans(&[], "NONE")).await;
        let report = drain_pending_once(&app.state, &mut MaskingRetries::default()).await;
        assert_eq!((report.letters_drained, report.replies_drained), (2, 1));
        assert_eq!(
            alerts(&mut events),
            [(letter.clone(), None), (reply.clone(), None)]
        );
        app.get(&page).admin().send().await.assert_status(200);
        assert_eq!(dashboard().await["pendingMaskingCrisis"], 0);
        app.close().await;
    }
}

/// A text too long for one answer is read in parts, and a name found in one part
/// is masked in all of it.
#[tokio::test]
async fn a_text_the_model_cannot_answer_for_as_a_whole_is_read_in_parts() {
    let mock = MockServer::start().await;
    for app in apps(&mock).await {
        mock.reset().await;
        mount_503(&mock).await;
        let writer = app.onboard().await;
        let filler: String = (1..=30)
            .map(|day| format!("{day}일에는 회사 일이 많아서 늦게 집에 왔고 저녁도 걸렀어요. "))
            .collect();
        let long = format!("같은 반 김가명이랑 멀어졌어요. {filler}김가명 생각이 자꾸 나요.");
        let long = sent(&app, &writer, &long).await;
        // Every word is taken for a name: too much for a whole text, and still
        // better read by staff than by nobody.
        let odd = "가나다라마바사아자차카타파하 거너더러머버서어저처커터퍼허 고노도로모보소오조초코토포호";
        let odd_id = sent(&app, &writer, odd).await;

        mount_by_text(&mock, |text| {
            if text.chars().count() > 450 {
                return cut_off();
            }
            let mut found = Vec::new();
            if text.contains("같은 반 김가명") {
                found.push(("김가명", "PERSON"));
            }
            for word in odd.split(' ') {
                if text.contains(word) {
                    found.push((word, "PERSON"));
                }
            }
            spans(&found, "NONE")
        })
        .await;
        let report = drain_pending_once(&app.state, &mut MaskingRetries::default()).await;
        assert_eq!((report.letters_drained, report.masking_failed), (2, 0));
        let letter = app.storage().get_letter(&long).await.unwrap().unwrap();
        assert_eq!(letter.mask_state, MaskState::Full);
        for text in [&letter.raw_text, &letter.processed_text] {
            assert!(!text.contains("김가명"), "{text}");
            assert_eq!(text.matches("[이름]").count(), 2, "{text}");
            assert_eq!(text.matches("회사 일이 많아서").count(), 30);
        }
        let letter = app.storage().get_letter(&odd_id).await.unwrap().unwrap();
        assert_eq!(letter.mask_state, MaskState::Full);
        assert!(letter.processed_text.contains("[이름]"));
        app.close().await;
    }
}
