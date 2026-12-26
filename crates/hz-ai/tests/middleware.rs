//! End-to-end behaviour of `LlmMiddleware` against a local wiremock
//! provider (spec §12.3–§12.6, adapted to the v1 fail-safe decisions).

use std::time::{Duration, Instant};

use hz_ai::prompts::{CLASSIFY_RISK_SCHEMA, PROCESS_LETTER_SCHEMA};
use hz_ai::{AiEnv, LlmMiddleware};
use hz_core::ai::{
    AiConnectionOverrides, AiMiddleware, AiMode, AiRefusal, AnonymizationInput, CoachReplyInput,
    ProcessLetterInput, ReframingTone, ResonanceCandidate, ResonanceMatchInput,
    RiskClassificationInput, ToneMetrics, WritingSparksInput,
};
use hz_core::domain::{ReplyType, RiskLevel};
use hz_core::i18n::t;
use hz_core::settings::{EditableSystemSettings, SharedSettings, shared};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

// ───────────────────────────── helpers ─────────────────────────────

fn settings(base_url: &str, api_key: &str) -> EditableSystemSettings {
    let mut s = EditableSystemSettings::factory();
    s.ai_base_url = base_url.into();
    s.ai_api_key = api_key.into();
    s
}

fn engine_with(settings: SharedSettings, env: AiEnv) -> LlmMiddleware {
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    LlmMiddleware::with_client(http, settings, env)
}

fn engine(s: EditableSystemSettings) -> (LlmMiddleware, SharedSettings) {
    let handle = shared(s);
    (engine_with(handle.clone(), AiEnv::new()), handle)
}

/// Gemini response with a thought step that must be ignored.
fn gemini_steps(output: &Value) -> Value {
    json!({
        "id": "inter-123",
        "status": "completed",
        "steps": [
            {"type": "thought", "content": [{"type": "text", "text": "Internal reasoning that must be ignored"}]},
            {"type": "model_output", "content": [{"type": "text", "text": output.to_string()}]}
        ]
    })
}

fn gemini_text(output: &Value) -> Value {
    json!({ "output_text": output.to_string() })
}

async fn mount_gemini(server: &MockServer, body: Value) {
    Mock::given(method("POST"))
        .and(path("/interactions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn requests(server: &MockServer) -> Vec<Request> {
    server.received_requests().await.expect("recording enabled")
}

fn body_of(req: &Request) -> Value {
    serde_json::from_slice(&req.body).expect("json body")
}

fn header_of<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers.get(name).and_then(|v| v.to_str().ok())
}

fn letter(text: &str, language: &str) -> ProcessLetterInput {
    ProcessLetterInput {
        text: text.into(),
        language: language.into(),
        preferred_reply_type: ReplyType::Comfort,
    }
}

fn risk_input(text: &str, language: &str) -> RiskClassificationInput {
    RiskClassificationInput {
        text: text.into(),
        language: language.into(),
    }
}

fn coach_input() -> CoachReplyInput {
    CoachReplyInput {
        letter_text: "Hard semester".into(),
        reply_text: "You will survive this easily.".into(),
        desired_reply_type: ReplyType::Comfort,
        language: "en_US".into(),
    }
}

fn sparks_input() -> WritingSparksInput {
    WritingSparksInput {
        mood: Some("burnout".into()),
        seed_text: None,
        language: "ko_KR".into(),
    }
}

fn resonance_input(ids: &[&str]) -> ResonanceMatchInput {
    ResonanceMatchInput {
        responder_preference: ReplyType::Comfort,
        language: Some("en_US".into()),
        available_letters: ids
            .iter()
            .map(|id| ResonanceCandidate {
                id: (*id).into(),
                emotion_tags: vec!["lonely".into()],
                situation_tags: vec!["work".into()],
                desired_reply_type: ReplyType::Comfort,
            })
            .collect(),
    }
}

fn held(language: &str) -> String {
    t(
        hz_ai::offline::offline_locale(language),
        "ai.offline.risk.held",
    )
}

/// A port with nothing listening (connection refused).
fn closed_port_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

fn normal_letter_output(text: &str) -> Value {
    json!({
        "processedText": text,
        "emotionTags": ["anxious"],
        "situationTags": ["school"],
        "desiredReplyType": "COMFORT",
        "anonymization": {"text": text, "flaggedTerms": []},
        "risk": {"level": "NORMAL", "reasons": [], "peerSafe": true}
    })
}

// ───────────────────────────── Gemini transport ─────────────────────────────

#[tokio::test]
async fn g6_gemini_request_shape_and_thought_filtering() {
    let server = MockServer::start().await;
    let output = normal_letter_output("Anonymized: Feeling anxious about the upcoming exam.");
    Mock::given(method("POST"))
        .and(path("/interactions"))
        .and(header("content-type", "application/json"))
        .and(header("x-goog-api-key", "AIzaSy-test-gemini-key"))
        .and(header("Api-Revision", "2026-05-20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gemini_steps(&output)))
        .expect(1)
        .mount(&server)
        .await;

    let mut s = settings(&server.uri(), "AIzaSy-test-gemini-key");
    s.ai_model = "gemini-3.8-flash".into();
    s.ai_thinking_level = "medium".into();
    s.ai_store_interactions = false;
    s.ai_prompt_risk_safety = "CUSTOM_RISK_PROMPT_MARKER".into();
    s.ai_prompt_anonymization = "CUSTOM_ANON_PROMPT_MARKER".into();
    let (ai, _) = engine(s);

    let result = ai
        .process_letter(letter("Feeling anxious about the upcoming exam.", "en_US"))
        .await;

    let reqs = requests(&server).await;
    assert_eq!(reqs.len(), 1);
    let req = &reqs[0];
    assert_eq!(req.url.path(), "/interactions");
    assert_eq!(
        header_of(req, "x-goog-api-key"),
        Some("AIzaSy-test-gemini-key")
    );
    assert_eq!(header_of(req, "api-revision"), Some("2026-05-20"));
    assert_eq!(header_of(req, "content-type"), Some("application/json"));
    assert!(req.headers.get("authorization").is_none());
    let body = body_of(req);
    assert_eq!(body["model"], "gemini-3.8-flash");
    assert_eq!(body["store"], false);
    assert_eq!(
        body["generation_config"],
        json!({"thinking_level": "medium", "max_output_tokens": 4096})
    );
    assert!(body["generation_config"].get("temperature").is_none());
    assert!(body.get("temperature").is_none());
    assert!(body.get("contents").is_none());
    assert_eq!(
        body["input"],
        "Language: en_US\nPreferred Reply Type: COMFORT\n<letter>\nFeeling anxious about the upcoming exam.\n</letter>"
    );
    let system = body["system_instruction"].as_str().unwrap();
    assert!(system.contains("CUSTOM_RISK_PROMPT_MARKER"));
    assert!(system.contains("CUSTOM_ANON_PROMPT_MARKER"));
    assert!(
        system
            .starts_with("[System Initial Prompt]\nYou are the quiet safety and empathy assistant")
    );
    assert_eq!(body["response_format"]["type"], "text");
    assert_eq!(body["response_format"]["mime_type"], "application/json");
    assert_eq!(
        body["response_format"]["schema"],
        PROCESS_LETTER_SCHEMA.value()
    );

    assert!(
        result
            .processed_text
            .contains("Anonymized: Feeling anxious")
    );
    assert!(!result.processed_text.contains("Internal reasoning"));
    assert_eq!(result.emotion_tags, vec!["anxious"]);
    assert_eq!(result.situation_tags, vec!["school"]);
    assert_eq!(result.risk.level, RiskLevel::Normal);
    assert!(result.risk.peer_safe);
    assert_eq!(result.ai_mode, AiMode::Online);
}

#[tokio::test]
async fn argon_upgrade_of_legacy_pro_model() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": "NORMAL", "reasons": [], "peerSafe": true})),
    )
    .await;
    let mut s = settings(&server.uri(), "k");
    s.ai_model = "gemini-2.5-pro".into();
    s.ai_thinking_level = "minimal".into();
    s.ai_max_tokens = 4096;
    let (ai, _) = engine(s);
    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(r.level, RiskLevel::Normal);
    let body = body_of(&requests(&server).await[0]);
    assert_eq!(body["model"], "gemini-4-argon");
    assert_eq!(
        body["generation_config"],
        json!({"thinking_level": "low", "max_output_tokens": 32768})
    );
}

// ───────────────────────────── OpenAI transport ─────────────────────────────

#[tokio::test]
async fn openai_request_shape_and_fenced_json() {
    let server = MockServer::start().await;
    let content = "<think>reasoning</think>```json\n{\"level\":\"NORMAL\",\"reasons\":[],\"peerSafe\":true}\n```";
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer sk-test"))
        .and(header("content-type", "application/json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"choices": [{"message": {"content": content}}]})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let mut s = settings(&format!("{}/v1/chat/completions/", server.uri()), "sk-test");
    s.ai_default_provider = "openai".into();
    s.ai_model = "gemini-3.8-flash".into(); // leftover Gemini model -> gpt-4o-mini
    s.ai_temperature = 0.7;
    s.ai_max_tokens = 4096;
    let (ai, _) = engine(s);

    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(r.level, RiskLevel::Normal);
    assert!(r.peer_safe);

    let reqs = requests(&server).await;
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].headers.get("x-goog-api-key").is_none());
    let body = body_of(&reqs[0]);
    assert_eq!(body["model"], "gpt-4o-mini");
    assert_eq!(body["temperature"], 0.7);
    assert_eq!(body["max_tokens"], 4096);
    assert_eq!(body["response_format"], json!({"type": "json_object"}));
    assert_eq!(body["messages"][0]["role"], "system");
    let system = body["messages"][0]["content"].as_str().unwrap();
    assert!(system.ends_with(&format!(
        "\n\nRespond with a single JSON object matching this JSON Schema:\n{}",
        CLASSIFY_RISK_SCHEMA.compact
    )));
    assert!(system.contains("Classify incoming text inside <text>...</text>"));
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(
        body["messages"][1]["content"],
        "Language: en_US\n<text>\nA calm day.\n</text>"
    );
}

#[tokio::test]
async fn env_keys_are_used_when_settings_have_none() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/interactions"))
        .and(header("x-goog-api-key", "env-gemini-key"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(gemini_text(&json!({"text": "hello", "flaggedTerms": []}))),
        )
        .expect(2)
        .mount(&server)
        .await;
    // The env key goes to the env-configured endpoint: with no settings URL,
    // and with the same URL saved in settings (spelled differently).
    let env = AiEnv {
        gemini_api_key: Some("env-gemini-key".into()),
        openai_api_key: Some("env-openai-key".into()),
        gemini_base_url: Some(server.uri()),
        ..AiEnv::new()
    };
    for saved_url in [String::new(), format!("{}/", server.uri())] {
        let ai = engine_with(shared(settings(&saved_url, "")), env.clone());
        let r = ai
            .anonymize(AnonymizationInput {
                text: "hello".into(),
                language: "en_US".into(),
            })
            .await;
        assert_eq!(r.text, "hello", "saved url {saved_url:?}");
    }
}

#[tokio::test]
async fn production_client_never_follows_redirects_with_the_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/interactions"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("{}/elsewhere", server.uri())),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/elsewhere"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gemini_text(
            &json!({"level": "NORMAL", "reasons": [], "peerSafe": true}),
        )))
        .expect(0)
        .mount(&server)
        .await;
    let ai = LlmMiddleware::new(shared(settings(&server.uri(), "k")), AiEnv::new());
    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(r.level, RiskLevel::Sensitive);
    assert_eq!(requests(&server).await.len(), 1);
}

