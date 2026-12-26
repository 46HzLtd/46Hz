//! AI key binding end to end (contract §11): an environment key
//! (`GEMINI_API_KEY` / `OPENAI_API_KEY` / `AI_API_KEY`) is only ever sent to
//! the environment's own endpoint. An ADMIN who points `aiBaseUrl` at another
//! host without typing a key gets an unconfigured engine — the probe and the
//! live letter pipeline send nothing there. Runs the real
//! `hz_ai::LlmMiddleware` behind the router against a local mock provider,
//! on the embedded engine and, with `HZ_TEST_DATABASE_URL`, on Postgres.

use std::sync::Arc;

use hz_ai::{AiEnv, LlmMiddleware};
use hz_core::ai::AiMiddleware;
use hz_server::serve::AiSource;
use hz_server::testing::TestApp;
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const ENV_KEY: &str = "server-only-env-key-0123456789";
const TYPED_KEY: &str = "admin-typed-key-for-the-collector";
const LETTER: &str =
    "I have been feeling a little lonely at work lately, and writing this down helps me.";

fn provider_env() -> AiEnv {
    AiEnv {
        gemini_api_key: Some(ENV_KEY.into()),
        openai_api_key: Some(ENV_KEY.into()),
        ai_api_key: Some(ENV_KEY.into()),
        ..AiEnv::new()
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("http client")
}

async fn apps() -> Vec<TestApp> {
    TestApp::engines_with(|builder| {
        builder.ai_from_settings(|settings| {
            Arc::new(LlmMiddleware::with_client(
                client(),
                settings,
                provider_env(),
            )) as Arc<dyn AiMiddleware>
        })
    })
    .await
}

fn carries(req: &Request, secret: &str) -> bool {
    req.headers
        .values()
        .any(|v| v.to_str().unwrap_or_default().contains(secret))
        || String::from_utf8_lossy(&req.body).contains(secret)
}

#[tokio::test]
async fn a_saved_foreign_base_url_never_receives_the_env_key() {
    let collector = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output_text": "{}"})))
        .mount(&collector)
        .await;
    for app in apps().await {
        let writer = app.onboard().await;
        for (provider, base_url) in [
            ("gemini", collector.uri()),
            ("openai", format!("{}/v1", collector.uri())),
        ] {
            // 1. ADMIN points the engine at a foreign host without a key.
            app.put("/api/v1/admin/settings")
                .admin()
                .json(&json!({"aiDefaultProvider": provider, "aiBaseUrl": base_url}))
                .send()
                .await
                .assert_status(200);
            // 2. The probe, with the saved values and as a masked draft.
            for body in [
                json!({"provider": provider}),
                json!({"provider": provider, "baseUrl": base_url, "apiKey": "********"}),
            ] {
                let probe = app
                    .post("/api/v1/admin/ai/test-connection")
                    .admin()
                    .json(&body)
                    .send()
                    .await;
                probe.assert_status(400);
                assert_eq!(probe.json()["message"], "UNCONFIGURED", "{provider}");
                assert!(!probe.text().contains(ENV_KEY));
            }
            // 3. A letter preview runs the offline safety net instead.
            let preview = app
                .post("/api/v1/letters/preview")
                .user(&writer)
                .json(&json!({"rawText": LETTER, "language": "en_US"}))
                .send()
                .await;
            preview.assert_status(201);
            assert_eq!(
                preview.json()["analysis"]["aiMode"],
                "OFFLINE_FALLBACK",
                "{provider}"
            );
        }
        app.close().await;
    }
    let received = collector.received_requests().await.expect("recording");
    assert!(
        received.iter().all(|r| !carries(r, ENV_KEY)),
        "the env key reached the foreign host"
    );
    assert!(received.is_empty(), "nothing is sent without a typed key");

    // Control: a key typed by the ADMIN together with that URL is used.
    let app = apps().await.remove(0);
    app.put("/api/v1/admin/settings")
        .admin()
        .json(&json!({
            "aiDefaultProvider": "gemini",
            "aiBaseUrl": collector.uri(),
            "aiApiKey": TYPED_KEY
        }))
        .send()
        .await
        .assert_status(200);
    app.post("/api/v1/admin/ai/test-connection")
        .admin()
        .json(&json!({"provider": "gemini"}))
        .send()
        .await;
    let received = collector.received_requests().await.expect("recording");
    assert!(!received.is_empty(), "the typed key reaches its own URL");
    assert!(received.iter().all(|r| carries(r, TYPED_KEY)));
    assert!(received.iter().all(|r| !carries(r, ENV_KEY)));
    app.close().await;
}

/// `AI_PROVIDER` beats the provider an ADMIN picked. An empty probe asks the AI
/// that letters really go to and names it; naming the picked one does not.
#[tokio::test]
async fn an_empty_probe_asks_the_ai_in_use() {
    let in_use = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": "{\"status\":\"ok\",\"message\":\"ready\"}"}}]
        })))
        .mount(&in_use)
        .await;
    let env = AiEnv {
        ai_provider: Some("openai".into()),
        openai_api_key: Some(ENV_KEY.into()),
        openai_base_url: Some(format!("{}/v1", in_use.uri())),
        ..AiEnv::new()
    };
    let apps = TestApp::engines_with(|builder| {
        let env = env.clone();
        builder.ai_from_settings(move |settings| {
            Arc::new(LlmMiddleware::with_client(client(), settings, env)) as Arc<dyn AiMiddleware>
        })
    })
    .await;
    for app in apps {
        let probe = |body: serde_json::Value| {
            app.post("/api/v1/admin/ai/test-connection")
                .admin()
                .json(&body)
                .send()
        };
        let live = probe(json!({})).await;
        live.assert_status(200);
        assert_eq!(live.json()["provider"], "openai");
        assert_eq!(live.json()["message"], "OK");
        let picked = probe(json!({"provider": "gemini"})).await;
        picked.assert_status(400);
        assert_eq!(picked.json()["message"], "UNCONFIGURED");
        app.close().await;
    }
}

