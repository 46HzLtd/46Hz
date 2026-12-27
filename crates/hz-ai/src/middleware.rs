//! `LlmMiddleware`: the production [`AiMiddleware`].
//!
//! Live settings are snapshotted at the start of every call. Every method is
//! infallible; failures map to the fail-safe results (never fabricated
//! content). Letter text, model output and keys are never logged — only the
//! capability name and a stable error code.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use hz_core::ai::{
    AiConnectionOverrides, AiConnectionTestResult, AiEnvironment, AiMeter, AiMiddleware, AiMode,
    AiModelOption, AiModelsListResult, AnonymizationInput, AnonymizationResult, CoachReplyInput,
    CoachedReplyResult, ProcessLetterInput, ProcessedLetterResult, ReframingTone, ReplyReframing,
    ResonanceMatchInput, ResonanceMatchResult, RiskClassificationInput, RiskClassificationResult,
    ToneMetrics, TranslateTextInput, TranslateTextResult, WritingSpark, WritingSparksInput,
    WritingSparksResult,
};
use hz_core::domain::{ReplyType, RiskLevel};
use hz_core::settings::{EditableSystemSettings, SharedSettings, snapshot};
use serde_json::{Map, Value};
use tracing::Instrument;

use crate::config::{AiEnv, ResolvedConfig, curated_models_for};
use crate::offline::{
    anonymize_offline, fail_safe_reply_risk, fail_safe_risk, merge_letter_with_screen,
    merge_with_screen, offline_processed_letter, offline_text, screen_reply_risk_offline,
    screen_risk_offline,
};
use crate::prompts::{self, Prompt};
use crate::transport::{self, AiError, JsonMode};

/// Locale key of the `prompt` given to a writing spark whose `prompt` the
/// model left empty (v0.2.2 value "감정 표현하기" in ko_KR).
pub const DEFAULT_SPARK_PROMPT_KEY: &str = "ai.sparks.defaultPrompt";

type Object = Map<String, Value>;

/// The AI middleware engine (Gemini Native Interactions / OpenAI-compatible
/// transports + the offline Zero-PII and crisis safety net).
#[derive(Clone)]
pub struct LlmMiddleware {
    http: reqwest::Client,
    settings: SharedSettings,
    env: AiEnv,
    /// The month's account of what the provider's calls cost.
    meter: Option<Arc<dyn AiMeter>>,
}

impl std::fmt::Debug for LlmMiddleware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmMiddleware")
            .field("env", &self.env)
            .finish_non_exhaustive()
    }
}

impl LlmMiddleware {
    /// Builds the engine with the default HTTP client (see [`Self::http_client`])
    /// and compiles the offline patterns.
    pub fn new(settings: SharedSettings, env: AiEnv) -> Self {
        Self::with_client(Self::http_client(), settings, env)
    }

    /// The production HTTP client: system proxy settings honoured, redirects
    /// disabled (a redirect would forward `x-goog-api-key` to another host,
    /// and the providers never redirect API calls).
    pub fn http_client() -> reqwest::Client {
        reqwest::Client::builder()
            .user_agent(format!("46hz-server/{}", hz_core::BUILD_VERSION))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default()
    }

    /// Reads provider variables from the process environment.
    pub fn from_env(settings: SharedSettings) -> Self {
        Self::new(settings, AiEnv::from_env())
    }

    /// Uses a caller-provided HTTP client (tests, custom TLS / proxy).
    pub fn with_client(http: reqwest::Client, settings: SharedSettings, env: AiEnv) -> Self {
        crate::offline::warm_up();
        Self {
            http,
            settings,
            env,
            meter: None,
        }
    }

    /// Counts every call into `meter`, and stops calling while its month is
    /// spent.
    #[must_use]
    pub fn with_meter(mut self, meter: Arc<dyn AiMeter>) -> Self {
        self.meter = Some(meter);
        self
    }

