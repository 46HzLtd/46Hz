//! "My records" (compliance P11): `GET /api/v1/session/records` shows a person
//! what is kept about them (their consent, their own origin records with the
//! clear columns and the keep-until date, sealed copies of troubling letters
//! they deleted) and nothing else: nothing of another person, no sealed value,
//! and nothing that depends on what staff or others did. Scenarios run on the
//! embedded engine and, with `HZ_TEST_DATABASE_URL`, on Postgres.
//!
//! The seal keys here are throwaway keys made for the test. Nothing in these
//! tests (or in the server) opens a seal.

mod flow;

use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Duration, Months, Utc};
use flow::*;
use hz_core::{OriginTargetType, SealState, StaffRole};
use hz_seal::{SealKeys, SealSigner};
use hz_server::api::rfc3339;
use hz_server::origin::OriginSeal;
use hz_server::testing::{TestApp, TestUser};
use hz_storage::OriginRecord;
use serde_json::{Value, json};

const RECORDS: &str = "/api/v1/session/records";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0 Safari/537.36";
const WRITER_IP: &str = "203.0.113.77";

struct Keys {
    seal: Arc<OriginSeal>,
    recipient_fingerprint: String,
}

/// A post-quantum representative key (what `hz-unseal generate` makes) and a
/// fresh server signing key. The secret half is dropped at once.
fn keys() -> Keys {
    let recipient = representative_key("46Hz representative (P11 test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let seal_keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let recipient_fingerprint = seal_keys.recipients().next().unwrap().fingerprint.clone();
    let generated = SealSigner::generate("p11-test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Keys {
        seal: Arc::new(OriginSeal::new(seal_keys, signer).unwrap()),
        recipient_fingerprint,
    }
}

/// Apps that seal origins, with room for the many reads of one scenario.
async fn sealing_apps(keys: &Keys) -> Vec<TestApp> {
    TestApp::engines_with(|b| {
        b.seal(Arc::clone(&keys.seal))
            .settings(|s| s.write_letter_max_requests = 100)
    })
    .await
}

async fn my_records(app: &TestApp, user: &TestUser) -> Value {
    let res = app.get(RECORDS).user(user).send().await;
    res.assert_status(200);
    res.json()
}

async fn stored(app: &TestApp, kind: OriginTargetType, id: &str) -> OriginRecord {
    let mut list = app.storage().list_origin_records(kind, id).await.unwrap();
    assert_eq!(list.len(), 1, "exactly one origin record: {list:?}");
    list.remove(0)
}

fn plus_months(at: DateTime<Utc>, months: u32) -> String {
    rfc3339(at.checked_add_months(Months::new(months)).unwrap())
}

/// The response's entry for one stored record.
fn entry<'a>(body: &'a Value, record: &OriginRecord) -> &'a Value {
    body["origins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == record.id.as_str())
        .unwrap_or_else(|| panic!("record {} is not listed: {body}", record.id))
}

