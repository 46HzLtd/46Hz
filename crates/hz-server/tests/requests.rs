//! Requests from authorities (compliance P9): the representative's routes
//! (`/api/v1/admin/requests/*`), the bundle a provision leaves the server in,
//! the disclosure register, "my records", and the console commands
//! (`hz-server verify-register`, `hz-server compliance report`).
//!
//! What these tests hold the server to:
//! - only the representative's account passes; a moderator and every other
//!   admin get `403`, and the mark counts (or stops counting) at once;
//! - a preservation request opens nothing, stops the scheduled deletion of
//!   what it names and changes no answer a user gets;
//! - a provision carries exactly the named items, every one sealed, with a
//!   manifest the server signed, and is registered in the same step;
//! - an emergency provision may carry the text too, sealed like any other;
//! - the person sees a provision in "my records" only from its notice date
//!   and never under a secrecy flag.
//!
//! To check what a bundle holds, the tests open a text item with a throwaway
//! post-quantum representative key generated here. The server never holds such a key and
//! has no code that opens a seal. That the database refuses direct changes to
//! the register is tested where the triggers live (`hz-storage`,
//! `tests/disclosure.rs`).

mod flow;

use std::sync::Arc;
use std::time::SystemTime;

use axum::http::Method;
use base64::Engine as _;
use chrono::Duration;
use flow::*;
use hz_core::compliance::{DisclosureBundle, REGISTER_GENESIS_HASH};
use hz_core::crypto::sha256_hex;
use hz_core::{
    AccessLogOutcome, DisclosureGround, DisclosureItemKind, LetterStatus, OriginTargetType,
    RiskLevel, StaffRole,
};
use hz_seal::{OriginKind, SealKeys, SealSigner, SealedText, SignerKey, verify_unwrapped_text};
use hz_server::api::rfc3339;
use hz_server::compliance_cli::{self, ComplianceArgs, ComplianceCommand};
use hz_server::origin::OriginSeal;
use hz_server::testing::{TestApp, TestResponse, TestUser};
use hz_storage::{ModerateLetter, OriginRecord, StaffAccessLogQuery, StaffAccount};
use serde_json::{Value, json};

/// A second letter text (≥ 40 UTF-16 units), so two letters differ.
const OTHER_LETTER: &str =
    "Some evenings feel very long and I am anxious about tomorrow, though nothing is wrong.";

struct Keys {
    seal: Arc<OriginSeal>,
    recipient: TestRepresentativeKey,
    recipient_fingerprint: String,
    signer_public: String,
}

/// A pure post-quantum v4 representative key and a fresh ML-DSA-87 server signing key.
fn keys() -> Keys {
    let recipient = representative_key("46Hz representative (test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let recipient_fingerprint = seal_keys.recipients().next().unwrap().fingerprint.clone();
    let generated = SealSigner::generate("test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Keys {
        seal: Arc::new(OriginSeal::new(seal_keys, signer).unwrap()),
        recipient,
        recipient_fingerprint,
        signer_public: generated.public_armored,
    }
}

/// Opens a text item with the test key and checks the server ML-DSA-87 signature.
fn open_text(sealed: &str, keys: &Keys) -> SealedText {
    assert_post_quantum(sealed);
    let inner = decrypt_v4_inner(sealed, &keys.recipient);
    let signer = SignerKey::from_armored(&keys.signer_public).unwrap();
    verify_unwrapped_text(&inner, &signer)
        .expect("signed by the server key")
        .text
}

/// A 64-digit SHA-256, as the representative would compute of a scan.
fn sha(seed: &str) -> String {
    sha256_hex(seed)
}

/// An ADMIN account marked as the representative's from the "console", and
/// a staff token for it.
async fn representative(app: &TestApp) -> (StaffAccount, String) {
    let account = app
        .create_staff("lead", StaffRole::Admin, "amber falcon window")
        .await;
    let account = app
        .storage()
        .set_staff_representative(&account.id, true, app.now())
        .await
        .unwrap();
    assert!(account.is_representative && account.may_receive_requests());
    let token = app.token_for(&account).await;
    (account, token)
}

async fn send(
    app: &TestApp,
    method: Method,
    path: &str,
    body: Option<&Value>,
    token: Option<&str>,
) -> TestResponse {
    let mut request = app.request(method, path).ip(&app.next_ip());
    if let Some(body) = body {
        request = request.json(body);
    }
    if let Some(token) = token {
        request = request.staff(token);
    }
    request.send().await
}

async fn post(app: &TestApp, token: &str, path: &str, body: Value) -> TestResponse {
    send(app, Method::POST, path, Some(&body), Some(token)).await
}

async fn get(app: &TestApp, token: &str, path: &str) -> TestResponse {
    send(app, Method::GET, path, None, Some(token)).await
}

async fn put(app: &TestApp, token: &str, path: &str, body: Value) -> TestResponse {
    send(app, Method::PUT, path, Some(&body), Some(token)).await
}

async fn the_record(app: &TestApp, kind: OriginTargetType, id: &str) -> OriginRecord {
    let mut list = app.storage().list_origin_records(kind, id).await.unwrap();
    assert_eq!(list.len(), 1, "exactly one origin record: {list:?}");
    list.remove(0)
}

async fn register_kinds(app: &TestApp, token: &str) -> Vec<String> {
    let res = get(app, token, "/api/v1/admin/requests/register").await;
    res.assert_status(200);
    let body = res.json();
    assert_eq!(body["verification"]["ok"], true, "{body}");
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["kind"].as_str().unwrap().to_owned())
        .collect()
}

