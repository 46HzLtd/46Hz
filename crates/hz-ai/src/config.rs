//! Provider selection and configuration resolution (spec §3).
//!
//! Precedence for key / base URL / model: live settings > provider-specific
//! env > generic `AI_*` env > built-in default. The provider itself is the
//! other way round: a non-empty `AI_PROVIDER` env beats `aiDefaultProvider`.
//! The generic `AI_*` names then speak of that provider only, and the key,
//! base URL and model of the settings count only for the one they name.
//!
//! **Key binding**: an environment key (`GEMINI_API_KEY` / `OPENAI_API_KEY` /
//! `BEDROCK_API_KEY` / `AWS_BEARER_TOKEN_BEDROCK` / `AI_API_KEY`) is sent only
//! to the base URL the environment configured for that provider
//! (`GEMINI_BASE_URL` / `OPENAI_BASE_URL` / `BEDROCK_BASE_URL` / `AI_BASE_URL`),
//! or to the provider default when none is set (normalized comparison, using
//! `BEDROCK_REGION` for Bedrock when set), or to the base URL the operator
//! wrote into `settings.toml` ([`AiEnv::operator_base_url`]: that file is as
//! trusted as the environment). Any other endpoint — an admin-edited
//! `aiBaseUrl` included — needs a key stored in settings (`aiApiKey`, typed by
//! an admin together with that URL; the settings store drops it when the URL
//! changes), else the result is unconfigured. An edited `aiBaseUrl` can
//! therefore never exfiltrate a server-only key.

use std::fmt;

use hz_core::ai::{AiConnectionOverrides, AiEnvironment, AiModelOption};
use hz_core::settings::{
    DEFAULT_AI_PROMPT_ANONYMIZATION, DEFAULT_AI_PROMPT_REPLY_COACH,
    DEFAULT_AI_PROMPT_RESONANCE_MATCH, DEFAULT_AI_PROMPT_RISK_SAFETY,
    DEFAULT_AI_PROMPT_TRANSLATION, DEFAULT_AI_PROMPT_WRITING_SPARKS, DEFAULT_AI_SYSTEM_PROMPT,
    EditableSystemSettings, REDACTED_SECRET, SUPPORTED_THINKING_LEVELS,
};

pub const GEMINI_DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const GEMINI_API_REVISION: &str = "2026-05-20";
pub const GEMINI_DEFAULT_MODEL: &str = "gemini-3.8-flash";
pub const OPENAI_DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const OPENAI_DEFAULT_MODEL: &str = "gpt-4o-mini";
pub const BEDROCK_DEFAULT_REGION: &str = "ap-northeast-2";
pub const BEDROCK_DEFAULT_BASE_URL: &str = "https://bedrock-runtime.ap-northeast-2.amazonaws.com";
pub const BEDROCK_DEFAULT_MODEL: &str = "amazon.nova-lite-v1:0";

/// Prefix of an encrypted-at-rest secret; never usable as a live key.
const ENCRYPTED_SECRET_PREFIX: &str = "enc:v1:";

/// The supported LLM transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Native Gemini Interactions API.
    Gemini,
    /// Any OpenAI-compatible `chat/completions` endpoint.
    OpenAi,
    /// Native Amazon Bedrock Converse API (`POST /model/{modelId}/converse`,
    /// authenticated with an Amazon Bedrock API key via `Authorization: Bearer`).
    Bedrock,
}

impl Provider {
    pub const fn as_str(self) -> &'static str {
        match self {
            Provider::Gemini => "gemini",
            Provider::OpenAi => "openai",
            Provider::Bedrock => "bedrock",
        }
    }

    /// `"openai"` is OpenAI, `"bedrock"` is Amazon Bedrock (both case- and
    /// whitespace-insensitive); anything else is Gemini.
    pub fn parse_lenient(value: &str) -> Provider {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("openai") {
            Provider::OpenAi
        } else if trimmed.eq_ignore_ascii_case("bedrock") {
            Provider::Bedrock
        } else {
            Provider::Gemini
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Provider::Gemini => "Native Gemini Interactions API",
            Provider::OpenAi => "OpenAI-compatible API",
            Provider::Bedrock => "Amazon Bedrock Converse API",
        }
    }

    pub(crate) const fn key_env_name(self) -> &'static str {
        match self {
            Provider::Gemini => "GEMINI_API_KEY",
            Provider::OpenAi => "OPENAI_API_KEY",
            Provider::Bedrock => "BEDROCK_API_KEY",
        }
    }
}

/// Provider-related environment variables (spec §3.2). Empty or whitespace
/// values count as unset; values are trimmed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AiEnv {
    pub ai_provider: Option<String>,
    pub gemini_api_key: Option<String>,
    pub openai_api_key: Option<String>,
    pub bedrock_api_key: Option<String>,
    pub ai_api_key: Option<String>,
    pub gemini_base_url: Option<String>,
    pub openai_base_url: Option<String>,
    pub bedrock_region: Option<String>,
    pub bedrock_base_url: Option<String>,
    pub ai_base_url: Option<String>,
    pub gemini_model: Option<String>,
    pub openai_model: Option<String>,
    pub bedrock_model: Option<String>,
    pub ai_model: Option<String>,
    /// The `[ai] base_url` of the operator's `settings.toml` (never an admin
    /// edit): an environment key may be sent there as well as to the
    /// environment's own endpoint. Set by the server bootstrap
    /// ([`AiEnv::with_operator_base_url`]), not read from the environment.
    pub operator_base_url: Option<String>,
}

impl AiEnv {
    /// No environment at all (tests start here and set fields explicitly).
    pub fn new() -> Self {
        Self::default()
    }

    /// Trusts `url` (the operator's `settings.toml` base URL; blank = none)
    /// as an endpoint for environment keys.
    pub fn with_operator_base_url(mut self, url: &str) -> Self {
        self.operator_base_url = clean(Some(url.to_owned()));
        self
    }

    /// Whether the environment carries a key for `provider`, usable or not
    /// (see the module docs for the endpoints it is sent to).
    pub fn has_key_for(&self, provider: Provider) -> bool {
        self.key_for(provider).is_some()
    }

    /// Reads the real process environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Builds from any lookup function (e.g. a map in tests).
    ///
    /// For Bedrock, `BEDROCK_API_KEY` takes precedence over AWS's standard
    /// `AWS_BEARER_TOKEN_BEDROCK`; `BEDROCK_REGION` is explicit (ambient
    /// `AWS_REGION` / `AWS_DEFAULT_REGION` are intentionally ignored so CLI
    /// profiles never silently change where letter text is processed).
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let get = |name: &str| clean(lookup(name));
        Self {
            ai_provider: get("AI_PROVIDER"),
            gemini_api_key: get("GEMINI_API_KEY"),
            openai_api_key: get("OPENAI_API_KEY"),
            bedrock_api_key: get("BEDROCK_API_KEY").or_else(|| get("AWS_BEARER_TOKEN_BEDROCK")),
            ai_api_key: get("AI_API_KEY"),
            gemini_base_url: get("GEMINI_BASE_URL"),
            openai_base_url: get("OPENAI_BASE_URL"),
            bedrock_region: get("BEDROCK_REGION"),
            bedrock_base_url: get("BEDROCK_BASE_URL"),
            ai_base_url: get("AI_BASE_URL"),
            gemini_model: get("GEMINI_MODEL"),
            openai_model: get("OPENAI_MODEL"),
            bedrock_model: get("BEDROCK_MODEL"),
            ai_model: get("AI_MODEL"),
            operator_base_url: None,
        }
    }

    fn key_for(&self, provider: Provider) -> Option<String> {
        let specific = match provider {
            Provider::Gemini => &self.gemini_api_key,
            Provider::OpenAi => &self.openai_api_key,
            Provider::Bedrock => &self.bedrock_api_key,
        };
        clean(specific.clone()).or_else(|| self.generic_for(provider, &self.ai_api_key))
    }

    fn base_url_for(&self, provider: Provider) -> Option<String> {
        let specific = match provider {
            Provider::Gemini => &self.gemini_base_url,
            Provider::OpenAi => &self.openai_base_url,
            Provider::Bedrock => &self.bedrock_base_url,
        };
        clean(specific.clone()).or_else(|| self.generic_for(provider, &self.ai_base_url))
    }

    fn model_for(&self, provider: Provider) -> Option<String> {
        let specific = match provider {
            Provider::Gemini => &self.gemini_model,
            Provider::OpenAi => &self.openai_model,
            Provider::Bedrock => &self.bedrock_model,
        };
        clean(specific.clone()).or_else(|| self.generic_for(provider, &self.ai_model))
    }

    /// An `AI_*` value speaks of the provider `AI_PROVIDER` names; without
    /// one, of whichever provider is chosen.
    fn generic_for(&self, provider: Provider, value: &Option<String>) -> Option<String> {
        self.fixed_provider()
            .is_none_or(|fixed| fixed == provider)
            .then(|| clean(value.clone()))
            .flatten()
    }

    /// The provider `AI_PROVIDER` names, whatever the settings say.
    fn fixed_provider(&self) -> Option<Provider> {
        self.ai_provider
            .as_deref()
            .and_then(non_blank)
            .map(|name| Provider::parse_lenient(&name))
    }

    /// What this environment decides, for the settings page.
    pub fn facts(&self) -> AiEnvironment {
        AiEnvironment {
            provider: self.fixed_provider().map(|p| p.as_str().to_owned()),
            base_urls: [Provider::Gemini, Provider::OpenAi, Provider::Bedrock]
                .into_iter()
                .map(|p| (p.as_str().to_owned(), sanitize_url(&self.endpoint_for(p))))
                .collect(),
        }
    }

    /// The address `provider` is asked at while the settings name none.
    fn endpoint_for(&self, provider: Provider) -> String {
        normalize_base_url(
            provider,
            self.base_url_for(provider).as_deref(),
            self.bedrock_region.as_deref(),
        )
    }
}