#[tokio::test]
async fn my_records_list_the_callers_own_records_and_nothing_sealed() {
    let keys = keys();
    for app in sealing_apps(&keys).await {
        let consent_at = app.now();
        let writer = app.onboard().await;
        let responder = app.onboard().await;
        let stranger = app.onboard().await;

        // A session is needed; nothing is told without one.
        app.get(RECORDS)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.get(RECORDS)
            .bearer("not-a-session-token")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");

        // A fresh account: the consent, the live retention months, no record.
        let fresh = my_records(&app, &stranger).await;
        assert_eq!(fresh["sensitiveConsentAt"], rfc3339(consent_at));
        assert_eq!(fresh["consentVersion"], hz_core::SENSITIVE_CONSENT_VERSION);
        assert_eq!(fresh["originRetentionMonths"], 3);
        assert_eq!(fresh["troublingRetentionMonths"], 12);
        assert_eq!(fresh["origins"], json!([]));
        assert_eq!(fresh["originsTruncated"], false);
        assert_eq!(fresh["sealedCopies"], json!([]));
        assert_eq!(fresh["provisions"], json!([]));
        assert!(fresh["contact"].is_null(), "no contact is set");

        // The writer confirms a letter from a browser-like client.
        app.advance(Duration::minutes(1));
        let draft = preview(&app, &writer, LETTER).await;
        let letter = draft["id"].as_str().unwrap().to_owned();
        app.post("/api/v1/letters")
            .user(&writer)
            .ip(WRITER_IP)
            .header("user-agent", BROWSER_UA)
            .json(&json!({ "letterId": letter, "processedText": draft["processedText"] }))
            .send()
            .await
            .assert_status(200);
        approve_letter(&app, &letter).await;

        // The responder replies, then the writer leaves a passage comment.
        app.advance(Duration::minutes(1));
        let reply = replied(&app, &responder, &letter).await;
        app.advance(Duration::minutes(1));
        let commented = app
            .post(&format!("/api/v1/letters/{letter}/comments"))
            .user(&writer)
            .json(&json!({ "content": "이 문장이 오래 남아요." }))
            .send()
            .await;
        commented.assert_status(201);
        let comment = commented.json()["id"].as_str().unwrap().to_owned();

        let letter_record = stored(&app, OriginTargetType::Letter, &letter).await;
        let reply_record = stored(&app, OriginTargetType::Reply, &reply).await;
        let comment_record = stored(&app, OriginTargetType::Comment, &comment).await;
        assert_eq!(letter_record.seal_state, SealState::Sealed);

        // The writer sees their two records, newest first.
        let res = app.get(RECORDS).user(&writer).send().await;
        res.assert_status(200);
        let mine = res.json();
        let origins = mine["origins"].as_array().unwrap();
        assert_eq!(origins.len(), 2, "{mine}");
        assert_eq!(origins[0]["id"], comment_record.id.as_str());
        assert_eq!(origins[0]["targetType"], "COMMENT");
        assert_eq!(origins[1]["id"], letter_record.id.as_str());
        assert_eq!(origins[1]["targetType"], "LETTER");
        for (shown, record) in [
            (&origins[0], &comment_record),
            (&origins[1], &letter_record),
        ] {
            assert_eq!(shown["letterId"], letter.as_str());
            assert_eq!(shown["collectedAt"], rfc3339(record.collected_at));
            assert_eq!(shown["client"], "maui", "the device session's client");
            assert_eq!(
                shown["osFamily"],
                serde_json::to_value(record.os_family).unwrap()
            );
            assert_eq!(shown["tier"], "ORDINARY");
            assert_eq!(shown["sealed"], record.seal_state == SealState::Sealed);
            assert_eq!(shown["keepUntil"], plus_months(record.collected_at, 3));
            // Exactly these properties, so nothing else can ride along.
            let mut names: Vec<&str> = shown
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            names.sort_unstable();
            assert_eq!(
                names,
                [
                    "client",
                    "collectedAt",
                    "id",
                    "keepUntil",
                    "letterId",
                    "osFamily",
                    "sealed",
                    "targetType",
                    "tier"
                ]
            );
        }
        assert_eq!(origins[1]["sealed"], true, "the letter's origin is sealed");

        // Nothing sealed and nothing of anyone else is in the answer.
        let text = res.text();
        let sealed = letter_record.sealed.as_deref().unwrap();
        assert!(sealed.starts_with("-----BEGIN 46HZ SEALED RECORD V4-----"));
        let signer = keys.seal.signer_fingerprint();
        for hidden in [
            WRITER_IP,
            "Mozilla",
            "Chrome/130",
            "BEGIN 46HZ SEALED",
            sealed,
            signer,
            keys.recipient_fingerprint.as_str(),
            letter_record.content_sha256.as_str(),
            comment_record.content_sha256.as_str(),
            "sealState",
            "sealSigner",
            "sealRecipients",
            "contentSha256",
            "troublingReason",
            "userId",
            writer.id.as_str(),
            responder.id.as_str(),
            stranger.id.as_str(),
            reply.as_str(),
            reply_record.id.as_str(),
        ] {
            assert!(!text.contains(hidden), "{hidden} is in the answer: {text}");
        }

        // The responder sees their reply's record only; the stranger none.
        let theirs = my_records(&app, &responder).await;
        let origins = theirs["origins"].as_array().unwrap();
        assert_eq!(origins.len(), 1, "{theirs}");
        assert_eq!(origins[0]["id"], reply_record.id.as_str());
        assert_eq!(origins[0]["targetType"], "REPLY");
        assert_eq!(origins[0]["letterId"], letter.as_str());
        assert_eq!(
            my_records(&app, &stranger).await["origins"],
            json!([]),
            "someone else's records are never listed"
        );

        // The cookie (web) authenticates like the bearer token.
        let web = app.get(RECORDS).user_cookie(&writer).send().await;
        web.assert_status(200);
        assert_eq!(web.json(), mine);

        // The contact and the retention months follow the live settings.
        app.set_settings(|s| {
            s.retention_appeal_contact = "  privacy@46hz.example ".into();
            s.origin_retention_months = 6;
        });
        let later = my_records(&app, &writer).await;
        assert_eq!(later["contact"], "privacy@46hz.example");
        assert_eq!(later["originRetentionMonths"], 6);
        assert_eq!(
            entry(&later, &letter_record)["keepUntil"],
            plus_months(letter_record.collected_at, 6)
        );
        app.close().await;
    }
}

