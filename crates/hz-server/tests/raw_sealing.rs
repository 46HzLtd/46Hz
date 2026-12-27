//! End-to-end verification of P2 raw-text sealing (`46hz-raw-v1`), Stage 1
//! local PII masking, external AI gating, disclosure bundle (`46hz-bundle-v2`)
//! and sealed copy (`46hz-copy-v4`) propagation, zero-PII logging, and
//! `hz-server seal-existing`.
//!
//! Runs on the embedded SQLite engine and, when `HZ_TEST_DATABASE_URL` is set,
//! on PostgreSQL.

mod flow;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use base64::Engine as _;
use flow::*;
use hz_ai::pii_local::{LocalPiiClient, LocalPiiConfig};
use hz_core::compliance::{BUNDLE_FORMAT, DisclosureBundle};
use hz_core::crypto::sha256_hex;
use hz_core::{DisclosureGround, RawSealState, ReplyStatus, StaffRole};
use hz_seal::bundle::check_bundle;
use hz_seal::{
    OriginKind, SEALED_COPY_FORMAT, SEALED_RAW_FORMAT, SealKeys, SealSigner, SealedCopy, SealedRaw,
    SignerKey, verify_unwrapped_copy, verify_unwrapped_raw,
};
use hz_server::origin::OriginSeal;
use hz_server::seal_existing_cli::seal_existing_with;
use hz_server::testing::TestApp;
use hz_storage::{
    ConfirmDraft, ModerateReply, NewComment, NewDraft, NewOriginRecord, RawSealData, SubmitReply,
};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Keys {
    seal: Arc<OriginSeal>,
    recipient: TestRepresentativeKey,
    signer_public: String,
}

