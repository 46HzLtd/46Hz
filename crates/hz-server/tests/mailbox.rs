//! Deleting a whole mailbox over HTTP: the person themselves
//! (`GET /session/mailbox`, `POST /session/mailbox/delete`, suspended people too) and an admin on
//! their request (`POST /admin/users/{id}/delete`). Scenarios run on the
//! embedded engine and, with `HZ_TEST_DATABASE_URL`, on Postgres.
//!
//! The seal keys here are throwaway keys made for the test. Nothing in these
//! tests (or in the server) opens a seal.

mod flow;

use std::sync::Arc;
use std::time::SystemTime;

use chrono::{Duration, Months};
use flow::*;
use hz_core::StaffRole;
use hz_seal::{SealKeys, SealSigner};
use hz_server::api::rfc3339;
use hz_server::origin::OriginSeal;
use hz_server::testing::{TestApp, TestUser};
use serde_json::{Value, json};

const MAILBOX: &str = "/api/v1/session/mailbox";
const DELETE: &str = "/api/v1/session/mailbox/delete";
const USERS: &str = "/api/v1/admin/users";

/// A throwaway representative key and server signing key.
fn seal() -> Arc<OriginSeal> {
    let recipient = representative_key("46Hz representative (mailbox test) <rep@example.invalid>");
    let public = public_armored(&recipient);
    let keys = SealKeys::from_armored(&[&public], SystemTime::now()).unwrap();
    let generated = SealSigner::generate("mailbox-test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    Arc::new(OriginSeal::new(keys, signer).unwrap())
}

async fn apps() -> Vec<TestApp> {
    let seal = seal();
    TestApp::engines_with(|b| {
        b.seal(Arc::clone(&seal))
            .settings(|s| s.write_letter_max_requests = 100)
    })
    .await
}

async fn suspend(app: &TestApp, user: &TestUser) {
    app.storage()
        .suspend_user(
            &user.id,
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            app.now(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_person_deletes_their_mailbox_for_good() {
    for app in apps().await {
        app.set_settings(|s| s.retention_appeal_contact = "  privacy@example.com ".into());
        let leaving = app.onboard().await;
        let other = app.onboard().await;
        let own = approved_letter(&app, &leaving).await;
        let high = submitted_letter(&app, &leaving, &format!("{LETTER} [HIGH]")).await;
        let answered = approved_letter(&app, &other).await;
        let reply = replied(&app, &leaving, &answered).await;
        approve_reply(&app, &reply).await;
        app.advance(Duration::minutes(30));

        // What goes and what stays, before anything is deleted.
        let high_origin = app
            .storage()
            .list_origin_records(hz_core::OriginTargetType::Letter, &high)
            .await
            .unwrap()
            .remove(0);
        let until = high_origin
            .troubling_since
            .unwrap()
            .checked_add_months(Months::new(12))
            .unwrap();
        assert_eq!(
            get_json(&app, &leaving, MAILBOX).await,
            json!({
                "anonymousHandle": leaving.handle,
                "letters": 2,
                "replies": 1,
                "comments": 0,
                "retainedLetters": 1,
                "retainedUntil": rfc3339(until),
                "contact": "privacy@example.com"
            })
        );
        assert_eq!(
            get_json(&app, &other, MAILBOX).await["retainedUntil"],
            Value::Null
        );

        // Nobody deletes a mailbox without its session.
        app.post(DELETE)
            .json(&json!({"anonymousHandle": leaving.handle}))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        // Nor another one than they were shown: this browser may have opened
        // it in another tab since.
        for (sent, code) in [
            (json!({"anonymousHandle": other.handle}), "mismatch"),
            (json!({}), "type"),
        ] {
            let res = app.post(DELETE).user(&leaving).json(&sent).send().await;
            res.assert_status(422);
            assert_eq!(fields(&res), vec![field("anonymousHandle", code)]);
        }
        assert!(app.storage().get_user(&leaving.id).await.unwrap().is_some());
        app.get(MAILBOX)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");

        // Both devices end: the one that asks and the one that listens.
        let recovered = app
            .post("/api/v1/session/recover")
            .json(&json!({"migrationCode": leaving.migration_code}))
            .send()
            .await;
        recovered.assert_status(200);
        let second_device = recovered.json()["sessionToken"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut stream = app
            .get("/api/v1/events/stream")
            .user(&leaving)
            .stream()
            .await;
        assert_eq!(stream.status, 200);
        let mut peer = app.get("/api/v1/events/stream").user(&other).stream().await;

        let res = app
            .post(DELETE)
            .user_cookie(&leaving)
            .json(&json!({"anonymousHandle": leaving.handle}))
            .send()
            .await;
        res.assert_status(204);
        assert_eq!(
            res.header("clear-site-data"),
            Some("\"cookies\", \"storage\", \"cache\"")
        );
        assert!(
            res.set_cookies()
                .iter()
                .any(|c| c.starts_with("46hz_session=;") && c.contains("Max-Age=0")),
            "{:?}",
            res.set_cookies()
        );
        assert!(stream.ends_within(FRAME_WAIT).await, "their stream ends");
        let frame = peer.next_event("lease.updated", FRAME_WAIT).await.unwrap();
        assert!(frame.contains(&own), "peers drop the letter: {frame}");
        assert!(!frame.contains(&leaving.id), "{frame}");

        // The session, the code and every page of theirs are gone.
        app.get("/api/v1/letters/inbox")
            .bearer(&second_device)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.get("/api/v1/letters/inbox")
            .user(&leaving)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.post(DELETE)
            .user(&leaving)
            .json(&json!({"anonymousHandle": leaving.handle}))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        let again = app
            .post("/api/v1/session/recover")
            .json(&json!({"migrationCode": leaving.migration_code}))
            .send()
            .await;
        assert!(!again.text().contains(&leaving.id));
        assert_ne!(again.status, 200, "the code opens nothing");
        assert!(app.storage().get_user(&leaving.id).await.unwrap().is_none());

        // The other person keeps their letter, without the reply.
        let detail = get_json(&app, &other, &format!("/api/v1/letters/{answered}")).await;
        assert_eq!(detail["replies"], json!([]));
        assert_eq!(
            audit_actions(&app, &leaving.id).await,
            vec!["MAILBOX_DELETED"]
        );
        // Only the letter held for a safety review left a sealed copy.
        let kept = app.storage().list_sealed_items(0).await.unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].letter_id, high);
        app.close().await;
    }
}

/// A double tap, or two devices at once: every answer is "gone" or "no
/// session", never an error, and it is recorded once.
#[tokio::test]
async fn deleting_twice_at_once_is_no_error() {
    for app in apps().await {
        let leaving = app.onboard().await;
        approved_letter(&app, &leaving).await;
        let body = json!({"anonymousHandle": leaving.handle});
        let send = || app.post(DELETE).user(&leaving).json(&body).send();
        let (a, b, c) = tokio::join!(send(), send(), send());
        let answers = [a.status, b.status, c.status];
        assert!(
            answers.iter().all(|s| [204, 401].contains(&s.as_u16())),
            "{answers:?}"
        );
        assert!(answers.iter().any(|s| s.as_u16() == 204), "{answers:?}");
        assert_eq!(
            audit_actions(&app, &leaving.id).await,
            vec!["MAILBOX_DELETED"]
        );
        app.close().await;
    }
}

#[tokio::test]
async fn a_suspended_person_may_still_leave() {
    for app in apps().await {
        let leaving = app.onboard().await;
        approved_letter(&app, &leaving).await;
        suspend(&app, &leaving).await;
        app.get("/api/v1/letters/inbox")
            .user(&leaving)
            .send()
            .await
            .assert_error(403, "SUSPENDED");
        let contents = get_json(&app, &leaving, MAILBOX).await;
        assert_eq!(
            contents["retainedLetters"], 1,
            "a suspension holds what they wrote for a safety review"
        );
        app.post(DELETE)
            .user(&leaving)
            .json(&json!({"anonymousHandle": leaving.handle}))
            .send()
            .await
            .assert_status(204);
        assert!(app.storage().get_user(&leaving.id).await.unwrap().is_none());
        assert_eq!(app.storage().list_sealed_items(0).await.unwrap().len(), 1);
        app.close().await;
    }
}

#[tokio::test]
async fn an_admin_deletes_a_mailbox_on_request() {
    for app in apps().await {
        let leaving = app.onboard().await;
        let other = app.onboard().await;
        let letter = approved_letter(&app, &leaving).await;
        let handle = leaving.handle.clone();
        let path = format!("{USERS}/{}/delete", leaving.id);
        let body = json!({"anonymousHandle": handle, "reason": " 본인 요청 (이메일) "});

        // Found by the handle the person names.
        let code = handle.split(' ').next_back().unwrap().to_lowercase();
        let found = app
            .get(&format!("{USERS}?handle={code}"))
            .admin()
            .send()
            .await;
        found.assert_status(200);
        assert!(ids(&found.json()["items"]).contains(&leaving.id));
        let nobody = app.get(&format!("{USERS}?handle=%25")).admin().send().await;
        assert_eq!(nobody.json()["items"], json!([]));
        let everyone = app.get(&format!("{USERS}?handle=")).admin().send().await;
        assert_eq!(ids(&everyone.json()["items"]).len(), 2);
        let long = app
            .get(&format!("{USERS}?handle={}", "a".repeat(65)))
            .admin()
            .send()
            .await;
        assert_eq!(fields(&long), vec![field("handle", "length_0_64")]);

        // Only an admin, only with the handle typed again and a reason.
        app.post(&path)
            .moderator()
            .json(&body)
            .send()
            .await
            .assert_error(403, "FORBIDDEN");
        app.post(&path)
            .user(&leaving)
            .json(&body)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        let wrong = other.handle.clone();
        for (sent, refused) in [
            (
                json!({"anonymousHandle": wrong, "reason": "r"}),
                field("anonymousHandle", "mismatch"),
            ),
            (
                json!({"anonymousHandle": handle, "reason": "  "}),
                field("reason", "length_1_800"),
            ),
            (json!({"anonymousHandle": handle}), field("reason", "type")),
        ] {
            let res = app.post(&path).admin().json(&sent).send().await;
            res.assert_status(422);
            assert_eq!(fields(&res), vec![refused], "{sent}");
        }
        assert!(app.storage().get_user(&leaving.id).await.unwrap().is_some());

        app.post(&path)
            .admin()
            .json(&body)
            .send()
            .await
            .assert_status(204);
        app.get("/api/v1/session/records")
            .user(&leaving)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.post(&path)
            .admin()
            .json(&body)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        assert!(app.storage().get_user(&other.id).await.unwrap().is_some());

        // The audit log names the admin and the reason; the letter only says
        // that it went with the mailbox.
        let log = app
            .get(&format!(
                "/api/v1/admin/moderation-log?targetType=USER&targetId={}",
                leaving.id
            ))
            .moderator()
            .send()
            .await
            .json();
        let event = &log["items"][0];
        assert_eq!(event["action"], "MAILBOX_DELETED");
        assert_eq!(event["reason"], "본인 요청 (이메일)");
        assert_eq!(event["actorRole"], "ADMIN");
        assert!(event["actorId"].is_string());
        assert_eq!(
            audit_actions(&app, &letter).await.first().unwrap(),
            "DELETED_WITH_MAILBOX"
        );
        // And the staff access log names whose mailbox it was.
        let access = app
            .get("/api/v1/admin/access-log?limit=50")
            .admin()
            .send()
            .await
            .json();
        assert!(
            access["items"].as_array().unwrap().iter().any(|row| {
                row["task"] == "POST /api/v1/admin/users/{id}/delete"
                    && row["targetUserId"] == leaving.id.as_str()
                    && row["outcome"] == "ALLOWED"
            }),
            "{access}"
        );
        app.close().await;
    }
}