#[tokio::test]
async fn my_records_outlive_the_letter_and_serve_suspended_users() {
    let keys = keys();
    for app in sealing_apps(&keys).await {
        let author = app.onboard().await;

        // A letter held as HIGH risk is troubling from its confirmation.
        app.advance(Duration::minutes(1));
        let high = submitted_letter(&app, &author, &format!("{LETTER} [HIGH]")).await;
        app.advance(Duration::minutes(1));
        let ordinary = submitted_letter(&app, &author, LETTER).await;
        let high_record = stored(&app, OriginTargetType::Letter, &high).await;
        let ordinary_record = stored(&app, OriginTargetType::Letter, &ordinary).await;
        let troubling_since = high_record
            .troubling_since
            .expect("a HIGH letter is troubling");

        let body = my_records(&app, &author).await;
        let shown = entry(&body, &high_record);
        assert_eq!(shown["tier"], "TROUBLING");
        assert_eq!(shown["letterId"], high.as_str());
        assert_eq!(shown["keepUntil"], plus_months(troubling_since, 12));
        // The reason and the time it became troubling stay with staff.
        assert!(shown.get("troublingReason").is_none() && shown.get("troublingSince").is_none());
        let shown = entry(&body, &ordinary_record);
        assert_eq!(shown["tier"], "ORDINARY");
        assert_eq!(
            shown["keepUntil"],
            plus_months(ordinary_record.collected_at, 3)
        );
        assert_eq!(body["sealedCopies"], json!([]));

        // The author deletes the troubling letter: its record stays (without
        // a letter to open) and the sealed copy is listed, never its content.
        app.advance(Duration::minutes(1));
        app.delete(&format!("/api/v1/letters/{high}"))
            .user(&author)
            .send()
            .await
            .assert_status(204);
        let items = app
            .storage()
            .list_sealed_items_for_letter(&high)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        let res = app.get(RECORDS).user(&author).send().await;
        res.assert_status(200);
        let body = res.json();
        let shown = entry(&body, &high_record);
        assert!(shown["letterId"].is_null(), "the letter is gone: {shown}");
        assert_eq!(shown["tier"], "TROUBLING");
        assert_eq!(shown["keepUntil"], plus_months(troubling_since, 12));
        assert_eq!(
            body["sealedCopies"],
            json!([{
                "id": items[0].id,
                "letterId": high,
                "deletedAt": rfc3339(items[0].created_at),
                "keepUntil": plus_months(items[0].troubling_since, 12)
            }])
        );
        let text = res.text();
        for hidden in [
            items[0].sealed.as_str(),
            items[0].content_sha256.as_str(),
            items[0].troubling_reason.as_str(),
            "BEGIN 46HZ SEALED",
            "[HIGH]",
            "lonely at work",
        ] {
            assert!(!text.contains(hidden), "{hidden} is in the answer: {text}");
        }

        // A suspended person may still see what is kept about them.
        app.storage()
            .suspend_user(
                &author.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        app.get("/api/v1/letters/inbox")
            .user(&author)
            .send()
            .await
            .assert_error(403, "SUSPENDED");
        let suspended = my_records(&app, &author).await;
        assert_eq!(suspended["origins"].as_array().unwrap().len(), 2);
        assert_eq!(suspended["sealedCopies"], body["sealedCopies"]);
        // Whatever the suspension did to the tier of the remaining record,
        // the answer says what is stored.
        let after = stored(&app, OriginTargetType::Letter, &ordinary).await;
        let shown = entry(&suspended, &after);
        assert_eq!(shown["tier"], after.tier.as_str());
        assert_eq!(
            shown["keepUntil"],
            serde_json::to_value(
                after
                    .tier
                    .retention_until(after.collected_at, after.troubling_since, 3, 12)
                    .map(rfc3339)
            )
            .unwrap()
        );
        app.close().await;
    }
}

/// The answer is a function of the caller's own rows and the live settings.
/// What other people do, what happens to their records and what staff look at
/// leaves it byte for byte the same.
///
/// Build D (P9) adds preservation requests and the provision register: extend
/// this test with a preservation request on the caller's letter and with a
/// provision that is not visible to them. Both must leave `before == after`.
#[tokio::test]
async fn my_records_do_not_change_with_what_others_or_staff_do() {
    let keys = keys();
    for app in sealing_apps(&keys).await {
        let me = app.onboard().await;
        let other = app.onboard().await;
        app.advance(Duration::minutes(1));
        let mine = approved_letter(&app, &me).await;

        let before = app.get(RECORDS).user(&me).send().await;
        before.assert_status(200);
        assert_eq!(
            app.get(RECORDS).user(&me).send().await.body,
            before.body,
            "asking twice gives the same bytes"
        );

        // Another person replies to my letter, writes a troubling letter,
        // deletes it (a sealed copy is kept of it) and is suspended.
        app.advance(Duration::minutes(1));
        replied(&app, &other, &mine).await;
        let theirs = submitted_letter(&app, &other, &format!("{LETTER} [HIGH]")).await;
        app.delete(&format!("/api/v1/letters/{theirs}"))
            .user(&other)
            .send()
            .await
            .assert_status(204);
        assert_eq!(
            app.storage()
                .list_sealed_items_for_letter(&theirs)
                .await
                .unwrap()
                .len(),
            1
        );
        app.storage()
            .suspend_user(
                &other.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();

        // Staff look at the compliance page, the users and my letter.
        for path in [
            "/api/v1/admin/compliance".to_owned(),
            "/api/v1/admin/users".to_owned(),
            format!("/api/v1/admin/letters/{mine}"),
            "/api/v1/admin/access-log".to_owned(),
        ] {
            app.get(&path).admin().send().await.assert_status(200);
        }

        let after = app.get(RECORDS).user(&me).send().await;
        after.assert_status(200);
        assert_eq!(
            after.body,
            before.body,
            "before: {}\nafter: {}",
            before.text(),
            after.text()
        );
        app.close().await;
    }
}

#[tokio::test]
async fn my_records_are_rate_limited_per_user() {
    let app = TestApp::builder()
        .settings(|s| s.write_letter_max_requests = 2)
        .build()
        .await;
    let user = app.onboard().await;
    let other = app.onboard().await;
    for _ in 0..2 {
        app.get(RECORDS).user(&user).send().await.assert_status(200);
    }
    let limited = app.get(RECORDS).user(&user).send().await;
    limited.assert_error(429, "RATE_LIMITED");
    let retry: u64 = limited.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry), "{retry}");
    // Its own key: another person, and the same person's letters, go on.
    app.get(RECORDS)
        .user(&other)
        .send()
        .await
        .assert_status(200);
    preview(&app, &user, LETTER).await;
    app.close().await;
}