    /// The configuration a call made now would use.
    pub fn resolved_config(&self) -> ResolvedConfig {
        ResolvedConfig::resolve(&snapshot(&self.settings), &self.env, None)
    }

    /// True when an API key is available for the active provider.
    pub fn is_configured(&self) -> bool {
        self.resolved_config().is_configured()
    }

    /// The settings of a call made now; with the month's budget spent, the AI
    /// is off in them. The admin's own model call test does not ask here.
    fn live(&self) -> (EditableSystemSettings, ResolvedConfig) {
        let mut settings = snapshot(&self.settings);
        if self.meter.as_ref().is_some_and(|m| m.is_spent(&settings)) {
            settings.enable_ai = false;
        }
        let cfg = ResolvedConfig::resolve(&settings, &self.env, None);
        (settings, cfg)
    }

    async fn ask(&self, cfg: &ResolvedConfig, prompt: &Prompt) -> Result<Object, AiError> {
        self.ask_with(cfg, prompt, JsonMode::Lenient).await
    }

    async fn ask_with(
        &self,
        cfg: &ResolvedConfig,
        prompt: &Prompt,
        mode: JsonMode,
    ) -> Result<Object, AiError> {
        let (http, meter) = (self.http.clone(), self.meter.clone());
        let (cfg, prompt) = (cfg.clone(), prompt.clone());
        // In a task of its own: whoever asked may be gone before the answer
        // comes (a closed page, a ranking that took too long), and the
        // provider bills the call all the same.
        let call = async move {
            let (system, input) = (&prompt.system_instruction, &prompt.user_input);
            let answer = transport::call(&http, &cfg, system, input, &prompt.schema).await;
            let usage = match &answer {
                Ok(answer) => Some(answer.usage),
                Err(AiError::Timeout) => {
                    Some(transport::worst_case(&cfg, system, input, &prompt.schema))
                }
                // Refused or never reached: nothing to pay for.
                Err(_) => None,
            };
            if let (Some(meter), Some(usage)) = (meter, usage) {
                meter.record(usage).await;
            }
            answer
        };
        let answer = tokio::spawn(call.in_current_span())
            .await
            .map_err(|_| AiError::Network("the call was cut off".into()))??;
        match transport::extract_json_with(&answer.text?, mode)? {
            Value::Object(map) => Ok(map),
            _ => Err(AiError::InvalidResponse(
                "model output is not a JSON object".into(),
            )),
        }
    }
}

fn warn_fallback(capability: &str, err: &AiError) {
    tracing::warn!(
        target: "hz_ai",
        capability,
        error = %err.code(),
        "[LlmMiddleware] AI call failed; using the offline safety net"
    );
}

fn invalid(detail: &str) -> AiError {
    AiError::InvalidResponse(detail.to_owned())
}