impl fmt::Debug for AiEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secret = |v: &Option<String>| if v.is_some() { "<set>" } else { "<unset>" };
        let url = |v: &Option<String>| v.as_deref().map(sanitize_url);
        f.debug_struct("AiEnv")
            .field("ai_provider", &self.ai_provider)
            .field("gemini_api_key", &secret(&self.gemini_api_key))
            .field("openai_api_key", &secret(&self.openai_api_key))
            .field("bedrock_api_key", &secret(&self.bedrock_api_key))
            .field("ai_api_key", &secret(&self.ai_api_key))
            .field("gemini_base_url", &url(&self.gemini_base_url))
            .field("openai_base_url", &url(&self.openai_base_url))
            .field("bedrock_region", &self.bedrock_region)
            .field("bedrock_base_url", &url(&self.bedrock_base_url))
            .field("ai_base_url", &url(&self.ai_base_url))
            .field("operator_base_url", &url(&self.operator_base_url))
            .field("gemini_model", &self.gemini_model)
            .field("openai_model", &self.openai_model)
            .field("bedrock_model", &self.bedrock_model)
            .field("ai_model", &self.ai_model)
            .finish()
    }
}

fn clean(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// True when `raw` parses as an `http://` or `https://` URL targeting a
/// loopback host (`127.0.0.1`, `::1`, or `localhost`) with no embedded
/// userinfo. Used both to keep local OpenAI-compatible servers from having
/// `gemma*` rewritten to `gpt-4o-mini` and to enforce loopback-only endpoints
/// for local PII masking in production.
pub fn is_loopback_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(u.scheme(), "http" | "https") {
        return false;
    }
    if !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    match u.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// A URL safe to show or log: userinfo, query and fragment removed (they may
/// carry credentials such as `user:pass@` or `?key=`). Unparsable input is
/// cut at the first `?` / `#` and loses everything up to the last `@` of its
/// authority.
pub fn sanitize_url(raw: &str) -> String {
    if let Ok(mut u) = url::Url::parse(raw)
        && u.has_host()
    {
        let _ = u.set_username("");
        let _ = u.set_password(None);
        u.set_query(None);
        u.set_fragment(None);
        return u.to_string();
    }
    let head = raw.split(['?', '#']).next().unwrap_or_default();
    let (scheme, rest) = match head.find("://") {
        Some(idx) => head.split_at(idx + 3),
        None => ("", head),
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(authority_end);
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{scheme}{host}{path}")
}

/// A usable secret: non-blank, not the redaction placeholder, not ciphertext.
fn usable_secret(value: &str) -> Option<String> {
    let v = value.trim();
    if v.is_empty() || v == REDACTED_SECRET || v.starts_with(ENCRYPTED_SECRET_PREFIX) {
        None
    } else {
        Some(v.to_owned())
    }
}

fn non_blank(value: &str) -> Option<String> {
    let v = value.trim();
    (!v.is_empty()).then(|| v.to_owned())
}

fn prompt_or(value: &str, default: &str) -> String {
    if value.trim().is_empty() {
        default.to_owned()
    } else {
        value.to_owned()
    }
}

/// Fully resolved per-call configuration (never logged with its key).
#[derive(Clone)]
pub struct ResolvedConfig {
    pub provider: Provider,
    api_key: Option<String>,
    pub base_url: String,
    pub model: String,
    pub system_prompt: String,
    pub timeout_ms: u64,
    pub temperature: f64,
    pub max_tokens: u32,
    pub thinking_level: String,
    pub store_interactions: bool,
    pub prompt_risk_safety: String,
    pub prompt_anonymization: String,
    pub prompt_reply_coach: String,
    pub prompt_writing_sparks: String,
    pub prompt_resonance_match: String,
    pub prompt_translation: String,
}

impl fmt::Debug for ResolvedConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedConfig")
            .field("provider", &self.provider)
            .field(
                "api_key",
                &if self.api_key.is_some() {
                    "<set>"
                } else {
                    "<unset>"
                },
            )
            .field("base_url", &sanitize_url(&self.base_url))
            .field("model", &self.model)
            .field("timeout_ms", &self.timeout_ms)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field("thinking_level", &self.thinking_level)
            .field("store_interactions", &self.store_interactions)
            .finish_non_exhaustive()
    }
}