async fn my_provisions(app: &TestApp, user: &TestUser) -> Value {
    get_json(app, user, "/api/v1/session/records").await["provisions"].clone()
}

/// Every route of the requests screen, with a body where one is read.
fn request_routes() -> Vec<(Method, &'static str, Option<Value>, u16)> {
    vec![
        (Method::GET, "/api/v1/admin/requests", None, 200),
        (
            Method::POST,
            "/api/v1/admin/requests/holds",
            Some(json!({})),
            422,
        ),
        (
            Method::POST,
            "/api/v1/admin/requests/own-records",
            Some(json!({})),
            422,
        ),
        (
            Method::POST,
            "/api/v1/admin/requests/holds/none/extend",
            None,
            404,
        ),
        (
            Method::POST,
            "/api/v1/admin/requests/holds/none/release",
            None,
            404,
        ),
        (
            Method::POST,
            "/api/v1/admin/requests/provisions",
            Some(json!({})),
            422,
        ),
        (
            Method::GET,
            "/api/v1/admin/requests/provisions/none",
            None,
            404,
        ),
        (
            Method::POST,
            "/api/v1/admin/requests/provisions/none/receipt",
            Some(json!({})),
            422,
        ),
        (
            Method::PUT,
            "/api/v1/admin/requests/provisions/none/notice",
            Some(json!({})),
            422,
        ),
        (Method::GET, "/api/v1/admin/requests/register", None, 200),
        (
            Method::GET,
            "/api/v1/admin/requests/report?from=2026-01-01T00:00:00Z&to=2026-07-01T00:00:00Z",
            None,
            200,
        ),
    ]
}