fn keys() -> Keys {
    let recipient = representative_key("46Hz representative (raw-seal test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let generated = SealSigner::generate("raw-seal-test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Keys {
        seal: Arc::new(OriginSeal::new(seal_keys, signer).unwrap()),
        recipient,
        signer_public: generated.public_armored,
    }
}

fn open_raw(sealed: &str, keys: &Keys) -> SealedRaw {
    assert_post_quantum(sealed);
    let inner = decrypt_v4_inner(sealed, &keys.recipient);
    let signer = SignerKey::from_armored(&keys.signer_public).unwrap();
    verify_unwrapped_raw(&inner, &signer)
        .expect("signed by the server key")
        .raw
}

fn open_copy(sealed: &str, keys: &Keys) -> SealedCopy {
    assert_post_quantum(sealed);
    let inner = decrypt_v4_inner(sealed, &keys.recipient);
    let signer = SignerKey::from_armored(&keys.signer_public).unwrap();
    verify_unwrapped_copy(&inner, &signer)
        .expect("signed by the server key")
        .copy
}

/// Captures tracing log lines inside a test scope so we can assert no raw PII
/// leaks into server logs.
#[derive(Clone, Default)]
struct LogSink(Arc<Mutex<Vec<u8>>>);

impl LogSink {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogSink {
    type Writer = LogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LogWriter(self.0.clone())
    }
}

async fn mock_local_pii_server() -> MockServer {
    let server = MockServer::start().await;
    // Returns deterministic synthetic spans for our test identifiers.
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
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn raw_text_is_sealed_and_masked_across_letter_reply_comment_bundle_and_copy() {
    let mock = mock_local_pii_server().await;
    let pii_cfg = LocalPiiConfig::for_endpoint(mock.uri(), "test-local-pii");
    let pii_client = Arc::new(LocalPiiClient::new(pii_cfg).unwrap());
    let keys = keys();

    let forbidden = [
        "김가명",
        "박다른",
        "푸른고",
        "솔빛동",
        "010-5555-6666",
        "010-7777-8888",
        "secret.writer@example.invalid",
    ];
    let assert_no_pii = |haystack: &str, label: &str| {
        for needle in forbidden {
            assert!(
                !haystack.contains(needle),
                "{label} leaked PII `{needle}`: {haystack}"
            );
        }
    };

    for app in
        TestApp::engines_with(|b| b.seal(keys.seal.clone()).local_pii(pii_client.clone())).await
    {
        let sink = LogSink::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(sink.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let rep = app
            .create_staff("rep.raw", StaffRole::Admin, "amber river candle")
            .await;
        let rep = app
            .storage()
            .set_staff_representative(&rep.id, true, app.now())
            .await
            .unwrap();
        let rep_token = app.token_for(&rep).await;

        // 1. Preview letter containing synthetic PII (name, school, place, phone, email).
        let raw_letter = "안녕하세요, 저는 솔빛동에 살고 푸른고에 다니는 김가명이에요. 오늘 너무 외롭고 힘들어서 010-5555-6666 이나 secret.writer@example.invalid 로 연락하고 싶어요.";
        let preview_res = app
            .post("/api/v1/letters/preview")
            .user(&writer)
            .json(&json!({ "rawText": raw_letter, "language": "ko_KR" }))
            .send()
            .await;
        preview_res.assert_status(201);
        let draft = preview_res.json();
        let letter_id = draft["id"].as_str().unwrap().to_owned();
        assert_no_pii(&preview_res.text(), "preview response");
        assert!(
            app.fake_ai
                .letter_texts()
                .iter()
                .all(|t| forbidden.iter().all(|f| !t.contains(f))),
            "external AI must receive masked text only"
        );

        // 2. Confirm with an edited body containing a second synthetic name and phone.
        let edited_letter = format!(
            "{} 그리고 박다른 친구에게도 010-7777-8888 로 말하지 못했어요.",
            draft["processedText"].as_str().unwrap()
        );
        let confirm_res = confirm(&app, &writer, &letter_id, &edited_letter).await;
        confirm_res.assert_status(200);
        assert_eq!(confirm_res.json()["reprocessed"], true);
        assert_no_pii(&confirm_res.text(), "confirm response");

        // Approve letter so peer can reply and comment.
        approve_letter(&app, &letter_id).await;

        // Author view and admin view both show masked text only.
        let author_res = app
            .get(&format!("/api/v1/letters/{letter_id}"))
            .user(&writer)
            .send()
            .await;
        author_res.assert_status(200);
        assert_no_pii(&author_res.text(), "author letter detail");

        let admin_letter_res = app
            .get(&format!("/api/v1/admin/letters/{letter_id}"))
            .admin()
            .send()
            .await;
        admin_letter_res.assert_status(200);
        assert_no_pii(&admin_letter_res.text(), "admin letter detail");

        // 3. Peer submits reply containing personal phone + name AND crisis hotline numbers.
        claim(&app, &responder, &letter_id).await.assert_status(200);
        let raw_reply = "김가명 님, 오늘 많이 버거웠겠어요. 제 번호 010-5555-6666 은 지워지겠지만 너무 힘들면 109 나 1577-0199 에 꼭 연락해 보세요.";
        let reply_res = app
            .post("/api/v1/replies")
            .user(&responder)
            .json(&json!({
                "letterId": letter_id,
                "rawText": raw_reply,
                "coachedText": raw_reply,
            }))
            .send()
            .await;
        reply_res.assert_status(201);
        let reply_body = reply_res.json();
        let reply_id = reply_body["reply"]["id"].as_str().unwrap().to_owned();
        let reply_delivered = reply_body["reply"]["coachedText"].as_str().unwrap();
        assert_no_pii(&reply_res.text(), "reply submit response");
        assert!(
            reply_delivered.contains("109") && reply_delivered.contains("1577-0199"),
            "crisis hotline numbers must be preserved in replies: {reply_delivered}"
        );
        approve_reply(&app, &reply_id).await;

        let admin_reply_res = app
            .get(&format!("/api/v1/admin/replies/{reply_id}"))
            .admin()
            .send()
            .await;
        admin_reply_res.assert_status(200);
        assert_no_pii(&admin_reply_res.text(), "admin reply detail");

        // 4. Author posts a passage comment with synthetic PII.
        let raw_comment = "박다른 이야기처럼 솔빛동 생각이 나서 공감했어요.";
        let raw_selected = "김가명 구절";
        let comment_res = app
            .post(&format!("/api/v1/letters/{letter_id}/comments"))
            .user(&writer)
            .json(&json!({
                "selectedText": raw_selected,
                "content": raw_comment,
            }))
            .send()
            .await;
        comment_res.assert_status(201);
        let comment_id = comment_res.json()["id"].as_str().unwrap().to_owned();
        assert_no_pii(&comment_res.text(), "comment response");

        // 5. DB readable columns contain zero PII, while disclosure bundle v2 carries
        //    all `46hz-raw-v1` seals verbatim and opens back to exact original text.
        let stored_letter = app.storage().get_letter(&letter_id).await.unwrap().unwrap();
        assert_no_pii(&stored_letter.raw_text, "DB letters.raw_text");
        assert_no_pii(&stored_letter.processed_text, "DB letters.processed_text");
        let stored_reply = app.storage().get_reply(&reply_id).await.unwrap().unwrap();
        assert_no_pii(&stored_reply.raw_text, "DB replies.raw_text");
        assert_no_pii(&stored_reply.coached_text, "DB replies.coached_text");
        let stored_detail = app
            .storage()
            .letter_detail(&letter_id, &writer.id, app.now())
            .await
            .unwrap()
            .unwrap();
        let stored_comment = stored_detail
            .comments
            .iter()
            .find(|c| c.id == comment_id)
            .expect("comment stored");
        assert_no_pii(&stored_comment.content, "DB letter_comments.content");
        assert_no_pii(
            &stored_comment.selected_text,
            "DB letter_comments.selected_text",
        );

        // Export a `46hz-bundle-v2` provision for letter + reply + comment.
        let provision_res = app
            .post("/api/v1/admin/requests/provisions")
            .staff(&rep_token)
            .json(&json!({
                "ground": DisclosureGround::Warrant.as_str(),
                "agency": "Test Court",
                "documentNumber": "2026-RAW-1",
                "requestSha256": sha256_hex("scan-raw-1"),
                "targets": [
                    { "targetType": "LETTER", "targetId": letter_id, "origin": true, "text": true },
                    { "targetType": "REPLY", "targetId": reply_id, "origin": true, "text": true },
                    { "targetType": "COMMENT", "targetId": comment_id, "origin": true, "text": true }
                ],
                "secrecy": false
            }))
            .send()
            .await;
        provision_res.assert_status(201);
        let bundle_b64 = provision_res.json()["bundleBase64"]
            .as_str()
            .unwrap()
            .to_owned();
        let bundle_bytes = base64::engine::general_purpose::STANDARD
            .decode(&bundle_b64)
            .unwrap();
        let bundle = DisclosureBundle::from_bytes(&bundle_bytes).unwrap();
        assert_eq!(bundle.format, BUNDLE_FORMAT);
        assert_eq!(bundle.format, "46hz-bundle-v2");
        let signer_pub = SignerKey::from_armored(&keys.signer_public).unwrap();
        let checked = check_bundle(&bundle_bytes, &signer_pub).unwrap();
        assert_eq!(checked.signer_fingerprint, keys.seal.signer_fingerprint());

        // Find and open the letter, reply and comment `46hz-raw-v1` seals from the bundle.
        let letter_item = checked
            .manifest
            .items
            .iter()
            .find(|e| e.kind == hz_core::DisclosureItemKind::Text && e.target_id == letter_id)
            .expect("letter text item");
        let letter_raw = open_raw(bundle.raw_sealed(&letter_item.item_id).unwrap(), &keys);
        assert_eq!(letter_raw.format, SEALED_RAW_FORMAT);
        assert_eq!(letter_raw.binding.kind, OriginKind::Letter);
        assert_eq!(letter_raw.binding.target_id, letter_id);
        assert_eq!(letter_raw.text, raw_letter);
        let letter_edit = open_raw(bundle.edit_sealed(&letter_item.item_id).unwrap(), &keys);
        assert_eq!(letter_edit.text, edited_letter);

        let reply_item = checked
            .manifest
            .items
            .iter()
            .find(|e| e.kind == hz_core::DisclosureItemKind::Text && e.target_id == reply_id)
            .expect("reply text item");
        let reply_raw = open_raw(bundle.raw_sealed(&reply_item.item_id).unwrap(), &keys);
        assert_eq!(reply_raw.binding.kind, OriginKind::Reply);
        assert_eq!(reply_raw.binding.target_id, reply_id);
        assert_eq!(reply_raw.text, raw_reply);
        assert_eq!(reply_raw.processed_text.as_deref(), Some(raw_reply));

        let comment_item = checked
            .manifest
            .items
            .iter()
            .find(|e| e.kind == hz_core::DisclosureItemKind::Text && e.target_id == comment_id)
            .expect("comment text item");
        let comment_raw = open_raw(bundle.raw_sealed(&comment_item.item_id).unwrap(), &keys);
        assert_eq!(comment_raw.binding.kind, OriginKind::Comment);
        assert_eq!(comment_raw.binding.target_id, comment_id);
        assert_eq!(comment_raw.text, raw_comment);
        assert_eq!(comment_raw.selected_text.as_deref(), Some(raw_selected));

        // 6. Escalate letter via rejected reply and delete -> `46hz-copy-v4` carries
        //    the receipt-time `raw_sealed` and `edit_sealed` verbatim.
        app.storage()
            .moderate_reply(
                ModerateReply {
                    reply_id: reply_id.clone(),
                    status: ReplyStatus::Rejected,
                    risk_level: None,
                    reason: None,
                    actor: hz_storage::testing::test_actor(StaffRole::Admin),
                },
                app.now(),
                0,
            )
            .await
            .unwrap();
        app.delete(&format!("/api/v1/letters/{letter_id}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        let items = app
            .storage()
            .list_sealed_items_for_letter(&letter_id)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        let copy = open_copy(&items[0].sealed, &keys);
        assert_eq!(copy.format, SEALED_COPY_FORMAT);
        assert_eq!(copy.format, "46hz-copy-v4");
        assert_no_pii(&copy.raw_text, "sealed copy clear raw_text");
        assert_eq!(
            copy.raw_sealed.as_deref(),
            bundle.raw_sealed(&letter_item.item_id)
        );
        assert_eq!(
            copy.edit_sealed.as_deref(),
            bundle.edit_sealed(&letter_item.item_id)
        );
        assert_eq!(items[0].raw_sealed, copy.raw_sealed);

        // 7. Zero PII reached the tracing logs.
        assert_no_pii(&sink.text(), "server tracing logs");

        app.close().await;
    }
}

#[tokio::test]
async fn local_pii_failure_or_required_off_blocks_external_ai_and_holds_sensitive() {
    // Subtest A: local PII server returns 503 -> 0 external AI calls, SENSITIVE hold.
    let broken = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&broken)
        .await;
    let client = Arc::new(
        LocalPiiClient::new(LocalPiiConfig::for_endpoint(broken.uri(), "broken")).unwrap(),
    );
    let app = TestApp::builder().local_pii(client).build().await;
    let writer = app.onboard().await;
    let peer = app.onboard().await;

    let res = app
        .post("/api/v1/letters/preview")
        .user(&writer)
        .json(&json!({ "rawText": format!("{LETTER} 010-1234-5678"), "language": "en_US" }))
        .send()
        .await;
    res.assert_status(201);
    let draft = res.json();
    assert_eq!(
        app.fake_ai.calls(),
        0,
        "external AI must receive 0 calls when local PII fails"
    );
    assert_eq!(draft["riskLevel"], "SENSITIVE");
    assert_eq!(draft["analysis"]["aiMode"], "OFFLINE_FALLBACK");
    assert_eq!(draft["analysis"]["risk"]["peerSafe"], false);
    assert!(
        !draft["rawText"].as_str().unwrap().contains("010-1234-5678"),
        "rule fallback still masks structured PII"
    );

    // Edited confirm while local PII is failing: still 0 external AI calls, stays SENSITIVE.
    let letter_id = draft["id"].as_str().unwrap().to_owned();
    let edited = format!(
        "{} edited 010-9999-8888",
        draft["processedText"].as_str().unwrap()
    );
    let confirm_res = confirm(&app, &writer, &letter_id, &edited).await;
    confirm_res.assert_status(200);
    assert_eq!(app.fake_ai.calls(), 0);
    assert_eq!(confirm_res.json()["letter"]["riskLevel"], "SENSITIVE");
    assert_eq!(confirm_res.json()["letter"]["maskState"], "PENDING");

    // Staff cannot moderate or approve a letter while local masking is PENDING.
    let pending_mod = app
        .storage()
        .moderate_letter(
            hz_storage::ModerateLetter {
                letter_id: letter_id.clone(),
                status: hz_core::LetterStatus::Approved,
                risk_level: hz_core::RiskLevel::Normal,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Moderator),
            },
            app.now(),
            0,
        )
        .await;
    assert!(matches!(
        pending_mod,
        Err(hz_storage::StorageError::NotFound)
    ));

    // Seed a pre-outage already-masked letter so peer can test coach + reply submit
    // while local PII is failing.
    let pre_outage = app
        .storage()
        .create_draft(
            NewDraft {
                letter_id: None,
                author_id: writer.id.clone(),
                raw_text: LETTER.to_owned(),
                processed_text: LETTER.to_owned(),
                emotion_tags: Vec::new(),
                situation_tags: Vec::new(),
                desired_reply_type: hz_core::ReplyType::Comfort,
                risk_level: hz_core::RiskLevel::Normal,
                language: "en_US".to_owned(),
                max_replies: 7,
                raw_seal: RawSealData::default(),
                mask_state: hz_core::MaskState::Full,
                pending_text: None,
            },
            app.now(),
        )
        .await
        .unwrap();
    app.storage()
        .confirm_draft(
            ConfirmDraft {
                author_id: writer.id.clone(),
                letter_id: pre_outage.id.clone(),
                raw_text: None,
                processed_text: LETTER.to_owned(),
                risk_level: hz_core::RiskLevel::Normal,
                origin: NewOriginRecord {
                    id: hz_core::new_id(),
                    user_id: writer.id.clone(),
                    collected_at: app.now(),
                    client: hz_storage::SessionClient::Web,
                    os_family: None,
                    seal_state: hz_core::SealState::NoKey,
                    sealed: None,
                    seal_signer: None,
                    seal_recipients: Vec::new(),
                    content_sha256: sha256_hex(LETTER),
                },
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            app.now(),
        )
        .await
        .unwrap();
    approve_letter(&app, &pre_outage.id).await;
    claim(&app, &peer, &pre_outage.id).await.assert_status(200);

    let coach_res = app
        .post("/api/v1/replies/coach")
        .user(&peer)
        .json(&json!({ "letterId": pre_outage.id, "replyText": REPLY }))
        .send()
        .await;
    coach_res.assert_status(200);
    assert_eq!(coach_res.json()["aiMode"], "OFFLINE_FALLBACK");
    assert_eq!(app.fake_ai.calls(), 0);

    let submit_res = app
        .post("/api/v1/replies")
        .user(&peer)
        .json(&json!({ "letterId": pre_outage.id, "rawText": REPLY, "coachedText": REPLY }))
        .send()
        .await;
    submit_res.assert_status(201);
    assert_eq!(submit_res.json()["reply"]["riskLevel"], "SENSITIVE");
    assert_eq!(submit_res.json()["reply"]["maskState"], "PENDING");
    assert_eq!(app.fake_ai.calls(), 0);

    // Writing sparks also sends 0 calls to external AI when local PII fails.
    let sparks_res = app
        .post("/api/v1/ai/writing-sparks")
        .user(&writer)
        .json(&json!({ "mood": "tired", "seedText": "long day" }))
        .send()
        .await;
    sparks_res.assert_status(200);
    assert_eq!(sparks_res.json()["aiMode"], "OFFLINE_FALLBACK");
    assert_eq!(sparks_res.json()["sparks"], json!([]));
    assert_eq!(app.fake_ai.calls(), 0);
    app.close().await;

    // Subtest B: HZ_AI_PII_REQUIRED=true with HZ_AI_PII_ENABLED=false -> 0 external AI calls.
    let required_app = TestApp::builder()
        .config(|c| {
            c.local_pii.enabled = false;
            c.local_pii.required = true;
        })
        .build()
        .await;
    let user = required_app.onboard().await;
    let res = required_app
        .post("/api/v1/letters/preview")
        .user(&user)
        .json(&json!({ "rawText": LETTER }))
        .send()
        .await;
    res.assert_status(201);
    assert_eq!(res.json()["riskLevel"], "SENSITIVE");
    assert_eq!(res.json()["analysis"]["aiMode"], "OFFLINE_FALLBACK");
    assert_eq!(required_app.fake_ai.calls(), 0);
    required_app.close().await;
}

#[tokio::test]
async fn seal_existing_upgrades_unsealed_rows_and_preserves_counselor_replies() {
    let keys = keys();
    for app in TestApp::engines().await {
        let author = app.onboard().await;
        let peer = app.onboard().await;
        let minor = app.onboard_minor().await;

        // Seed pre-upgrade unsealed rows directly via storage (simulating pre-v18 plaintext).
        let raw_letter = "옛 원문입니다. 연락처 010-1111-2222 와 해솔중학교를 적었어요.";
        let draft = app
            .storage()
            .create_draft(
                NewDraft {
                    letter_id: None,
                    author_id: author.id.clone(),
                    raw_text: raw_letter.to_owned(),
                    processed_text: raw_letter.to_owned(),
                    emotion_tags: Vec::new(),
                    situation_tags: Vec::new(),
                    desired_reply_type: hz_core::ReplyType::Comfort,
                    risk_level: hz_core::RiskLevel::Normal,
                    language: "ko_KR".to_owned(),
                    max_replies: 7,
                    raw_seal: RawSealData::default(),
                    mask_state: hz_core::MaskState::Full,
                    pending_text: None,
                },
                app.now(),
            )
            .await
            .unwrap();
        app.storage()
            .confirm_draft(
                ConfirmDraft {
                    author_id: author.id.clone(),
                    letter_id: draft.id.clone(),
                    processed_text: raw_letter.to_owned(),
                    risk_level: hz_core::RiskLevel::Normal,
                    origin: NewOriginRecord {
                        id: hz_core::new_id(),
                        user_id: author.id.clone(),
                        collected_at: app.now(),
                        client: hz_storage::SessionClient::Web,
                        os_family: None,
                        seal_state: hz_core::SealState::NoKey,
                        sealed: None,
                        seal_signer: None,
                        seal_recipients: Vec::new(),
                        content_sha256: sha256_hex(raw_letter),
                    },
                    edit_sealed: None,
                    raw_text: None,
                    mask_state: None,
                    pending_text: None,
                },
                app.now(),
            )
            .await
            .unwrap();
        approve_letter(&app, &draft.id).await;
        claim(&app, &peer, &draft.id).await.assert_status(200);

        let raw_reply = "옛 답장 원문 010-3333-4444 힘들면 109 에 전화하세요.";
        let peer_reply = app
            .storage()
            .submit_reply(
                SubmitReply {
                    reply_id: hz_core::new_id(),
                    letter_id: draft.id.clone(),
                    responder_id: peer.id.clone(),
                    raw_text: raw_reply.to_owned(),
                    coached_text: raw_reply.to_owned(),
                    risk_level: hz_core::RiskLevel::Normal,
                    origin: NewOriginRecord {
                        id: hz_core::new_id(),
                        user_id: peer.id.clone(),
                        collected_at: app.now(),
                        client: hz_storage::SessionClient::Web,
                        os_family: None,
                        seal_state: hz_core::SealState::NoKey,
                        sealed: None,
                        seal_signer: None,
                        seal_recipients: Vec::new(),
                        content_sha256: sha256_hex(raw_reply),
                    },
                    raw_seal: RawSealData::default(),
                    mask_state: hz_core::MaskState::Full,
                    pending_text: None,
                },
                app.now(),
                15,
            )
            .await
            .unwrap();

        let raw_comment = "옛 댓글 010-4444-5555";
        let comment = app
            .storage()
            .add_comment(
                NewComment {
                    comment_id: hz_core::new_id(),
                    letter_id: draft.id.clone(),
                    author_id: author.id.clone(),
                    selected_text: "해솔중학교 구절".to_owned(),
                    content: raw_comment.to_owned(),
                    max_per_user: 5,
                    origin: NewOriginRecord {
                        id: hz_core::new_id(),
                        user_id: author.id.clone(),
                        collected_at: app.now(),
                        client: hz_storage::SessionClient::Web,
                        os_family: None,
                        seal_state: hz_core::SealState::NoKey,
                        sealed: None,
                        seal_signer: None,
                        seal_recipients: Vec::new(),
                        content_sha256: sha256_hex(raw_comment),
                    },
                    raw_seal: RawSealData::default(),
                    mask_state: hz_core::MaskState::Full,
                    pending_text: None,
                },
                app.now(),
            )
            .await
            .unwrap();

        // Also seed a counselor letter + counselor reply (without seal keys -> NO_KEY).
        let minor_draft = preview(&app, &minor, LETTER).await;
        let minor_id = minor_draft["id"].as_str().unwrap().to_owned();
        confirm(
            &app,
            &minor,
            &minor_id,
            minor_draft["processedText"].as_str().unwrap(),
        )
        .await
        .assert_status(200);
        let counselor_text =
            "안녕하세요 상담사입니다. 도움이 필요하면 010-8888-9999 대신 1388 로 편히 연락 주세요.";
        let counsel_res = app
            .post("/api/v1/admin/counsel/replies")
            .moderator()
            .json(&json!({ "letterId": minor_id, "text": counselor_text }))
            .send()
            .await;
        counsel_res.assert_status(201);
        let counselor_reply_id = counsel_res.json()["reply"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let before = app.storage().count_unsealed_raw().await.unwrap();
        assert_eq!(before.letters, 2);
        assert_eq!(before.replies, 2);
        assert_eq!(before.comments, 1);

        // Run seal-existing (with VACUUM / VACUUM FULL).
        let report = seal_existing_with(
            app.state.storage.clone(),
            &keys.seal,
            None,
            false,
            false,
            app.now(),
        )
        .await
        .unwrap();
        assert_eq!(report.letters, 2);
        assert_eq!(report.replies, 2);
        assert_eq!(report.comments, 1);
        assert!(report.vacuumed);
        assert_eq!(app.storage().count_unsealed_raw().await.unwrap().total(), 0);

        // Peer rows are masked (hotline 109 kept); counselor reply text is untouched!
        let updated_letter = app.storage().get_letter(&draft.id).await.unwrap().unwrap();
        assert!(!updated_letter.raw_text.contains("010-1111-2222"));
        assert!(!updated_letter.raw_text.contains("해솔중학교"));
        let updated_reply = app
            .storage()
            .get_reply(&peer_reply.id)
            .await
            .unwrap()
            .unwrap();
        assert!(!updated_reply.raw_text.contains("010-3333-4444"));
        assert!(updated_reply.raw_text.contains("109"));
        let detail_after = app
            .storage()
            .letter_detail(&draft.id, &author.id, app.now())
            .await
            .unwrap()
            .unwrap();
        let updated_comment = detail_after
            .comments
            .iter()
            .find(|c| c.id == comment.id)
            .expect("updated comment");
        assert!(!updated_comment.content.contains("010-4444-5555"));
        assert!(!updated_comment.selected_text.contains("해솔중학교"));
        let updated_counselor_reply = app
            .storage()
            .get_reply(&counselor_reply_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            updated_counselor_reply.raw_text, counselor_text,
            "counselor reply text stays untouched as written"
        );
        assert_eq!(updated_counselor_reply.coached_text, counselor_text);

        // Re-running is idempotent (0 rows, no vacuum needed).
        let rerun = seal_existing_with(
            app.state.storage.clone(),
            &keys.seal,
            None,
            false,
            false,
            app.now(),
        )
        .await
        .unwrap();
        assert_eq!(rerun.total(), 0);
        assert!(!rerun.vacuumed);

        let _ = RawSealState::Sealed;
        app.close().await;
    }
}
