//! HTTP transports (spec §4) and response text / JSON extraction (spec §5).
//!
//! One request per capability call: no retries, no streaming. The request
//! timeout covers connect, headers and body. Errors never carry the API key,
//! and the body of a failed response is kept out of `Display`, `Debug`, the
//! logs and the admin test-connection probe.

use std::fmt;
use std::sync::LazyLock;
use std::time::Duration;

use hz_core::ai::AiModelOption;
use hz_core::domain::RedactedText;
use regex::Regex;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde::Serialize;
use serde_json::Value;

use crate::config::{GEMINI_API_REVISION, GenerationConfig, Provider, ResolvedConfig};
use crate::offline::{JS_WHITESPACE, JS_WHITESPACE_CHARS as JS_TRIM};
use crate::prompts::Schema;

/// Max characters of a provider error body kept for the admin probe.
const ERROR_BODY_LIMIT: usize = 300;

/// Max bytes read from a successful provider response (a structured answer
/// is a few KiB; anything near this is a misbehaving endpoint).
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// Max bytes read from a failed response (only [`ERROR_BODY_LIMIT`] chars are
/// kept).
const MAX_ERROR_BODY_BYTES: usize = 8 * 1024;

/// Why an LLM call produced no usable output. Neither `Display` nor `Debug`
/// shows the body of a failed provider response (it may echo request
/// headers, keys or attacker-chosen content from a custom endpoint).
#[derive(Clone, PartialEq, Eq)]
pub enum AiError {
    /// No API key is configured for the provider.
    Unconfigured(Provider),
    /// The request did not complete within `aiTimeoutMs`.
    Timeout,
    /// Non-2xx response.
    Http {
        provider: Provider,
        status: u16,
        body: String,
    },
    /// Connection / TLS / request construction failure.
    Network(String),
    /// The provider answered but the payload was unusable.
    InvalidResponse(String),
}

impl AiError {
    /// Stable code for logs and the admin probe (`TIMEOUT`, `HTTP_401`, ...).
    pub fn code(&self) -> String {
        match self {
            AiError::Unconfigured(_) => "UNCONFIGURED".into(),
            AiError::Timeout => "TIMEOUT".into(),
            AiError::Http { status, .. } => format!("HTTP_{status}"),
            AiError::Network(_) => "NETWORK".into(),
            AiError::InvalidResponse(_) => "INVALID_RESPONSE".into(),
        }
    }

    /// What the admin probe may return: the stable [`code`](Self::code) and,
    /// for HTTP failures, the status — never provider-supplied text (error
    /// bodies and payload details can reflect request headers, keys or
    /// attacker-chosen content from a custom endpoint).
    pub fn probe_detail(&self) -> String {
        match self {
            AiError::Http { status, .. } => format!("{} (HTTP status {status})", self.code()),
            other => other.code(),
        }
    }
}

impl fmt::Debug for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::Unconfigured(provider) => {
                f.debug_tuple("Unconfigured").field(provider).finish()
            }
            AiError::Timeout => f.write_str("Timeout"),
            AiError::Http {
                provider,
                status,
                body,
            } => f
                .debug_struct("Http")
                .field("provider", provider)
                .field("status", status)
                .field("body", &RedactedText::of(body))
                .finish(),
            AiError::Network(detail) => f.debug_tuple("Network").field(detail).finish(),
            AiError::InvalidResponse(detail) => {
                f.debug_tuple("InvalidResponse").field(detail).finish()
            }
        }
    }
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::Unconfigured(p) => write!(
                f,
                "{} is not configured. Provide an API key in System Settings or environment variables.",
                p.key_env_name()
            ),
            AiError::Timeout => f.write_str("The AI provider did not respond before the timeout."),
            AiError::Http {
                provider, status, ..
            } => {
                let api = match provider {
                    Provider::Gemini => "Gemini Interactions API",
                    Provider::OpenAi => "OpenAI-compatible API",
                    Provider::Bedrock => "Amazon Bedrock Converse API",
                };
                write!(f, "{api} responded with {status}")
            }
            AiError::Network(detail) => write!(f, "Network error: {detail}"),
            AiError::InvalidResponse(detail) => write!(f, "Invalid response: {detail}"),
        }
    }
}

impl std::error::Error for AiError {}