#[tokio::test]
async fn only_the_representative_reaches_the_requests_routes() {
    for app in TestApp::engines().await {
        let (account, representative_token) = representative(&app).await;
        let other_admin = app
            .create_staff("second", StaffRole::Admin, "river stone lantern")
            .await;
        let refused = [
            ("moderator", app.moderator_token()),
            ("development admin", app.admin_token()),
            ("another admin", app.token_for(&other_admin).await),
        ];
        for (method, path, body, expected) in request_routes() {
            // Nobody signed in.
            send(&app, method.clone(), path, body.as_ref(), None)
                .await
                .assert_error(401, "UNAUTHENTICATED");
            // A moderator and every admin but the representative: refused
            // before the body or the database is looked at.
            for (who, token) in &refused {
                let res = send(
                    &app,
                    method.clone(),
                    path,
                    body.as_ref(),
                    Some(token.as_str()),
                )
                .await;
                assert_eq!(res.status.as_u16(), 403, "{who} on {method} {path}");
                assert_eq!(res.error_code().as_deref(), Some("FORBIDDEN"));
            }
            // The representative passes the guard.
            let res = send(
                &app,
                method.clone(),
                path,
                body.as_ref(),
                Some(representative_token.as_str()),
            )
            .await;
            assert_eq!(
                res.status.as_u16(),
                expected,
                "representative on {method} {path}: {}",
                res.text()
            );
        }
        // The hand-written register notes are gone with the monthly disc
        // (schema 17): the route answers 404 to everyone.
        let res = post(
            &app,
            &representative_token,
            "/api/v1/admin/requests/register/notes",
            json!({ "kind": "MANIFEST" }),
        )
        .await;
        assert_eq!(res.status.as_u16(), 404, "{}", res.text());

        // A refused call is recorded with who tried and what it aimed at.
        post(
            &app,
            &app.admin_token(),
            "/api/v1/admin/requests/provisions",
            json!({}),
        )
        .await
        .assert_status(403);
        let log = app
            .storage()
            .list_staff_access_logs(StaffAccessLogQuery {
                page: 0,
                page_size: 5,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(log.rows[0].task, "POST /api/v1/admin/requests/provisions");
        assert_eq!(log.rows[0].outcome, AccessLogOutcome::Denied);
        assert_eq!(log.rows[0].target_kind.as_deref(), Some("DISCLOSURE_CASE"));
        assert_eq!(log.rows[0].staff_id, app.dev_staff(StaffRole::Admin).id);

        // The capability the console reads: the representative only.
        let capability = |token: String| {
            let app = &app;
            async move {
                let res = get(app, &token, "/api/v1/admin/session").await;
                res.assert_status(200);
                res.json()["capabilities"]["canExportCompliancePacket"].clone()
            }
        };
        assert_eq!(capability(representative_token.clone()).await, true);
        assert_eq!(capability(app.admin_token()).await, false);
        assert_eq!(capability(app.moderator_token()).await, false);

        // The old packet export stays refused for everyone, the
        // representative included.
        post(
            &app,
            &representative_token,
            "/api/v1/admin/compliance-packet",
            json!({"targetId": "any"}),
        )
        .await
        .assert_error(403, "FORBIDDEN");

        // The mark taken away at the console counts at once: the same token
        // is refused, and the capability is gone.
        app.storage()
            .set_staff_representative(&account.id, false, app.now())
            .await
            .unwrap();
        get(&app, &representative_token, "/api/v1/admin/requests")
            .await
            .assert_error(403, "FORBIDDEN");
        assert_eq!(capability(representative_token.clone()).await, false);
        // Marking another admin moves it: now that account passes.
        app.storage()
            .set_staff_representative(&other_admin.id, true, app.now())
            .await
            .unwrap();
        get(
            &app,
            &app.token_for(&other_admin).await,
            "/api/v1/admin/requests",
        )
        .await
        .assert_status(200);
        app.close().await;
    }
}

#[tokio::test]
async fn a_preservation_request_stops_the_purge_and_changes_no_user_answer() {
    let keys = keys();
    for app in TestApp::engines_with(|b| b.seal(keys.seal.clone())).await {
        let (_, token) = representative(&app).await;
        let writer = app.onboard().await;
        let held = submitted_letter(&app, &writer, LETTER).await;
        let free = submitted_letter(&app, &writer, OTHER_LETTER).await;
        let records_before = get_json(&app, &writer, "/api/v1/session/records").await;
        let detail_before = get_json(&app, &writer, &format!("/api/v1/letters/{held}")).await;
        let now = app.now();

        // What is refused, with the field that says why.
        let hold_body = |sha256: Option<String>, target: &str| {
            let mut body = json!({
                "agency": "서울중앙지방검찰청",
                "documentNumber": "2026-보존-1",
                "targets": [{"targetType": "LETTER", "targetId": target}],
            });
            if let Some(sha256) = sha256 {
                body["requestSha256"] = json!(sha256);
            }
            body
        };
        let path = "/api/v1/admin/requests/holds";
        let res = post(&app, &token, path, hold_body(None, &held)).await;
        res.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&res), vec![field("requestSha256", "required")]);
        let mut future = hold_body(Some(sha("scan")), &held);
        future["receivedAt"] = json!(rfc3339(now + Duration::minutes(1)));
        let res = post(&app, &token, path, future).await;
        assert_eq!(fields(&res), vec![field("receivedAt", "future")]);
        let res = post(&app, &token, path, hold_body(Some(sha("scan")), "nothing")).await;
        res.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&res), vec![field("targets[0]", "not_found")]);
        assert!(register_kinds(&app, &token).await.is_empty());

        // The request is recorded: it holds for the live number of days.
        let res = post(&app, &token, path, hold_body(Some(sha("scan")), &held)).await;
        res.assert_status(201);
        let hold = res.json();
        let hold_id = hold["id"].as_str().unwrap().to_owned();
        let hold_days = i64::from(app.state.settings().preservation_hold_days);
        assert_eq!(hold["active"], true);
        assert_eq!(hold["canExtend"], true);
        assert_eq!(hold["receivedAt"], rfc3339(now));
        assert_eq!(hold["expiresAt"], rfc3339(now + Duration::days(hold_days)));
        assert_eq!(hold["requestSha256"], sha("scan"));
        assert_eq!(
            hold["targets"],
            json!([{"targetType": "LETTER", "targetId": held}])
        );
        assert!(hold["end"].is_null() && hold["releasedAt"].is_null());

        // Nothing a user is answered changes: not "my records", not the letter.
        assert_eq!(
            get_json(&app, &writer, "/api/v1/session/records").await,
            records_before
        );
        assert_eq!(
            get_json(&app, &writer, &format!("/api/v1/letters/{held}")).await,
            detail_before
        );

        // The purge skips what the request names and takes the rest.
        let purged = app
            .storage()
            .purge_origin_records(now + Duration::seconds(1))
            .await
            .unwrap();
        assert_eq!(purged, 1, "only the letter no request names");
        assert_eq!(
            app.storage()
                .list_origin_records(OriginTargetType::Letter, &held)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            app.storage()
                .list_origin_records(OriginTargetType::Letter, &free)
                .await
                .unwrap()
                .is_empty()
        );

        // One extension, by the live number of days; never a second.
        let extension = i64::from(app.state.settings().preservation_extension_days);
        let extend = format!("/api/v1/admin/requests/holds/{hold_id}/extend");
        let res = post(&app, &token, &extend, json!({})).await;
        res.assert_status(200);
        let extended = res.json();
        assert_eq!(
            extended["expiresAt"],
            rfc3339(now + Duration::days(hold_days + extension))
        );
        assert_eq!(extended["canExtend"], false);
        assert_eq!(extended["active"], true);
        let res = post(&app, &token, &extend, json!({})).await;
        res.assert_error(409, "CONFLICT");
        assert_eq!(fields(&res), vec![field("hold", "already_extended")]);

        // The author deletes the letter: the answer is the usual one, and a
        // sealed copy is kept that "my records" never lists.
        app.delete(&format!("/api/v1/letters/{held}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        let overview = get(&app, &token, "/api/v1/admin/requests").await.json();
        let targets = overview["holds"][0]["targets"].as_array().unwrap().clone();
        assert!(
            targets
                .iter()
                .any(|target| target["targetType"] == "SEALED_COPY"),
            "the kept copy is added to the request: {targets:?}"
        );
        let after_delete = get_json(&app, &writer, "/api/v1/session/records").await;
        assert_eq!(after_delete["sealedCopies"], json!([]));
        assert_eq!(after_delete["provisions"], json!([]));
        assert!(
            app.storage()
                .list_sealed_items(100)
                .await
                .unwrap()
                .is_empty(),
            "a copy kept only for a request is not listed to staff either"
        );

        // Released: ended now, and nothing more can be done with it.
        let release = format!("/api/v1/admin/requests/holds/{hold_id}/release");
        let res = post(&app, &token, &release, json!({})).await;
        res.assert_status(200);
        let released = res.json();
        assert_eq!(released["active"], false);
        assert_eq!(released["end"], "RELEASED");
        assert_eq!(released["releasedAt"], rfc3339(now));
        for path in [&release, &extend] {
            let res = post(&app, &token, path, json!({})).await;
            res.assert_error(409, "CONFLICT");
            assert_eq!(fields(&res), vec![field("hold", "ended")], "{path}");
        }

        // Every step is one register entry, each chained to the one before.
        assert_eq!(
            register_kinds(&app, &token).await,
            [
                "PRESERVATION",
                "PRESERVATION_EXTENDED",
                "PRESERVATION_RELEASED"
            ]
        );
        let register = get(&app, &token, "/api/v1/admin/requests/register")
            .await
            .json();
        let entries = register["items"].as_array().unwrap();
        assert_eq!(entries[0]["seq"], 1);
        assert_eq!(entries[0]["prevHash"], REGISTER_GENESIS_HASH);
        assert_eq!(entries[1]["prevHash"], entries[0]["entryHash"]);
        assert_eq!(entries[2]["prevHash"], entries[1]["entryHash"]);
        assert_eq!(entries[0]["holdId"], hold_id.as_str());
        assert_eq!(entries[0]["payload"]["ground"], "PRESERVATION");
        assert_eq!(entries[0]["payload"]["requestSha256"], sha("scan"));
        assert!(register["nextAfterSeq"].is_null());
        assert_eq!(register["verification"]["verified"], 3);
        assert_eq!(register["verification"]["headSeq"], 3);
        assert_eq!(
            register["verification"]["headHash"],
            entries[2]["entryHash"]
        );
        // Paged: a full page names where to read on.
        let page = get(&app, &token, "/api/v1/admin/requests/register?limit=2")
            .await
            .json();
        assert_eq!(page["items"].as_array().unwrap().len(), 2);
        assert_eq!(page["nextAfterSeq"], 2);
        let rest = get(&app, &token, "/api/v1/admin/requests/register?afterSeq=2")
            .await
            .json();
        assert_eq!(rest["items"].as_array().unwrap().len(), 1);
        assert_eq!(rest["items"][0]["kind"], "PRESERVATION_RELEASED");
        app.close().await;
    }
}