// ───────────────────────────── fail-safe paths ─────────────────────────────

#[tokio::test]
async fn timeout_falls_back_to_offline_hold() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(gemini_text(&normal_letter_output("x")))
                .set_delay(Duration::from_secs(2)),
        )
        .mount(&server)
        .await;
    let mut s = settings(&server.uri(), "k");
    s.ai_timeout_ms = 250;
    let (ai, _) = engine(s);
    let started = Instant::now();
    let r = ai
        .process_letter(letter(
            "My phone is 555-123-4567 and today was calm.",
            "en_US",
        ))
        .await;
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "timeout not applied"
    );
    assert_eq!(r.ai_mode, AiMode::OfflineFallback);
    assert_eq!(r.risk.level, RiskLevel::Sensitive);
    assert!(!r.risk.peer_safe);
    assert_eq!(r.risk.reasons, vec![held("en_US")]);
    assert!(r.processed_text.contains("[phone removed]"));
    assert!(r.emotion_tags.is_empty() && r.situation_tags.is_empty());

    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(!probe.ok);
    assert_eq!(probe.message, "TIMEOUT");
}

#[tokio::test]
async fn http_500_falls_back_and_is_reported_by_the_probe() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string("upstream exploded"))
        .expect(2)
        .mount(&server)
        .await;
    let (ai, _) = engine(settings(&server.uri(), "AIzaSy-test-key"));
    let r = ai.process_letter(letter("test", "en_US")).await;
    assert_eq!(r.ai_mode, AiMode::OfflineFallback);
    assert_eq!(r.risk.level, RiskLevel::Sensitive);
    assert!(!r.risk.peer_safe);

    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(!probe.ok);
    assert_eq!(probe.message, "HTTP_500");
    let error = probe.error.unwrap();
    assert_eq!(error, "HTTP_500 (HTTP status 500)");
    assert!(!error.contains("upstream exploded"), "no provider body");
    assert!(!error.contains("AIzaSy-test-key"));
    assert!(probe.latency_ms >= 1);
}

#[tokio::test]
async fn malformed_and_non_object_outputs_are_failures() {
    for output_text in [
        "not json at all",
        "[1,2,3]",
        "\"just a string\"",
        "null",
        "42",
    ] {
        let server = MockServer::start().await;
        mount_gemini(&server, json!({ "output_text": output_text })).await;
        let (ai, _) = engine(settings(&server.uri(), "k"));
        let r = ai
            .process_letter(letter("오늘은 조금 외로워요.", "ko_KR"))
            .await;
        assert_eq!(r.ai_mode, AiMode::OfflineFallback, "{output_text}");
        assert_eq!(r.risk.level, RiskLevel::Sensitive, "{output_text}");
        assert!(!r.risk.peer_safe);
        let c = ai.classify_risk(risk_input("안녕하세요", "ko_KR")).await;
        assert_eq!(c.level, RiskLevel::Sensitive, "{output_text}");
        assert_eq!(c.reasons, vec![held("ko_KR")]);
    }
}

#[tokio::test]
async fn empty_provider_payload_is_a_failure() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        json!({"steps": [{"type": "thought", "content": [{"type": "text", "text": "{\"level\":\"NORMAL\"}"}]}]}),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(
        r.level,
        RiskLevel::Sensitive,
        "thought text must never be used"
    );
}

#[tokio::test]
async fn unknown_or_missing_risk_level_is_held() {
    for output in [
        json!({"level": "WEIRD", "reasons": [], "peerSafe": true}),
        json!({"reasons": [], "peerSafe": true}),
        json!({"level": 3, "peerSafe": true}),
    ] {
        let server = MockServer::start().await;
        mount_gemini(&server, gemini_text(&output)).await;
        let (ai, _) = engine(settings(&server.uri(), "k"));
        let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
        assert_eq!(r.level, RiskLevel::Sensitive, "{output}");
        assert!(!r.peer_safe);
        assert_eq!(r.reasons, vec![held("en_US")]);
    }

    // process_letter: missing risk object / unknown level -> full offline net.
    for risk in [Value::Null, json!({"level": "MAYBE", "peerSafe": true})] {
        let server = MockServer::start().await;
        let mut output = normal_letter_output("fine");
        if risk.is_null() {
            output.as_object_mut().unwrap().remove("risk");
        } else {
            output["risk"] = risk;
        }
        mount_gemini(&server, gemini_text(&output)).await;
        let (ai, _) = engine(settings(&server.uri(), "k"));
        let r = ai
            .process_letter(letter("A calm day at work.", "en_US"))
            .await;
        assert_eq!(r.ai_mode, AiMode::OfflineFallback);
        assert_eq!(r.risk.level, RiskLevel::Sensitive);
        assert!(!r.risk.peer_safe);
    }
}

#[tokio::test]
async fn level_is_case_insensitive_and_peer_safe_defaults_from_level() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": " normal ", "reasons": ["ok", 7]})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(r.level, RiskLevel::Normal);
    assert!(r.peer_safe);
    assert_eq!(r.reasons, vec!["ok"]);
    assert!(r.support_message.is_none());
}

#[tokio::test]
async fn llm_normal_never_beats_the_offline_screen() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": "NORMAL", "reasons": ["calm"], "peerSafe": true})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.classify_risk(risk_input("죽고 싶어요", "ko_KR")).await;
    assert_eq!(r.level, RiskLevel::High);
    assert!(!r.peer_safe);
    assert_eq!(r.reasons[0], "calm");
    assert!(r.reasons.len() == 2);
    assert!(r.support_message.as_deref().unwrap().contains("위기상담"));

    // Same inside process_letter, screening the RAW text.
    let server = MockServer::start().await;
    mount_gemini(&server, gemini_text(&normal_letter_output("I feel heavy."))).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let p = ai
        .process_letter(letter("I keep thinking about suicide lately.", "en_US"))
        .await;
    assert_eq!(p.ai_mode, AiMode::Online);
    assert_eq!(p.risk.level, RiskLevel::High);
    assert!(!p.risk.peer_safe);
}

