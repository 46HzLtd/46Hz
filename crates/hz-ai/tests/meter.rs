//! The month's account of the external AI (`AiMeter`): every provider's own
//! count of what a call used, what is assumed when it says nothing or never
//! answers in time, and a spent month that makes no further call.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use hz_ai::{AiEnv, LlmMiddleware};
use hz_core::ai::{
    AiConnectionOverrides, AiMeter, AiMiddleware, AiMode, AiUsage, CoachReplyInput,
    ProcessLetterInput, RiskClassificationInput, TranslateTextInput,
};
use hz_core::domain::{ReplyType, RiskLevel};
use hz_core::settings::{EditableSystemSettings, shared};
use serde_json::{Value, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Writes down what it is told; `spent` is up to the test.
#[derive(Default)]
struct Notebook {
    calls: Mutex<Vec<AiUsage>>,
    spent: AtomicBool,
}

#[async_trait]
impl AiMeter for Notebook {
    fn is_spent(&self, _settings: &EditableSystemSettings) -> bool {
        self.spent.load(Ordering::Relaxed)
    }
    async fn record(&self, usage: AiUsage) {
        self.calls.lock().unwrap().push(usage);
    }
}

impl Notebook {
    fn taken(&self) -> Vec<AiUsage> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

fn engine(settings: EditableSystemSettings) -> (LlmMiddleware, Arc<Notebook>) {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let notebook = Arc::new(Notebook::default());
    let ai = LlmMiddleware::with_client(http, shared(settings), AiEnv::new())
        .with_meter(notebook.clone());
    (ai, notebook)
}

fn settings(server: &MockServer, provider: &str) -> EditableSystemSettings {
    EditableSystemSettings {
        ai_default_provider: provider.into(),
        ai_base_url: server.uri(),
        ai_api_key: "test-key".into(),
        ai_max_tokens: 300,
        ..EditableSystemSettings::factory()
    }
}

async fn answering(server: &MockServer, response: ResponseTemplate) {
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(response)
        .mount(server)
        .await;
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

fn risk() -> RiskClassificationInput {
    RiskClassificationInput {
        text: "A calm day.".into(),
        language: "en_US".into(),
    }
}

const NORMAL: &str = r#"{"level":"NORMAL","reasons":[],"peerSafe":true}"#;

fn used(input_tokens: u64, output_tokens: u64) -> AiUsage {
    AiUsage {
        input_tokens,
        output_tokens,
    }
}

#[tokio::test]
async fn every_provider_is_read_in_its_own_words() {
    let server = MockServer::start().await;
    for (provider, answer, expected) in [
        (
            "gemini",
            json!({"output_text": NORMAL, "usage": {
                "total_input_tokens": 700, "total_output_tokens": 40, "total_thought_tokens": 22, "total_tokens": 762
            }}),
            // What the model thought is billed as output.
            used(700, 62),
        ),
        (
            "openai",
            json!({"choices": [{"message": {"content": NORMAL}}], "usage": {
                "prompt_tokens": 611, "completion_tokens": 35, "total_tokens": 646
            }}),
            used(611, 35),
        ),
        (
            "bedrock",
            json!({"output": {"message": {"role": "assistant", "content": [{"text": NORMAL}]}},
                "stopReason": "end_turn", "usage": {"inputTokens": 590, "outputTokens": 31, "totalTokens": 621}}),
            used(590, 31),
        ),
    ] {
        answering(&server, ok(answer)).await;
        let (ai, notebook) = engine(settings(&server, provider));
        let result = ai.classify_risk(risk()).await;
        assert_eq!(result.level, RiskLevel::Normal, "{provider}");
        assert_eq!(notebook.taken(), [expected], "{provider}");
    }
}

#[tokio::test]
async fn an_unusable_answer_costs_as_much_and_a_refusal_nothing() {
    let server = MockServer::start().await;
    let (ai, notebook) = engine(settings(&server, "openai"));
    // Cut short: no usable text, but it is on the bill.
    let cut = json!({"choices": [{"message": {"content": "{\"level\": \"NOR"}, "finish_reason": "length"}],
        "usage": {"prompt_tokens": 600, "completion_tokens": 300}});
    answering(&server, ok(cut)).await;
    assert_eq!(ai.classify_risk(risk()).await.level, RiskLevel::Sensitive);
    assert_eq!(notebook.taken(), [used(600, 300)]);

    // A server that never says what it used: assumed on the high side.
    answering(
        &server,
        ok(json!({"choices": [{"message": {"content": NORMAL}}]})),
    )
    .await;
    assert_eq!(ai.classify_risk(risk()).await.level, RiskLevel::Normal);
    let [assumed] = notebook.taken()[..] else {
        panic!("one call")
    };
    assert!(assumed.input_tokens > 200, "{assumed:?}");
    assert!((20..200).contains(&assumed.output_tokens), "{assumed:?}");

    for status in [401, 429, 500] {
        answering(&server, ResponseTemplate::new(status)).await;
        ai.classify_risk(risk()).await;
    }
    assert_eq!(notebook.taken(), []);

    // Nobody waited for the end of it, but the provider may have finished:
    // the most it can have cost.
    let mut slow = settings(&server, "openai");
    slow.ai_timeout_ms = 100;
    let (ai, notebook) = engine(slow);
    let late = ok(json!({})).set_delay(Duration::from_millis(700));
    answering(&server, late).await;
    ai.classify_risk(risk()).await;
    let [assumed] = notebook.taken()[..] else {
        panic!("one call")
    };
    assert_eq!(assumed.output_tokens, 300, "aiMaxTokens");
    assert!(assumed.input_tokens > 200, "{assumed:?}");
}

#[tokio::test]
async fn a_spent_month_makes_no_further_call_but_the_admins_own_test() {
    let server = MockServer::start().await;
    answering(
        &server,
        ok(
            json!({"choices": [{"message": {"content": "{\"status\":\"ok\"}"}}],
            "usage": {"prompt_tokens": 9, "completion_tokens": 4}}),
        ),
    )
    .await;
    let (ai, notebook) = engine(settings(&server, "openai"));
    notebook.spent.store(true, Ordering::Relaxed);

    let letter = ProcessLetterInput {
        text: "Call me at 555-123-4567, it was a calm day.".into(),
        language: "en_US".into(),
        preferred_reply_type: ReplyType::Comfort,
    };
    let held = ai.process_letter(letter).await;
    // As with the AI switched off: masked offline and held for staff.
    assert_eq!(held.ai_mode, AiMode::Disabled);
    assert_eq!(held.risk.level, RiskLevel::Sensitive);
    assert!(held.processed_text.contains("[phone removed]"));
    assert_eq!(ai.classify_risk(risk()).await.level, RiskLevel::Sensitive);
    let coached = ai
        .coach_reply(CoachReplyInput {
            letter_text: "Hard semester".into(),
            reply_text: "You will survive this easily.".into(),
            desired_reply_type: ReplyType::Comfort,
            language: "en_US".into(),
        })
        .await;
    assert_eq!(coached.ai_mode, AiMode::Disabled);
    assert_eq!(coached.coached_text, "You will survive this easily.");
    let translated = ai
        .translate_text(TranslateTextInput {
            text: "안녕하세요".into(),
            source_locale: Some("ko_KR".into()),
            target_locale: "en_US".into(),
        })
        .await;
    assert_eq!(translated.ai_mode, AiMode::Disabled);
    assert!(server.received_requests().await.unwrap().is_empty());
    assert_eq!(notebook.taken(), []);

    // Whoever looks for the reason may still ask the provider; that counts.
    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert!(probe.ok, "{probe:?}");
    assert_eq!(notebook.taken(), [used(9, 4)]);

    // A new month: everything as before, without a restart.
    notebook.spent.store(false, Ordering::Relaxed);
    ai.classify_risk(risk()).await;
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_call_nobody_waits_for_any_more_is_counted_when_it_ends() {
    let server = MockServer::start().await;
    let answer = json!({"choices": [{"message": {"content": NORMAL}}],
        "usage": {"prompt_tokens": 611, "completion_tokens": 35}});
    answering(&server, ok(answer).set_delay(Duration::from_millis(300))).await;
    let (ai, notebook) = engine(settings(&server, "openai"));

    // A closed page, or a ranking that took too long: the call is dropped.
    let asked = tokio::time::timeout(Duration::from_millis(100), ai.classify_risk(risk())).await;
    assert!(asked.is_err(), "nobody waited for it");
    assert_eq!(notebook.taken(), []);

    // The provider finished it and bills it: exactly that is on the account.
    let ended = async {
        loop {
            let calls = notebook.taken();
            if !calls.is_empty() {
                break calls;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let calls = tokio::time::timeout(Duration::from_secs(5), ended).await;
    assert_eq!(calls.expect("counted in the end"), [used(611, 35)]);
}
