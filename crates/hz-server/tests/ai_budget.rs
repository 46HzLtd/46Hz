//! The monthly limit on what the external AI costs (`aiMonthlyBudgetUsd`) and
//! the daily one of a person (`aiMaxPerUserDaily`), end to end: the real
//! `hz_ai::LlmMiddleware` against a local stand-in for the provider, on the
//! embedded engine and, with `HZ_TEST_DATABASE_URL`, on Postgres.

mod flow;

use std::sync::atomic::{AtomicUsize, Ordering};

use hz_ai::AiEnv;
use hz_core::EditableSystemSettings;
use hz_server::serve::AiSource;
use hz_server::testing::{TestApp, TestUser};
use serde_json::{Value, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const LETTER: &str =
    "I have been feeling a little lonely at work lately, and writing this down helps me.";

/// Every answer costs exactly one cent at 2 and 10 dollars a million tokens.
async fn provider() -> MockServer {
    let server = MockServer::start().await;
    let checked = json!({
        "processedText": LETTER, "emotionTags": ["lonely"], "situationTags": ["work"],
        "desiredReplyType": "COMFORT", "flaggedTerms": [],
        "level": "NORMAL", "reasons": [], "peerSafe": true,
        "risk": {"level": "NORMAL", "reasons": [], "peerSafe": true}
    });
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": checked.to_string()}}],
            "usage": {"prompt_tokens": 1_000, "completion_tokens": 800}
        })))
        .mount(&server)
        .await;
    server
}

fn priced(s: &mut EditableSystemSettings) {
    s.ai_default_provider = "openai".into();
    s.ai_input_price_usd = 2.0;
    s.ai_output_price_usd = 10.0;
}

async fn apps(server: &MockServer) -> Vec<TestApp> {
    let env = AiEnv {
        openai_api_key: Some("only-for-the-stand-in".into()),
        openai_base_url: Some(format!("{}/v1", server.uri())),
        ..AiEnv::new()
    };
    TestApp::engines_with(|builder| {
        builder
            .settings(priced)
            .ai_source(AiSource::llm_middleware(env.clone()))
    })
    .await
}

async fn asked(server: &MockServer) -> usize {
    server.received_requests().await.expect("recording").len()
}

/// `writer` previews a letter, a new one each time.
async fn preview(app: &TestApp, writer: &TestUser) -> Value {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let preview = app
        .post("/api/v1/letters/preview")
        .user(writer)
        .json(&json!({"rawText": format!("{LETTER} Page {number}."), "language": "en_US"}))
        .send()
        .await;
    preview.assert_status(201);
    preview.json()
}

async fn usage(app: &TestApp) -> Value {
    let usage = app.get("/api/v1/admin/ai/usage").admin().send().await;
    usage.assert_status(200);
    usage.json()
}

async fn paused_until(app: &TestApp) -> Value {
    let dashboard = app
        .get("/api/v1/admin/dashboard?tz=UTC")
        .moderator()
        .send()
        .await;
    dashboard.assert_status(200);
    dashboard.json()["aiPausedUntil"].clone()
}