fn string_items(value: Option<&Value>) -> Option<Vec<String>> {
    value.and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

fn non_blank_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// Case/whitespace-insensitive risk level; unknown → `None` (= failure).
fn parse_risk_level(value: Option<&Value>) -> Option<RiskLevel> {
    RiskLevel::parse(&value?.as_str()?.trim().to_ascii_uppercase())
}

fn normalize_reply_type(value: Option<&Value>, fallback: ReplyType) -> ReplyType {
    value
        .and_then(Value::as_str)
        .and_then(|v| ReplyType::parse(&v.trim().to_ascii_uppercase()))
        .unwrap_or(fallback)
}

/// Ordered union (first occurrence wins).
fn union(mut base: Vec<String>, extra: Vec<String>) -> Vec<String> {
    for item in extra {
        if !base.contains(&item) {
            base.push(item);
        }
    }
    base
}

/// Coerces an LLM risk object. Requires a valid `level`.
fn coerce_llm_risk(obj: &Object) -> Result<RiskClassificationResult, AiError> {
    let level = parse_risk_level(obj.get("level")).ok_or_else(|| invalid("risk level"))?;
    let spam = obj.get("spam").and_then(Value::as_bool).unwrap_or(false)
        && !matches!(level, RiskLevel::High | RiskLevel::Blocked);
    Ok(RiskClassificationResult {
        level,
        reasons: string_items(obj.get("reasons")).unwrap_or_default(),
        peer_safe: obj
            .get("peerSafe")
            .and_then(Value::as_bool)
            .unwrap_or(level == RiskLevel::Normal),
        support_message: non_blank_str(obj.get("supportMessage")).map(str::to_owned),
        spam,
    })
}

/// LLM anonymization re-scrubbed by the offline net (flags unioned).
fn scrub(text: &str, llm_flags: Vec<String>, language: &str) -> AnonymizationResult {
    let offline = anonymize_offline(text, language);
    AnonymizationResult {
        text: offline.text,
        flagged_terms: union(llm_flags, offline.flagged_terms),
    }
}

fn unprocessed_reply(input: &CoachReplyInput, mode: AiMode) -> CoachedReplyResult {
    CoachedReplyResult {
        coached_text: input.reply_text.clone(),
        flags: Vec::new(),
        suggestions: Vec::new(),
        reframings: Vec::new(),
        metrics: ToneMetrics::NEUTRAL,
        ai_mode: mode,
    }
}

fn no_sparks(mode: AiMode) -> WritingSparksResult {
    WritingSparksResult {
        sparks: Vec::new(),
        suggested_emotion_tags: Vec::new(),
        ai_mode: mode,
    }
}

fn unranked(input: &ResonanceMatchInput, mode: AiMode) -> ResonanceMatchResult {
    ResonanceMatchResult {
        recommended_letter_ids: input
            .available_letters
            .iter()
            .map(|l| l.id.clone())
            .collect(),
        match_reasons: BTreeMap::new(),
        ai_ranked: false,
        ai_mode: mode,
    }
}

fn no_translation(mode: AiMode) -> TranslateTextResult {
    TranslateTextResult {
        translated_text: None,
        detected_locale: None,
        model: None,
        ai_mode: mode,
    }
}

fn normalize_detected_locale(
    raw: Option<&str>,
    source_text: &str,
    hint: Option<&str>,
) -> Option<String> {
    if let Some(tag) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = tag.to_ascii_lowercase();
        if lower.starts_with("ko") {
            return Some("ko_KR".to_owned());
        }
        if lower.starts_with("zh") {
            return Some("zh_CN".to_owned());
        }
        if lower.starts_with("en") {
            return Some("en_US".to_owned());
        }
        if tag.len() <= 16
            && tag
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Some(tag.to_owned());
        }
    }
    hz_core::text::detect_text_locale(source_text)
        .map(str::to_owned)
        .or_else(|| {
            hint.map(str::trim)
                .filter(|s| hz_core::is_supported_locale(s))
                .map(str::to_owned)
        })
}

/// JS-style numeric coercion for a 0..100 score: number or numeric string.
fn score(value: Option<&Value>) -> Option<f64> {
    let n = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    n.is_finite().then(|| n.clamp(0.0, 100.0))
}

fn coerce_metrics(value: Option<&Value>) -> ToneMetrics {
    let Some(obj) = value.and_then(Value::as_object) else {
        return ToneMetrics::NEUTRAL;
    };
    // v0.2.2: metrics are only trusted when `empathy` is a real number.
    let Some(empathy) = obj
        .get("empathy")
        .filter(|v| v.is_number())
        .and_then(|v| score(Some(v)))
    else {
        return ToneMetrics::NEUTRAL;
    };
    ToneMetrics {
        empathy,
        gentleness: score(obj.get("gentleness")).unwrap_or(90.0),
        non_judgmental: score(obj.get("nonJudgmental")).unwrap_or(90.0),
    }
}