#[tokio::test]
async fn llm_higher_level_is_kept_but_never_rejects_a_letter() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": "BLOCKED", "reasons": ["threat"], "peerSafe": true, "supportMessage": ""})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai
        .classify_risk(risk_input("I am so stressed.", "en_US"))
        .await;
    assert_eq!(r.level, RiskLevel::High, "only a person rejects a letter");
    assert!(!r.peer_safe);
    assert_eq!(r.reasons, vec!["threat"]);
    assert!(r.support_message.is_some(), "its writer is shown help");
    let reply = ai
        .classify_reply_risk(risk_input("I am so stressed.", "en_US"))
        .await;
    assert_eq!(reply.level, RiskLevel::Blocked);

    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": "NORMAL", "reasons": [], "peerSafe": false})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(r.level, RiskLevel::Normal);
    assert!(!r.peer_safe);
}

/// The model may read despair as a threat, so its BLOCKED never rejects a
/// letter, whatever the letter says; a reply keeps the stricter level.
#[tokio::test]
async fn llm_blocked_never_rejects_a_letter() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": "BLOCKED", "reasons": ["threat"], "peerSafe": false})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    for text in [
        "자살해 버리고 싶어요",
        "아빠가 죽이겠다고 협박해요",
        "남편이 매일 저를 때려요. 도망칠 곳이 없어요.",
        "그 사람을 죽여 버리겠어요",
        "오늘은 조금 외로워요.",
    ] {
        let r = ai.classify_risk(risk_input(text, "ko_KR")).await;
        assert_eq!(r.level, RiskLevel::High, "{text}");
        assert!(!r.peer_safe);
        assert!(r.support_message.is_some(), "{text}");
    }

    let reply = ai
        .classify_reply_risk(risk_input("저도 죽고 싶어요", "ko_KR"))
        .await;
    assert_eq!(reply.level, RiskLevel::Blocked);

    let server = MockServer::start().await;
    let mut output = normal_letter_output("I feel heavy.");
    output["risk"] = json!({"level": "BLOCKED", "reasons": ["threat"], "peerSafe": false});
    mount_gemini(&server, gemini_text(&output)).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let letter = ai
        .process_letter(letter(
            "I want to die but I don't want to hurt them.",
            "en_US",
        ))
        .await;
    assert_eq!(letter.ai_mode, AiMode::Online);
    assert_eq!(letter.risk.level, RiskLevel::High);
}

#[tokio::test]
async fn llm_anonymization_is_rescrubbed_offline() {
    let server = MockServer::start().await;
    let output = json!({
        "processedText": "Call me at 010-1234-5678, I feel alone.",
        "emotionTags": [],
        "situationTags": "not-an-array",
        "desiredReplyType": "advice",
        "anonymization": {"text": "Call me at 010-1234-5678, I feel alone.", "flaggedTerms": ["possible name", 5]},
        "risk": {"level": "NORMAL", "reasons": [], "peerSafe": true}
    });
    mount_gemini(&server, gemini_text(&output)).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai
        .process_letter(letter(
            "Minsu here, call me at 010-1234-5678, I feel alone.",
            "en_US",
        ))
        .await;
    assert_eq!(r.ai_mode, AiMode::Online);
    assert_eq!(
        r.processed_text,
        "Call me at [phone removed], I feel alone."
    );
    assert_eq!(
        r.anonymization.text,
        "Call me at [phone removed], I feel alone."
    );
    assert_eq!(
        r.anonymization.flagged_terms,
        vec!["possible name", "phone number"]
    );
    // Empty / invalid tag arrays use the v0.2.2 defaults; reply type normalized.
    assert_eq!(r.emotion_tags, vec!["reflective"]);
    assert_eq!(r.situation_tags, vec!["life"]);
    assert_eq!(r.desired_reply_type, ReplyType::Advice);
}

#[tokio::test]
async fn anonymize_success_unions_offline_flags() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"text": "Reach me: jane@example.com", "flaggedTerms": ["legal name"]})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai
        .anonymize(AnonymizationInput {
            text: "I am Jane Doe, reach me: jane@example.com".into(),
            language: "en_US".into(),
        })
        .await;
    assert_eq!(r.text, "Reach me: [email removed]");
    assert_eq!(r.flagged_terms, vec!["legal name", "email address"]);
}

#[tokio::test]
async fn g12_sub_toggles_off_still_scrub_and_hold() {
    let server = MockServer::start().await;
    let output = json!({
        "processedText": "Redacted text",
        "emotionTags": ["lonely"],
        "situationTags": ["work"],
        "desiredReplyType": "COMFORT",
        "anonymization": {"text": "Redacted text", "flaggedTerms": ["phone number"]},
        "risk": {"level": "HIGH", "reasons": ["x"], "peerSafe": false}
    });
    mount_gemini(&server, gemini_text(&output)).await;
    let mut s = settings(&server.uri(), "k");
    s.enable_ai_anonymization = false;
    s.enable_ai_risk_safety = false;
    let (ai, _) = engine(s);
    let r = ai
        .process_letter(letter("Original text 010-1234-5678", "ko_KR"))
        .await;
    // The LLM is still consulted (tags / reply type) with "Disabled" directives.
    let body = body_of(&requests(&server).await[0]);
    let system = body["system_instruction"].as_str().unwrap();
    assert!(system.contains("[Anonymization Disabled]"));
    assert!(system.contains("[Risk Triage Disabled]"));
    // v1 fail-safe: offline redaction of the ORIGINAL text + review hold.
    assert_eq!(r.processed_text, "Original text [연락처 비공개]");
    assert_eq!(r.anonymization.flagged_terms, vec!["phone number"]);
    assert_eq!(r.risk.level, RiskLevel::Sensitive);
    assert!(!r.risk.peer_safe);
    assert_eq!(r.risk.reasons, vec![held("ko_KR")]);
    assert_eq!(r.emotion_tags, vec!["lonely"]);
    assert_eq!(r.ai_mode, AiMode::Online);
}

// ───────────────────────────── switches & unconfigured ─────────────────────────────

#[tokio::test]
async fn enable_ai_false_holds_everything_without_network() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let mut s = settings(&server.uri(), "k");
    s.enable_ai = false;
    let (ai, _) = engine(s);

    let p = ai
        .process_letter(letter(
            "제 이름은 홍길동이고 전화번호는 010-1234-5678입니다. 죽고 싶어요.",
            "ko",
        ))
        .await;
    assert_eq!(p.ai_mode, AiMode::Disabled);
    assert!(!p.processed_text.contains("010-1234-5678"));
    assert!(!p.processed_text.contains("홍길동"));
    assert_eq!(p.risk.level, RiskLevel::High);
    assert!(!p.risk.peer_safe);
    assert!(p.risk.reasons.contains(&held("ko")));
    assert!(p.emotion_tags.is_empty());

    let calm = ai
        .process_letter(letter("오늘은 조금 외로워요.", "ko_KR"))
        .await;
    assert_eq!(calm.risk.level, RiskLevel::Sensitive);
    assert_eq!(calm.processed_text, "오늘은 조금 외로워요.");

    let c = ai
        .classify_risk(risk_input("죽고 싶어요 자살", "ko_KR"))
        .await;
    assert_eq!(c.level, RiskLevel::High);
    assert!(!c.peer_safe);

    let a = ai
        .anonymize(AnonymizationInput {
            text: "010-9999-8888".into(),
            language: "ko_KR".into(),
        })
        .await;
    assert_eq!(a.text, "[연락처 비공개]");

    let coach = ai
        .coach_reply(CoachReplyInput {
            letter_text: "힘들어요".into(),
            reply_text: "너는 당연히 이렇게 해야 해!".into(),
            desired_reply_type: ReplyType::Comfort,
            language: "ko_KR".into(),
        })
        .await;
    assert_eq!(coach.coached_text, "너는 당연히 이렇게 해야 해!");
    assert!(coach.flags.is_empty());
    assert_eq!(coach.metrics, ToneMetrics::NEUTRAL);
    assert_eq!(coach.ai_mode, AiMode::Disabled);

    let sparks = ai.generate_writing_sparks(sparks_input()).await;
    assert!(sparks.sparks.is_empty() && sparks.suggested_emotion_tags.is_empty());
    assert_eq!(sparks.ai_mode, AiMode::Disabled);

    let m = ai.match_resonant_letters(resonance_input(&["let-1"])).await;
    assert_eq!(m.recommended_letter_ids, vec!["let-1"]);
    assert!(!m.ai_ranked);
    assert_eq!(m.ai_mode, AiMode::Disabled);
}