#[tokio::test]
async fn a_provision_carries_only_the_named_items_sealed_and_is_registered() {
    let keys = keys();
    for app in TestApp::engines_with(|b| b.seal(keys.seal.clone())).await {
        let (account, token) = representative(&app).await;
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let stranger = app.onboard().await;
        let named = approved_letter(&app, &writer).await;
        let unnamed = submitted_letter(&app, &writer, OTHER_LETTER).await;
        let reply = replied(&app, &responder, &named).await;
        let now = app.now();
        let path = "/api/v1/admin/requests/provisions";
        let body = json!({
            "ground": "WARRANT",
            "agency": "서울중앙지방법원",
            "documentNumber": "2026-영장-12",
            "requestSha256": sha("warrant"),
            "targets": [
                {"targetType": "LETTER", "targetId": named, "origin": true, "text": true},
                {"targetType": "REPLY", "targetId": reply, "origin": true},
            ],
        });

        // A target without a sealed origin record: nothing leaves, nothing
        // is recorded.
        let mut unknown = body.clone();
        unknown["targets"] =
            json!([{"targetType": "LETTER", "targetId": "nothing", "origin": true}]);
        let res = post(&app, &token, path, unknown).await;
        res.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(
            fields(&res),
            vec![field("targets[0]", "origin_unavailable")]
        );
        assert!(register_kinds(&app, &token).await.is_empty());

        let res = post(&app, &token, path, body).await;
        res.assert_status(201);
        assert_eq!(res.header("cache-control"), Some("no-store"));
        let answer = res.json();
        let provision = &answer["provision"];
        let case_id = provision["id"].as_str().unwrap().to_owned();
        assert_eq!(provision["ground"], "WARRANT");
        assert_eq!(provision["itemCount"], 3);
        assert_eq!(provision["staffId"], account.id.as_str());
        assert_eq!(provision["staffLogin"], "lead");
        assert_eq!(provision["signer"], keys.seal.signer_fingerprint());
        assert_eq!(
            provision["recipients"],
            json!([keys.recipient_fingerprint.clone()])
        );
        assert!(
            provision["noticeFrom"].is_null(),
            "a warrant provision has no notice date until one is set"
        );
        assert_eq!(provision["visibleToPerson"], false);
        assert_eq!(
            answer["bundleFileName"],
            format!("46hz-bundle-{case_id}.json")
        );

        // The bundle file: its digest is the one that was registered.
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(answer["bundleBase64"].as_str().unwrap())
            .unwrap();
        assert_eq!(provision["bundleSha256"], sha256_hex(&bytes));
        assert_eq!(provision["bundleBytes"], bytes.len());
        let bundle = DisclosureBundle::from_bytes(&bytes).unwrap();
        let manifest = bundle.check().unwrap();
        assert_eq!(manifest.case_id, case_id);
        assert_eq!(manifest.ground, DisclosureGround::Warrant);
        assert_eq!(manifest.staff_login, "lead");
        // Exactly what the body named, in its order: nothing of the other
        // letter, and no text of the reply.
        let listed: Vec<(DisclosureItemKind, OriginTargetType, &str)> = manifest
            .items
            .iter()
            .map(|item| (item.kind, item.target_type, item.target_id.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                (
                    DisclosureItemKind::Origin,
                    OriginTargetType::Letter,
                    named.as_str()
                ),
                (
                    DisclosureItemKind::Text,
                    OriginTargetType::Letter,
                    named.as_str()
                ),
                (
                    DisclosureItemKind::Origin,
                    OriginTargetType::Reply,
                    reply.as_str()
                ),
            ]
        );
        // The server signed the manifest text.
        SignerKey::from_armored(&keys.signer_public)
            .unwrap()
            .verify_detached(
                bundle.manifest.as_bytes(),
                bundle.manifest_signature.as_deref().unwrap(),
            )
            .unwrap();
        // Nothing in the file is readable: no text, no address, no person,
        // and nothing of the letter the paper did not name.
        let letter = app.storage().get_letter(&named).await.unwrap().unwrap();
        let file = String::from_utf8(bytes.clone()).unwrap();
        for hidden in [
            letter.raw_text.as_str(),
            REPLY,
            OTHER_LETTER,
            "127.0.0.1",
            unnamed.as_str(),
            writer.id.as_str(),
            responder.id.as_str(),
        ] {
            assert!(!file.contains(hidden), "{hidden} is in the bundle in clear");
        }
        // A stored sealed value leaves exactly as the database holds it.
        let origin = the_record(&app, OriginTargetType::Letter, &named).await;
        assert_eq!(manifest.items[0].record_id, origin.id);
        assert_eq!(
            bundle.sealed(&manifest.items[0].item_id),
            origin.sealed.as_deref()
        );
        // The text was sealed for this bundle: only the representative's key
        // opens it, and it is bound to its item.
        let text_item = &manifest.items[1];
        let opened = open_text(bundle.sealed(&text_item.item_id).unwrap(), &keys);
        assert_eq!(opened.text, letter.raw_text);
        assert_eq!(
            opened.processed_text.as_deref(),
            Some(letter.processed_text.as_str())
        );
        assert_eq!(opened.binding.item_id, text_item.item_id);
        assert_eq!(opened.binding.kind, OriginKind::Letter);
        assert_eq!(opened.binding.target_id, named);
        assert_eq!(opened.binding.content_sha256, text_item.content_sha256);
        assert_eq!(text_item.content_sha256, sha256_hex(&letter.raw_text));

        // What was recorded: the items (whose record it is stays on the
        // server), and the register entry of the same step.
        let items = answer["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["userId"], writer.id.as_str());
        assert_eq!(items[2]["userId"], responder.id.as_str());
        assert_eq!(items[1]["sealedSha256"], text_item.sealed_sha256.as_str());
        assert_eq!(answer["entry"]["kind"], "PROVISION");
        assert_eq!(answer["entry"]["seq"], 1);
        assert_eq!(answer["entry"]["caseId"], case_id.as_str());
        assert_eq!(
            answer["entry"]["payload"]["bundleSha256"],
            provision["bundleSha256"]
        );
        let detail_path = format!("{path}/{case_id}");
        let detail = get(&app, &token, &detail_path).await;
        detail.assert_status(200);
        assert_eq!(detail.json()["items"].as_array().unwrap().len(), 3);
        assert!(
            detail.json().get("bundleBase64").is_none(),
            "the bundle is handed out once"
        );
        get(&app, &token, &format!("{path}/nothing"))
            .await
            .assert_error(404, "NOT_FOUND");

        // "My records": nothing until the representative sets a date.
        assert_eq!(my_provisions(&app, &writer).await, json!([]));
        let notice = format!("{detail_path}/notice");
        let res = put(&app, &token, &notice, json!({})).await;
        res.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&res), vec![field("secrecy", "type")]);
        let res = put(
            &app,
            &token,
            &notice,
            json!({"noticeFrom": rfc3339(now), "secrecy": false}),
        )
        .await;
        res.assert_status(200);
        assert_eq!(res.json()["visibleToPerson"], true);
        // Each person sees their own items of it, and nobody else anything.
        assert_eq!(
            my_provisions(&app, &writer).await,
            json!([{
                "providedAt": provision["createdAt"],
                "authority": "서울중앙지방법원",
                "basis": "WARRANT",
                "items": ["ORIGIN", "TEXT"],
            }])
        );
        assert_eq!(
            my_provisions(&app, &responder).await[0]["items"],
            json!(["ORIGIN"])
        );
        assert_eq!(my_provisions(&app, &stranger).await, json!([]));
        // A secrecy duty hides it again, whatever the date says.
        let res = put(
            &app,
            &token,
            &notice,
            json!({"noticeFrom": rfc3339(now), "secrecy": true}),
        )
        .await;
        res.assert_status(200);
        assert_eq!(res.json()["visibleToPerson"], false);
        assert_eq!(my_provisions(&app, &writer).await, json!([]));
        assert_eq!(my_provisions(&app, &responder).await, json!([]));

        // The completion receipt: once.
        let receipt = format!("{detail_path}/receipt");
        let res = post(&app, &token, &receipt, json!({"receiptSha256": "abc"})).await;
        assert_eq!(fields(&res), vec![field("receiptSha256", "sha256")]);
        let res = post(
            &app,
            &token,
            &receipt,
            json!({"receiptSha256": sha("receipt")}),
        )
        .await;
        res.assert_status(200);
        assert_eq!(res.json()["receiptSha256"], sha("receipt"));
        assert_eq!(res.json()["receiptAt"], rfc3339(now));
        let res = post(
            &app,
            &token,
            &receipt,
            json!({"receiptSha256": sha("another")}),
        )
        .await;
        res.assert_error(409, "CONFLICT");
        assert_eq!(fields(&res), vec![field("receipt", "exists")]);

        assert_eq!(
            register_kinds(&app, &token).await,
            ["PROVISION", "NOTICE_UPDATED", "NOTICE_UPDATED", "RECEIPT"]
        );
        app.close().await;
    }
}