fn coerce_reframing(value: &Value) -> Option<ReplyReframing> {
    let obj = value.as_object()?;
    let tone = match obj
        .get("tone")?
        .as_str()?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "warm" => ReframingTone::Warm,
        "listening" => ReframingTone::Listening,
        "grounding" => ReframingTone::Grounding,
        _ => return None,
    };
    Some(ReplyReframing {
        label: obj.get("label")?.as_str()?.to_owned(),
        text: non_blank_str(obj.get("text"))?.to_owned(),
        tone,
    })
}

impl LlmMiddleware {
    async fn try_process_letter(
        &self,
        settings: &EditableSystemSettings,
        cfg: &ResolvedConfig,
        input: &ProcessLetterInput,
    ) -> Result<ProcessedLetterResult, AiError> {
        let anonymize = settings.enable_ai_anonymization;
        let triage = settings.enable_ai_risk_safety;
        let prompt = prompts::process_letter(
            cfg,
            &input.text,
            &input.language,
            input.preferred_reply_type.as_str(),
            anonymize,
            triage,
        );
        // Strict: the result carries the risk level.
        let parsed = self.ask_with(cfg, &prompt, JsonMode::Strict).await?;

        let risk = if triage {
            let risk_obj = parsed
                .get("risk")
                .and_then(Value::as_object)
                .ok_or_else(|| invalid("risk object"))?;
            merge_letter_with_screen(
                coerce_llm_risk(risk_obj)?,
                screen_risk_offline(&input.text, &input.language),
                &input.language,
            )
        } else {
            fail_safe_risk(&input.text, &input.language)
        };

        let (processed_text, anonymization) = if anonymize {
            let llm_anon = parsed.get("anonymization").and_then(Value::as_object);
            let anon_text = non_blank_str(llm_anon.and_then(|a| a.get("text")))
                .unwrap_or(&input.text)
                .to_owned();
            let llm_flags =
                string_items(llm_anon.and_then(|a| a.get("flaggedTerms"))).unwrap_or_default();
            let anonymization = scrub(&anon_text, llm_flags, &input.language);
            let processed_source = non_blank_str(parsed.get("processedText")).unwrap_or(&anon_text);
            let processed = anonymize_offline(processed_source, &input.language);
            let anonymization = AnonymizationResult {
                text: anonymization.text,
                flagged_terms: union(anonymization.flagged_terms, processed.flagged_terms),
            };
            (processed.text, anonymization)
        } else {
            let offline = anonymize_offline(&input.text, &input.language);
            (offline.text.clone(), offline)
        };

        let tags = |key: &str, fallback: &str| {
            string_items(parsed.get(key))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| vec![fallback.to_owned()])
        };