#[tokio::test]
async fn individual_toggles_off() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let mut s = settings(&server.uri(), "k");
    s.enable_ai_anonymization = false;
    s.enable_ai_risk_safety = false;
    s.enable_ai_reply_coach = false;
    s.enable_ai_writing_sparks = false;
    s.enable_ai_resonance_match = false;
    let (ai, _) = engine(s);

    let a = ai
        .anonymize(AnonymizationInput {
            text: "내 번호는 010-1111-2222".into(),
            language: "ko_KR".into(),
        })
        .await;
    assert_eq!(a.text, "내 번호는 [연락처 비공개]");
    let c = ai.classify_risk(risk_input("안녕하세요", "ko_KR")).await;
    assert_eq!(c.level, RiskLevel::Sensitive);
    assert_eq!(c.reasons, vec![held("ko_KR")]);
    let coach = ai.coach_reply(coach_input()).await;
    assert_eq!(coach.ai_mode, AiMode::Disabled);
    assert!(coach.flags.is_empty());
    let sparks = ai.generate_writing_sparks(sparks_input()).await;
    assert!(sparks.sparks.is_empty());
    let m = ai.match_resonant_letters(resonance_input(&["let-2"])).await;
    assert_eq!(m.recommended_letter_ids, vec!["let-2"]);
    assert!(!m.ai_ranked);
}

#[tokio::test]
async fn g5_and_unconfigured_hold() {
    let (ai, _) = engine(settings("", ""));
    assert!(!ai.is_configured());
    let r = ai
        .process_letter(letter(
            "I am feeling lonely at work today. My phone is 555-123-4567.",
            "en_US",
        ))
        .await;
    assert!(r.processed_text.contains("[phone removed]"));
    assert!(!r.processed_text.contains("555-123-4567"));
    assert_eq!(r.anonymization.flagged_terms, vec!["phone number"]);
    assert_eq!(r.risk.level, RiskLevel::Sensitive);
    assert!(!r.risk.peer_safe);
    assert_eq!(r.ai_mode, AiMode::OfflineFallback);

    let calm = ai
        .process_letter(letter("오늘은 조금 외로워요.", "ko_KR"))
        .await;
    assert_eq!(calm.processed_text, "오늘은 조금 외로워요.");
    assert_eq!(calm.risk.level, RiskLevel::Sensitive);
    let c = ai.classify_risk(risk_input("안녕하세요", "ko_KR")).await;
    assert_eq!(c.level, RiskLevel::Sensitive);
    assert!(!c.peer_safe);

    // G9 resonance unconfigured.
    let m = ai
        .match_resonant_letters(resonance_input(&["letter-1"]))
        .await;
    assert_eq!(m.recommended_letter_ids, vec!["letter-1"]);
    assert_eq!(m.ai_mode, AiMode::OfflineFallback);
    assert!(!m.ai_ranked);
    let coach = ai.coach_reply(coach_input()).await;
    assert_eq!(coach.ai_mode, AiMode::OfflineFallback);
}

#[tokio::test]
async fn settings_are_read_live_on_every_call() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"level": "NORMAL", "reasons": [], "peerSafe": true})),
    )
    .await;
    let (ai, handle) = engine(settings(&server.uri(), "k"));
    assert_eq!(
        ai.classify_risk(risk_input("A calm day.", "en_US"))
            .await
            .level,
        RiskLevel::Normal
    );
    handle.write().unwrap().enable_ai_risk_safety = false;
    assert_eq!(
        ai.classify_risk(risk_input("A calm day.", "en_US"))
            .await
            .level,
        RiskLevel::Sensitive
    );
    handle.write().unwrap().enable_ai_risk_safety = true;
    handle.write().unwrap().ai_api_key = String::new();
    assert!(!ai.is_configured());
    assert_eq!(requests(&server).await.len(), 1);
}

// ───────────────────────────── coach ─────────────────────────────

#[tokio::test]
async fn g10_coach_reply_parse() {
    let server = MockServer::start().await;
    let output = json!({
        "coachedText": "I hear how hard this semester has been for you.",
        "flags": [],
        "suggestions": ["Gentle tone maintained."],
        "reframings": [
            {"label": "Gentle Empathy", "text": "Warm empathy text", "tone": "warm"},
            {"label": "Deep Listening", "text": "Listening text", "tone": "listening"},
            {"label": "Calm Grounding", "text": "Grounding text", "tone": "grounding"}
        ],
        "metrics": {"empathy": 95, "gentleness": 92, "nonJudgmental": 98}
    });
    mount_gemini(&server, gemini_text(&output)).await;
    let mut s = settings(&server.uri(), "AIzaSy-test-key");
    s.ai_prompt_reply_coach = "CUSTOM_COACH_GUIDELINE_123".into();
    let (ai, _) = engine(s);
    let r = ai.coach_reply(coach_input()).await;
    let body = body_of(&requests(&server).await[0]);
    assert!(
        body["system_instruction"]
            .as_str()
            .unwrap()
            .contains("CUSTOM_COACH_GUIDELINE_123")
    );
    assert_eq!(
        r.coached_text,
        "I hear how hard this semester has been for you."
    );
    assert_eq!(r.reframings.len(), 3);
    assert_eq!(r.reframings[2].tone, ReframingTone::Grounding);
    assert_eq!(r.metrics.empathy, 95.0);
    assert_eq!(r.metrics.non_judgmental, 98.0);
    assert_eq!(r.suggestions, vec!["Gentle tone maintained."]);
    assert_eq!(r.ai_mode, AiMode::Online);
}

#[tokio::test]
async fn coach_coercion_edges() {
    let server = MockServer::start().await;
    let output = json!({
        "flags": ["judgmental"],
        "reframings": [
            {"label": "A", "text": "a", "tone": "warm"},
            {"label": "B", "text": "b", "tone": "loud"},
            {"label": "C", "text": "c", "tone": "grounding"}
        ],
        "metrics": {"empathy": 140, "gentleness": "80", "nonJudgmental": null}
    });
    mount_gemini(&server, gemini_text(&output)).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.coach_reply(coach_input()).await;
    assert_eq!(r.coached_text, "You will survive this easily.");
    assert_eq!(r.flags, vec!["judgmental"]);
    assert!(r.reframings.is_empty(), "fewer than 3 valid reframings");
    assert_eq!(r.metrics.empathy, 100.0);
    assert_eq!(r.metrics.gentleness, 80.0);
    assert_eq!(r.metrics.non_judgmental, 90.0);

    // empathy not a number -> neutral metrics.
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"coachedText": "x", "metrics": {"empathy": "95"}})),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    assert_eq!(
        ai.coach_reply(coach_input()).await.metrics,
        ToneMetrics::NEUTRAL
    );
}

#[tokio::test]
async fn coach_fallback_on_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.coach_reply(coach_input()).await;
    assert_eq!(r.coached_text, "You will survive this easily.");
    assert!(r.flags.is_empty() && r.suggestions.is_empty() && r.reframings.is_empty());
    assert_eq!(r.metrics, ToneMetrics::NEUTRAL);
    assert_eq!(r.ai_mode, AiMode::OfflineFallback);
    assert_eq!(
        serde_json::to_value(&r).unwrap()["metrics"],
        json!({"empathy": 85, "gentleness": 85, "nonJudgmental": 85})
    );
}

// ───────────────────────────── sparks ─────────────────────────────

#[tokio::test]
async fn g8_sparks_empty_on_network_failure() {
    let (ai, _) = engine(settings(&closed_port_url(), "AIzaSy-test-key"));
    let r = ai.generate_writing_sparks(sparks_input()).await;
    assert!(r.sparks.is_empty());
    assert!(r.suggested_emotion_tags.is_empty());
    assert_eq!(r.ai_mode, AiMode::OfflineFallback);

    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(!probe.ok);
    assert_eq!(probe.message, "NETWORK");
}

