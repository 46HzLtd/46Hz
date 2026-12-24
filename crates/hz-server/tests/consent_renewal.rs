//! Asking again for the consent to the processing of sensitive information
//! after its wording changed (`REQUIRED_CONSENT_VERSION`): nothing new is
//! taken in until the person agrees, and everything else stays open.
//! Scenarios run on the embedded engine and, with `HZ_TEST_DATABASE_URL`, on
//! Postgres.

mod flow;

use axum::http::Method;
use flow::*;
use hz_core::{ModerationTargetType, SENSITIVE_CONSENT_VERSION, StaffRole};
use hz_server::testing::{TestApp, TestUser};
use hz_storage::ModerationLogQuery;
use serde_json::{Value, json};

const CONSENT: &str = "/api/v1/session/consent";
/// Later than every version a build ships.
const NEWER: &str = "2999-01-01";

/// Servers that ask for [`NEWER`], and people who agreed to today's wording.
async fn apps() -> Vec<TestApp> {
    TestApp::engines_with(|b| {
        b.config(|c| c.required_consent_version = Some(NEWER.to_owned()))
            .settings(|s| s.write_letter_max_requests = 100)
    })
    .await
}

async fn agree(app: &TestApp, user: &TestUser, version: &str) -> Value {
    let res = app
        .post(CONSENT)
        .user(user)
        .json(&json!({"sensitiveConsent": true, "consentVersion": version}))
        .send()
        .await;
    res.assert_status(200);
    res.json()
}

#[tokio::test]
async fn nothing_new_is_taken_in_before_the_person_agrees_again() {
    for app in apps().await {
        let writer = app.onboard().await;
        let other = app.onboard().await;
        // Written while the consent was good.
        agree(&app, &writer, NEWER).await;
        agree(&app, &other, NEWER).await;
        let own = approved_letter(&app, &writer).await;
        let theirs = approved_letter(&app, &other).await;
        let reply = replied(&app, &writer, &theirs).await;
        app.storage()
            .renew_consent(&writer.id, SENSITIVE_CONSENT_VERSION, app.now())
            .await
            .unwrap();

        let me = get_json(&app, &writer, "/api/v1/session/me").await;
        assert_eq!(me["user"]["consentRenewal"], NEWER);
        let refused = [
            ("/api/v1/letters/preview", json!({"rawText": LETTER})),
            (
                "/api/v1/letters",
                json!({"letterId": own, "processedText": LETTER}),
            ),
            (
                "/api/v1/replies",
                json!({"letterId": theirs, "rawText": REPLY, "coachedText": REPLY}),
            ),
            (
                "/api/v1/replies/coach",
                json!({"letterId": theirs, "rawText": REPLY}),
            ),
            (&format!("/api/v1/letters/{theirs}/claim"), json!({})),
            (
                &format!("/api/v1/letters/{own}/comments"),
                json!({"selectedText": "a", "content": "b"}),
            ),
            ("/api/v1/ai/writing-sparks", json!({})),
            ("/api/v1/ai/anonymize", json!({"text": LETTER})),
        ];
        for (path, body) in &refused {
            let res = app.post(path).user(&writer).json(body).send().await;
            res.assert_error(403, "CONSENT_REQUIRED");
            // In words too, like every refusal a person may meet.
            let message = res.json()["error"]["message"].clone();
            assert!(message.as_str().is_some_and(|m| m.len() > 20), "{message}");
        }

        // Reading, helping, changing settings, reporting and deleting go on.
        for path in [
            "/api/v1/letters/inbox",
            &format!("/api/v1/letters/{own}"),
            "/api/v1/reply-pool",
            "/api/v1/session/records",
            "/api/v1/session/mailbox",
            "/api/v1/support-resources",
        ] {
            app.get(path).user(&writer).send().await.assert_status(200);
        }
        app.patch("/api/v1/session/preferences")
            .user(&writer)
            .json(&json!({"theme": "dark"}))
            .send()
            .await
            .assert_status(200);
        app.delete(&format!("/api/v1/replies/{reply}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);
        app.delete(&format!("/api/v1/letters/{own}"))
            .user(&writer)
            .send()
            .await
            .assert_status(204);

        // Having agreed, the person writes on; so does whoever agreed before.
        assert!(
            agree(&app, &writer, NEWER)
                .await
                .get("consentRenewal")
                .is_none()
        );
        for person in [&writer, &other] {
            preview(&app, person, &format!("Another evening. {LETTER}")).await;
        }
        app.close().await;
    }
}

#[tokio::test]
async fn the_consent_is_given_to_the_wording_that_is_asked_for_and_leaves_a_trace() {
    for app in apps().await {
        let user = app.onboard().await;
        app.request(Method::POST, CONSENT)
            .json(&json!({"sensitiveConsent": true, "consentVersion": NEWER}))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        for (body, field, code) in [
            (
                json!({"consentVersion": NEWER}),
                "sensitiveConsent",
                "required",
            ),
            (
                json!({"sensitiveConsent": false, "consentVersion": NEWER}),
                "sensitiveConsent",
                "required",
            ),
            (json!({"sensitiveConsent": true}), "consentVersion", "type"),
            (
                json!({"sensitiveConsent": true, "consentVersion": "no spaces"}),
                "consentVersion",
                "invalid",
            ),
            // A client whose text is older cannot agree to the newer one.
            (
                json!({"sensitiveConsent": true, "consentVersion": SENSITIVE_CONSENT_VERSION}),
                "consentVersion",
                "outdated",
            ),
        ] {
            let res = app.post(CONSENT).user(&user).json(&body).send().await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(
                res.error_fields(),
                vec![(field.to_owned(), code.to_owned())],
                "{body}"
            );
        }

        app.advance(chrono::Duration::minutes(5));
        agree(&app, &user, NEWER).await;
        let given = app.now();
        app.advance(chrono::Duration::minutes(5));
        agree(&app, &user, NEWER).await;
        let stored = app.storage().get_user(&user.id).await.unwrap().unwrap();
        assert_eq!(stored.consent_version.as_deref(), Some(NEWER));
        assert_eq!(stored.sensitive_consent_at, Some(given), "asked twice");
        let events = app
            .storage()
            .list_moderation_events(ModerationLogQuery {
                target_type: Some(ModerationTargetType::User),
                target_id: Some(user.id.clone()),
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            (
                events[0].action.as_str(),
                events[0].previous_status.as_deref(),
                events[0].new_status.as_deref()
            ),
            (
                "CONSENT_RENEWED",
                Some(SENSITIVE_CONSENT_VERSION),
                Some(NEWER)
            )
        );

        // Suspended people are asked too, and stay suspended.
        app.storage()
            .suspend_user(
                &user.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        assert_eq!(agree(&app, &user, "2999-01-02").await["suspended"], true);
        app.close().await;
    }
}

/// Today nobody is asked: every consent ever given is still good.
#[tokio::test]
async fn a_server_that_asks_for_nothing_never_says_so() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let me = get_json(&app, &user, "/api/v1/session/me").await;
        assert!(me["user"].get("consentRenewal").is_none());
        preview(&app, &user, LETTER).await;
        app.close().await;
    }
}