#[tokio::test]
async fn an_emergency_provision_may_carry_the_text() {
    let keys = keys();
    for app in TestApp::engines_with(|b| b.seal(keys.seal.clone())).await {
        let (_, token) = representative(&app).await;
        let writer = app.onboard().await;
        let first = submitted_letter(&app, &writer, LETTER).await;
        let second = submitted_letter(&app, &writer, OTHER_LETTER).await;
        let now = app.now();
        let path = "/api/v1/admin/requests/provisions";
        let emergency = |target: &str, text: bool| {
            json!({
                "ground": "EMERGENCY",
                "agency": "서울종로경찰서",
                "documentNumber": "2026-긴급-3",
                "targets": [{"targetType": "LETTER", "targetId": target, "origin": true, "text": text}],
            })
        };

        // A preservation request exports nothing, and a paper needs its scan.
        let mut preservation = emergency(&first, false);
        preservation["ground"] = json!("PRESERVATION");
        let res = post(&app, &token, path, preservation).await;
        assert!(
            fields(&res).contains(&field("ground", "no_export")),
            "{}",
            res.text()
        );
        let mut warrant = emergency(&first, false);
        warrant["ground"] = json!("WARRANT");
        let res = post(&app, &token, path, warrant).await;
        assert_eq!(fields(&res), vec![field("requestSha256", "required")]);
        assert!(register_kinds(&app, &token).await.is_empty());
        let overview = get(&app, &token, "/api/v1/admin/requests").await.json();
        assert_eq!(overview["provisions"], json!([]));

        // The origin items and the text, because a rescue may need what the
        // letter says: made without a scan (the request may come by telephone
        // first). Telling the person may be put off, but only with a reason.
        let later = rfc3339(now + Duration::days(3));
        for hidden in [json!({"noticeFrom": later}), json!({"secrecy": true})] {
            let mut body = emergency(&first, true);
            body.as_object_mut()
                .unwrap()
                .extend(hidden.as_object().unwrap().clone());
            let res = post(&app, &token, path, body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), vec![field("noticeReason", "required")]);
        }
        assert!(register_kinds(&app, &token).await.is_empty());
        let mut body = emergency(&first, true);
        body["noticeReason"] = json!("알리면 함께 사는 사람이 알게 되어 위험해요");
        let res = post(&app, &token, path, body).await;
        res.assert_status(201);
        let answer = res.json();
        assert!(answer["provision"]["requestSha256"].is_null());
        assert!(answer["provision"]["noticeFrom"].is_null());
        assert_eq!(answer["provision"]["visibleToPerson"], false);
        let put_off = answer["provision"]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            answer["entry"]["payload"]["noticeReason"],
            "알리면 함께 사는 사람이 알게 되어 위험해요"
        );
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(answer["bundleBase64"].as_str().unwrap())
            .unwrap();
        let bundle = DisclosureBundle::from_bytes(&bytes).unwrap();
        let manifest = bundle.check().unwrap();
        assert_eq!(manifest.ground, DisclosureGround::Emergency);
        let kinds: Vec<DisclosureItemKind> = manifest.items.iter().map(|item| item.kind).collect();
        assert_eq!(
            kinds,
            [DisclosureItemKind::Origin, DisclosureItemKind::Text]
        );
        // The text is sealed like on any other ground: nothing is readable in
        // the file, and only the representative's key opens it.
        let letter = app.storage().get_letter(&first).await.unwrap().unwrap();
        let file = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            !file.contains(letter.raw_text.as_str()),
            "the text is in the bundle in clear"
        );
        let text_item = &manifest.items[1];
        let opened = open_text(bundle.sealed(&text_item.item_id).unwrap(), &keys);
        assert_eq!(opened.text, letter.raw_text);
        assert_eq!(opened.binding.item_id, text_item.item_id);
        assert_eq!(opened.binding.target_id, first);
        assert_eq!(my_provisions(&app, &writer).await, json!([]));

        // The danger is over: the person sees it from now on, no reason needed.
        let detail = get(&app, &token, &format!("{path}/{put_off}")).await.json();
        assert_eq!(
            detail["noticeReason"],
            "알리면 함께 사는 사람이 알게 되어 위험해요"
        );
        let notice = format!("{path}/{put_off}/notice");
        let res = put(&app, &token, &notice, json!({"secrecy": true})).await;
        assert_eq!(fields(&res), vec![field("noticeReason", "required")]);
        let lifted = put(&app, &token, &notice, json!({"secrecy": false})).await;
        lifted.assert_status(200);
        assert_eq!(lifted.json()["visibleToPerson"], true);
        assert_eq!(
            my_provisions(&app, &writer).await.as_array().unwrap().len(),
            1
        );
        put(
            &app,
            &token,
            &notice,
            json!({"secrecy": false, "noticeReason": "다시 위험해졌어요"}),
        )
        .await
        .assert_status(200);
        assert_eq!(my_provisions(&app, &writer).await, json!([]));

        // The origin items alone remain possible, and the person sees an
        // emergency provision at once.
        post(&app, &token, path, emergency(&second, false))
            .await
            .assert_status(201);
        let shown = my_provisions(&app, &writer).await;
        assert_eq!(shown.as_array().unwrap().len(), 1, "{shown}");
        assert_eq!(shown[0]["basis"], "EMERGENCY");
        assert_eq!(shown[0]["authority"], "서울종로경찰서");
        assert_eq!(shown[0]["items"], json!(["ORIGIN"]));
        app.close().await;
    }

    // A server without seal keys (development) can provide nothing.
    let app = TestApp::new().await;
    let (_, token) = representative(&app).await;
    let writer = app.onboard().await;
    let letter = submitted_letter(&app, &writer, LETTER).await;
    let overview = get(&app, &token, "/api/v1/admin/requests").await.json();
    assert!(overview["seal"].is_null());
    let res = post(
        &app,
        &token,
        "/api/v1/admin/requests/provisions",
        json!({
            "ground": "EMERGENCY",
            "agency": "서울종로경찰서",
            "documentNumber": "2026-긴급-3",
            "targets": [{"targetType": "LETTER", "targetId": letter, "origin": true}],
        }),
    )
    .await;
    res.assert_error(409, "CONFLICT");
    assert_eq!(fields(&res), vec![field("seal", "not_configured")]);
    app.close().await;
}