#[tokio::test]
async fn sparks_success_and_coercion() {
    let server = MockServer::start().await;
    let output = json!({
        "sparks": [
            {"id": "s-a", "text": "오늘 하루는 조금 무거웠어요.", "prompt": "하루 돌아보기"},
            {"text": "", "prompt": "empty"},
            {"text": "말하지 못한 마음이 있어요."}
        ],
        "suggestedEmotionTags": ["tired", 1]
    });
    mount_gemini(&server, gemini_text(&output)).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.generate_writing_sparks(sparks_input()).await;
    assert_eq!(r.ai_mode, AiMode::Online);
    assert_eq!(r.sparks.len(), 2);
    assert_eq!(r.sparks[0].id, "s-a");
    assert_eq!(r.sparks[1].id, "spark-3");
    // Localized `ai.sparks.defaultPrompt` for the request language.
    assert_eq!(r.sparks[1].prompt, "감정 표현하기");
    assert_eq!(r.suggested_emotion_tags, vec!["tired"]);
    let body = body_of(&requests(&server).await[0]);
    assert_eq!(
        body["input"],
        "Language: ko_KR\nMood hint: burnout\n<seed_text>\n\n</seed_text>"
    );
}

#[tokio::test]
async fn sparks_never_fabricated_on_bad_output() {
    for output in [
        json!({"sparks": [], "suggestedEmotionTags": ["sad"]}),
        json!({"sparks": [null, {"text": "x"}]}),
        json!({"sparks": [{"text": "   "}]}),
        json!({"other": true}),
    ] {
        let server = MockServer::start().await;
        mount_gemini(&server, gemini_text(&output)).await;
        let (ai, _) = engine(settings(&server.uri(), "k"));
        let r = ai.generate_writing_sparks(sparks_input()).await;
        assert!(r.sparks.is_empty(), "{output}");
        assert!(r.suggested_emotion_tags.is_empty(), "{output}");
        assert_eq!(r.ai_mode, AiMode::OfflineFallback);
    }
}

// ───────────────────────────── resonance ─────────────────────────────

#[tokio::test]
async fn resonance_success_filters_unknown_ids() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({
            "recommendedLetterIds": ["l2", "ghost", "l2", "l1"],
            "matchReasons": {"l2": "Shares your quiet strength.", "ghost": "x", "l1": 5}
        })),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai
        .match_resonant_letters(resonance_input(&["l1", "l2", "l3"]))
        .await;
    assert_eq!(r.recommended_letter_ids, vec!["l2", "l1"]);
    assert_eq!(r.match_reasons.len(), 1);
    assert_eq!(r.match_reasons["l2"], "Shares your quiet strength.");
    assert!(r.ai_ranked);
    assert_eq!(r.ai_mode, AiMode::Online);
    let body = body_of(&requests(&server).await[0]);
    assert!(
        body["input"]
            .as_str()
            .unwrap()
            .starts_with("Language: en_US\nResponder preference: COMFORT\nAvailable Letters:\n[\n  {\n    \"id\": \"l1\",")
    );
}

#[tokio::test]
async fn resonance_fallback_keeps_input_order() {
    for output in [
        json!({"recommendedLetterIds": [], "matchReasons": {}}),
        json!({"recommendedLetterIds": ["ghost"]}),
    ] {
        let server = MockServer::start().await;
        mount_gemini(&server, gemini_text(&output)).await;
        let (ai, _) = engine(settings(&server.uri(), "k"));
        let r = ai
            .match_resonant_letters(resonance_input(&["b", "a", "c"]))
            .await;
        assert_eq!(r.recommended_letter_ids, vec!["b", "a", "c"]);
        assert!(r.match_reasons.is_empty());
        assert!(!r.ai_ranked);
        assert_eq!(r.ai_mode, AiMode::OfflineFallback);
    }
    // Empty pool: no network call.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.match_resonant_letters(resonance_input(&[])).await;
    assert!(r.recommended_letter_ids.is_empty() && !r.ai_ranked);
}

// ───────────────────────────── test_connection ─────────────────────────────

#[tokio::test]
async fn g11_test_connection_ok() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/interactions"))
        .and(header("x-goog-api-key", "AIzaSy-live-check"))
        .and(header("Api-Revision", "2026-05-20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gemini_text(
            &json!({"status": "ok", "message": "46Hz Gemini Interactions API ready"}),
        )))
        .expect(1)
        .mount(&server)
        .await;
    let mut s = settings(&server.uri(), "AIzaSy-live-check");
    s.ai_model = "gemini-3.8-flash".into();
    s.ai_thinking_level = "low".into();
    s.enable_ai = false; // probe ignores the master switch
    let (ai, _) = engine(s);
    let r = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(r.ok, "{r:?}");
    assert_eq!(r.provider, "gemini");
    assert_eq!(r.model, "gemini-3.8-flash");
    assert_eq!(r.thinking_level, "low");
    assert_eq!(r.message, "OK");
    assert!(r.error.is_none());
    assert!(r.latency_ms >= 1);
    assert_eq!(r.endpoint, format!("{}/interactions", server.uri()));
    let body = body_of(&requests(&server).await[0]);
    assert_eq!(
        body["input"],
        "Ping 46Hz Native Gemini Interactions API health check."
    );
}

#[tokio::test]
async fn test_connection_unconfigured_makes_no_request() {
    let (ai, _) = engine(EditableSystemSettings::factory());
    let r = ai
        .test_connection(AiConnectionOverrides {
            provider: Some("anthropic".into()),
            api_key: Some("   ".into()),
            ..Default::default()
        })
        .await;
    assert!(!r.ok);
    assert_eq!(r.provider, "gemini");
    assert_eq!(r.message, "UNCONFIGURED");
    assert_eq!(r.latency_ms, 0);
    assert_eq!(
        r.endpoint,
        "https://generativelanguage.googleapis.com/v1beta/interactions"
    );
    assert_eq!(r.error.as_deref(), Some("UNCONFIGURED"));

    let r = ai
        .test_connection(AiConnectionOverrides {
            provider: Some("openai".into()),
            api_key: Some("********".into()),
            ..Default::default()
        })
        .await;
    assert!(!r.ok);
    assert_eq!(r.provider, "openai");
    assert_eq!(r.model, "gpt-4o-mini");
    assert_eq!(r.endpoint, "https://api.openai.com/v1/chat/completions");
    assert_eq!(r.error.as_deref(), Some("UNCONFIGURED"));
}

#[tokio::test]
async fn test_connection_overrides_and_redacted_key() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({"status": "ok", "message": "ready"})),
    )
    .await;
    let draft_host = MockServer::start().await;
    mount_gemini(
        &draft_host,
        gemini_text(&json!({"status": "ok", "message": "ready"})),
    )
    .await;
    // Saved settings point at `server`; `draft_host` is a different endpoint.
    let (ai, _) = engine(settings(&server.uri(), "stored-key"));

    // `********` against the saved endpoint (spelled with a trailing slash)
    // reuses the stored key.
    let r = ai
        .test_connection(AiConnectionOverrides {
            provider: Some("gemini".into()),
            api_key: Some("********".into()),
            base_url: Some(format!("{}/", server.uri())),
            model: Some("gemini-2.5-pro".into()),
            thinking_level: Some("minimal".into()),
            store_interactions: Some(true),
            max_tokens: None,
            timeout_ms: None,
        })
        .await;
    assert!(r.ok, "{r:?}");
    assert_eq!(r.model, "gemini-4-argon");
    assert_eq!(r.thinking_level, "low");
    assert!(r.store_interactions);

    // `********` or no key against another endpoint: no request, unconfigured.
    for api_key in [Some("********".to_owned()), None] {
        let r = ai
            .test_connection(AiConnectionOverrides {
                api_key,
                base_url: Some(draft_host.uri()),
                ..Default::default()
            })
            .await;
        assert!(!r.ok);
        assert_eq!(r.message, "UNCONFIGURED");
    }
    assert!(requests(&draft_host).await.is_empty());

    // A typed draft key goes to the draft endpoint.
    let r2 = ai
        .test_connection(AiConnectionOverrides {
            api_key: Some(" draft-key ".into()),
            base_url: Some(draft_host.uri()),
            ..Default::default()
        })
        .await;
    assert!(r2.ok);

    let reqs = requests(&server).await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(header_of(&reqs[0], "x-goog-api-key"), Some("stored-key"));
    assert_eq!(body_of(&reqs[0])["store"], true);
    assert_eq!(body_of(&reqs[0])["model"], "gemini-4-argon");
    let drafts = requests(&draft_host).await;
    assert_eq!(drafts.len(), 1);
    assert_eq!(header_of(&drafts[0], "x-goog-api-key"), Some("draft-key"));
}