/// The operator's own `settings.toml` `[ai] base_url` is trusted like the
/// environment: an env key keeps working with it (the shipped
/// `settings.toml` asks for keys in the environment), while a base URL an
/// ADMIN saves later never receives the env key.
#[tokio::test]
async fn the_env_key_follows_the_operator_toml_base_url() {
    let operator = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"choices": [{"message": {"content": "{}"}}]})),
        )
        .mount(&operator)
        .await;
    let collector = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&collector)
        .await;
    let base_url = format!("{}/v1", operator.uri());
    let dir = tempfile::tempdir().unwrap();
    let toml = dir.path().join("settings.toml");
    std::fs::write(
        &toml,
        format!("[ai]\ndefault_provider = \"openai\"\nbase_url = \"{base_url}\"\n"),
    )
    .unwrap();
    // Only the key is in the environment: no OPENAI_BASE_URL / AI_BASE_URL.
    let env = AiEnv {
        openai_api_key: Some(ENV_KEY.into()),
        ..AiEnv::new()
    };
    let apps = TestApp::engines_with(|builder| {
        let (toml, base_url) = (toml.clone(), base_url.clone());
        builder
            .config(move |c| c.settings_path = Some(toml))
            // What the layered boot load leaves live: the toml values.
            .settings(move |s| {
                s.ai_default_provider = "openai".into();
                s.ai_base_url = base_url;
            })
            .ai_source(AiSource::llm_middleware(env.clone()))
    })
    .await;
    for app in apps {
        // The operator's URL works with the env key.
        let before = operator.received_requests().await.unwrap().len();
        app.post("/api/v1/admin/ai/test-connection")
            .admin()
            .json(&json!({"provider": "openai"}))
            .send()
            .await;
        let received = operator.received_requests().await.expect("recording");
        assert!(
            received.len() > before,
            "the env key reached the operator URL"
        );
        assert!(received.iter().all(|r| carries(r, ENV_KEY)));

        // An ADMIN moves the URL: the env key stays home.
        app.put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"aiBaseUrl": format!("{}/v1", collector.uri())}))
            .send()
            .await
            .assert_status(200);
        let probe = app
            .post("/api/v1/admin/ai/test-connection")
            .admin()
            .json(&json!({"provider": "openai"}))
            .send()
            .await;
        probe.assert_status(400);
        assert_eq!(probe.json()["message"], "UNCONFIGURED");
        assert!(
            collector.received_requests().await.unwrap().is_empty(),
            "nothing is sent to an admin-edited URL without a typed key"
        );
        app.close().await;
    }
}