#[tokio::test]
async fn a_person_who_asks_gets_their_own_records() {
    let keys = keys();
    for app in TestApp::engines_with(|b| b.seal(keys.seal.clone())).await {
        let (_, token) = representative(&app).await;
        let path = "/api/v1/admin/requests/own-records";
        let writer = app.onboard().await;
        let other = app.onboard().await;
        let letter = submitted_letter(&app, &writer, LETTER).await;
        submitted_letter(&app, &other, OTHER_LETTER).await;
        // The number the person reads in "my records" and quotes.
        let number = async |user: &TestUser| {
            let records = get_json(&app, user, "/api/v1/session/records").await;
            records["origins"][0]["id"].as_str().unwrap().to_owned()
        };
        let (mine, theirs) = (number(&writer).await, number(&other).await);
        let body = |records: Value, text: bool| {
            json!({
                "records": records,
                "includeText": text,
                "documentNumber": "열람-1",
                "requestSha256": sha("the saved mail"),
            })
        };

        for (records, name, code) in [
            (json!([]), "records", "required"),
            (json!("x"), "records", "type"),
            (json!([mine, 7]), "records[1]", "type"),
            (json!([mine, theirs]), "records[1]", "other_person"),
            (json!([mine, "unknown"]), "records[1]", "not_found"),
            (json!([letter]), "records[0]", "not_found"),
        ] {
            let refused = post(&app, &token, path, body(records, false)).await;
            refused.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&refused), vec![field(name, code)]);
        }
        let empty = post(&app, &token, path, json!({"records": [mine]})).await;
        assert_eq!(
            fields(&empty),
            vec![
                field("documentNumber", "type"),
                field("requestSha256", "required")
            ]
        );
        // The other form cannot name this ground.
        let wrong = post(
            &app,
            &token,
            "/api/v1/admin/requests/provisions",
            json!({
                "ground": "SUBJECT_REQUEST",
                "agency": "SELF",
                "documentNumber": "열람-1",
                "requestSha256": sha("the saved mail"),
                "targets": [{"targetType": "LETTER", "targetId": letter, "origin": true}],
            }),
        )
        .await;
        wrong.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&wrong), vec![field("ground", "no_export")]);
        assert!(register_kinds(&app, &token).await.is_empty());

        let made = post(&app, &token, path, body(json!([mine]), true)).await;
        made.assert_status(201);
        assert_eq!(made.header("cache-control"), Some("no-store"));
        let made = made.json();
        assert_eq!(made["provision"]["ground"], "SUBJECT_REQUEST");
        assert_eq!(made["provision"]["visibleToPerson"], true);
        assert_eq!(register_kinds(&app, &token).await, ["PROVISION"]);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(made["bundleBase64"].as_str().unwrap())
            .unwrap();
        let bundle = DisclosureBundle::from_bytes(&bytes).unwrap();
        let manifest = bundle.check().unwrap();
        assert_eq!(manifest.ground, DisclosureGround::SubjectRequest);
        assert_eq!(manifest.items.len(), 2);
        assert_eq!(manifest.items[1].kind, DisclosureItemKind::Text);
        let opened = open_text(bundle.sealed(&manifest.items[1].item_id).unwrap(), &keys);
        assert_eq!(opened.binding.target_id, letter);
        assert!(!String::from_utf8(bytes).unwrap().contains(LETTER));

        // The person sees it at once, in words; nobody else does.
        let shown = my_provisions(&app, &writer).await;
        assert_eq!(shown[0]["basis"], "SUBJECT_REQUEST", "{shown}");
        assert_ne!(shown[0]["authority"], "SELF");
        assert_eq!(shown[0]["items"], json!(["ORIGIN", "TEXT"]));
        assert_eq!(my_provisions(&app, &other).await, json!([]));
        app.close().await;
    }
}