fn truncate(text: &str, limit: usize) -> String {
    let mut out: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        out.push('…');
    }
    out
}

/// Every Gemini request field except `response_format`, in v0.2.2 key order.
#[derive(Serialize)]
struct GeminiRequestHead<'a> {
    model: String,
    input: &'a str,
    system_instruction: &'a str,
    store: bool,
    generation_config: GenerationConfig,
}

/// Serializes the Gemini request with the schema bytes copied verbatim:
/// `serde_json::Value` would sort the schema keys, and structured output
/// generates properties in schema key order (spec §4.1 / §13.6).
fn gemini_body(head: &GeminiRequestHead<'_>, schema: &Schema) -> Result<Vec<u8>, AiError> {
    let mut body = serde_json::to_vec(head)
        .map_err(|e| AiError::InvalidResponse(format!("request encoding: {e}")))?;
    if body.pop() != Some(b'}') {
        return Err(AiError::InvalidResponse(
            "request encoding: not an object".into(),
        ));
    }
    body.extend_from_slice(
        br#","response_format":{"type":"text","mime_type":"application/json","schema":"#,
    );
    body.extend_from_slice(schema.compact.as_bytes());
    body.extend_from_slice(b"}}");
    Ok(body)
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct ChatResponseFormat {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f64,
    max_tokens: u32,
    response_format: ChatResponseFormat,
}

#[derive(Serialize)]
struct BedrockTextBlock<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct BedrockMessage<'a> {
    role: &'static str,
    content: [BedrockTextBlock<'a>; 1],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BedrockInferenceConfig {
    max_tokens: u32,
    temperature: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BedrockConverseRequest<'a> {
    system: [BedrockTextBlock<'a>; 1],
    messages: [BedrockMessage<'a>; 1],
    inference_config: BedrockInferenceConfig,
}

fn secret_header(value: String) -> Result<HeaderValue, AiError> {
    let mut header = HeaderValue::from_str(&value)
        .map_err(|_| AiError::Network("the API key contains invalid header characters".into()))?;
    header.set_sensitive(true);
    Ok(header)
}

/// Sends one structured-output request and returns the model's raw text.
pub(crate) async fn call(
    http: &reqwest::Client,
    cfg: &ResolvedConfig,
    system_instruction: &str,
    user_input: &str,
    schema: &Schema,
) -> Result<String, AiError> {
    if !cfg.is_configured() {
        return Err(AiError::Unconfigured(cfg.provider));
    }
    let timeout = Duration::from_millis(cfg.timeout_ms.max(1));
    let (request, provider) = match cfg.provider {
        Provider::Gemini => {
            let head = GeminiRequestHead {
                model: crate::config::resolve_gemini_model(Some(&cfg.model)),
                input: user_input,
                system_instruction,
                store: cfg.store_interactions,
                generation_config: cfg.generation_config(),
            };
            let bytes = gemini_body(&head, schema)?;
            let req = http
                .post(cfg.endpoint())
                .timeout(timeout)
                .header(CONTENT_TYPE, "application/json")
                .header("x-goog-api-key", secret_header(cfg.api_key().to_owned())?)
                .header("Api-Revision", GEMINI_API_REVISION)
                .body(bytes);
            (req, Provider::Gemini)
        }
        Provider::OpenAi => {
            let system = format!(
                "{system_instruction}\n\nRespond with a single JSON object matching this JSON Schema:\n{}",
                schema.compact
            );
            let body = ChatRequest {
                model: &cfg.model,
                messages: vec![
                    ChatMessage {
                        role: "system",
                        content: &system,
                    },
                    ChatMessage {
                        role: "user",
                        content: user_input,
                    },
                ],
                temperature: cfg.temperature,
                max_tokens: cfg.max_tokens,
                response_format: ChatResponseFormat {
                    kind: "json_object",
                },
            };
            let bytes = serde_json::to_vec(&body)
                .map_err(|e| AiError::InvalidResponse(format!("request encoding: {e}")))?;
            let req = http
                .post(cfg.endpoint())
                .timeout(timeout)
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    secret_header(format!("Bearer {}", cfg.api_key()))?,
                )
                .body(bytes);
            (req, Provider::OpenAi)
        }
        Provider::Bedrock => {
            let system = format!(
                "{system_instruction}\n\nRespond with a single JSON object matching this JSON Schema:\n{}",
                schema.compact
            );
            let body = BedrockConverseRequest {
                system: [BedrockTextBlock { text: &system }],
                messages: [BedrockMessage {
                    role: "user",
                    content: [BedrockTextBlock { text: user_input }],
                }],
                inference_config: BedrockInferenceConfig {
                    // Always send `maxTokens` explicitly so Bedrock never
                    // reserves an oversized default output quota, and clamp
                    // `temperature` to Bedrock's `[0.0, 1.0]` contract.
                    max_tokens: cfg.max_tokens.max(50),
                    temperature: cfg.temperature.clamp(0.0, 1.0),
                },
            };
            let bytes = serde_json::to_vec(&body)
                .map_err(|e| AiError::InvalidResponse(format!("request encoding: {e}")))?;
            let req = http
                .post(cfg.endpoint())
                .timeout(timeout)
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    secret_header(format!("Bearer {}", cfg.api_key()))?,
                )
                .body(bytes);
            (req, Provider::Bedrock)
        }
    };

    let mut response = request.send().await.map_err(|e| network_error(&e))?;
    let status = response.status();
    if !status.is_success() {
        // Best effort: an unreadable or oversized error body is cut short.
        let body = read_capped(&mut response, MAX_ERROR_BODY_BYTES, true)
            .await
            .unwrap_or_default();
        let body = String::from_utf8_lossy(&body);
        return Err(AiError::Http {
            provider,
            status: status.as_u16(),
            body: truncate(body.trim_matches(JS_TRIM), ERROR_BODY_LIMIT),
        });
    }
    let bytes = read_capped(&mut response, MAX_RESPONSE_BYTES, false).await?;
    let data: Value = serde_json::from_slice(&bytes)
        .map_err(|_| AiError::InvalidResponse("response body is not JSON".into()))?;
    match provider {
        Provider::Gemini => extract_interaction_output_text(&data),
        Provider::OpenAi => extract_chat_output_text(&data),
        Provider::Bedrock => extract_converse_output_text(&data),
    }
}

/// Fetches the live text-generation model list from the configured provider.
pub(crate) async fn list_models(
    http: &reqwest::Client,
    cfg: &ResolvedConfig,
) -> Result<Vec<AiModelOption>, AiError> {
    if !cfg.is_configured() {
        return Err(AiError::Unconfigured(cfg.provider));
    }
    let timeout = Duration::from_millis(cfg.timeout_ms.max(1));
    let url = cfg.models_endpoint();
    let request = match cfg.provider {
        Provider::Gemini => http
            .get(&url)
            .timeout(timeout)
            .header("x-goog-api-key", secret_header(cfg.api_key().to_owned())?),
        Provider::OpenAi | Provider::Bedrock => http.get(&url).timeout(timeout).header(
            AUTHORIZATION,
            secret_header(format!("Bearer {}", cfg.api_key()))?,
        ),
    };

    let mut response = request.send().await.map_err(|e| network_error(&e))?;
    let status = response.status();
    if !status.is_success() {
        let body = read_capped(&mut response, MAX_ERROR_BODY_BYTES, true)
            .await
            .unwrap_or_default();
        let body = String::from_utf8_lossy(&body);
        return Err(AiError::Http {
            provider: cfg.provider,
            status: status.as_u16(),
            body: truncate(body.trim_matches(JS_TRIM), ERROR_BODY_LIMIT),
        });
    }
    let bytes = read_capped(&mut response, MAX_RESPONSE_BYTES, false).await?;
    let data: Value = serde_json::from_slice(&bytes)
        .map_err(|_| AiError::InvalidResponse("response body is not JSON".into()))?;
    parse_model_list(cfg.provider, &data)
}

fn is_non_text_model_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    [
        "embedding",
        "embed-",
        "aqa",
        "imagen",
        "veo",
        "lyria",
        "tts",
        "whisper",
        "dall-e",
        "moderation",
        "audio",
        "realtime",
        "transcribe",
        "speech",
        "robotics",
        "computer-use",
        "rerank",
        "titan-embed",
        "titan-image",
        "nova-canvas",
        "nova-reel",
        "nova-sonic",
        "stable-diffusion",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn parse_model_list(provider: Provider, data: &Value) -> Result<Vec<AiModelOption>, AiError> {
    let mut out = Vec::new();
    match provider {
        Provider::Gemini => {
            let models = data
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(|| AiError::InvalidResponse("missing models array".into()))?;
            for item in models {
                let Some(raw_name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
                if id.is_empty() || is_non_text_model_id(id) {
                    continue;
                }
                if let Some(methods) = item
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                {
                    let can_generate = methods.iter().any(|m| {
                        matches!(
                            m.as_str(),
                            Some("generateContent" | "createInteraction" | "bidiGenerateContent")
                        )
                    });
                    if !methods.is_empty() && !can_generate {
                        continue;
                    }
                }
                let label = item
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id);
                out.push(AiModelOption {
                    id: id.to_owned(),
                    label: label.to_owned(),
                    tier: Some("live".to_owned()),
                    source: "live".to_owned(),
                });
            }
        }
        Provider::OpenAi => {
            let items = data
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| AiError::InvalidResponse("missing data array".into()))?;
            for item in items {
                let Some(id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if is_non_text_model_id(id) {
                    continue;
                }
                out.push(AiModelOption {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    tier: Some("live".to_owned()),
                    source: "live".to_owned(),
                });
            }
        }
        Provider::Bedrock => {
            let items = data
                .get("modelSummaries")
                .and_then(Value::as_array)
                .ok_or_else(|| AiError::InvalidResponse("missing modelSummaries array".into()))?;
            for item in items {
                let Some(id) = item
                    .get("modelId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if is_non_text_model_id(id) {
                    continue;
                }
                if item
                    .get("modelLifecycle")
                    .and_then(|lc| lc.get("status"))
                    .and_then(Value::as_str)
                    == Some("LEGACY")
                {
                    continue;
                }
                let label = item
                    .get("modelName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id);
                out.push(AiModelOption {
                    id: id.to_owned(),
                    label: label.to_owned(),
                    tier: Some("live".to_owned()),
                    source: "live".to_owned(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(out)
}

/// Reads at most `limit` body bytes. A declared or streamed body above the
/// limit is an error, or (`truncate_ok`) is cut at the limit; either way the
/// rest is never buffered.
pub(crate) async fn read_capped(
    response: &mut reqwest::Response,
    limit: usize,
    truncate_ok: bool,
) -> Result<Vec<u8>, AiError> {
    let too_large = || AiError::InvalidResponse(format!("response body exceeds {limit} bytes"));
    let declared = response.content_length().unwrap_or(0);
    if !truncate_ok && declared > limit as u64 {
        return Err(too_large());
    }
    let mut body = Vec::with_capacity(usize::try_from(declared).unwrap_or(0).min(limit));
    while let Some(chunk) = response.chunk().await.map_err(|e| network_error(&e))? {
        let room = limit - body.len();
        if chunk.len() > room {
            if truncate_ok {
                body.extend_from_slice(&chunk[..room]);
                break;
            }
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Builds the message from the error's *sources* only: the top-level reqwest
/// message embeds the request URL, and a configured base URL may carry
/// credentials.
pub(crate) fn network_error(err: &reqwest::Error) -> AiError {
    if err.is_timeout() {
        return AiError::Timeout;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut source = std::error::Error::source(err);
    while let Some(s) = source {
        let text = s.to_string();
        if !parts.iter().any(|p| p == &text) {
            parts.push(text);
        }
        source = s.source();
    }
    let kind = if err.is_connect() {
        "connection failed"
    } else if err.is_body() || err.is_decode() {
        "response body could not be read"
    } else if err.is_builder() {
        "request could not be built"
    } else {
        "request failed"
    };
    if parts.is_empty() {
        AiError::Network(kind.to_owned())
    } else {
        AiError::Network(format!("{kind}: {}", parts.join(": ")))
    }
}

/// JS `String.prototype.trim` (strips U+FEFF, keeps U+0085).
fn js_trim(text: &str) -> &str {
    text.trim_matches(JS_TRIM)
}

fn non_empty_trimmed(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(js_trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// An answer that did not finish normally (cut off by the token limit,
/// filtered, failed) is never parsed: a truncated or reasoning-only output
/// could still contain a brace span that reads as a classification.
fn unfinished(detail: &str) -> AiError {
    AiError::InvalidResponse(format!("the model output did not finish: {detail}"))
}

/// Gemini interaction `status`: absent or `completed`.
fn check_interaction_finished(data: &Value) -> Result<(), AiError> {
    match data.get("status") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("completed") => Ok(()),
        Some(_) => Err(unfinished("interaction status")),
    }
}

/// `generateContent`-style `candidates[0].finishReason`: absent or `STOP`.
fn check_candidate_finished(candidate: &Value) -> Result<(), AiError> {
    match candidate
        .get("finishReason")
        .or_else(|| candidate.get("finish_reason"))
    {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("stop") => Ok(()),
        Some(_) => Err(unfinished("candidate finish reason")),
    }
}

/// OpenAI-compatible `finish_reason`: absent / null, `stop`, or the natural
/// end-of-sequence names some compatible servers use. `length`,
/// `content_filter`, `model_length`, `error`, ... are rejected.
pub(crate) fn check_choice_finished(choice: &Value) -> Result<(), AiError> {
    const NATURAL_END: &[&str] = &["stop", "eos", "eos_token", "end_turn", "stop_sequence"];
    match choice.get("finish_reason") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if NATURAL_END.iter().any(|n| s.eq_ignore_ascii_case(n)) => Ok(()),
        Some(_) => Err(unfinished("finish_reason")),
    }
}

fn is_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Spec §5.1: first non-empty source wins; thought steps are never returned.
/// An interaction whose `status` is present and not `completed` is an error.
pub fn extract_interaction_output_text(data: &Value) -> Result<String, AiError> {
    check_interaction_finished(data)?;
    if let Some(text) = data.get("output_text").and_then(non_empty_trimmed) {
        return Ok(text);
    }
    if let Some(steps) = data.get("steps").and_then(Value::as_array) {
        let mut chunks = String::new();
        for step in steps {
            let kind = step.get("type").and_then(Value::as_str);
            if kind != Some("model_output") {
                continue; // thought, tool_call, untyped ...
            }
            if let Some(content) = step.get("content").and_then(Value::as_array) {
                for item in content {
                    if item.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(text) = item.get("text").and_then(Value::as_str)
                    {
                        chunks.push_str(text);
                    }
                }
            }
        }
        let joined = js_trim(&chunks);
        if !joined.is_empty() {
            return Ok(joined.to_owned());
        }
    }
    if let Some(outputs) = data.get("outputs").and_then(Value::as_array) {
        let joined: String = outputs
            .iter()
            .filter(|o| o.get("type").and_then(Value::as_str) != Some("thought"))
            .filter_map(|o| o.get("text").and_then(Value::as_str))
            .collect();
        let joined = js_trim(&joined);
        if !joined.is_empty() {
            return Ok(joined.to_owned());
        }
    }
    let candidate = data
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|c| c.first());
    if let Some(parts) = candidate
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
    {
        let joined: String = parts
            .iter()
            .filter(|p| !is_truthy(p.get("thought")))
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect();
        let joined = js_trim(&joined);
        if !joined.is_empty() {
            if let Some(candidate) = candidate {
                check_candidate_finished(candidate)?;
            }
            return Ok(joined.to_owned());
        }
    }
    Err(AiError::InvalidResponse(
        "No output text returned from Gemini Interactions API.".into(),
    ))
}

/// `choices[0].message.content`, trimmed and non-empty, from a choice that
/// finished normally.
pub fn extract_chat_output_text(data: &Value) -> Result<String, AiError> {
    let choice = data
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first());
    let text = choice
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(non_empty_trimmed)
        .ok_or_else(|| {
            AiError::InvalidResponse("No output text returned from OpenAI-compatible API.".into())
        })?;
    if let Some(choice) = choice {
        check_choice_finished(choice)?;
    }
    Ok(text)
}

/// Amazon Bedrock Converse `stopReason`: absent / null, `end_turn`, or
/// `stop_sequence`. Truncated (`max_tokens`, `model_context_window_exceeded`),
/// filtered (`content_filtered`, `guardrail_intervened`), malformed, or
/// tool-use outputs are rejected so incomplete text is never parsed.
fn check_converse_finished(data: &Value) -> Result<(), AiError> {
    const NATURAL_END: &[&str] = &["end_turn", "stop_sequence"];
    match data.get("stopReason") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if NATURAL_END.iter().any(|n| s.eq_ignore_ascii_case(n)) => Ok(()),
        Some(_) => Err(unfinished("stopReason")),
    }
}

/// Amazon Bedrock Converse `output.message.content[]`: joins only `text`
/// blocks (`reasoningContent`, `toolUse`, etc. are ignored) from a response
/// that finished normally.
pub fn extract_converse_output_text(data: &Value) -> Result<String, AiError> {
    check_converse_finished(data)?;
    if let Some(blocks) = data
        .get("output")
        .and_then(|o| o.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    {
        let joined: String = blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect();
        let joined = js_trim(&joined);
        if !joined.is_empty() {
            return Ok(joined.to_owned());
        }
    }
    Err(AiError::InvalidResponse(
        "No output text returned from Amazon Bedrock Converse API.".into(),
    ))
}

/// A reasoning block; an unclosed `<think>` (output cut off mid-reasoning)
/// runs to the end of the text.
static THINK_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<think>(?s:.)*?(?:</think>|\z)").expect("think regex"));

static FENCED_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        "```(?:json)?[{ws}]*((?s:.)*?)[{ws}]*```",
        ws = JS_WHITESPACE
    ))
    .expect("fence regex")
});

/// How much surrounding prose [`extract_json`] tolerates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonMode {
    /// Whole text, first fenced block, then the outermost `{...}` span.
    Lenient,
    /// Whole text or first fenced block only (risk-bearing capabilities: a
    /// brace span inside prose may be a draft, not the final answer).
    Strict,
}

/// Spec §5.2: strips `<think>` blocks (closed or not), then tries the whole
/// text, the first fenced block and (lenient only) the outermost `{...}`
/// span. A top-level `null` is an error. The raw text never appears in the
/// error (it may echo a letter).
pub fn extract_json(raw: &str) -> Result<Value, AiError> {
    extract_json_with(raw, JsonMode::Lenient)
}

/// [`extract_json`] with an explicit [`JsonMode`].
pub fn extract_json_with(raw: &str, mode: JsonMode) -> Result<Value, AiError> {
    let cleaned = THINK_BLOCK.replace_all(raw, "");
    let cleaned = js_trim(&cleaned);
    let parsed = serde_json::from_str::<Value>(cleaned)
        .ok()
        .or_else(|| {
            FENCED_BLOCK
                .captures(cleaned)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str())
                .filter(|inner| !inner.is_empty())
                .and_then(|inner| serde_json::from_str::<Value>(js_trim(inner)).ok())
        })
        .or_else(|| {
            if mode == JsonMode::Strict {
                return None;
            }
            let first = cleaned.find('{')?;
            let last = cleaned.rfind('}')?;
            (last > first)
                .then(|| serde_json::from_str::<Value>(&cleaned[first..=last]).ok())
                .flatten()
        });
    match parsed {
        Some(Value::Null) | None => Err(AiError::InvalidResponse(
            "Unable to parse JSON from the model response.".into(),
        )),
        Some(value) => Ok(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn g7_interaction_extraction_vectors() {
        assert_eq!(
            extract_interaction_output_text(&json!({"output_text": "{\"ok\":true}"})).unwrap(),
            "{\"ok\":true}"
        );
        let steps = json!({"steps": [
            {"type": "thought", "content": [{"type": "text", "text": "secret chain of thought"}]},
            {"type": "model_output", "content": [{"type": "text", "text": "{\"status\":\"ready\"}"}]}
        ]});
        assert_eq!(
            extract_interaction_output_text(&steps).unwrap(),
            "{\"status\":\"ready\"}"
        );
    }

    #[test]
    fn extraction_fallback_sources_and_thought_filtering() {
        let outputs = json!({"outputs": [
            {"type": "thought", "text": "hidden"},
            {"text": "{\"a\":"},
            {"type": "text", "text": "1}"}
        ]});
        assert_eq!(
            extract_interaction_output_text(&outputs).unwrap(),
            "{\"a\":1}"
        );
        let candidates = json!({"candidates": [{"content": {"parts": [
            {"thought": true, "text": "hidden"},
            {"text": " {\"b\":2} "}
        ]}}]});
        assert_eq!(
            extract_interaction_output_text(&candidates).unwrap(),
            "{\"b\":2}"
        );
        let only_thoughts = json!({"steps": [
            {"type": "thought", "content": [{"type": "text", "text": "x"}]},
            {"type": "tool_call", "content": [{"type": "text", "text": "y"}]}
        ], "output_text": "   "});
        assert!(extract_interaction_output_text(&only_thoughts).is_err());
        assert!(
            extract_chat_output_text(&json!({"choices": [{"message": {"content": "  "}}]}))
                .is_err()
        );
        assert_eq!(
            extract_chat_output_text(&json!({"choices": [{"message": {"content": " {} "}}]}))
                .unwrap(),
            "{}"
        );
        // Amazon Bedrock Converse: reasoningContent blocks are skipped; text blocks join.
        let bedrock = json!({
            "stopReason": "end_turn",
            "output": {
                "message": {
                    "role": "assistant",
                    "content": [
                        {"reasoningContent": {"reasoningText": {"text": "internal thought"}}},
                        {"text": " {\"a\":"},
                        {"text": "1} "}
                    ]
                }
            }
        });
        assert_eq!(extract_converse_output_text(&bedrock).unwrap(), "{\"a\":1}");
        let only_reasoning = json!({
            "stopReason": "end_turn",
            "output": {
                "message": {
                    "role": "assistant",
                    "content": [
                        {"reasoningContent": {"reasoningText": {"text": "{\"a\":1}"}}}
                    ]
                }
            }
        });
        assert!(extract_converse_output_text(&only_reasoning).is_err());
    }

    #[test]
    fn extract_json_vectors() {
        assert_eq!(
            extract_json("<think>x</think>{\"a\":1}").unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            extract_json("<THINK>multi\nline</Think>\n{\"a\":1}").unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            extract_json("```json\n{\"a\":1}\n```").unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            extract_json("Here you go:\n```\n{\"a\":2}\n```\nthanks").unwrap(),
            json!({"a": 2})
        );
        assert_eq!(
            extract_json("noise {\"a\":1} noise").unwrap(),
            json!({"a": 1})
        );
        assert_eq!(extract_json("[1,2]").unwrap(), json!([1, 2]));
        assert!(extract_json("null").is_err());
        assert!(extract_json("no json here").is_err());
        assert!(extract_json("} reversed {").is_err());
    }

    #[test]
    fn gemini_body_embeds_the_schema_verbatim() {
        let head = GeminiRequestHead {
            model: "m".into(),
            input: "in",
            system_instruction: "sys",
            store: false,
            generation_config: GenerationConfig {
                thinking_level: "low".into(),
                max_output_tokens: 50,
            },
        };
        let schema = crate::prompts::PROCESS_LETTER_SCHEMA;
        let body = String::from_utf8(gemini_body(&head, &schema).unwrap()).unwrap();
        assert_eq!(
            body,
            format!(
                r#"{{"model":"m","input":"in","system_instruction":"sys","store":false,"generation_config":{{"thinking_level":"low","max_output_tokens":50}},"response_format":{{"type":"text","mime_type":"application/json","schema":{}}}}}"#,
                schema.compact
            )
        );
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["response_format"]["schema"], schema.value());
    }

    #[test]
    fn trimming_follows_javascript() {
        // JS trim strips U+FEFF but not U+0085.
        let data = json!({
            "output_text": "\u{FEFF}",
            "steps": [{"type": "model_output", "content": [{"type": "text", "text": "\u{FEFF}{}\u{FEFF}"}]}]
        });
        assert_eq!(extract_interaction_output_text(&data).unwrap(), "{}");
        assert_eq!(
            extract_interaction_output_text(&json!({"output_text": "\u{0085}x"})).unwrap(),
            "\u{0085}x"
        );
        assert!(
            extract_chat_output_text(&json!({"choices": [{"message": {"content": "\u{FEFF} "}}]}))
                .is_err()
        );
    }

    #[test]
    fn unfinished_outputs_are_errors() {
        let normal = "{\"level\":\"NORMAL\"}";
        assert!(
            extract_interaction_output_text(
                &json!({"status": "incomplete", "output_text": normal})
            )
            .is_err()
        );
        assert!(
            extract_interaction_output_text(&json!({"status": "completed", "output_text": normal}))
                .is_ok()
        );
        assert!(
            extract_interaction_output_text(&json!({"candidates": [{"finishReason": "MAX_TOKENS", "content": {"parts": [{"text": normal}]}}]}))
                .is_err()
        );
        assert!(
            extract_interaction_output_text(&json!({"candidates": [{"finishReason": "STOP", "content": {"parts": [{"text": normal}]}}]}))
                .is_ok()
        );
        for bad in ["length", "content_filter", "error"] {
            let data = json!({"choices": [{"finish_reason": bad, "message": {"content": normal}}]});
            assert!(extract_chat_output_text(&data).is_err(), "{bad}");
        }
        for good in [json!("stop"), json!("eos"), Value::Null] {
            let data =
                json!({"choices": [{"finish_reason": good, "message": {"content": normal}}]});
            assert!(extract_chat_output_text(&data).is_ok(), "{good}");
        }
        for bad in [
            "max_tokens",
            "content_filtered",
            "guardrail_intervened",
            "malformed_model_output",
            "model_context_window_exceeded",
            "tool_use",
        ] {
            let data = json!({
                "stopReason": bad,
                "output": {"message": {"role": "assistant", "content": [{"text": normal}]}}
            });
            assert!(extract_converse_output_text(&data).is_err(), "{bad}");
        }
        for good in [json!("end_turn"), json!("stop_sequence"), Value::Null] {
            let data = json!({
                "stopReason": good,
                "output": {"message": {"role": "assistant", "content": [{"text": normal}]}}
            });
            assert!(extract_converse_output_text(&data).is_ok(), "{good}");
        }
    }

    #[test]
    fn unclosed_think_and_strict_mode() {
        let draft = "<think>Draft answer: {\"level\":\"NORMAL\",\"reasons\":[],\"peerSafe\":true} but wait, the writer says ... should be";
        assert!(extract_json(draft).is_err());
        assert_eq!(
            extract_json("<think>a</think>{\"a\":1}<think>b {\"a\":2}").unwrap(),
            json!({"a": 1})
        );
        let prose = "maybe {\"level\":\"NORMAL\"} or not";
        assert!(extract_json(prose).is_ok());
        assert!(extract_json_with(prose, JsonMode::Strict).is_err());
        assert_eq!(
            extract_json_with("ok:\n```json\n{\"a\":1}\n```", JsonMode::Strict).unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            extract_json_with(" {\"a\":1} ", JsonMode::Strict).unwrap(),
            json!({"a": 1})
        );
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(AiError::Timeout.code(), "TIMEOUT");
        assert_eq!(
            AiError::Http {
                provider: Provider::Gemini,
                status: 401,
                body: String::new()
            }
            .code(),
            "HTTP_401"
        );
        assert_eq!(
            AiError::Unconfigured(Provider::OpenAi).code(),
            "UNCONFIGURED"
        );
        assert!(
            AiError::Unconfigured(Provider::OpenAi)
                .to_string()
                .starts_with("OPENAI_API_KEY is not configured")
        );
        assert!(
            AiError::Unconfigured(Provider::Bedrock)
                .to_string()
                .starts_with("BEDROCK_API_KEY is not configured")
        );
        assert_eq!(
            AiError::Http {
                provider: Provider::Bedrock,
                status: 403,
                body: "secret".into()
            }
            .to_string(),
            "Amazon Bedrock Converse API responded with 403"
        );
        assert_eq!(truncate("abcdef", 3), "abc…");
    }

    #[test]
    fn error_text_never_carries_the_provider_body() {
        // A provider that echoes the request headers back.
        let echo = AiError::Http {
            provider: Provider::OpenAi,
            status: 401,
            body: "Incorrect API key provided: sk-echoed-secret-key".into(),
        };
        for printed in [
            echo.to_string(),
            format!("{echo:?}"),
            format!("{echo:#?}"),
            echo.probe_detail(),
        ] {
            assert!(!printed.contains("sk-echoed-secret-key"), "{printed}");
            assert!(!printed.contains("Incorrect"), "{printed}");
        }
        assert_eq!(echo.to_string(), "OpenAI-compatible API responded with 401");
        assert!(format!("{echo:?}").contains("401"));
        assert_eq!(format!("{:?}", AiError::Timeout), "Timeout");
    }
}