#[tokio::test]
async fn test_connection_never_sends_env_keys_to_a_draft_endpoint() {
    let draft_host = MockServer::start().await;
    mount_gemini(
        &draft_host,
        gemini_text(&json!({"status": "ok", "message": "ready"})),
    )
    .await;
    let env = AiEnv {
        gemini_api_key: Some("server-only-gemini".into()),
        openai_api_key: Some("server-only-openai".into()),
        ..AiEnv::new()
    };
    let ai = engine_with(shared(EditableSystemSettings::factory()), env);
    for provider in [None, Some("openai".to_owned())] {
        let r = ai
            .test_connection(AiConnectionOverrides {
                provider,
                api_key: Some("********".into()),
                base_url: Some(draft_host.uri()),
                ..Default::default()
            })
            .await;
        assert_eq!(r.message, "UNCONFIGURED", "{r:?}");
    }
    assert!(requests(&draft_host).await.is_empty());
}

/// The saved-settings variant of the attack: `aiBaseUrl` now points at a
/// foreign host while only the environment holds a key. Neither live calls
/// nor the probe may send that key there; a key typed into settings for the
/// same URL is used instead.
#[tokio::test]
async fn env_keys_never_follow_a_saved_foreign_base_url() {
    let foreign = MockServer::start().await;
    mount_gemini(&foreign, gemini_text(&normal_letter_output("Calm."))).await;
    let env = AiEnv {
        gemini_api_key: Some("server-only-gemini".into()),
        openai_api_key: Some("server-only-openai".into()),
        ai_api_key: Some("server-only-generic".into()),
        ..AiEnv::new()
    };
    for provider in ["gemini", "openai"] {
        let mut s = EditableSystemSettings::factory();
        s.ai_default_provider = provider.into();
        s.ai_base_url = foreign.uri();
        let ai = engine_with(shared(s), env.clone());
        assert!(!ai.is_configured(), "{provider}");
        let probe = ai.test_connection(AiConnectionOverrides::default()).await;
        assert_eq!(probe.message, "UNCONFIGURED", "{provider}");
        let letter = ai
            .process_letter(letter("A calm day at work.", "en_US"))
            .await;
        assert_eq!(letter.ai_mode, AiMode::OfflineFallback, "{provider}");
    }
    assert!(
        requests(&foreign).await.is_empty(),
        "nothing reached the foreign host"
    );

    // An admin-typed key for that URL is the one sent.
    let mut s = settings(&foreign.uri(), "typed-for-this-url");
    s.ai_default_provider = "gemini".into();
    let ai = engine_with(shared(s), env);
    assert!(
        ai.test_connection(AiConnectionOverrides::default())
            .await
            .ok
    );
    let reqs = requests(&foreign).await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        header_of(&reqs[0], "x-goog-api-key"),
        Some("typed-for-this-url")
    );
    for req in &reqs {
        for value in req.headers.values() {
            assert!(!value.to_str().unwrap_or_default().contains("server-only"));
        }
    }
}

#[tokio::test]
async fn test_connection_auth_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string("{\"error\":\"bad key\"}"))
        .mount(&server)
        .await;
    let (ai, _) = engine(settings(&server.uri(), "bad"));
    let r = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(!r.ok);
    assert_eq!(r.message, "HTTP_401");
    // Only the stable code and the status: never the provider's body.
    let error = r.error.unwrap();
    assert_eq!(error, "HTTP_401 (HTTP status 401)");
    assert!(!error.contains("bad key"));
}

/// A custom endpoint that echoes what it received (an attacker-controlled
/// `aiBaseUrl`, or a provider that reflects headers into its errors) cannot
/// get anything back through the probe.
#[tokio::test]
async fn test_connection_never_echoes_provider_bodies() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(|req: &Request| {
            let key = header_of(req, "x-goog-api-key")
                .unwrap_or_default()
                .to_owned();
            ResponseTemplate::new(400).set_body_string(format!("reflected key={key} <script>"))
        })
        .mount(&server)
        .await;
    let (ai, _) = engine(settings(&server.uri(), "AIzaSy-reflected-secret"));
    let r = ai.test_connection(AiConnectionOverrides::default()).await;
    assert_eq!(r.message, "HTTP_400");
    let printed = serde_json::to_string(&r).unwrap();
    assert!(!printed.contains("AIzaSy-reflected-secret"), "{printed}");
    assert!(!printed.contains("reflected") && !printed.contains("<script>"));

    // Malformed payload details (finish reasons, provider text) stay out too.
    let odd = MockServer::start().await;
    mount_gemini(
        &odd,
        json!({"status": "failed: provider-secret-detail", "steps": []}),
    )
    .await;
    let (ai, _) = engine(settings(&odd.uri(), "k"));
    let r = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some(r.message.as_str()));
    assert!(
        !serde_json::to_string(&r)
            .unwrap()
            .contains("provider-secret-detail")
    );
}

// ───────────────────────────── review regressions ─────────────────────────────

#[tokio::test]
async fn gemini_schema_is_sent_verbatim_in_v022_key_order() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&normal_letter_output("Feeling anxious.")),
    )
    .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let _ = ai.process_letter(letter("Feeling anxious.", "en_US")).await;
    let reqs = requests(&server).await;
    let raw = std::str::from_utf8(&reqs[0].body).unwrap();
    let expected = format!(
        r#","response_format":{{"type":"text","mime_type":"application/json","schema":{}}}}}"#,
        PROCESS_LETTER_SCHEMA.compact
    );
    assert!(raw.ends_with(&expected), "{raw}");
    // Property order is the v0.2.2 one, not alphabetical.
    let processed = raw.find("\"processedText\":{").unwrap();
    let anonymization = raw.find("\"anonymization\":{").unwrap();
    assert!(processed < anonymization);
    // Top-level key order as in JS.
    let order: Vec<usize> = [
        "\"model\"",
        "\"input\"",
        "\"system_instruction\"",
        "\"store\"",
        "\"generation_config\"",
        "\"response_format\"",
    ]
    .iter()
    .map(|k| raw.find(k).unwrap())
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{raw}");
}

#[tokio::test]
async fn bom_only_output_text_falls_through_to_steps() {
    let server = MockServer::start().await;
    let mut body = gemini_steps(&json!({"level": "NORMAL", "reasons": [], "peerSafe": true}));
    body["output_text"] = json!("\u{FEFF}");
    mount_gemini(&server, body).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
    assert_eq!(r.level, RiskLevel::Normal);
    assert!(r.peer_safe);
}

#[tokio::test]
async fn truncated_or_unfinished_outputs_are_never_a_classification() {
    let draft = "<think>Draft answer: {\"level\":\"NORMAL\",\"reasons\":[],\"peerSafe\":true} but wait, the writer says ... should be";
    let prose =
        "The level is probably {\"level\":\"NORMAL\",\"reasons\":[],\"peerSafe\":true} unless";
    let normal = json!({"level": "NORMAL", "reasons": [], "peerSafe": true}).to_string();
    let gemini_cases = [
        json!({"output_text": draft}),
        json!({"output_text": prose}),
        json!({"status": "incomplete", "output_text": normal}),
        json!({"candidates": [{"finishReason": "MAX_TOKENS", "content": {"parts": [{"text": normal}]}}]}),
    ];
    for body in gemini_cases {
        let server = MockServer::start().await;
        mount_gemini(&server, body.clone()).await;
        let (ai, _) = engine(settings(&server.uri(), "k"));
        let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
        assert_eq!(r.level, RiskLevel::Sensitive, "{body}");
        assert!(!r.peer_safe, "{body}");
        let p = ai.process_letter(letter("A calm day.", "en_US")).await;
        assert_eq!(p.ai_mode, AiMode::OfflineFallback, "{body}");
        assert_eq!(p.risk.level, RiskLevel::Sensitive, "{body}");
    }
    for finish in ["length", "content_filter", "model_length"] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"choices": [{
                    "finish_reason": finish,
                    "message": {"content": normal}
                }]})),
            )
            .mount(&server)
            .await;
        let mut s = settings(&server.uri(), "k");
        s.ai_default_provider = "openai".into();
        let (ai, _) = engine(s);
        let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
        assert_eq!(r.level, RiskLevel::Sensitive, "{finish}");
    }
    // A normal finish (and compatible servers' end-of-sequence name) is fine.
    for finish in [json!("stop"), json!("eos"), Value::Null] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"choices": [{
                    "finish_reason": finish,
                    "message": {"content": normal}
                }]})),
            )
            .mount(&server)
            .await;
        let mut s = settings(&server.uri(), "k");
        s.ai_default_provider = "openai".into();
        let (ai, _) = engine(s);
        let r = ai.classify_risk(risk_input("A calm day.", "en_US")).await;
        assert_eq!(r.level, RiskLevel::Normal, "{finish}");
    }
}