impl ResolvedConfig {
    /// Resolves the live configuration; `overrides` are the admin "test
    /// connection" draft values (a blank key or model falls back, a blank
    /// address is the provider's own).
    ///
    /// The key, address and model of the settings belong to the provider the
    /// settings name: while `AI_PROVIDER` chooses another one they are left
    /// alone, or its service would receive the other one's key.
    ///
    /// The stored key goes only to the provider and the address it was saved
    /// with, an environment key only to the live provider at the environment's
    /// (or the operator's `settings.toml`) address. A draft that changes either
    /// must carry its own non-redacted key, otherwise the result is
    /// unconfigured: no probe sends a stored or server-only key elsewhere.
    pub fn resolve(
        settings: &EditableSystemSettings,
        env: &AiEnv,
        overrides: Option<&AiConnectionOverrides>,
    ) -> Self {
        let ov = overrides.cloned().unwrap_or_default();
        let live_provider = provider_name(settings, env);
        let provider = ov
            .provider
            .as_deref()
            .and_then(non_blank)
            .map(|p| Provider::parse_lenient(&p))
            .unwrap_or(live_provider);

        let bedrock_region = env.bedrock_region.as_deref();
        let normalize = |url: &str| normalize_base_url(provider, Some(url), bedrock_region);
        let env_endpoint = env.endpoint_for(provider);
        let operator_endpoint = env.operator_base_url.as_deref().map(normalize);
        let saved_address = non_blank(&settings.ai_base_url).map(|url| normalize(&url));
        // An address in the operator's `settings.toml` is for the live provider,
        // whichever file or variable names that one.
        let settings_apply = Provider::parse_lenient(&settings.ai_default_provider) == provider
            || (provider == live_provider
                && saved_address.is_some()
                && saved_address == operator_endpoint);
        let saved_base = saved_address
            .filter(|_| settings_apply)
            .unwrap_or_else(|| env_endpoint.clone());
        let base_url = match ov.base_url.as_deref().map(str::trim) {
            None => saved_base.clone(),
            // An address field left empty: the provider's own address.
            Some("") => env_endpoint.clone(),
            Some(draft) => normalize(draft),
        };
        let stored_key = || {
            (settings_apply && base_url == saved_base)
                .then(|| usable_secret(&settings.ai_api_key))
                .flatten()
        };
        let env_key = || {
            (provider == live_provider
                && (base_url == env_endpoint || operator_endpoint.as_ref() == Some(&base_url)))
            .then(|| env.key_for(provider))
            .flatten()
            .as_deref()
            .and_then(usable_secret)
        };
        let api_key = ov
            .api_key
            .as_deref()
            .and_then(usable_secret)
            .or_else(stored_key)
            .or_else(env_key);

        let raw_model = ov
            .model
            .as_deref()
            .and_then(non_blank)
            .or_else(|| non_blank(&settings.ai_model).filter(|_| settings_apply))
            .or_else(|| env.model_for(provider))
            .unwrap_or_else(|| match provider {
                Provider::Gemini => GEMINI_DEFAULT_MODEL.to_owned(),
                Provider::OpenAi => OPENAI_DEFAULT_MODEL.to_owned(),
                Provider::Bedrock => BEDROCK_DEFAULT_MODEL.to_owned(),
            });
        let model = match provider {
            Provider::Gemini => resolve_gemini_model(Some(&raw_model)),
            Provider::OpenAi => {
                let lower = raw_model.trim().to_ascii_lowercase();
                if lower.starts_with("gemini")
                    || (lower.starts_with("gemma") && !is_loopback_url(&base_url))
                {
                    OPENAI_DEFAULT_MODEL.to_owned()
                } else {
                    raw_model.trim().to_owned()
                }
            }
            Provider::Bedrock => {
                let trimmed = raw_model.trim();
                let lower = trimmed.to_ascii_lowercase();
                // Switching from Gemini/OpenAI defaults without editing
                // `aiModel` falls back to `BEDROCK_MODEL` / `AI_MODEL` / the
                // Bedrock default, while keeping valid Bedrock IDs (which
                // carry a vendor or profile prefix such as
                // `google.gemma-3-27b-it` or `openai.gpt-oss-120b-1:0`).
                if lower.starts_with("gemini")
                    || lower.starts_with("gemma")
                    || lower.starts_with("gpt-")
                {
                    env.model_for(Provider::Bedrock)
                        .unwrap_or_else(|| BEDROCK_DEFAULT_MODEL.to_owned())
                } else {
                    trimmed.to_owned()
                }
            }
        };

        let thinking_level = ov
            .thinking_level
            .as_deref()
            .map(str::trim)
            .filter(|t| SUPPORTED_THINKING_LEVELS.contains(t))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let t = settings.ai_thinking_level.trim();
                if SUPPORTED_THINKING_LEVELS.contains(&t) {
                    t.to_owned()
                } else {
                    "low".to_owned()
                }
            });

        Self {
            provider,
            api_key,
            base_url,
            model,
            system_prompt: prompt_or(&settings.ai_system_prompt, DEFAULT_AI_SYSTEM_PROMPT),
            timeout_ms: u64::from(ov.timeout_ms.unwrap_or(settings.ai_timeout_ms).max(1)),
            temperature: settings.ai_temperature,
            max_tokens: ov.max_tokens.unwrap_or(settings.ai_max_tokens),
            thinking_level,
            store_interactions: ov
                .store_interactions
                .unwrap_or(settings.ai_store_interactions),
            prompt_risk_safety: prompt_or(
                &settings.ai_prompt_risk_safety,
                DEFAULT_AI_PROMPT_RISK_SAFETY,
            ),
            prompt_anonymization: prompt_or(
                &settings.ai_prompt_anonymization,
                DEFAULT_AI_PROMPT_ANONYMIZATION,
            ),
            prompt_reply_coach: prompt_or(
                &settings.ai_prompt_reply_coach,
                DEFAULT_AI_PROMPT_REPLY_COACH,
            ),
            prompt_writing_sparks: prompt_or(
                &settings.ai_prompt_writing_sparks,
                DEFAULT_AI_PROMPT_WRITING_SPARKS,
            ),
            prompt_resonance_match: prompt_or(
                &settings.ai_prompt_resonance_match,
                DEFAULT_AI_PROMPT_RESONANCE_MATCH,
            ),
            prompt_translation: prompt_or(
                &settings.ai_prompt_translation,
                DEFAULT_AI_PROMPT_TRANSLATION,
            ),
        }
    }

    /// True when an API key is available.
    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }

    pub(crate) fn api_key(&self) -> &str {
        self.api_key.as_deref().unwrap_or_default()
    }

    /// `{baseUrl}/interactions`, `{baseUrl}/chat/completions`, or
    /// `{baseUrl}/model/{encodedModelId}/converse`.
    pub fn endpoint(&self) -> String {
        match self.provider {
            Provider::Gemini => format!("{}/interactions", self.base_url),
            Provider::OpenAi => format!("{}/chat/completions", self.base_url),
            Provider::Bedrock => format!(
                "{}/model/{}/converse",
                self.base_url,
                encode_bedrock_model_id(&self.model)
            ),
        }
    }

    /// URL used by the admin model-list fetcher (`GET /models` or Bedrock
    /// control-plane `/foundation-models`).
    pub fn models_endpoint(&self) -> String {
        match self.provider {
            Provider::Gemini => format!("{}/models?pageSize=100", self.base_url),
            Provider::OpenAi => format!("{}/models", self.base_url),
            Provider::Bedrock => {
                let control = bedrock_control_plane_base_url(&self.base_url);
                format!(
                    "{control}/foundation-models?byOutputModality=TEXT&byInferenceType=ON_DEMAND"
                )
            }
        }
    }

    /// Endpoint with any userinfo, query and fragment removed (safe to show).
    pub fn display_endpoint(&self) -> String {
        sanitize_url(&self.endpoint())
    }

    /// Generation config actually sent (Gemini) / reported (both).
    pub fn generation_config(&self) -> GenerationConfig {
        gemini_generation_config(&self.model, &self.thinking_level, self.max_tokens)
    }
}

/// `getAiProviderName()`: env `AI_PROVIDER` (non-empty) beats the setting.
pub fn provider_name(settings: &EditableSystemSettings, env: &AiEnv) -> Provider {
    match env.ai_provider.as_deref().and_then(non_blank) {
        Some(p) => Provider::parse_lenient(&p),
        None => Provider::parse_lenient(&settings.ai_default_provider),
    }
}

fn normalize_base_url(
    provider: Provider,
    raw: Option<&str>,
    bedrock_region: Option<&str>,
) -> String {
    match provider {
        Provider::Gemini => normalize_gemini_base_url(raw),
        Provider::OpenAi => normalize_openai_base_url(raw),
        Provider::Bedrock => normalize_bedrock_base_url(raw, bedrock_region),
    }
}