        Ok(ProcessedLetterResult {
            processed_text,
            emotion_tags: tags("emotionTags", "reflective"),
            situation_tags: tags("situationTags", "life"),
            desired_reply_type: normalize_reply_type(
                parsed.get("desiredReplyType"),
                input.preferred_reply_type,
            ),
            anonymization,
            risk,
            ai_mode: AiMode::Online,
        })
    }

    async fn try_classify_risk(
        &self,
        cfg: &ResolvedConfig,
        input: &RiskClassificationInput,
        reply: bool,
    ) -> Result<RiskClassificationResult, AiError> {
        let prompt = prompts::classify_risk(cfg, &input.text, &input.language, reply);
        let parsed = self.ask_with(cfg, &prompt, JsonMode::Strict).await?;
        let risk = coerce_llm_risk(&parsed)?;
        Ok(if reply {
            merge_with_screen(
                risk,
                screen_reply_risk_offline(&input.text, &input.language),
            )
        } else {
            merge_letter_with_screen(
                risk,
                screen_risk_offline(&input.text, &input.language),
                &input.language,
            )
        })
    }

    async fn try_anonymize(
        &self,
        cfg: &ResolvedConfig,
        input: &AnonymizationInput,
    ) -> Result<AnonymizationResult, AiError> {
        let prompt = prompts::anonymize(cfg, &input.text, &input.language);
        let parsed = self.ask(cfg, &prompt).await?;
        let text = parsed
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("anonymized text"))?;
        let flags = string_items(parsed.get("flaggedTerms")).unwrap_or_default();
        Ok(scrub(text, flags, &input.language))
    }

    async fn try_coach_reply(
        &self,
        cfg: &ResolvedConfig,
        input: &CoachReplyInput,
    ) -> Result<CoachedReplyResult, AiError> {
        let prompt = prompts::coach_reply(cfg, input);
        let parsed = self.ask(cfg, &prompt).await?;
        let reframings = match parsed.get("reframings").and_then(Value::as_array) {
            Some(items) if items.len() >= 3 => {
                let valid: Vec<ReplyReframing> =
                    items.iter().filter_map(coerce_reframing).collect();
                if valid.len() >= 3 { valid } else { Vec::new() }
            }
            _ => Vec::new(),
        };
        Ok(CoachedReplyResult {
            coached_text: parsed
                .get("coachedText")
                .and_then(Value::as_str)
                .map_or_else(|| input.reply_text.clone(), str::to_owned),
            flags: string_items(parsed.get("flags")).unwrap_or_default(),
            suggestions: string_items(parsed.get("suggestions")).unwrap_or_default(),
            reframings,
            metrics: coerce_metrics(parsed.get("metrics")),
            ai_mode: AiMode::Online,
        })
    }

    async fn try_writing_sparks(
        &self,
        cfg: &ResolvedConfig,
        input: &WritingSparksInput,
    ) -> Result<WritingSparksResult, AiError> {
        let prompt = prompts::writing_sparks(cfg, input);
        let parsed = self.ask(cfg, &prompt).await?;
        let items = parsed
            .get("sparks")
            .and_then(Value::as_array)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("no sparks"))?;
        let default_prompt = offline_text(&input.language, DEFAULT_SPARK_PROMPT_KEY);
        let mut sparks = Vec::with_capacity(items.len());
        for (idx, item) in items.iter().enumerate() {
            // v0.2.2 threw on a non-object element; keep that (whole result empty).
            let obj = item.as_object().ok_or_else(|| invalid("spark element"))?;
            let Some(text) = non_blank_str(obj.get("text")) else {
                continue; // an empty spark is not content
            };
            sparks.push(WritingSpark {
                id: non_blank_str(obj.get("id"))
                    .map_or_else(|| format!("spark-{}", idx + 1), str::to_owned),
                text: text.to_owned(),
                prompt: non_blank_str(obj.get("prompt"))
                    .map_or_else(|| default_prompt.clone(), str::to_owned),
            });
        }
        if sparks.is_empty() {
            return Err(invalid("no usable sparks"));
        }
        Ok(WritingSparksResult {
            sparks,
            suggested_emotion_tags: string_items(parsed.get("suggestedEmotionTags"))
                .unwrap_or_else(|| vec!["reflective".to_owned()]),
            ai_mode: AiMode::Online,
        })
    }

    async fn try_match(
        &self,
        cfg: &ResolvedConfig,
        input: &ResonanceMatchInput,
    ) -> Result<ResonanceMatchResult, AiError> {
        let prompt = prompts::resonance_match(cfg, input);
        let parsed = self.ask(cfg, &prompt).await?;
        let known: Vec<&str> = input
            .available_letters
            .iter()
            .map(|l| l.id.as_str())
            .collect();
        let mut ids: Vec<String> = Vec::new();
        for id in string_items(parsed.get("recommendedLetterIds")).unwrap_or_default() {
            if known.contains(&id.as_str()) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Err(invalid("no known letter ids"));
        }
        let match_reasons = parsed
            .get("matchReasons")
            .and_then(Value::as_object)
            .map(|reasons| {
                reasons
                    .iter()
                    .filter(|(id, _)| known.contains(&id.as_str()))
                    .filter_map(|(id, reason)| {
                        non_blank_str(Some(reason)).map(|r| (id.clone(), r.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(ResonanceMatchResult {
            recommended_letter_ids: ids,
            match_reasons,
            ai_ranked: true,
            ai_mode: AiMode::Online,
        })
    }

    async fn try_translate_text(
        &self,
        cfg: &ResolvedConfig,
        input: &TranslateTextInput,
    ) -> Result<TranslateTextResult, AiError> {
        let prompt = prompts::translate_text(cfg, input);
        let parsed = self.ask(cfg, &prompt).await?;
        let translated = non_blank_str(parsed.get("translatedText"))
            .ok_or_else(|| invalid("translatedText"))?
            .trim()
            .to_owned();
        let detected = normalize_detected_locale(
            non_blank_str(parsed.get("detectedLanguage")),
            &input.text,
            input.source_locale.as_deref(),
        );
        Ok(TranslateTextResult {
            translated_text: Some(translated),
            detected_locale: detected,
            model: Some(cfg.model.clone()),
            ai_mode: AiMode::Online,
        })
    }
}

#[async_trait]
impl AiMiddleware for LlmMiddleware {
    async fn process_letter(&self, input: ProcessLetterInput) -> ProcessedLetterResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai {
            return offline_processed_letter(&input, AiMode::Disabled);
        }
        if !cfg.is_configured() {
            return offline_processed_letter(&input, AiMode::OfflineFallback);
        }
        match self.try_process_letter(&settings, &cfg, &input).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("process_letter", &err);
                offline_processed_letter(&input, AiMode::OfflineFallback)
            }
        }
    }

    async fn classify_risk(&self, input: RiskClassificationInput) -> RiskClassificationResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_risk_safety || !cfg.is_configured() {
            return fail_safe_risk(&input.text, &input.language);
        }
        match self.try_classify_risk(&cfg, &input, false).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("classify_risk", &err);
                fail_safe_risk(&input.text, &input.language)
            }
        }
    }

    async fn classify_reply_risk(
        &self,
        input: RiskClassificationInput,
    ) -> RiskClassificationResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_risk_safety || !cfg.is_configured() {
            return fail_safe_reply_risk(&input.text, &input.language);
        }
        match self.try_classify_risk(&cfg, &input, true).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("classify_reply_risk", &err);
                fail_safe_reply_risk(&input.text, &input.language)
            }
        }
    }

    async fn anonymize(&self, input: AnonymizationInput) -> AnonymizationResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_anonymization || !cfg.is_configured() {
            return anonymize_offline(&input.text, &input.language);
        }
        match self.try_anonymize(&cfg, &input).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("anonymize", &err);
                anonymize_offline(&input.text, &input.language)
            }
        }
    }

    async fn coach_reply(&self, input: CoachReplyInput) -> CoachedReplyResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_reply_coach {
            return unprocessed_reply(&input, AiMode::Disabled);
        }
        if !cfg.is_configured() {
            return unprocessed_reply(&input, AiMode::OfflineFallback);
        }
        match self.try_coach_reply(&cfg, &input).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("coach_reply", &err);
                unprocessed_reply(&input, AiMode::OfflineFallback)
            }
        }
    }

    async fn generate_writing_sparks(&self, input: WritingSparksInput) -> WritingSparksResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_writing_sparks {
            return no_sparks(AiMode::Disabled);
        }
        if !cfg.is_configured() {
            return no_sparks(AiMode::OfflineFallback);
        }
        match self.try_writing_sparks(&cfg, &input).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("generate_writing_sparks", &err);
                no_sparks(AiMode::OfflineFallback)
            }
        }
    }

    async fn match_resonant_letters(&self, input: ResonanceMatchInput) -> ResonanceMatchResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_resonance_match {
            return unranked(&input, AiMode::Disabled);
        }
        if !cfg.is_configured() {
            return unranked(&input, AiMode::OfflineFallback);
        }
        if input.available_letters.is_empty() {
            return unranked(&input, AiMode::Online);
        }
        match self.try_match(&cfg, &input).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("match_resonant_letters", &err);
                unranked(&input, AiMode::OfflineFallback)
            }
        }
    }

    async fn translate_text(&self, input: TranslateTextInput) -> TranslateTextResult {
        let (settings, cfg) = self.live();
        if !settings.enable_ai || !settings.enable_ai_translation {
            return no_translation(AiMode::Disabled);
        }
        if !cfg.is_configured() {
            return no_translation(AiMode::OfflineFallback);
        }
        if !hz_core::is_supported_locale(&input.target_locale) || input.text.trim().is_empty() {
            return no_translation(AiMode::OfflineFallback);
        }
        match self.try_translate_text(&cfg, &input).await {
            Ok(result) => result,
            Err(err) => {
                warn_fallback("translate_text", &err);
                no_translation(AiMode::OfflineFallback)
            }
        }
    }

    fn environment(&self) -> AiEnvironment {
        self.env.facts()
    }

    async fn test_connection(&self, overrides: AiConnectionOverrides) -> AiConnectionTestResult {
        let settings = snapshot(&self.settings);
        let cfg = ResolvedConfig::resolve(&settings, &self.env, Some(&overrides));
        let generation = cfg.generation_config();
        let mut result = AiConnectionTestResult {
            ok: false,
            provider: cfg.provider.as_str().to_owned(),
            model: cfg.model.clone(),
            endpoint: cfg.display_endpoint(),
            thinking_level: generation.thinking_level,
            store_interactions: cfg.store_interactions,
            latency_ms: 0,
            message: String::new(),
            error: None,
            reason: None,
        };
        if !cfg.is_configured() {
            let err = AiError::Unconfigured(cfg.provider);
            result.message = err.code();
            result.error = Some(err.probe_detail());
            return result;
        }
        let started = Instant::now();
        let prompt = prompts::test_connection(&cfg, cfg.provider);
        let outcome = self.ask(&cfg, &prompt).await;
        result.latency_ms = u64::try_from(started.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        match outcome {
            Ok(_) => {
                result.ok = true;
                result.message = "OK".to_owned();
            }
            Err(err) => {
                result.reason = err.refusal();
                tracing::warn!(
                    target: "hz_ai",
                    error = %err.code(),
                    reason = ?result.reason,
                    "[LlmMiddleware] AI connection test failed"
                );
                // Never the provider's body: only the code and HTTP status.
                result.message = err.code();
                result.error = Some(err.probe_detail());
            }
        }
        result
    }

    async fn list_models(&self, overrides: AiConnectionOverrides) -> AiModelsListResult {
        let settings = snapshot(&self.settings);
        let cfg = ResolvedConfig::resolve(&settings, &self.env, Some(&overrides));
        let curated = curated_models_for(cfg.provider);
        if !cfg.is_configured() {
            return AiModelsListResult {
                ok: true,
                provider: cfg.provider.as_str().to_owned(),
                models: curated,
                live_fetched: false,
                message: "UNCONFIGURED".to_owned(),
                error: None,
            };
        }
        match transport::list_models(&self.http, &cfg).await {
            Ok(live) => {
                let mut merged: Vec<AiModelOption> = curated;
                for model in live {
                    if !merged.iter().any(|existing| existing.id == model.id) {
                        merged.push(model);
                    }
                }
                AiModelsListResult {
                    ok: true,
                    provider: cfg.provider.as_str().to_owned(),
                    models: merged,
                    live_fetched: true,
                    message: "OK".to_owned(),
                    error: None,
                }
            }
            Err(err) => {
                tracing::warn!(
                    target: "hz_ai",
                    provider = cfg.provider.as_str(),
                    error = %err.code(),
                    "admin AI model-list fetch failed"
                );
                AiModelsListResult {
                    ok: false,
                    provider: cfg.provider.as_str().to_owned(),
                    models: curated,
                    live_fetched: false,
                    message: err.code(),
                    error: Some(err.probe_detail()),
                }
            }
        }
    }
}