#[tokio::test]
async fn the_report_and_the_console_commands() {
    let keys = keys();
    for app in TestApp::engines_with(|b| b.seal(keys.seal.clone())).await {
        let (_, token) = representative(&app).await;
        // A troubling record of this month: a letter staff rejected.
        let writer = app.onboard().await;
        let rejected = submitted_letter(&app, &writer, LETTER).await;
        app.storage()
            .moderate_letter(
                ModerateLetter {
                    letter_id: rejected.clone(),
                    status: LetterStatus::Rejected,
                    risk_level: RiskLevel::Normal,
                    reason: Some("test".into()),
                    actor: hz_storage::testing::test_actor(StaffRole::Moderator),
                },
                app.now(),
                app.state.settings().delivery_delay_seconds,
            )
            .await
            .unwrap();

        // Two register entries: a preservation request and its release (the
        // representative writes no entry by hand since schema 17).
        let res = post(
            &app,
            &token,
            "/api/v1/admin/requests/holds",
            json!({
                "agency": "서울중앙지방검찰청",
                "documentNumber": "2026-보존-9",
                "requestSha256": sha("scan"),
                "targets": [{"targetType": "LETTER", "targetId": rejected}],
            }),
        )
        .await;
        res.assert_status(201);
        let hold_id = res.json()["id"].as_str().unwrap().to_owned();
        post(
            &app,
            &token,
            &format!("/api/v1/admin/requests/holds/{hold_id}/release"),
            json!({}),
        )
        .await
        .assert_status(200);
        assert_eq!(
            register_kinds(&app, &token).await,
            ["PRESERVATION", "PRESERVATION_RELEASED"]
        );
        // The half-yearly counts: numbers only.
        let report = get(
            &app,
            &token,
            "/api/v1/admin/requests/report?from=2026-01-01T00:00:00Z&to=2026-07-01T00:00:00Z",
        )
        .await;
        report.assert_status(200);
        let counts = report.json();
        assert_eq!(counts["entriesByKind"]["PRESERVATION"], 1);
        assert_eq!(counts["entriesByKind"]["PRESERVATION_RELEASED"], 1);
        assert_eq!(counts["entriesByKind"]["PROVISION"], 0);
        // The retired kinds are not counted any more.
        assert!(counts["entriesByKind"].get("MANIFEST").is_none());
        assert!(counts["entriesByKind"].get("DISC_SHREDDED").is_none());
        assert_eq!(counts["provisionsByGround"]["WARRANT"], 0);
        assert_eq!(counts["people"], 0);
        assert_eq!(counts["preservationRequests"], 1);
        let res = get(
            &app,
            &token,
            "/api/v1/admin/requests/report?from=2026-07-01T00:00:00Z&to=2026-01-01T00:00:00Z",
        )
        .await;
        assert_eq!(fields(&res), vec![field("period", "inverted")]);
        let res = get(&app, &token, "/api/v1/admin/requests/report").await;
        assert_eq!(
            fields(&res),
            vec![field("from", "required"), field("to", "required")]
        );

        // `hz-server verify-register`: the chain holds.
        let verify = compliance_cli::execute(
            app.storage(),
            &ComplianceArgs {
                command: ComplianceCommand::VerifyRegister,
                env_file: None,
                json: true,
            },
        )
        .await
        .unwrap();
        assert!(verify.ok);
        let verified: Value = serde_json::from_str(&verify.output).unwrap();
        assert_eq!(verified["ok"], true);
        assert_eq!(verified["verified"], 2);

        // Its text names the head the representative keeps offline.
        let text = compliance_cli::execute(
            app.storage(),
            &ComplianceArgs {
                command: ComplianceCommand::VerifyRegister,
                env_file: None,
                json: false,
            },
        )
        .await
        .unwrap();
        assert!(
            text.output.contains(&format!(
                "head: entry 2 {}",
                verified["headHash"].as_str().unwrap()
            )),
            "{}",
            text.output
        );

        // `hz-server compliance report`: the same counts at the console.
        let (from, to) = compliance_cli::half_bounds("2026-H1").unwrap();
        let report = compliance_cli::execute(
            app.storage(),
            &ComplianceArgs {
                command: ComplianceCommand::Report { from, to },
                env_file: None,
                json: true,
            },
        )
        .await
        .unwrap();
        let counted: Value = serde_json::from_str(&report.output).unwrap();
        assert_eq!(counted["preservationRequests"], 1);
        assert_eq!(counted["entriesByKind"]["PRESERVATION_RELEASED"], 1);
        assert!(counted["entriesByKind"].get("MANIFEST").is_none());
        for hidden in [rejected.as_str(), writer.id.as_str(), LETTER] {
            assert!(!report.output.contains(hidden), "{hidden} in the report");
        }
        app.close().await;
    }
}
#[tokio::test]
async fn a_provision_still_leaves_when_only_the_access_log_cannot_be_written() {
    let keys = keys();
    for app in TestApp::engines_with(|b| b.seal(keys.seal.clone())).await {
        let (_account, token) = representative(&app).await;
        let writer = app.onboard().await;
        let named = approved_letter(&app, &writer).await;
        // The export commits; the access-log write after it fails.
        hz_storage::testing::drop_staff_access_log_table(&app.sql)
            .await
            .unwrap();
        let res = post(
            &app,
            &token,
            "/api/v1/admin/requests/provisions",
            json!({
                "ground": "WARRANT",
                "agency": "서울중앙지방법원",
                "documentNumber": "2026-영장-77",
                "requestSha256": sha("warrant-77"),
                "targets": [{"targetType": "LETTER", "targetId": named, "origin": true}],
            }),
        )
        .await;
        // The only copy of the bundle still reaches the representative.
        res.assert_status(201);
        let answer = res.json();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(answer["bundleBase64"].as_str().unwrap())
            .unwrap();
        assert_eq!(answer["provision"]["bundleSha256"], sha256_hex(&bytes));
        // The register records the provision.
        let entries = app.storage().list_register_entries(0, 0).await.unwrap();
        assert!(
            entries
                .iter()
                .any(|entry| entry.kind.as_str() == "PROVISION"),
            "{entries:?}"
        );
        // Anything else still fails closed without its access-log row.
        send(
            &app,
            Method::GET,
            "/api/v1/admin/requests/register",
            None,
            Some(&token),
        )
        .await
        .assert_error(500, "INTERNAL");
        app.close().await;
    }
}