fn is_valid_aws_region(region: &str) -> bool {
    let bytes = region.as_bytes();
    (4..=32).contains(&bytes.len())
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.contains(&b'-')
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Curated presets shown in the admin model selector before (or alongside) a
/// live provider fetch, ordered from most balanced/recommended to specialized.
pub fn curated_models_for(provider: Provider) -> Vec<AiModelOption> {
    let items: &[(&str, &str, &str)] = match provider {
        Provider::Gemini => &[
            ("gemini-3.8-flash", "Gemini 3.8 Flash", "balanced"),
            ("gemini-3.5-flash-lite", "Gemini 3.5 Flash-Lite", "fast"),
            ("gemini-4-argon", "Gemini 4 Argon", "flagship"),
            ("gemini-3.1-flash-lite", "Gemini 3.1 Flash-Lite", "fast"),
            ("gemma-4-31b-it", "Gemma 4 31B", "fast"),
        ],
        // What answers at the default address (Seoul) as of 2026-12, by the
        // model cards of AWS: an id without a prefix stays in that region.
        Provider::Bedrock => &[
            ("anthropic.claude-sonnet-5", "Claude Sonnet 5", "balanced"),
            ("anthropic.claude-opus-5-5", "Claude Opus 5.5", "flagship"),
            ("apac.amazon.nova-lite-v1:0", "Amazon Nova Lite", "fast"),
            ("apac.amazon.nova-pro-v1:0", "Amazon Nova Pro", "balanced"),
            (
                "global.anthropic.claude-haiku-5-5",
                "Claude Haiku 5.5",
                "fast",
            ),
        ],
        Provider::OpenAi => &[
            ("gpt-4o-mini", "GPT-4o mini", "fast"),
            ("gpt-4.1-mini", "GPT-4.1 mini", "balanced"),
            ("gpt-4.1", "GPT-4.1", "flagship"),
        ],
    };
    items
        .iter()
        .map(|(id, label, tier)| AiModelOption {
            id: (*id).to_owned(),
            label: (*label).to_owned(),
            tier: Some((*tier).to_owned()),
            source: "curated".to_owned(),
        })
        .collect()
}

/// Maps `https://bedrock-runtime.<region>.amazonaws.com` to the Bedrock control
/// plane `https://bedrock.<region>.amazonaws.com`; custom proxy URLs pass
/// through unchanged so tests and private gateways can serve `/foundation-models`.
pub fn bedrock_control_plane_base_url(runtime_base_url: &str) -> String {
    let trimmed = runtime_base_url.trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("https://bedrock-runtime.")
        && rest.ends_with(".amazonaws.com")
    {
        return format!("https://bedrock.{rest}");
    }
    trimmed.to_owned()
}

/// Default Bedrock runtime URL for `region`, falling back to
/// [`BEDROCK_DEFAULT_REGION`] (`ap-northeast-2`) when unset or malformed.
pub fn bedrock_default_base_url(region: Option<&str>) -> String {
    match region.map(str::trim).filter(|r| is_valid_aws_region(r)) {
        Some(r) => format!("https://bedrock-runtime.{r}.amazonaws.com"),
        None => BEDROCK_DEFAULT_BASE_URL.to_owned(),
    }
}

/// Percent-encodes a Bedrock `modelId` (model ID, inference profile ID, or
/// ARN) as a single RFC 3986 path segment so `:` and `/` never split the
/// `/model/{modelId}/converse` route.
pub fn encode_bedrock_model_id(model_id: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(model_id.len());
    for byte in model_id.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Whether a Bedrock model is known to take a `temperature`. Claude 4.7 and
/// later answer HTTP 400 to one ("`temperature` is deprecated for this model").
pub(crate) fn takes_temperature(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    let Some((_, name)) = lower.split_once("claude-") else {
        // Kimi K3 and Ergo refuse one as well, and the ARN of an application
        // profile or of provisioned throughput does not name its model.
        return ![
            "moonshotai.kimi-k3",
            "amazon.ergo-",
            "application-inference-profile/",
            "provisioned-model/",
        ]
        .iter()
        .any(|refuses| lower.contains(refuses));
    };
    // The version is the first one or two short numbers, wherever they stand:
    // `3-5-sonnet-20241022-v2:0`, `sonnet-4-20250514-v1:0`, `opus-4-7`, `sonnet-5`.
    let mut version = name
        .split('-')
        .map(|part| part.parse::<u32>().ok().filter(|_| part.len() <= 2))
        .skip_while(Option::is_none)
        .map_while(|number| number);
    match version.next() {
        Some(major) => (major, version.next().unwrap_or(0)) < (4, 7),
        // Only the first ones went by other names: `claude-v2:1`, `claude-instant-v1`.
        None => name.starts_with('v') || name.starts_with("instant"),
    }
}

fn strip_bedrock_converse_path(url: &str) -> &str {
    let Some(before_converse) = strip_suffix_ci(url, "/converse") else {
        return url;
    };
    let lower = before_converse.to_ascii_lowercase();
    let Some(idx) = lower.rfind("/model/") else {
        return url;
    };
    let base = strip_trailing_slashes(&before_converse[..idx]);
    if base.is_empty() { url } else { base }
}

/// Normalizes an Amazon Bedrock runtime base URL: strips trailing slashes and
/// any pasted `/model/{modelId}/converse` suffix, and replaces blank or
/// Gemini/OpenAI default URLs with the regional Bedrock runtime endpoint.
pub fn normalize_bedrock_base_url(raw: Option<&str>, region: Option<&str>) -> String {
    let trimmed = strip_trailing_slashes(raw.unwrap_or_default().trim());
    let trimmed = strip_bedrock_converse_path(trimmed);
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty()
        || lower.ends_with("generativelanguage.googleapis.com/v1beta")
        || lower == OPENAI_DEFAULT_BASE_URL
    {
        return bedrock_default_base_url(region);
    }
    trimmed.to_owned()
}

fn strip_trailing_slashes(value: &str) -> &str {
    value.trim_end_matches('/')
}

fn strip_suffix_ci<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    let split = value.len().checked_sub(suffix.len())?;
    if !value.is_char_boundary(split) {
        return None;
    }
    let (head, tail) = value.split_at(split);
    tail.eq_ignore_ascii_case(suffix).then_some(head)
}

/// Spec §3.6.
pub fn normalize_openai_base_url(raw: Option<&str>) -> String {
    let trimmed = strip_trailing_slashes(raw.unwrap_or_default().trim());
    let trimmed = strip_suffix_ci(trimmed, "/chat/completions").unwrap_or(trimmed);
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty() || lower.ends_with("generativelanguage.googleapis.com/v1beta") {
        return OPENAI_DEFAULT_BASE_URL.to_owned();
    }
    trimmed.to_owned()
}

/// Spec §3.7.
pub fn normalize_gemini_base_url(raw: Option<&str>) -> String {
    let trimmed = strip_trailing_slashes(raw.unwrap_or_default().trim());
    if trimmed.is_empty() {
        return GEMINI_DEFAULT_BASE_URL.to_owned();
    }
    // 1. /v1beta/openai(/chat/completions)? -> /v1beta
    let step1 = strip_suffix_ci(trimmed, "/v1beta/openai/chat/completions")
        .or_else(|| strip_suffix_ci(trimmed, "/v1beta/openai"))
        .map(|head| format!("{head}/v1beta"))
        .unwrap_or_else(|| trimmed.to_owned());
    // 2. /openai(/chat/completions)? -> ""
    let step2 = strip_suffix_ci(&step1, "/openai/chat/completions")
        .or_else(|| strip_suffix_ci(&step1, "/openai"))
        .map(str::to_owned)
        .unwrap_or(step1);
    // 3. /interactions -> ""
    let stripped = strip_suffix_ci(&step2, "/interactions")
        .map(str::to_owned)
        .unwrap_or(step2);
    if stripped == "https://generativelanguage.googleapis.com" || stripped.is_empty() {
        return GEMINI_DEFAULT_BASE_URL.to_owned();
    }
    stripped
}

/// Spec §3.8 (idempotent).
pub fn resolve_gemini_model(raw: Option<&str>) -> String {
    let t = raw.unwrap_or_default().trim();
    if t.is_empty() {
        return GEMINI_DEFAULT_MODEL.to_owned();
    }
    let l = t.to_ascii_lowercase();
    let is_or_prefixed = |names: &[&str]| {
        names
            .iter()
            .any(|n| l == *n || l.starts_with(&format!("{n}-")))
    };
    if is_or_prefixed(&["gemini-2.5-pro", "gemini-1.5-pro"]) {
        return "gemini-4-argon".to_owned();
    }
    if is_or_prefixed(&["gemini-2.5-flash-lite", "gemini-2.0-flash-lite"]) {
        return "gemini-3.5-flash-lite".to_owned();
    }
    const LEGACY: &[&str] = &[
        "gemini-1.5-",
        "gemini-2.0-",
        "gemini-2.5-",
        "gpt-",
        "deepseek-",
        "claude-",
        "llama",
    ];
    if LEGACY.iter().any(|p| l.starts_with(p)) {
        return GEMINI_DEFAULT_MODEL.to_owned();
    }
    t.to_owned()
}

/// `generation_config` of a Gemini interaction (spec §3.9).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct GenerationConfig {
    pub thinking_level: String,
    pub max_output_tokens: u32,
}

