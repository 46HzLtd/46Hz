//! Zero-PII logging: failures are logged with a stable code only, never the
//! letter text, the model / provider output or the API key.
//!
//! Lives in its own test binary so the process-wide subscriber sees every
//! event (tracing caches callsite interest across threads).

use std::sync::{Arc, Mutex};

use hz_ai::{AiEnv, LlmMiddleware, LocalPiiClient, LocalPiiConfig, MaskKind};
use hz_core::ai::{
    AiConnectionOverrides, AiMiddleware, AnonymizationInput, ProcessLetterInput,
    RiskClassificationInput,
};
use hz_core::domain::ReplyType;
use hz_core::settings::{EditableSystemSettings, shared};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn failures_never_log_letter_text_or_keys() {
    let capture = Capture::default();
    let writer = capture.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .init();

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string("echo: SECRET-LETTER-BODY"))
        .mount(&server)
        .await;
    let mut settings = EditableSystemSettings::factory();
    settings.ai_base_url = server.uri();
    settings.ai_api_key = "SECRET-API-KEY-123".into();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let ai = LlmMiddleware::with_client(http, shared(settings), AiEnv::new());

    let _ = ai
        .process_letter(ProcessLetterInput {
            text: "SECRET-LETTER-BODY 010-1234-5678".into(),
            language: "en_US".into(),
            preferred_reply_type: ReplyType::Comfort,
        })
        .await;
    let _ = ai
        .classify_risk(RiskClassificationInput {
            text: "SECRET-LETTER-BODY".into(),
            language: "en_US".into(),
        })
        .await;
    let _ = ai
        .anonymize(AnonymizationInput {
            text: "SECRET-LETTER-BODY".into(),
            language: "en_US".into(),
        })
        .await;
    let probe = ai.test_connection(AiConnectionOverrides::default()).await;
    assert_eq!(probe.message, "HTTP_500");

    let local_cfg = LocalPiiConfig::for_endpoint(server.uri(), "qwen3.5-9b")
        .with_api_key(Some("SECRET-LOCAL-PII-KEY-999".into()));
    let local_client = LocalPiiClient::new(local_cfg).unwrap();
    let local_err = local_client
        .mask(
            "SECRET-LETTER-BODY 010-1234-5678",
            "en_US",
            MaskKind::Letter,
        )
        .await
        .unwrap_err();
    assert_eq!(local_err.code(), "HTTP_500");

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.matches("HTTP_500").count() >= 5,
        "expected warnings: {logs}"
    );
    assert!(
        logs.contains("capability=\"process_letter\"")
            || logs.contains("capability=process_letter")
    );
    assert!(
        logs.contains("capability=\"pii_local\"") || logs.contains("capability=pii_local"),
        "{logs}"
    );
    assert!(!logs.contains("SECRET-LETTER-BODY"), "{logs}");
    assert!(!logs.contains("SECRET-API-KEY-123"), "{logs}");
    assert!(!logs.contains("SECRET-LOCAL-PII-KEY-999"), "{logs}");
    assert!(!logs.contains("010-1234-5678"), "{logs}");
}