#[tokio::test]
async fn at_the_limit_the_ai_rests_until_the_next_month_and_letters_go_on() {
    let server = provider().await;
    for app in apps(&server).await {
        // Tests begin on 1 March 2026, 09:00 UTC.
        let before = asked(&server).await;
        let writer = app.onboard().await;
        app.put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"aiMonthlyBudgetUsd": 0.02}))
            .send()
            .await
            .assert_status(200);
        let none = usage(&app).await;
        assert_eq!(
            none,
            json!({
                "thisMonth": {"month": "2026-03", "calls": 0, "inputTokens": 0, "outputTokens": 0, "costUsd": 0.0},
                "budgetUsd": 0.02, "spent": false, "resetsAt": "2026-04-01T00:00:00.000Z", "earlier": []
            })
        );
        assert_eq!(paused_until(&app).await, Value::Null);

        // The first letter: its check, and its Korean translation for staff,
        // which this stand-in answers without a text.
        assert_eq!(preview(&app, &writer).await["analysis"]["aiMode"], "ONLINE");
        let first = asked(&server).await - before;
        assert!((1..=2).contains(&first), "{first} calls");
        while !usage(&app).await["spent"].as_bool().unwrap() {
            preview(&app, &writer).await;
        }
        let spent = usage(&app).await;
        let calls = asked(&server).await - before;
        assert_eq!(spent["thisMonth"]["calls"], json!(calls));
        assert_eq!(spent["thisMonth"]["inputTokens"], json!(1_000 * calls));
        assert_eq!(spent["thisMonth"]["costUsd"], json!(0.01 * calls as f64));
        assert_eq!(paused_until(&app).await, "2026-04-01T00:00:00.000Z");

        // Not one call more. The letter is written, masked and held for a
        // person, like every letter while the AI is off.
        let held = preview(&app, &writer).await;
        assert_eq!(held["analysis"]["aiMode"], "DISABLED");
        assert_eq!(held["analysis"]["risk"]["level"], "SENSITIVE");
        let (id, text) = (held["id"].as_str().unwrap(), held["processedText"].as_str());
        let confirmed = flow::confirm(&app, &writer, id, text.unwrap()).await;
        confirmed.assert_status(200);
        assert_eq!(confirmed.json()["letter"]["status"], "PENDING");
        // No screen offers a helper that would not come.
        let config = app.get("/api/v1/config/public").send().await.json();
        assert_eq!(config["ai"]["enabled"], json!(false));
        assert_eq!(config["ai"]["writingSparks"], json!(false));
        let sparks = app
            .post("/api/v1/ai/writing-sparks")
            .user(&writer)
            .json(&json!({"mood": "tired"}))
            .send()
            .await;
        sparks.assert_status(200);
        assert_eq!(asked(&server).await - before, calls);
        // The settings themselves stay as the operator left them.
        let settings = app.get("/api/v1/admin/settings").admin().send().await;
        assert_eq!(settings.json()["settings"]["enableAi"], json!(true));

        // A higher limit opens it at once.
        app.set_settings(|s| s.ai_monthly_budget_usd = 10.0);
        assert_eq!(preview(&app, &writer).await["analysis"]["aiMode"], "ONLINE");
        assert_eq!(paused_until(&app).await, Value::Null);
        app.set_settings(|s| s.ai_monthly_budget_usd = 0.02);
        assert_eq!(
            preview(&app, &writer).await["analysis"]["aiMode"],
            "DISABLED"
        );

        // Midnight UTC on 1 April: a new account, the old one on record.
        app.advance(chrono::Duration::days(31));
        let april = usage(&app).await;
        assert_eq!(april["thisMonth"]["month"], "2026-04");
        assert_eq!(april["thisMonth"]["calls"], json!(0));
        assert_eq!(april["spent"], json!(false));
        assert_eq!(april["resetsAt"], "2026-05-01T00:00:00.000Z");
        assert_eq!(april["earlier"][0]["month"], "2026-03");
        let writer = app.onboard().await;
        assert_eq!(preview(&app, &writer).await["analysis"]["aiMode"], "ONLINE");

        // A restart forgets neither month.
        let known = usage(&app).await;
        let mut app = app;
        app.restart().await;
        assert_eq!(usage(&app).await, known);
        assert_ne!(known["thisMonth"]["calls"], json!(0));
        app.close().await;
    }
}

#[tokio::test]
async fn nobody_uses_up_the_month_for_everyone() {
    let server = provider().await;
    for app in apps(&server).await {
        app.set_settings(|s| {
            s.ai_max_per_user_daily = 5;
            s.write_letter_max_requests = 100;
        });
        let (busy, other) = (app.onboard().await, app.onboard().await);
        let before = asked(&server).await;
        for _ in 0..12 {
            preview(&app, &busy).await;
        }
        assert_eq!(asked(&server).await - before, 5, "five a day, not one more");
        // They are not refused; their letter waits for a person.
        let held = preview(&app, &busy).await;
        assert_eq!(held["analysis"]["aiMode"], "OFFLINE_FALLBACK");
        assert_eq!(held["analysis"]["risk"]["level"], "SENSITIVE");
        // Everyone else goes on.
        assert_eq!(preview(&app, &other).await["analysis"]["aiMode"], "ONLINE");
        app.close().await;
    }
}

#[tokio::test]
async fn the_account_is_for_admins_and_a_limit_needs_its_prices() {
    let app = TestApp::new().await;
    app.get("/api/v1/admin/ai/usage")
        .send()
        .await
        .assert_status(401);
    app.get("/api/v1/admin/ai/usage")
        .moderator()
        .send()
        .await
        .assert_error(403, "FORBIDDEN");
    let refused = app
        .put("/api/v1/admin/settings")
        .admin()
        .json(&json!({"aiMonthlyBudgetUsd": 50}))
        .send()
        .await;
    refused.assert_status(422);
    let mut fields = refused.error_fields();
    fields.sort();
    let needed = |field: &str| (field.to_owned(), "needed_for_budget".to_owned());
    assert_eq!(
        fields,
        [needed("aiInputPriceUsd"), needed("aiOutputPriceUsd")]
    );
    app.close().await;
}