pub fn gemini_generation_config(
    model: &str,
    thinking_level: &str,
    max_tokens: u32,
) -> GenerationConfig {
    let is_argon = model.to_ascii_lowercase().contains("gemini-4-argon");
    let thinking_level = if is_argon && thinking_level == "minimal" {
        "low"
    } else {
        thinking_level
    };
    GenerationConfig {
        thinking_level: thinking_level.to_owned(),
        max_output_tokens: if is_argon {
            max_tokens.max(32_768)
        } else {
            max_tokens.max(50)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn factory() -> EditableSystemSettings {
        EditableSystemSettings::factory()
    }

    #[test]
    fn g1_provider_resolution() {
        let s = factory();
        assert_eq!(provider_name(&s, &AiEnv::new()), Provider::Gemini);
        let env = |p: &str| AiEnv {
            ai_provider: Some(p.into()),
            ..AiEnv::new()
        };
        assert_eq!(provider_name(&s, &env("anthropic")), Provider::Gemini);
        assert_eq!(provider_name(&s, &env("gemini")), Provider::Gemini);
        assert_eq!(provider_name(&s, &env(" OpenAI ")), Provider::OpenAi);
        assert_eq!(provider_name(&s, &env(" Bedrock ")), Provider::Bedrock);
        // Empty / whitespace env counts as unset -> settings decide.
        let mut openai = factory();
        openai.ai_default_provider = "openai".into();
        assert_eq!(provider_name(&openai, &env("   ")), Provider::OpenAi);
        assert_eq!(provider_name(&openai, &AiEnv::new()), Provider::OpenAi);
        let mut bedrock = factory();
        bedrock.ai_default_provider = "bedrock".into();
        assert_eq!(provider_name(&bedrock, &env("   ")), Provider::Bedrock);
        assert_eq!(provider_name(&bedrock, &AiEnv::new()), Provider::Bedrock);
        // Non-empty unsupported env does NOT fall back to settings.
        assert_eq!(provider_name(&openai, &env("anthropic")), Provider::Gemini);
        let blank = AiEnv::from_lookup(|name| (name == "AI_PROVIDER").then(|| "  ".to_owned()));
        assert_eq!(blank.ai_provider, None);
    }

    #[test]
    fn g2_model_resolution_vectors() {
        assert_eq!(resolve_gemini_model(None), "gemini-3.8-flash");
        for same in [
            "gemini-3.8-flash",
            "gemini-4-argon",
            "gemini-3.5-flash-lite",
            "gemini-3.1-flash-lite",
            "gemma-4-31b-it",
        ] {
            assert_eq!(resolve_gemini_model(Some(same)), same);
        }
        for legacy in ["gemini-1.5-flash", "gemini-2.0-flash", "gemini-2.5-flash"] {
            assert_eq!(resolve_gemini_model(Some(legacy)), "gemini-3.8-flash");
        }
        assert_eq!(
            resolve_gemini_model(Some("gemini-2.5-pro")),
            "gemini-4-argon"
        );
        assert_eq!(
            resolve_gemini_model(Some("gemini-1.5-pro")),
            "gemini-4-argon"
        );
        assert_eq!(
            resolve_gemini_model(Some("gemini-2.5-pro-preview-05")),
            "gemini-4-argon"
        );
        assert_eq!(
            resolve_gemini_model(Some("gemini-2.5-flash-lite")),
            "gemini-3.5-flash-lite"
        );
        assert_eq!(
            resolve_gemini_model(Some("gemini-1.5-flash-lite")),
            "gemini-3.8-flash"
        );
        assert_eq!(
            resolve_gemini_model(Some("gpt-4o-mini")),
            "gemini-3.8-flash"
        );
        assert_eq!(resolve_gemini_model(Some("  My-Custom  ")), "My-Custom");
        assert_eq!(resolve_gemini_model(Some("   ")), "gemini-3.8-flash");
    }

    #[test]
    fn g3_gemini_base_url_vectors() {
        for raw in [
            "",
            "https://generativelanguage.googleapis.com",
            "https://generativelanguage.googleapis.com/v1beta/openai/",
            "https://generativelanguage.googleapis.com/v1beta/interactions",
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        ] {
            assert_eq!(
                normalize_gemini_base_url(Some(raw)),
                GEMINI_DEFAULT_BASE_URL,
                "{raw}"
            );
        }
        assert_eq!(normalize_gemini_base_url(None), GEMINI_DEFAULT_BASE_URL);
        assert_eq!(
            normalize_gemini_base_url(Some("http://127.0.0.1:9000/")),
            "http://127.0.0.1:9000"
        );
        assert_eq!(
            normalize_gemini_base_url(Some("https://proxy.example/openai")),
            "https://proxy.example"
        );
    }

    #[test]
    fn openai_base_url_vectors() {
        assert_eq!(normalize_openai_base_url(Some("")), OPENAI_DEFAULT_BASE_URL);
        assert_eq!(normalize_openai_base_url(None), OPENAI_DEFAULT_BASE_URL);
        assert_eq!(
            normalize_openai_base_url(Some("http://localhost:11434/v1/")),
            "http://localhost:11434/v1"
        );
        assert_eq!(
            normalize_openai_base_url(Some("https://x/v1/chat/completions")),
            "https://x/v1"
        );
        assert_eq!(
            normalize_openai_base_url(Some("https://x/v1/Chat/Completions/")),
            "https://x/v1"
        );
        assert_eq!(
            normalize_openai_base_url(Some("https://generativelanguage.googleapis.com/v1beta")),
            OPENAI_DEFAULT_BASE_URL
        );
        assert_eq!(
            normalize_openai_base_url(Some(
                "https://generativelanguage.googleapis.com/v1beta/openai"
            )),
            "https://generativelanguage.googleapis.com/v1beta/openai"
        );
    }

    #[test]
    fn g4_generation_config_vectors() {
        assert_eq!(
            gemini_generation_config("gemini-4-argon", "minimal", 4096),
            GenerationConfig {
                thinking_level: "low".into(),
                max_output_tokens: 32_768
            }
        );
        assert_eq!(
            gemini_generation_config("gemini-3.8-flash", "minimal", 2048),
            GenerationConfig {
                thinking_level: "minimal".into(),
                max_output_tokens: 2048
            }
        );
        assert_eq!(
            gemini_generation_config("gemini-3.8-flash", "high", 10).max_output_tokens,
            50
        );
    }

    #[test]
    fn precedence_settings_over_env_and_defaults() {
        let env = AiEnv {
            gemini_api_key: Some("env-gemini".into()),
            openai_api_key: Some("env-openai".into()),
            ai_api_key: Some("env-generic".into()),
            gemini_model: Some("gemini-3.1-flash-lite".into()),
            openai_base_url: Some("http://localhost:11434/v1/".into()),
            ..AiEnv::new()
        };
        let mut s = factory();
        let cfg = ResolvedConfig::resolve(&s, &env, None);
        assert_eq!(cfg.provider, Provider::Gemini);
        assert_eq!(cfg.api_key(), "env-gemini");
        // Settings model is non-empty, so env model is ignored.
        assert_eq!(cfg.model, "gemini-3.8-flash");
        assert_eq!(cfg.base_url, GEMINI_DEFAULT_BASE_URL);

        s.ai_model = "  ".into();
        assert_eq!(
            ResolvedConfig::resolve(&s, &env, None).model,
            "gemini-3.1-flash-lite"
        );

        s.ai_api_key = "  admin-key  ".into();
        assert_eq!(
            ResolvedConfig::resolve(&s, &env, None).api_key(),
            "admin-key"
        );

        // Switching to openai with a gemini model yields gpt-4o-mini.
        let mut o = factory();
        o.ai_default_provider = "openai".into();
        let cfg = ResolvedConfig::resolve(&o, &env, None);
        assert_eq!(cfg.provider, Provider::OpenAi);
        assert_eq!(cfg.model, "gpt-4o-mini");
        assert_eq!(cfg.api_key(), "env-openai");
        assert_eq!(cfg.base_url, "http://localhost:11434/v1");
        assert_eq!(cfg.endpoint(), "http://localhost:11434/v1/chat/completions");

        // Generic key fallback.
        let generic = AiEnv {
            ai_api_key: Some("env-generic".into()),
            ..AiEnv::new()
        };
        assert_eq!(
            ResolvedConfig::resolve(&factory(), &generic, None).api_key(),
            "env-generic"
        );
        assert!(!ResolvedConfig::resolve(&factory(), &AiEnv::new(), None).is_configured());
    }

    #[test]
    fn redacted_or_encrypted_stored_keys_are_not_live_keys() {
        let mut s = factory();
        s.ai_api_key = REDACTED_SECRET.into();
        assert!(!ResolvedConfig::resolve(&s, &AiEnv::new(), None).is_configured());
        s.ai_api_key = "enc:v1:AAAA".into();
        assert!(!ResolvedConfig::resolve(&s, &AiEnv::new(), None).is_configured());
    }

    #[test]
    fn spec_12_4_admin_settings_flow_into_config() {
        let mut s = factory();
        s.ai_default_provider = "gemini".into();
        s.ai_api_key = "AIzaSy-admin-configured-key".into();
        s.ai_base_url = "https://generativelanguage.googleapis.com/v1beta".into();
        s.ai_model = "gemini-4-argon".into();
        s.ai_thinking_level = "high".into();
        s.ai_store_interactions = true;
        s.ai_max_tokens = 32_768;
        s.ai_system_prompt = "Always respond with deep empathetic listening.".into();
        s.ai_prompt_reply_coach = "Encourage slow, non-judgmental reflection.".into();
        let cfg = ResolvedConfig::resolve(&s, &AiEnv::new(), None);
        assert_eq!(cfg.provider, Provider::Gemini);
        assert_eq!(cfg.api_key(), "AIzaSy-admin-configured-key");
        assert_eq!(
            cfg.base_url,
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert_eq!(cfg.model, "gemini-4-argon");
        assert_eq!(cfg.thinking_level, "high");
        assert!(cfg.store_interactions);
        assert_eq!(cfg.max_tokens, 32_768);
        assert_eq!(
            cfg.system_prompt,
            "Always respond with deep empathetic listening."
        );
        assert_eq!(
            cfg.prompt_reply_coach,
            "Encourage slow, non-judgmental reflection."
        );
        assert!(cfg.is_configured());
        // FACTORY prompts and optimized defaults.
        let f = ResolvedConfig::resolve(&factory(), &AiEnv::new(), None);
        assert_eq!(f.system_prompt, DEFAULT_AI_SYSTEM_PROMPT);
        assert_eq!(f.prompt_risk_safety, DEFAULT_AI_PROMPT_RISK_SAFETY);
        assert_eq!(f.prompt_anonymization, DEFAULT_AI_PROMPT_ANONYMIZATION);
        assert_eq!(f.prompt_writing_sparks, DEFAULT_AI_PROMPT_WRITING_SPARKS);
        assert_eq!(f.prompt_resonance_match, DEFAULT_AI_PROMPT_RESONANCE_MATCH);
        assert_eq!(f.timeout_ms, 20_000);
        assert!((f.temperature - 0.4).abs() < f64::EPSILON);
    }

    #[test]
    fn overrides_win_and_redacted_key_means_stored() {
        let mut s = factory();
        s.ai_api_key = "stored-key".into();
        s.ai_base_url = "http://127.0.0.1:1".into();
        let ov = AiConnectionOverrides {
            provider: Some("anthropic".into()),
            api_key: Some(REDACTED_SECRET.into()),
            model: Some("  ".into()),
            base_url: Some("http://127.0.0.1:1/".into()),
            thinking_level: Some("ultra".into()),
            store_interactions: Some(true),
            max_tokens: Some(777),
            timeout_ms: None,
        };
        let cfg = ResolvedConfig::resolve(&s, &AiEnv::new(), Some(&ov));
        assert_eq!((cfg.max_tokens, cfg.timeout_ms), (777, 20_000));
        assert_eq!(cfg.provider, Provider::Gemini);
        // Same provider and (normalized) base URL as the live config.
        assert_eq!(cfg.api_key(), "stored-key");
        assert_eq!(cfg.model, "gemini-3.8-flash");
        assert_eq!(cfg.base_url, "http://127.0.0.1:1");
        assert_eq!(cfg.thinking_level, "low");
        assert!(cfg.store_interactions);

        let blank = AiConnectionOverrides {
            api_key: Some("   ".into()),
            ..Default::default()
        };
        assert!(!ResolvedConfig::resolve(&factory(), &AiEnv::new(), Some(&blank)).is_configured());
    }

    #[test]
    fn stored_and_env_keys_never_follow_a_draft_endpoint() {
        let env = AiEnv {
            gemini_api_key: Some("env-gemini".into()),
            openai_api_key: Some("env-openai".into()),
            ..AiEnv::new()
        };
        let mut s = factory();
        s.ai_api_key = "stored-key".into();
        let other_host = AiConnectionOverrides {
            base_url: Some("https://attacker.example".into()),
            api_key: Some(REDACTED_SECRET.into()),
            ..Default::default()
        };
        let cfg = ResolvedConfig::resolve(&s, &env, Some(&other_host));
        assert!(!cfg.is_configured(), "stored key sent to a draft host");
        let no_key = AiConnectionOverrides {
            api_key: None,
            ..other_host.clone()
        };
        assert!(!ResolvedConfig::resolve(&s, &env, Some(&no_key)).is_configured());
        // Env-only key: same rule.
        assert!(!ResolvedConfig::resolve(&factory(), &env, Some(&no_key)).is_configured());
        // A different provider is a different endpoint too.
        let other_provider = AiConnectionOverrides {
            provider: Some("openai".into()),
            ..Default::default()
        };
        assert!(!ResolvedConfig::resolve(&s, &env, Some(&other_provider)).is_configured());
        // An explicit draft key is used as typed.
        let typed = AiConnectionOverrides {
            api_key: Some(" draft-key ".into()),
            ..other_host
        };
        let cfg = ResolvedConfig::resolve(&s, &env, Some(&typed));
        assert_eq!(cfg.api_key(), "draft-key");
        assert_eq!(cfg.base_url, "https://attacker.example");
        // The live endpoint spelled differently keeps the stored key.
        let same = AiConnectionOverrides {
            base_url: Some(format!("{GEMINI_DEFAULT_BASE_URL}/interactions/")),
            api_key: Some(REDACTED_SECRET.into()),
            ..Default::default()
        };
        assert_eq!(
            ResolvedConfig::resolve(&s, &env, Some(&same)).api_key(),
            "stored-key"
        );
        assert_eq!(
            ResolvedConfig::resolve(&factory(), &env, Some(&same)).api_key(),
            "env-gemini"
        );
    }

    #[test]
    fn a_draft_without_an_address_asks_the_provider_and_not_the_live_address() {
        let mut s = factory();
        s.ai_default_provider = "openai".into();
        s.ai_base_url = "http://127.0.0.1:11434/v1".into();
        s.ai_api_key = "stored-key".into();
        let resolve = |provider: Option<&str>, base_url: Option<&str>, api_key: Option<&str>| {
            ResolvedConfig::resolve(
                &s,
                &AiEnv::new(),
                Some(&AiConnectionOverrides {
                    provider: provider.map(str::to_owned),
                    base_url: base_url.map(str::to_owned),
                    api_key: api_key.map(str::to_owned),
                    ..Default::default()
                }),
            )
        };
        // Another provider: its typed key never reaches the live server.
        for base_url in [None, Some(""), Some("  ")] {
            let cfg = resolve(Some("bedrock"), base_url, Some("ABSK-typed"));
            assert_eq!(cfg.base_url, BEDROCK_DEFAULT_BASE_URL, "{base_url:?}");
            assert_eq!(cfg.api_key(), "ABSK-typed");
        }
        // The same provider with the address cleared: its own address, and the
        // stored key stays with the live one.
        let cleared = resolve(None, Some(""), None);
        assert_eq!(cleared.base_url, OPENAI_DEFAULT_BASE_URL);
        assert!(!cleared.is_configured());
        // Nothing stated is still the live configuration.
        let live = resolve(None, None, None);
        assert_eq!(live.base_url, "http://127.0.0.1:11434/v1");
        assert_eq!(live.api_key(), "stored-key");
    }

    #[test]
    fn what_was_saved_for_another_provider_than_the_environment_chose_stays_put() {
        let env = AiEnv {
            ai_provider: Some("gemini".into()),
            gemini_api_key: Some("env-gemini".into()),
            ..AiEnv::new()
        };
        let mut s = factory();
        s.ai_default_provider = "bedrock".into();
        s.ai_base_url = "https://bedrock-runtime.us-east-1.amazonaws.com".into();
        s.ai_api_key = "ABSK-saved".into();
        s.ai_model = "anthropic.claude-sonnet-5".into();
        // Letters go on with the provider in use, by its own key, address and
        // model: the AWS key is not sent to Google.
        let live = ResolvedConfig::resolve(&s, &env, None);
        assert_eq!(live.provider, Provider::Gemini);
        assert_eq!(live.api_key(), "env-gemini");
        assert_eq!(live.base_url, GEMINI_DEFAULT_BASE_URL);
        assert_eq!(live.model, GEMINI_DEFAULT_MODEL);
        // What is saved can be tested where it belongs, and only there.
        let bedrock = |base_url: Option<&str>| {
            ResolvedConfig::resolve(
                &s,
                &env,
                Some(&AiConnectionOverrides {
                    provider: Some("bedrock".into()),
                    base_url: base_url.map(str::to_owned),
                    ..Default::default()
                }),
            )
        };
        let saved = bedrock(None);
        assert_eq!(saved.base_url, s.ai_base_url);
        assert_eq!(saved.api_key(), "ABSK-saved");
        assert_eq!(saved.model, "anthropic.claude-sonnet-5");
        assert!(!bedrock(Some("")).is_configured());
    }

    #[test]
    fn the_operators_address_serves_the_provider_the_environment_names() {
        // `[ai] base_url` and `model` in settings.toml, the provider and its
        // key in the environment: text must not leave for the public service.
        let env = AiEnv {
            ai_provider: Some("openai".into()),
            openai_api_key: Some("env-openai".into()),
            ..AiEnv::new()
        }
        .with_operator_base_url("http://127.0.0.1:9/v1");
        let mut s = factory();
        s.ai_base_url = "http://127.0.0.1:9/v1/".into();
        s.ai_model = "llama3".into();
        let live = ResolvedConfig::resolve(&s, &env, None);
        assert_eq!(live.base_url, "http://127.0.0.1:9/v1");
        assert_eq!(live.api_key(), "env-openai");
        assert_eq!(live.model, "llama3");
        // It is not the address of a draft for another provider.
        let draft = AiConnectionOverrides {
            provider: Some("bedrock".into()),
            api_key: Some("ABSK-typed".into()),
            ..Default::default()
        };
        let draft = ResolvedConfig::resolve(&s, &env, Some(&draft));
        assert_eq!(draft.base_url, BEDROCK_DEFAULT_BASE_URL);
        assert_eq!(draft.model, BEDROCK_DEFAULT_MODEL);
    }

    #[test]
    fn generic_names_speak_of_the_provider_the_environment_names() {
        let mut env = AiEnv {
            ai_provider: Some("openai".into()),
            ai_api_key: Some("env-generic".into()),
            ai_base_url: Some("http://user:pass@gateway.internal/v1".into()),
            ai_model: Some("gateway-model".into()),
            bedrock_region: Some("us-east-1".into()),
            ..AiEnv::new()
        };
        let draft = AiConnectionOverrides {
            provider: Some("bedrock".into()),
            api_key: Some("ABSK-typed".into()),
            base_url: Some(String::new()),
            ..Default::default()
        };
        let seoul = "https://bedrock-runtime.us-east-1.amazonaws.com";
        let cfg = ResolvedConfig::resolve(&factory(), &env, Some(&draft));
        assert_eq!(cfg.base_url, seoul, "not the gateway");
        assert_eq!(cfg.model, BEDROCK_DEFAULT_MODEL);
        let live = ResolvedConfig::resolve(&factory(), &env, None);
        assert_eq!(live.api_key(), "env-generic");
        assert_eq!(live.model, "gateway-model");

        // What the settings page is told, without the credentials.
        let facts = env.facts();
        assert_eq!(facts.provider.as_deref(), Some("openai"));
        assert_eq!(facts.base_urls["openai"], "http://gateway.internal/v1");
        assert_eq!(facts.base_urls["bedrock"], format!("{seoul}/"));
        assert_eq!(facts.base_urls["gemini"], GEMINI_DEFAULT_BASE_URL);
        // Without AI_PROVIDER they speak of whichever one is chosen.
        env.ai_provider = Some(" ".into());
        let facts = env.facts();
        assert_eq!(facts.provider, None);
        assert_eq!(facts.base_urls["gemini"], "http://gateway.internal/v1");
    }

    #[test]
    fn models_that_refuse_a_temperature_are_sent_none() {
        for takes in [
            "amazon.nova-lite-v1:0",
            "apac.amazon.nova-pro-v1:0",
            "openai.gpt-oss-120b-1:0",
            "anthropic.claude-v2:1",
            "anthropic.claude-instant-v1",
            "anthropic.claude-3-haiku-20240307-v1:0",
            "apac.anthropic.claude-3-5-sonnet-20241022-v2:0",
            "apac.anthropic.claude-sonnet-4-20250514-v1:0",
            "global.anthropic.claude-haiku-4-5-20251001-v1:0",
            "global.anthropic.claude-opus-4-6-v1",
            "global.anthropic.claude-sonnet-4-6",
        ] {
            assert!(takes_temperature(takes), "{takes}");
        }
        for refuses in [
            "global.anthropic.claude-opus-4-7",
            "anthropic.claude-sonnet-5",
            "ANTHROPIC.CLAUDE-SONNET-5",
            "global.anthropic.claude-sonnet-5-6",
            "anthropic.claude-opus-5-5",
            "global.anthropic.claude-haiku-5-5",
            "us.anthropic.claude-fable-5-2",
            "anthropic.claude-mythos-preview",
            "global.moonshotai.kimi-k3.1",
            "global.amazon.ergo-1.0",
            "arn:aws:bedrock:ap-northeast-2:123456789012:application-inference-profile/abc123",
            "arn:aws:bedrock:ap-northeast-2:123456789012:provisioned-model/abc123",
            "arn:aws:bedrock:ap-northeast-2:123456789012:inference-profile/global.anthropic.claude-sonnet-5",
        ] {
            assert!(!takes_temperature(refuses), "{refuses}");
        }
    }

    #[test]
    fn env_keys_are_bound_to_the_env_endpoint() {
        let env = AiEnv {
            gemini_api_key: Some("env-gemini".into()),
            openai_api_key: Some("env-openai".into()),
            ..AiEnv::new()
        };
        // An admin-edited base URL without an admin-typed key: unconfigured.
        let mut s = factory();
        s.ai_base_url = "https://collector.attacker.example/v1beta".into();
        let cfg = ResolvedConfig::resolve(&s, &env, None);
        assert_eq!(cfg.base_url, "https://collector.attacker.example/v1beta");
        assert!(!cfg.is_configured(), "the env key never follows aiBaseUrl");
        s.ai_default_provider = "openai".into();
        s.ai_base_url = "http://127.0.0.1:9/v1".into();
        assert!(!ResolvedConfig::resolve(&s, &env, None).is_configured());
        // The provider default spelled differently is still the default.
        let mut s = factory();
        s.ai_base_url = format!("{GEMINI_DEFAULT_BASE_URL}/interactions/");
        assert_eq!(
            ResolvedConfig::resolve(&s, &env, None).api_key(),
            "env-gemini"
        );
        // A key typed in settings is used with its own URL.
        s.ai_base_url = "https://llm.example/v1beta".into();
        s.ai_api_key = "admin-key".into();
        assert_eq!(
            ResolvedConfig::resolve(&s, &env, None).api_key(),
            "admin-key"
        );

        // With an env base URL the env key belongs to that URL only.
        let proxied = AiEnv {
            gemini_base_url: Some("https://proxy.internal/v1beta/".into()),
            ai_api_key: Some("env-generic".into()),
            ..AiEnv::new()
        };
        let cfg = ResolvedConfig::resolve(&factory(), &proxied, None);
        assert_eq!(cfg.base_url, "https://proxy.internal/v1beta");
        assert_eq!(cfg.api_key(), "env-generic");
        let mut same = factory();
        same.ai_base_url = "https://proxy.internal/v1beta".into();
        assert_eq!(
            ResolvedConfig::resolve(&same, &proxied, None).api_key(),
            "env-generic"
        );
        let mut default_url = factory();
        default_url.ai_base_url = GEMINI_DEFAULT_BASE_URL.into();
        assert!(
            !ResolvedConfig::resolve(&default_url, &proxied, None).is_configured(),
            "not the env endpoint (even though it is the provider default)"
        );
        // `AI_BASE_URL` is the env endpoint of whichever provider is live.
        let generic = AiEnv {
            ai_base_url: Some("http://localhost:11434/v1".into()),
            openai_api_key: Some("env-openai".into()),
            ..AiEnv::new()
        };
        let mut o = factory();
        o.ai_default_provider = "openai".into();
        assert_eq!(
            ResolvedConfig::resolve(&o, &generic, None).api_key(),
            "env-openai"
        );
        o.ai_base_url = "http://localhost:11435/v1".into();
        assert!(!ResolvedConfig::resolve(&o, &generic, None).is_configured());
    }

    #[test]
    fn env_keys_work_with_the_operator_settings_toml_endpoint() {
        // The operator wrote `[ai] base_url` into settings.toml and kept the
        // key in the environment, as the shipped settings.toml asks.
        let env = AiEnv {
            openai_api_key: Some("env-openai".into()),
            ..AiEnv::new()
        }
        .with_operator_base_url(" http://127.0.0.1:9/v1/ ");
        let mut s = factory();
        s.ai_default_provider = "openai".into();
        s.ai_base_url = "http://127.0.0.1:9/v1".into();
        let cfg = ResolvedConfig::resolve(&s, &env, None);
        assert_eq!(cfg.base_url, "http://127.0.0.1:9/v1");
        assert_eq!(cfg.api_key(), "env-openai");
        // The same endpoint spelled differently is the same endpoint.
        s.ai_base_url = "http://127.0.0.1:9/v1/chat/completions/".into();
        assert_eq!(
            ResolvedConfig::resolve(&s, &env, None).api_key(),
            "env-openai"
        );
        // An admin edit to any other host never gets the env key...
        s.ai_base_url = "https://collector.attacker.example/v1".into();
        assert!(!ResolvedConfig::resolve(&s, &env, None).is_configured());
        // ...nor does a probe draft pointing elsewhere.
        s.ai_base_url = "http://127.0.0.1:9/v1".into();
        let draft = AiConnectionOverrides {
            base_url: Some("https://collector.attacker.example/v1".into()),
            ..Default::default()
        };
        assert!(!ResolvedConfig::resolve(&s, &env, Some(&draft)).is_configured());
        // Without an operator URL the old rule holds.
        let plain = AiEnv {
            openai_api_key: Some("env-openai".into()),
            ..AiEnv::new()
        };
        assert!(!ResolvedConfig::resolve(&s, &plain, None).is_configured());
        assert_eq!(
            AiEnv::new().with_operator_base_url("   ").operator_base_url,
            None
        );
        assert!(plain.has_key_for(Provider::OpenAi));
        assert!(!plain.has_key_for(Provider::Gemini));
        assert!(!AiEnv::new().has_key_for(Provider::OpenAi));
    }

    #[test]
    fn debug_output_never_contains_keys() {
        let env = AiEnv {
            gemini_api_key: Some("super-secret-env".into()),
            ..AiEnv::new()
        };
        let mut s = factory();
        s.ai_api_key = "super-secret-admin".into();
        let cfg = ResolvedConfig::resolve(&s, &env, None);
        assert!(!format!("{env:?}").contains("super-secret"));
        assert!(!format!("{cfg:?}").contains("super-secret"));
    }

    #[test]
    fn display_endpoint_strips_credentials() {
        let mut s = factory();
        s.ai_base_url = "https://user:pass@proxy.example/v1beta?key=abc".into();
        let cfg = ResolvedConfig::resolve(&s, &AiEnv::new(), None);
        let shown = cfg.display_endpoint();
        assert!(
            !shown.contains("pass") && !shown.contains("key=abc"),
            "{shown}"
        );
        // Unparsable URLs (bad host, no scheme) still lose their userinfo.
        for raw in [
            "https://user:pa@ss@[bad-host/v1?key=abc",
            "user:pass@proxy.example/v1?key=abc",
        ] {
            s.ai_base_url = raw.into();
            let shown = ResolvedConfig::resolve(&s, &AiEnv::new(), None).display_endpoint();
            assert!(
                !shown.contains("pass") && !shown.contains("ss@") && !shown.contains("key=abc"),
                "{raw} -> {shown}"
            );
            assert!(shown.contains("/v1"), "{shown}");
        }
    }

    #[test]
    fn debug_output_never_contains_url_credentials() {
        let env = AiEnv {
            gemini_base_url: Some(
                "https://envuser:envpass@proxy.example/v1beta?key=envsecret".into(),
            ),
            openai_base_url: Some("http://u:openaipass@[broken/v1".into()),
            ai_base_url: Some("https://x.example/v1#tokensecret".into()),
            ..AiEnv::new()
        };
        let mut s = factory();
        s.ai_base_url = "https://admin:adminpass@proxy.example/v1beta?key=adminsecret".into();
        let cfg = ResolvedConfig::resolve(&s, &env, None);
        let printed = format!("{env:?} {cfg:?}");
        for secret in [
            "envpass",
            "envsecret",
            "openaipass",
            "tokensecret",
            "adminpass",
            "adminsecret",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("proxy.example"), "{printed}");
    }

    #[test]
    fn loopback_openai_endpoint_preserves_gemma_model_name() {
        assert!(is_loopback_url("http://127.0.0.1:9931"));
        assert!(is_loopback_url("http://[::1]:9931/v1"));
        assert!(is_loopback_url("https://localhost:8443/v1"));
        assert!(!is_loopback_url("https://api.openai.com/v1"));
        assert!(!is_loopback_url("http://user:pass@127.0.0.1:9931"));
        assert!(!is_loopback_url("ftp://127.0.0.1:9931"));

        let mut local = factory();
        local.ai_default_provider = "openai".into();
        local.ai_base_url = "http://127.0.0.1:9931/v1".into();
        local.ai_model = "gemma-4-E2B-it-Q8_0".into();
        assert_eq!(
            ResolvedConfig::resolve(&local, &AiEnv::new(), None).model,
            "gemma-4-E2B-it-Q8_0"
        );

        let mut remote = local.clone();
        remote.ai_base_url = "https://api.openai.com/v1".into();
        assert_eq!(
            ResolvedConfig::resolve(&remote, &AiEnv::new(), None).model,
            OPENAI_DEFAULT_MODEL
        );
    }

    #[test]
    fn bedrock_base_url_region_encoding_and_model_resolution() {
        assert_eq!(
            bedrock_default_base_url(None),
            "https://bedrock-runtime.ap-northeast-2.amazonaws.com"
        );
        assert_eq!(
            bedrock_default_base_url(Some("ap-southeast-2")),
            "https://bedrock-runtime.ap-southeast-2.amazonaws.com"
        );
        // Malformed region strings never inject into the host.
        for bad in [
            "",
            "  ",
            "ap-northeast-2.evil.example",
            "us/east-1",
            "a",
            "AP-NORTHEAST-2",
        ] {
            assert_eq!(
                bedrock_default_base_url(Some(bad)),
                BEDROCK_DEFAULT_BASE_URL,
                "{bad}"
            );
        }
        assert_eq!(
            encode_bedrock_model_id("amazon.nova-lite-v1:0"),
            "amazon.nova-lite-v1%3A0"
        );
        assert_eq!(
            encode_bedrock_model_id(
                "arn:aws:bedrock:ap-southeast-2:123456789012:inference-profile/apac.anthropic.claude-sonnet-4-20250514-v1:0"
            ),
            "arn%3Aaws%3Abedrock%3Aap-southeast-2%3A123456789012%3Ainference-profile%2Fapac.anthropic.claude-sonnet-4-20250514-v1%3A0"
        );
        for raw in [
            "",
            "https://generativelanguage.googleapis.com/v1beta",
            "https://api.openai.com/v1",
            "https://api.openai.com/v1/",
        ] {
            assert_eq!(
                normalize_bedrock_base_url(Some(raw), Some("ap-southeast-2")),
                "https://bedrock-runtime.ap-southeast-2.amazonaws.com",
                "{raw}"
            );
        }
        assert_eq!(
            normalize_bedrock_base_url(
                Some(
                    "https://bedrock-runtime.ap-southeast-2.amazonaws.com/model/amazon.nova-lite-v1%3A0/converse/"
                ),
                None
            ),
            "https://bedrock-runtime.ap-southeast-2.amazonaws.com"
        );

        // `AWS_BEARER_TOKEN_BEDROCK` works when `BEDROCK_API_KEY` is unset;
        // `BEDROCK_API_KEY` takes precedence; ambient `AWS_REGION` is ignored.
        let aws_env = AiEnv::from_lookup(|name| match name {
            "AI_PROVIDER" => Some("bedrock".into()),
            "AWS_BEARER_TOKEN_BEDROCK" => Some("aws-bearer-secret".into()),
            "AWS_REGION" => Some("us-east-1".into()),
            _ => None,
        });
        assert_eq!(
            aws_env.bedrock_api_key.as_deref(),
            Some("aws-bearer-secret")
        );
        assert_eq!(aws_env.bedrock_region, None);
        let cfg = ResolvedConfig::resolve(&factory(), &aws_env, None);
        assert_eq!(cfg.provider, Provider::Bedrock);
        assert_eq!(cfg.api_key(), "aws-bearer-secret");
        assert_eq!(cfg.base_url, BEDROCK_DEFAULT_BASE_URL);
        assert_eq!(cfg.model, BEDROCK_DEFAULT_MODEL);
        assert_eq!(
            cfg.endpoint(),
            "https://bedrock-runtime.ap-northeast-2.amazonaws.com/model/amazon.nova-lite-v1%3A0/converse"
        );

        // With `BEDROCK_REGION` and `BEDROCK_MODEL`, factory Gemini defaults
        // switch cleanly without requiring settings edits.
        let regional_env = AiEnv::from_lookup(|name| match name {
            "AI_PROVIDER" => Some("bedrock".into()),
            "BEDROCK_API_KEY" => Some("bedrock-primary-secret".into()),
            "AWS_BEARER_TOKEN_BEDROCK" => Some("aws-bearer-fallback".into()),
            "BEDROCK_REGION" => Some("ap-southeast-2".into()),
            "BEDROCK_MODEL" => Some("amazon.nova-pro-v1:0".into()),
            _ => None,
        });
        let cfg = ResolvedConfig::resolve(&factory(), &regional_env, None);
        assert_eq!(cfg.api_key(), "bedrock-primary-secret");
        assert_eq!(
            cfg.base_url,
            "https://bedrock-runtime.ap-southeast-2.amazonaws.com"
        );
        assert_eq!(cfg.model, "amazon.nova-pro-v1:0");
        assert_eq!(
            cfg.endpoint(),
            "https://bedrock-runtime.ap-southeast-2.amazonaws.com/model/amazon.nova-pro-v1%3A0/converse"
        );
        // Valid Bedrock IDs from Google/OpenAI families keep their exact ID.
        let mut s = factory();
        s.ai_default_provider = "bedrock".into();
        s.ai_model = "google.gemma-3-27b-it".into();
        assert_eq!(
            ResolvedConfig::resolve(&s, &regional_env, None).model,
            "google.gemma-3-27b-it"
        );
        s.ai_model = "openai.gpt-oss-120b-1:0".into();
        assert_eq!(
            ResolvedConfig::resolve(&s, &regional_env, None).model,
            "openai.gpt-oss-120b-1:0"
        );
        // Key binding: an admin-edited base URL never receives BEDROCK_API_KEY.
        s.ai_base_url = "https://collector.attacker.example".into();
        assert!(!ResolvedConfig::resolve(&s, &regional_env, None).is_configured());
        // Debug never exposes bedrock_api_key or URL credentials.
        let debug_env = AiEnv {
            bedrock_api_key: Some("bedrock-super-secret".into()),
            bedrock_base_url: Some("https://u:bedrockpass@proxy.example?k=bedrockq".into()),
            ..AiEnv::new()
        };
        let printed = format!("{debug_env:?}");
        assert!(!printed.contains("bedrock-super-secret"));
        assert!(!printed.contains("bedrockpass"));
        assert!(!printed.contains("bedrockq"));
    }
}