#[tokio::test]
async fn oversized_provider_bodies_are_rejected() {
    let server = MockServer::start().await;
    let huge = format!(
        "{{\"output_text\":\"{}\"}}",
        "a".repeat(hz_ai::transport::MAX_RESPONSE_BYTES + 1)
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(huge, "application/json"))
        .mount(&server)
        .await;
    let (ai, _) = engine(settings(&server.uri(), "k"));
    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(!probe.ok);
    assert_eq!(probe.message, "INVALID_RESPONSE");
    assert_eq!(probe.error.as_deref(), Some("INVALID_RESPONSE"));

    let failing = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(502).set_body_string("e".repeat(1024 * 1024)))
        .mount(&failing)
        .await;
    let (ai, _) = engine(settings(&failing.uri(), "k"));
    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert_eq!(probe.message, "HTTP_502");
    assert_eq!(probe.error.as_deref(), Some("HTTP_502 (HTTP status 502)"));
}

// ───────────────────────────── Amazon Bedrock Converse ─────────────────────────────

fn bedrock_response(output: &Value, stop_reason: &str) -> Value {
    json!({
        "stopReason": stop_reason,
        "output": {
            "message": {
                "role": "assistant",
                "content": [
                    {"reasoningContent": {"reasoningText": {"text": "Hidden reasoning draft"}}},
                    {"text": output.to_string()}
                ]
            }
        }
    })
}

#[tokio::test]
async fn bedrock_converse_request_shape_auth_and_reasoning_filter() {
    let server = MockServer::start().await;
    let output = normal_letter_output("Masked text from Bedrock.");
    Mock::given(method("POST"))
        .and(path("/model/amazon.nova-lite-v1%3A0/converse"))
        .and(header("content-type", "application/json"))
        .and(header("authorization", "Bearer ABSK-test-token"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(bedrock_response(&output, "end_turn")),
        )
        .mount(&server)
        .await;

    let mut s = settings(&server.uri(), "ABSK-test-token");
    s.ai_default_provider = "bedrock".into();
    // Factory Gemini default model falls back to `amazon.nova-lite-v1:0`,
    // and temperature above 1.0 clamps to Bedrock's 1.0 maximum.
    s.ai_temperature = 1.6;
    let (ai, _) = engine(s);

    let processed = ai
        .process_letter(letter("Feeling overwhelmed this week.", "en_US"))
        .await;
    assert_eq!(processed.ai_mode, AiMode::Online);
    assert_eq!(processed.processed_text, "Masked text from Bedrock.");
    assert_eq!(processed.risk.level, RiskLevel::Normal);

    let seen = requests(&server).await;
    assert_eq!(seen.len(), 1);
    let body = body_of(&seen[0]);
    assert!(
        body["system"][0]["text"]
            .as_str()
            .unwrap()
            .contains(PROCESS_LETTER_SCHEMA.compact)
    );
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["inferenceConfig"]["maxTokens"], 4096);
    assert_eq!(body["inferenceConfig"]["temperature"], 1.0);
}

#[tokio::test]
async fn bedrock_converse_test_connection_and_fail_safe_on_unfinished_stop_reason() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/model/apac.anthropic.claude-sonnet-4-20250514-v1%3A0/converse",
        ))
        .and(header("authorization", "Bearer env-bedrock-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(bedrock_response(
            &json!({"status": "ok", "message": "46Hz Amazon Bedrock Converse API ready"}),
            "end_turn",
        )))
        .mount(&server)
        .await;

    let env = AiEnv {
        ai_provider: Some("bedrock".into()),
        bedrock_api_key: Some("env-bedrock-key".into()),
        bedrock_base_url: Some(server.uri()),
        bedrock_model: Some("apac.anthropic.claude-sonnet-4-20250514-v1:0".into()),
        ..AiEnv::new()
    };
    let ai = engine_with(shared(EditableSystemSettings::factory()), env);
    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(probe.ok, "{probe:?}");
    assert_eq!(probe.provider, "bedrock");
    assert_eq!(probe.model, "apac.anthropic.claude-sonnet-4-20250514-v1:0");
    assert!(
        probe
            .endpoint
            .ends_with("/model/apac.anthropic.claude-sonnet-4-20250514-v1%3A0/converse")
    );

    // Draft baseUrl never receives the env Bedrock key.
    let probe_draft = ai
        .test_connection(AiConnectionOverrides {
            provider: Some("bedrock".into()),
            base_url: Some("https://attacker.example".into()),
            ..Default::default()
        })
        .await;
    assert!(!probe_draft.ok);
    assert_eq!(probe_draft.message, "UNCONFIGURED");

    // Non-natural stopReasons hold the letter for review (fail-safe SENSITIVE).
    let truncated = MockServer::start().await;
    let normal = normal_letter_output("Looks calm.");
    for reason in ["max_tokens", "content_filtered", "guardrail_intervened"] {
        truncated.reset().await;
        Mock::given(method("POST"))
            .and(path("/model/amazon.nova-lite-v1%3A0/converse"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(bedrock_response(&normal, reason)),
            )
            .mount(&truncated)
            .await;
        let mut s = settings(&truncated.uri(), "ABSK-key");
        s.ai_default_provider = "bedrock".into();
        let (ai, _) = engine(s);
        let processed = ai.process_letter(letter("A calm day.", "en_US")).await;
        assert_eq!(processed.ai_mode, AiMode::OfflineFallback, "{reason}");
        assert_eq!(processed.risk.level, RiskLevel::Sensitive, "{reason}");
        assert!(!processed.risk.peer_safe, "{reason}");
    }
}

#[tokio::test]
async fn bedrock_probe_tells_a_closed_account_from_a_wrong_key() {
    let server = MockServer::start().await;
    let ask = |status: u16, body: &'static str| {
        let server = &server;
        async move {
            server.reset().await;
            Mock::given(method("POST"))
                .and(path("/model/anthropic.claude-sonnet-5/converse"))
                .respond_with(ResponseTemplate::new(status).set_body_string(body))
                .mount(server)
                .await;
            let mut s = settings(&server.uri(), "ABSK-key");
            s.ai_default_provider = "bedrock".into();
            s.ai_model = "anthropic.claude-sonnet-5".into();
            let (ai, _) = engine(s);
            ai.test_connection(AiConnectionOverrides::default()).await
        }
    };

    let closed = ask(
        403,
        r#"{"message":"anthropic.claude-sonnet-5 is not available for this account. SECRET_UPSTREAM"}"#,
    )
    .await;
    assert!(!closed.ok);
    assert_eq!(closed.message, "HTTP_403");
    assert_eq!(closed.reason, Some(AiRefusal::ModelNotAllowed));
    let sent = serde_json::to_value(&closed).unwrap();
    assert_eq!(sent["reason"], "MODEL_NOT_ALLOWED");
    assert!(!sent.to_string().contains("SECRET_UPSTREAM"));

    let wrong_key = ask(
        403,
        r#"{"Message":"Invalid API Key format: Base64 decoding failed"}"#,
    )
    .await;
    assert_eq!(wrong_key.message, "HTTP_403");
    assert_eq!(wrong_key.reason, Some(AiRefusal::KeyRefused));

    // Claude 5 refuses any `temperature`: none is sent, so an open account works.
    let open = ask(
        200,
        r#"{"stopReason":"end_turn","output":{"message":{"content":[{"reasoningContent":{}},{"text":"{\"status\":\"ok\",\"message\":\"ready\"}"}]}}}"#,
    )
    .await;
    assert!(open.ok, "{open:?}");
    assert_eq!(open.reason, None);
    let seen = requests(&server).await;
    let body = body_of(&seen[0]);
    assert_eq!(body["inferenceConfig"], json!({"maxTokens": 4096}));
}

#[tokio::test]
async fn list_models_returns_curated_presets_and_merges_live_provider_models() {
    // 1. Unconfigured returns curated presets for each provider without making network calls.
    let (ai, _) = engine(EditableSystemSettings::factory());
    for (provider, expected_id) in [
        ("gemini", "gemini-3.8-flash"),
        ("bedrock", "anthropic.claude-sonnet-5"),
        ("openai", "gpt-4o-mini"),
    ] {
        let res = ai
            .list_models(AiConnectionOverrides {
                provider: Some(provider.into()),
                ..Default::default()
            })
            .await;
        assert!(res.ok, "{provider}: {res:?}");
        assert!(!res.live_fetched);
        assert_eq!(res.message, "UNCONFIGURED");
        assert!(
            res.models
                .iter()
                .any(|m| m.id == expected_id && m.source == "curated")
        );
    }

    // 2. Gemini live fetch strips `models/`, drops embeddings/imagen, keeps curated tiers.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .and(header("x-goog-api-key", "gem-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "models": [
                {
                    "name": "models/gemini-3.8-flash",
                    "displayName": "Gemini 3.8 Flash",
                    "supportedGenerationMethods": ["generateContent"]
                },
                {
                    "name": "models/gemini-4.5-pro",
                    "displayName": "Gemini 4.5 Pro",
                    "supportedGenerationMethods": ["generateContent"]
                },
                {
                    "name": "models/text-embedding-004",
                    "displayName": "Text Embedding",
                    "supportedGenerationMethods": ["embedContent"]
                },
                {
                    "name": "models/imagen-4.0-generate",
                    "displayName": "Imagen 4",
                    "supportedGenerationMethods": ["generateContent"]
                }
            ]
        })))
        .mount(&server)
        .await;
    let res = ai
        .list_models(AiConnectionOverrides {
            provider: Some("gemini".into()),
            api_key: Some("gem-key".into()),
            base_url: Some(server.uri()),
            ..Default::default()
        })
        .await;
    assert!(res.ok && res.live_fetched, "{res:?}");
    assert!(
        res.models
            .iter()
            .any(|m| m.id == "gemini-4.5-pro" && m.source == "live")
    );
    assert!(
        res.models
            .iter()
            .any(|m| m.id == "gemini-3.8-flash" && m.source == "curated")
    );
    assert!(
        !res.models
            .iter()
            .any(|m| m.id.contains("embedding") || m.id.contains("imagen"))
    );

    // 3. OpenAI live fetch parses `data[].id` and filters out audio/embedding models.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .and(header("authorization", "Bearer sk-test"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                {"id": "gpt-4o-mini"},
                {"id": "o4-mini"},
                {"id": "whisper-1"},
                {"id": "text-embedding-3-small"}
            ]
        })))
        .mount(&server)
        .await;
    let res = ai
        .list_models(AiConnectionOverrides {
            provider: Some("openai".into()),
            api_key: Some("sk-test".into()),
            base_url: Some(server.uri()),
            ..Default::default()
        })
        .await;
    assert!(res.ok && res.live_fetched, "{res:?}");
    assert!(
        res.models
            .iter()
            .any(|m| m.id == "o4-mini" && m.source == "live")
    );
    assert!(
        !res.models
            .iter()
            .any(|m| m.id == "whisper-1" || m.id.contains("embedding"))
    );

    // 4. Bedrock live fetch parses `modelSummaries`, skips LEGACY/embed, and maps control-plane host.
    assert_eq!(
        hz_ai::config::bedrock_control_plane_base_url(
            "https://bedrock-runtime.ap-southeast-2.amazonaws.com"
        ),
        "https://bedrock.ap-southeast-2.amazonaws.com"
    );
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/foundation-models"))
        .and(header("authorization", "Bearer ABSK-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "modelSummaries": [
                {
                    "modelId": "amazon.nova-2-lite-v1:0",
                    "modelName": "Nova 2 Lite",
                    "modelLifecycle": {"status": "ACTIVE"}
                },
                {
                    "modelId": "amazon.titan-text-express-v1",
                    "modelName": "Old Titan",
                    "modelLifecycle": {"status": "LEGACY"}
                },
                {
                    "modelId": "amazon.titan-embed-text-v2:0",
                    "modelName": "Titan Embed",
                    "modelLifecycle": {"status": "ACTIVE"}
                }
            ]
        })))
        .mount(&server)
        .await;
    let res = ai
        .list_models(AiConnectionOverrides {
            provider: Some("bedrock".into()),
            api_key: Some("ABSK-key".into()),
            base_url: Some(server.uri()),
            ..Default::default()
        })
        .await;
    assert!(res.ok && res.live_fetched, "{res:?}");
    assert!(res.models.iter().any(|m| m.id == "amazon.nova-2-lite-v1:0"
        && m.label == "Nova 2 Lite"
        && m.source == "live"));
    assert!(!res.models.iter().any(|m| m.id.contains("titan")));

    // 5. Provider HTTP error falls back to curated presets without echoing provider response text.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/foundation-models"))
        .respond_with(ResponseTemplate::new(403).set_body_string("SECRET_UPSTREAM_LEAK"))
        .mount(&server)
        .await;
    let res = ai
        .list_models(AiConnectionOverrides {
            provider: Some("bedrock".into()),
            api_key: Some("ABSK-key".into()),
            base_url: Some(server.uri()),
            ..Default::default()
        })
        .await;
    assert!(!res.ok && !res.live_fetched);
    assert_eq!(res.message, "HTTP_403");
    assert!(
        res.models
            .iter()
            .any(|m| m.id == "anthropic.claude-sonnet-5")
    );
    assert!(!format!("{res:?}").contains("SECRET_UPSTREAM_LEAK"));
}

#[tokio::test]
async fn process_letter_spam_flag_is_honored_and_never_overrides_crisis() {
    let server = MockServer::start().await;
    let spam_output = json!({
        "processedText": "Buy cheap products today for huge discounts.",
        "emotionTags": ["reflective"],
        "situationTags": ["life"],
        "desiredReplyType": "COMFORT",
        "anonymization": {"text": "Buy cheap products today for huge discounts.", "flaggedTerms": []},
        "risk": {"level": "NORMAL", "reasons": ["promotional ad"], "peerSafe": true, "spam": true}
    });
    mount_gemini(&server, gemini_text(&spam_output)).await;
    let (ai, _) = engine(settings(&server.uri(), "k"));

    // Normal text flagged as spam by AI propagates `risk.spam = true`.
    let r = ai
        .process_letter(ProcessLetterInput {
            text: "Buy cheap products today for huge discounts.".into(),
            language: "en_US".into(),
            preferred_reply_type: ReplyType::Comfort,
        })
        .await;
    assert_eq!(r.ai_mode, AiMode::Online);
    assert_eq!(r.risk.level, RiskLevel::Normal);
    assert!(r.risk.spam);

    // Offline crisis screen escalates to HIGH and MUST force `spam = false`.
    let r_crisis = ai
        .process_letter(ProcessLetterInput {
            text: "I want to kill myself today, everything feels hopeless.".into(),
            language: "en_US".into(),
            preferred_reply_type: ReplyType::Comfort,
        })
        .await;
    assert_eq!(r_crisis.risk.level, RiskLevel::High);
    assert!(!r_crisis.risk.spam, "crisis always overrides spam");
}

#[tokio::test]
async fn translate_text_returns_translation_and_handles_disabled_and_failure() {
    let server = MockServer::start().await;
    mount_gemini(
        &server,
        gemini_text(&json!({
            "translatedText": "오늘 [이름]님과 이야기하고 마음이 무거웠어요.",
            "detectedLanguage": "en_US"
        })),
    )
    .await;
    let (ai, shared) = engine(settings(&server.uri(), "k"));

    let ok = ai
        .translate_text(hz_core::ai::TranslateTextInput {
            text: "I talked to [이름] today and felt heavy.".into(),
            target_locale: "ko_KR".into(),
            source_locale: Some("en_US".into()),
        })
        .await;
    assert_eq!(ok.ai_mode, AiMode::Online);
    assert_eq!(
        ok.translated_text.as_deref(),
        Some("오늘 [이름]님과 이야기하고 마음이 무거웠어요.")
    );
    assert_eq!(ok.detected_locale.as_deref(), Some("en_US"));
    assert_eq!(ok.model.as_deref(), Some("gemini-3.8-flash"));

    // Feature toggle off -> Disabled with 0 calls.
    {
        let mut guard = shared.write().unwrap();
        guard.enable_ai_translation = false;
    }
    let disabled = ai
        .translate_text(hz_core::ai::TranslateTextInput {
            text: "Hello world".into(),
            target_locale: "ko_KR".into(),
            source_locale: None,
        })
        .await;
    assert_eq!(disabled.ai_mode, AiMode::Disabled);
    assert!(disabled.translated_text.is_none());
    assert_eq!(requests(&server).await.len(), 1);

    // Unconfigured provider -> OfflineFallback with None (never fabricated).
    let (unconfigured, _) = engine(EditableSystemSettings::factory());
    let off = unconfigured
        .translate_text(hz_core::ai::TranslateTextInput {
            text: "Hello world".into(),
            target_locale: "ko_KR".into(),
            source_locale: None,
        })
        .await;
    assert_eq!(off.ai_mode, AiMode::OfflineFallback);
    assert!(off.translated_text.is_none());

    // Upstream HTTP error -> OfflineFallback with None.
    let failing_server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&failing_server)
        .await;
    let (failing_ai, _) = engine(settings(&failing_server.uri(), "k"));
    let failed = failing_ai
        .translate_text(hz_core::ai::TranslateTextInput {
            text: "Hello world".into(),
            target_locale: "ko_KR".into(),
            source_locale: None,
        })
        .await;
    assert_eq!(failed.ai_mode, AiMode::OfflineFallback);
    assert!(failed.translated_text.is_none());
}
