//! Test harness (`cfg(test)` or feature `testing`) for hz-server integration
//! tests of every stage.
//!
//! - [`TestApp`]: the full router over a temporary embedded database (or, with
//!   `HZ_TEST_DATABASE_URL`, a fresh Postgres schema), a deterministic
//!   [`FakeAi`], a [`ManualClock`] for business time and factory settings
//!   with `deliveryDelaySeconds = 0`. Requests go through `tower::oneshot`
//!   with a socket peer attached (`ConnectInfo`).
//! - [`TestRequest`] / [`TestResponse`] / [`TestStream`]: request builder,
//!   buffered response helpers and an SSE frame reader.
//! - [`TestApp::onboard`] creates a user through the real endpoint as a
//!   bearer client (`X-Hz-Client: maui`, so the body carries the token;
//!   unique `X-Forwarded-For` per call, so the `onboard:<ip>` limit never
//!   trips), with the consent every onboarding needs ([`onboard_body`]);
//!   [`TestApp::staff_token`] mints ADMIN / MODERATOR tokens for the
//!   development accounts `admin` / `moderator` a development server seeds
//!   (cheap passphrase digests: [`crate::config::TEST_PASSPHRASE_ITERATIONS`]);
//!   [`TestApp::create_staff`], [`TestApp::token_for`] and
//!   [`TestApp::passphrase_login`] (both steps, with the code an
//!   authenticator app would show) help with other accounts.
//! - Requests carry `Host: localhost` unless a test sets its own `Host`
//!   (a local client, as the MCP loopback grant expects).
//!
//! ```ignore
//! for app in TestApp::engines().await {
//!     let user = app.onboard().await;
//!     let me = app.get("/api/v1/session/me").user(&user).send().await;
//!     assert_eq!(me.status, 200);
//!     app.close().await;
//! }
//! ```

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use http_body_util::BodyExt;
use hz_ai::LocalPiiClient;
use hz_core::ai::{
    AiConnectionOverrides, AiConnectionTestResult, AiMiddleware, AiMode, AnonymizationInput,
    AnonymizationResult, CoachReplyInput, CoachedReplyResult, ProcessLetterInput,
    ProcessedLetterResult, ResonanceMatchInput, ResonanceMatchResult, RiskClassificationInput,
    RiskClassificationResult, ToneMetrics, WritingSpark, WritingSparksInput, WritingSparksResult,
};
use hz_core::settings::SharedSettings;
use hz_core::totp::{self, TotpSecret};
use hz_core::{EditableSystemSettings, RiskLevel, StaffRole};
use hz_scheduler::ManualClock;
use hz_storage::{DynStorage, EngineKind, SqlStorage, StorageConfig, StorageEngine};
use hz_storage::{NewStaffAccount, StaffAccount};
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt;

use crate::auth::{CLIENT_HEADER, digest_hex, token_digest};
use crate::client_ip::Connection;
use crate::config::ServerConfig;
use crate::cookies::SESSION_COOKIE;
use crate::origin::OriginSeal;
use crate::rate_limit::keys;
use crate::routes::router;
use crate::secrets::PendingTextCipher;
use crate::serve::{AiSource, StateOptions, build_state};
use crate::staff::authenticator::TicketPurpose;
use crate::state::AppState;
use crate::web::AssetSource;
use crate::web_push::PushSender;

/// Business-time origin of every [`TestApp`].
pub fn test_epoch() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0)
        .single()
        .expect("valid epoch")
}

/// Factory settings with the Schumann delay disabled (`deliveryDelaySeconds = 0`)
/// and the per-address claim budget lifted: every request of a test comes from
/// the one socket peer unless it sets `X-Forwarded-For`, so the budget of
/// that address would otherwise end long scenarios (tests of the budget
/// lower `claimMaxPerClient` themselves).
pub fn test_settings() -> EditableSystemSettings {
    EditableSystemSettings {
        delivery_delay_seconds: 0,
        claim_max_per_client: 1000,
        ..EditableSystemSettings::factory()
    }
}

// ───────────────────────────── FakeAi ─────────────────────────────

/// Deterministic AI double.
///
/// - risk: `[BLOCKED]` / `[HIGH]` / `[SENSITIVE]` markers in the text, else
///   `NORMAL` (online, peer safe);
/// - anonymization: words containing `@` → `[email]`, words with ≥ 7 digits
///   → `[phone]` (originals in `flaggedTerms`);
/// - tags: `lonely`/`외로` → `lonely`, `anxious`/`불안` → `anxious`,
///   `work`/`직장` → situation `work`;
/// - coaching echoes the reply (`should` → flag `advice`); sparks return one
///   item; resonance recommends the first candidate; test-connection is ok.
#[derive(Debug, Default)]
pub struct FakeAi {
    calls: AtomicUsize,
    translate_calls: AtomicUsize,
    fail_translations: std::sync::atomic::AtomicBool,
    /// The texts sent to `process_letter`, in order.
    letter_texts: std::sync::Mutex<Vec<String>>,
    /// The texts sent to `classify_reply_risk`, in order.
    reply_risk_texts: std::sync::Mutex<Vec<String>>,
    /// The `(target_locale, text)` pairs sent to `translate_text`, in order.
    translation_requests: std::sync::Mutex<Vec<(String, String)>>,
}

impl FakeAi {
    /// Total middleware calls so far.
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    /// Total `translate_text` calls so far.
    pub fn translate_calls(&self) -> usize {
        self.translate_calls.load(Ordering::SeqCst)
    }

    /// Force `translate_text` to simulate provider failure (`OfflineFallback`).
    pub fn set_fail_translations(&self, fail: bool) {
        self.fail_translations.store(fail, Ordering::SeqCst);
    }

    /// Every `(target_locale, text)` sent to `translate_text` so far.
    pub fn translation_requests(&self) -> Vec<(String, String)> {
        self.translation_requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Every text sent to `process_letter` so far.
    pub fn letter_texts(&self) -> Vec<String> {
        self.letter_texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Every text sent to `classify_reply_risk` so far (what a provider would
    /// have received for a submitted reply).
    pub fn reply_risk_texts(&self) -> Vec<String> {
        self.reply_risk_texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn hit(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }

    pub fn risk_of(text: &str) -> RiskLevel {
        if text.contains("[BLOCKED]") {
            RiskLevel::Blocked
        } else if text.contains("[HIGH]") {
            RiskLevel::High
        } else if text.contains("[SENSITIVE]") {
            RiskLevel::Sensitive
        } else {
            RiskLevel::Normal
        }
    }

    pub fn scrub(text: &str) -> AnonymizationResult {
        let mut flagged = Vec::new();
        let words: Vec<String> = text
            .split(' ')
            .map(|word| {
                if word.contains('@') {
                    flagged.push(word.to_owned());
                    "[email]".to_owned()
                } else if word.chars().filter(char::is_ascii_digit).count() >= 7 {
                    flagged.push(word.to_owned());
                    "[phone]".to_owned()
                } else {
                    word.to_owned()
                }
            })
            .collect();
        AnonymizationResult {
            text: words.join(" "),
            flagged_terms: flagged,
        }
    }

    fn classify(text: &str) -> RiskClassificationResult {
        let level = Self::risk_of(text);
        let spam = text.to_ascii_uppercase().contains("[SPAM]")
            && !matches!(level, RiskLevel::High | RiskLevel::Blocked);
        RiskClassificationResult {
            level,
            reasons: if level == RiskLevel::Normal {
                Vec::new()
            } else {
                vec![format!("fake:{}", level.as_str())]
            },
            peer_safe: level == RiskLevel::Normal,
            support_message: None,
            spam,
        }
    }
}

#[async_trait]
impl AiMiddleware for FakeAi {
    async fn process_letter(&self, input: ProcessLetterInput) -> ProcessedLetterResult {
        self.hit();
        self.letter_texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(input.text.clone());
        let anonymization = Self::scrub(input.text.trim());
        let lower = input.text.to_lowercase();
        let mut emotion_tags = Vec::new();
        if lower.contains("lonely") || lower.contains("외로") {
            emotion_tags.push("lonely".to_owned());
        }
        if lower.contains("anxious") || lower.contains("불안") {
            emotion_tags.push("anxious".to_owned());
        }
        let situation_tags = if lower.contains("work") || lower.contains("직장") {
            vec!["work".to_owned()]
        } else {
            Vec::new()
        };
        ProcessedLetterResult {
            processed_text: anonymization.text.clone(),
            emotion_tags,
            situation_tags,
            desired_reply_type: input.preferred_reply_type,
            anonymization,
            risk: Self::classify(&input.text),
            ai_mode: AiMode::Online,
        }
    }

    async fn classify_risk(&self, input: RiskClassificationInput) -> RiskClassificationResult {
        self.hit();
        Self::classify(&input.text)
    }

    async fn classify_reply_risk(
        &self,
        input: RiskClassificationInput,
    ) -> RiskClassificationResult {
        self.hit();
        self.reply_risk_texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(input.text.clone());
        Self::classify(&input.text)
    }

    async fn anonymize(&self, input: AnonymizationInput) -> AnonymizationResult {
        self.hit();
        Self::scrub(&input.text)
    }

    async fn coach_reply(&self, input: CoachReplyInput) -> CoachedReplyResult {
        self.hit();
        let flags = if input.reply_text.to_lowercase().contains("should") {
            vec!["advice".to_owned()]
        } else {
            Vec::new()
        };
        CoachedReplyResult {
            coached_text: input.reply_text.trim().to_owned(),
            flags,
            suggestions: Vec::new(),
            reframings: Vec::new(),
            metrics: ToneMetrics::NEUTRAL,
            ai_mode: AiMode::Online,
        }
    }

    async fn generate_writing_sparks(&self, input: WritingSparksInput) -> WritingSparksResult {
        self.hit();
        WritingSparksResult {
            sparks: vec![WritingSpark {
                id: "fake-spark-1".into(),
                text: format!("fake spark ({})", input.language),
                prompt: input.mood.unwrap_or_default(),
            }],
            suggested_emotion_tags: Vec::new(),
            ai_mode: AiMode::Online,
        }
    }

    async fn match_resonant_letters(&self, input: ResonanceMatchInput) -> ResonanceMatchResult {
        self.hit();
        let first = input.available_letters.first().map(|c| c.id.clone());
        ResonanceMatchResult {
            recommended_letter_ids: first.clone().into_iter().collect(),
            match_reasons: first
                .map(|id| BTreeMap::from([(id, "fake-match".to_owned())]))
                .unwrap_or_default(),
            ai_ranked: true,
            ai_mode: AiMode::Online,
        }
    }

    async fn translate_text(
        &self,
        input: hz_core::ai::TranslateTextInput,
    ) -> hz_core::ai::TranslateTextResult {
        self.hit();
        self.translate_calls.fetch_add(1, Ordering::SeqCst);
        self.translation_requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((input.target_locale.clone(), input.text.clone()));
        if self.fail_translations.load(Ordering::SeqCst) {
            return hz_core::ai::TranslateTextResult {
                translated_text: None,
                detected_locale: None,
                model: None,
                ai_mode: AiMode::OfflineFallback,
            };
        }
        let prefix = match input.target_locale.as_str() {
            "ko_KR" => "[KO] ",
            "en_US" => "[EN] ",
            "zh_CN" => "[ZH] ",
            _ => "[TR] ",
        };
        hz_core::ai::TranslateTextResult {
            translated_text: Some(format!("{prefix}{}", input.text.trim())),
            detected_locale: hz_core::text::detect_text_locale(&input.text)
                .map(str::to_owned)
                .or(input.source_locale),
            model: Some("fake-translator".into()),
            ai_mode: AiMode::Online,
        }
    }

    async fn test_connection(&self, overrides: AiConnectionOverrides) -> AiConnectionTestResult {
        self.hit();
        AiConnectionTestResult {
            ok: true,
            provider: overrides.provider.unwrap_or_else(|| "gemini".into()),
            model: overrides.model.unwrap_or_else(|| "fake-model".into()),
            endpoint: "fake://ai".into(),
            thinking_level: overrides.thinking_level.unwrap_or_else(|| "low".into()),
            store_interactions: overrides.store_interactions.unwrap_or(false),
            latency_ms: 1,
            message: "OK".into(),
            error: None,
            reason: None,
        }
    }
}

// ───────────────────────────── TestApp ─────────────────────────────

type ConfigHook = Box<dyn FnOnce(&mut ServerConfig) + Send>;

/// The client of the push services, without the waits between two tries.
fn push_sender() -> PushSender {
    PushSender::new(true).expect("push client").impatient()
}

pub struct TestAppBuilder {
    settings: EditableSystemSettings,
    config_hooks: Vec<ConfigHook>,
    web: Option<Arc<dyn AssetSource>>,
    ai: Option<AiSource>,
    seal: Option<Arc<OriginSeal>>,
    local_pii: Option<Arc<LocalPiiClient>>,
    pending_cipher: Option<Arc<PendingTextCipher>>,
}

impl TestAppBuilder {
    /// Seals origins and raw text with `seal` (without it they are stored as `NO_KEY`).
    pub fn seal(mut self, seal: Arc<OriginSeal>) -> Self {
        self.seal = Some(seal);
        self
    }

    /// Runs Stage 1 local PII masking through `client` (e.g. against a wiremock server).
    pub fn local_pii(mut self, client: Arc<LocalPiiClient>) -> Self {
        self.local_pii = Some(client);
        self
    }

    /// Overrides the AES-256-GCM cipher used for `pending_text`.
    pub fn pending_cipher(mut self, cipher: Arc<PendingTextCipher>) -> Self {
        self.pending_cipher = Some(cipher);
        self
    }

    /// Adjusts the live settings (starts from [`test_settings`]).
    pub fn settings(mut self, f: impl FnOnce(&mut EditableSystemSettings)) -> Self {
        f(&mut self.settings);
        self
    }

    /// Adjusts the server configuration (starts from [`ServerConfig::for_tests`]).
    pub fn config(mut self, f: impl FnOnce(&mut ServerConfig) + Send + 'static) -> Self {
        self.config_hooks.push(Box::new(f));
        self
    }

    /// Serves `assets` as the web export.
    pub fn web(mut self, assets: impl AssetSource) -> Self {
        self.web = Some(Arc::new(assets));
        self
    }

    /// Replaces the [`FakeAi`] (e.g. with a slow or failing double).
    pub fn ai(mut self, ai: Arc<dyn AiMiddleware>) -> Self {
        self.ai = Some(AiSource::Ready(ai));
        self
    }

    /// Uses `ai` as the binary does (e.g. [`AiSource::llm_middleware`], which
    /// also learns the `settings.toml` base URL of the app's config).
    pub fn ai_source(mut self, ai: AiSource) -> Self {
        self.ai = Some(ai);
        self
    }

    /// Builds the AI from the app's live settings handle (e.g. the real
    /// `hz_ai::LlmMiddleware`, which reads settings on every call).
    pub fn ai_from_settings(
        mut self,
        factory: impl FnOnce(SharedSettings) -> Arc<dyn AiMiddleware> + Send + 'static,
    ) -> Self {
        self.ai = Some(AiSource::from_settings(factory));
        self
    }

    /// Embedded engine in a temporary directory.
    pub async fn build(self) -> TestApp {
        let dir = tempfile::TempDir::new().expect("create temporary directory");
        let config = StorageConfig::embedded(dir.path().join("46hz-test.db"));
        let sql = hz_storage::connect(&config)
            .await
            .expect("open embedded test database");
        self.finish(sql, config, Some(dir)).await
    }

    /// A fresh Postgres schema, or `None` when `HZ_TEST_DATABASE_URL` is unset.
    pub async fn build_postgres(self) -> Option<TestApp> {
        let sql = hz_storage::testing::postgres_storage().await?;
        let config = StorageConfig::postgres(
            std::env::var(hz_storage::testing::TEST_DATABASE_URL_ENV).unwrap_or_default(),
        );
        Some(self.finish(sql, config, None).await)
    }

    async fn finish(
        self,
        sql: SqlStorage,
        storage_config: StorageConfig,
        dir: Option<tempfile::TempDir>,
    ) -> TestApp {
        let mut config = ServerConfig::for_tests(storage_config);
        for hook in self.config_hooks {
            hook(&mut config);
        }
        let fake_ai = Arc::new(FakeAi::default());
        let ai = self.ai.unwrap_or_else(|| AiSource::Ready(fake_ai.clone()));
        let clock = Arc::new(ManualClock::new(test_epoch()));
        let (stop, shutdown) = watch::channel(false);
        let storage: DynStorage = Arc::new(sql.clone());
        let state = build_state(
            config,
            storage,
            ai,
            shutdown,
            StateOptions {
                clock: clock.clone(),
                web: self.web,
                seal: self.seal,
                local_pii: self.local_pii,
                pending_cipher: self.pending_cipher,
                push: Some(push_sender()),
            },
        )
        .await
        .expect("build test state");
        state.settings_store.set_live(self.settings);
        let engine = state.storage.kind();
        let dev_staff = dev_accounts(&state).await;
        TestApp {
            router: router(state.clone()),
            state,
            clock,
            fake_ai,
            sql,
            engine,
            stop,
            _dir: dir,
            next_ip: AtomicU32::new(1),
            dev_staff,
        }
    }
}

/// The application under test.
pub struct TestApp {
    pub state: AppState,
    pub router: Router,
    pub clock: Arc<ManualClock>,
    /// The default AI double (unused when replaced with [`TestAppBuilder::ai`]).
    pub fake_ai: Arc<FakeAi>,
    pub sql: SqlStorage,
    pub engine: EngineKind,
    stop: watch::Sender<bool>,
    _dir: Option<tempfile::TempDir>,
    next_ip: AtomicU32,
    /// The development staff accounts (`admin`, `moderator`, `counselor`) as seeded;
    /// empty when the app runs as production.
    dev_staff: Vec<StaffAccount>,
}

/// The development accounts a development server seeds at start.
async fn dev_accounts(state: &AppState) -> Vec<StaffAccount> {
    let mut accounts = Vec::new();
    for (login_id, ..) in crate::staff::DEV_ACCOUNTS {
        if let Some(account) = state
            .storage
            .find_staff_account_by_login(login_id)
            .await
            .expect("read the development staff accounts")
            .filter(StaffAccount::is_active)
        {
            accounts.push(account);
        }
    }
    accounts
}

/// An onboarding request body with the consent to the processing of
/// sensitive information: `sensitiveConsent: true` and the current
/// `consentVersion` are added to `body` unless it already has the key (so a
/// test of the consent itself says exactly what it sends).
pub fn onboard_body(mut body: Value) -> Value {
    if let Some(fields) = body.as_object_mut() {
        fields
            .entry("sensitiveConsent")
            .or_insert(Value::Bool(true));
        fields
            .entry("consentVersion")
            .or_insert_with(|| Value::from(hz_core::SENSITIVE_CONSENT_VERSION));
    }
    body
}

/// A user created through `POST /session/onboard`.
#[derive(Debug, Clone, PartialEq)]
pub struct TestUser {
    pub id: String,
    pub handle: String,
    pub token: String,
    pub migration_code: String,
    /// The `X-Forwarded-For` used to onboard.
    pub ip: String,
    /// The onboarding response body.
    pub body: Value,
}

impl TestUser {
    /// `46hz_session=<token>`.
    pub fn cookie(&self) -> String {
        format!("{SESSION_COOKIE}={}", self.token)
    }
}

impl TestApp {
    pub fn builder() -> TestAppBuilder {
        TestAppBuilder {
            settings: test_settings(),
            config_hooks: Vec::new(),
            web: None,
            ai: None,
            seal: None,
            local_pii: None,
            pending_cipher: None,
        }
    }

    /// Embedded engine with defaults.
    pub async fn new() -> Self {
        Self::builder().build().await
    }

    /// The embedded app plus, with `HZ_TEST_DATABASE_URL`, a Postgres one.
    pub async fn engines() -> Vec<TestApp> {
        Self::engines_with(|b| b).await
    }

    /// [`TestApp::engines`] with the same builder customization for each.
    pub async fn engines_with(
        customize: impl Fn(TestAppBuilder) -> TestAppBuilder,
    ) -> Vec<TestApp> {
        let mut apps = vec![customize(Self::builder()).build().await];
        match customize(Self::builder()).build_postgres().await {
            Some(app) => apps.push(app),
            None => eprintln!("skipped postgres variant: HZ_TEST_DATABASE_URL is not set"),
        }
        apps
    }

    pub fn storage(&self) -> &dyn StorageEngine {
        self.state.storage.as_ref()
    }

    pub fn now(&self) -> DateTime<Utc> {
        hz_scheduler::Clock::now(self.clock.as_ref())
    }

    pub fn advance(&self, by: chrono::Duration) {
        self.clock.advance(by);
    }

    /// Modifies the live settings (not persisted, not audited).
    pub fn set_settings(&self, f: impl FnOnce(&mut EditableSystemSettings)) {
        let mut settings = self.state.settings();
        f(&mut settings);
        self.state.settings_store.set_live(settings);
    }

    /// A unique documentation-range client IP.
    pub fn next_ip(&self) -> String {
        let n = self.next_ip.fetch_add(1, Ordering::SeqCst);
        format!("198.18.{}.{}", (n / 250) % 250, n % 250 + 1)
    }

    pub fn request(&self, method: Method, path: &str) -> TestRequest<'_> {
        TestRequest {
            app: self,
            method,
            path: path.to_owned(),
            headers: Vec::new(),
            cookies: Vec::new(),
            body: None,
            peer: SocketAddr::from(([127, 0, 0, 1], 40_000)),
            local: Some(TEST_LOCAL_ADDR),
        }
    }

    pub fn get(&self, path: &str) -> TestRequest<'_> {
        self.request(Method::GET, path)
    }

    pub fn post(&self, path: &str) -> TestRequest<'_> {
        self.request(Method::POST, path)
    }

    pub fn put(&self, path: &str) -> TestRequest<'_> {
        self.request(Method::PUT, path)
    }

    pub fn patch(&self, path: &str) -> TestRequest<'_> {
        self.request(Method::PATCH, path)
    }

    pub fn delete(&self, path: &str) -> TestRequest<'_> {
        self.request(Method::DELETE, path)
    }

    /// Onboards an adult `COMFORT` user (`ko_KR`) who consented.
    pub async fn onboard(&self) -> TestUser {
        self.onboard_with(json!({"ageRange": "ADULT", "preferredReplyType": "COMFORT"}))
            .await
    }

    /// Onboards with an explicit request body (panics unless 201). The
    /// consent is added when the body does not speak of it ([`onboard_body`]).
    pub async fn onboard_with(&self, body: Value) -> TestUser {
        self.onboard_client(body, "maui").await
    }

    /// Onboards an adult `COMFORT` user from a native client that says
    /// `X-Hz-Client: <client>` (`maui` or `winui`).
    pub async fn onboard_as(&self, client: &str) -> TestUser {
        self.onboard_client(
            json!({"ageRange": "ADULT", "preferredReplyType": "COMFORT"}),
            client,
        )
        .await
    }

    async fn onboard_client(&self, body: Value, client: &str) -> TestUser {
        let ip = self.next_ip();
        let res = self
            .post("/api/v1/session/onboard")
            .ip(&ip)
            .header(CLIENT_HEADER, client)
            .json(&onboard_body(body))
            .send()
            .await;
        assert_eq!(
            res.status,
            StatusCode::CREATED,
            "onboard failed: {}",
            res.text()
        );
        let json = res.json();
        TestUser {
            id: json["user"]["id"].as_str().unwrap_or_default().to_owned(),
            handle: json["user"]["anonymousHandle"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            token: json["sessionToken"].as_str().unwrap_or_default().to_owned(),
            migration_code: json["migrationCode"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            ip,
            body: json,
        }
    }

    /// A valid staff token for the development account of `role` (12 h from
    /// the test clock). It dies like a real one when that account is
    /// disabled, reset or changed (use [`Self::refresh_dev_staff`] after
    /// such a change made on purpose).
    pub fn staff_token(&self, role: StaffRole) -> String {
        let account = self
            .dev_staff
            .iter()
            .find(|a| a.role == role)
            .expect("the development staff account exists (not in production)");
        self.state.staff_tokens.issue_for(account, self.now()).0
    }

    /// A valid staff token for `account` as given (its id, role and
    /// credential version), with the idle record a sign-in opens.
    pub async fn token_for(&self, account: &StaffAccount) -> String {
        let now = self.now();
        let (token, expires_at) = self.state.staff_tokens.issue_for(account, now);
        self.storage()
            .start_staff_session(
                &digest_hex(&token_digest(&token)),
                &account.id,
                expires_at,
                now,
            )
            .await
            .expect("open the idle record of a staff token");
        token
    }

    /// The secret of the authenticator app `account_id` has registered.
    pub async fn authenticator_of(&self, account_id: &str) -> Option<TotpSecret> {
        let account = self
            .storage()
            .get_staff_account(account_id)
            .await
            .expect("read a staff account")?;
        let app = account.authenticator?;
        Some(
            self.state
                .staff_crypto
                .open_authenticator(account_id, &app.secret)
                .expect("this server sealed the secret"),
        )
    }

    /// The six digits `secret`'s app shows now.
    pub fn code_now(&self, secret: &TotpSecret) -> String {
        totp::code_at(secret, totp::step_at(self.now()))
    }

    /// Lets the code of now work (again) for `account_id`, and forgets its
    /// tries: a test signs in more often than thirty seconds allow.
    pub async fn forget_used_codes(&self, account_id: &str) {
        hz_storage::testing::forget_staff_code_step(&self.sql, account_id).await;
        let account = self
            .storage()
            .get_staff_account(account_id)
            .await
            .expect("read a staff account");
        if let Some(account) = account {
            let version = account.credential_version;
            let limiter = &self.state.rate_limiter;
            limiter.forget(&keys::staff_code(account_id, version));
            limiter.forget(&keys::staff_code_wrong(account_id, version));
        }
    }

    /// The development staff account of `role`, as last loaded.
    pub fn dev_staff(&self, role: StaffRole) -> &StaffAccount {
        self.dev_staff
            .iter()
            .find(|a| a.role == role)
            .expect("the development staff account exists (not in production)")
    }

    /// Reloads the development accounts (after a test changed one).
    pub async fn refresh_dev_staff(&mut self) {
        self.dev_staff = dev_accounts(&self.state).await;
    }

    /// An ACTIVE account holding sign-in `words` (three words in their
    /// normalized form; the digest is stored at the app's cheap cost) with
    /// first-use expiry at `staffEnrollmentDays`, created as the server
    /// console would.
    pub async fn create_staff(&self, login_id: &str, role: StaffRole, words: &str) -> StaffAccount {
        let now = self.now();
        self.storage()
            .create_staff_account(
                NewStaffAccount {
                    login_id: login_id.to_owned(),
                    display_name: format!("{login_id} (test)"),
                    role,
                    passphrase: self.state.staff_crypto.stored(words),
                    enrollment_expires_at: Some(crate::staff::enrollment_expiry(
                        self.state.settings().staff_enrollment_days,
                        now,
                    )),
                    dev_seeded: false,
                },
                None,
                now,
            )
            .await
            .expect("create a staff account")
    }

    /// `POST /admin/login` with `body` as a native client (`staffToken` in
    /// the body), from a fresh client address (so the login limiter never
    /// trips).
    pub async fn login_with(&self, body: &Value) -> TestResponse {
        self.post("/api/v1/admin/login")
            .ip(&self.next_ip())
            .header(CLIENT_HEADER, "maui")
            .json(body)
            .send()
            .await
    }

    /// Signs in with three generated words as a native client from a fresh
    /// client address, with the code of the account's authenticator app (the
    /// one it has, or the one the first step offers) when it is asked for.
    /// The first step's own answer when that one was refused.
    pub async fn passphrase_login(&self, words: &str) -> TestResponse {
        let first = self.login_with(&json!({"passphrase": words})).await;
        if first.status != StatusCode::ACCEPTED {
            return first;
        }
        let ticket = first.json()["ticket"]
            .as_str()
            .expect("a ticket")
            .to_owned();
        let opened = self
            .state
            .staff_crypto
            .open_ticket(&ticket, TicketPurpose::SignIn, self.now())
            .expect("this server sealed the ticket");
        let secret = match opened.new_app {
            Some(new_app) => new_app,
            None => {
                self.forget_used_codes(&opened.account_id).await;
                self.authenticator_of(&opened.account_id)
                    .await
                    .expect("the account has an app")
            }
        };
        self.post("/api/v1/admin/login/code")
            .header(CLIENT_HEADER, "maui")
            .json(&json!({"ticket": ticket, "code": self.code_now(&secret)}))
            .send()
            .await
    }

    pub fn admin_token(&self) -> String {
        self.staff_token(StaffRole::Admin)
    }

    pub fn moderator_token(&self) -> String {
        self.staff_token(StaffRole::Moderator)
    }

    /// Onboards a `COMFORT` user who said they are 14 to 17 (`UNDER_18`):
    /// counselors answer their letters.
    pub async fn onboard_minor(&self) -> TestUser {
        self.onboard_with(json!({"ageRange": "UNDER_18", "preferredReplyType": "COMFORT"}))
            .await
    }

    /// Simulates a process restart: a fresh [`AppState`] over the same
    /// database, configuration, clock and live settings. Everything the
    /// process kept in memory starts empty (rate limiter, stream slots, the
    /// staff-token revocation set, which is then reloaded from storage). The
    /// AI is the default [`FakeAi`].
    pub async fn restart(&mut self) {
        let state = build_state(
            self.state.config.as_ref().clone(),
            self.state.storage.clone(),
            AiSource::Ready(self.fake_ai.clone()),
            self.state.shutdown.clone(),
            StateOptions {
                clock: self.clock.clone(),
                web: self.state.web.clone(),
                seal: self.state.seal.clone(),
                local_pii: self.state.local_pii.clone(),
                pending_cipher: None,
                push: Some(push_sender()),
            },
        )
        .await
        .expect("rebuild test state");
        state.settings_store.set_live(self.state.settings());
        self.router = router(state.clone());
        self.dev_staff = dev_accounts(&state).await;
        self.state = state;
    }

    /// Ends SSE streams and closes the pool.
    pub async fn close(self) {
        let _ = self.stop.send(true);
        self.sql.close().await;
    }
}

/// The local socket address test requests arrive at unless they say
/// otherwise ([`TestRequest::local`]).
pub const TEST_LOCAL_ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 4646);

pub struct TestRequest<'a> {
    app: &'a TestApp,
    method: Method,
    path: String,
    headers: Vec<(String, String)>,
    cookies: Vec<String>,
    body: Option<(String, Vec<u8>)>,
    peer: SocketAddr,
    local: Option<SocketAddr>,
}

impl TestRequest<'_> {
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// Adds `name=value` to the `Cookie` header.
    pub fn cookie(mut self, pair: &str) -> Self {
        self.cookies.push(pair.to_owned());
        self
    }

    pub fn bearer(self, token: &str) -> Self {
        self.header("authorization", &format!("Bearer {token}"))
    }

    /// Authenticates as `user` with `Authorization: Bearer` (MAUI style).
    pub fn user(self, user: &TestUser) -> Self {
        self.bearer(&user.token)
    }

    /// Authenticates as `user` with the `46hz_session` cookie (web style).
    pub fn user_cookie(self, user: &TestUser) -> Self {
        let cookie = user.cookie();
        self.cookie(&cookie)
    }

    /// `X-Hz-Staff-Token`.
    pub fn staff(self, token: &str) -> Self {
        self.header("x-hz-staff-token", token)
    }

    pub fn admin(self) -> Self {
        let token = self.app.admin_token();
        self.staff(&token)
    }

    pub fn moderator(self) -> Self {
        let token = self.app.moderator_token();
        self.staff(&token)
    }

    /// `X-Forwarded-For` (the default trusted client IP header).
    pub fn ip(self, ip: &str) -> Self {
        self.header("x-forwarded-for", ip)
    }

    /// The TCP peer (default `127.0.0.1:40000`).
    pub fn peer(mut self, peer: SocketAddr) -> Self {
        self.peer = peer;
        self
    }

    /// The local address of the accepted socket (default
    /// [`TEST_LOCAL_ADDR`]); `None` for a socket that cannot tell.
    pub fn local(mut self, local: Option<SocketAddr>) -> Self {
        self.local = local;
        self
    }

    pub fn json(mut self, value: &Value) -> Self {
        self.body = Some((
            "application/json".to_owned(),
            serde_json::to_vec(value).expect("serializable JSON"),
        ));
        self
    }

    /// A raw body with an explicit content type (`""` sends none).
    pub fn raw_body(mut self, content_type: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.body = Some((content_type.to_owned(), bytes.into()));
        self
    }

    fn build(self) -> (Router, Request<Body>) {
        let mut builder = Request::builder()
            .method(self.method)
            .uri(self.path.as_str());
        if !self
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("host"))
        {
            builder = builder.header(header::HOST, "localhost");
        }
        for (name, value) in &self.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if !self.cookies.is_empty() {
            builder = builder.header(header::COOKIE, self.cookies.join("; "));
        }
        let body = match self.body {
            Some((content_type, bytes)) => {
                if !content_type.is_empty() {
                    builder = builder.header(header::CONTENT_TYPE, content_type);
                }
                Body::from(bytes)
            }
            None => Body::empty(),
        };
        let mut request = builder.body(body).expect("valid test request");
        request.extensions_mut().insert(ConnectInfo(Connection {
            peer: self.peer,
            local: self.local,
        }));
        (self.app.router.clone(), request)
    }

    /// Sends and buffers the whole response.
    pub async fn send(self) -> TestResponse {
        let (router, request) = self.build();
        let response = router.oneshot(request).await.expect("infallible router");
        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .collect()
            .await
            .expect("readable body")
            .to_bytes();
        TestResponse {
            status,
            headers,
            body,
        }
    }

    /// Sends and keeps the body streaming (SSE).
    pub async fn stream(self) -> TestStream {
        let (router, request) = self.build();
        let response = router.oneshot(request).await.expect("infallible router");
        let status = response.status();
        let headers = response.headers().clone();
        TestStream {
            status,
            headers,
            body: response.into_body(),
            buffer: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The JSON body (panics with the raw body when it is not JSON).
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("not JSON ({}): {}", self.status, self.text()))
    }

    /// `error.code` of an error envelope.
    pub fn error_code(&self) -> Option<String> {
        serde_json::from_slice::<Value>(&self.body)
            .ok()?
            .pointer("/error/code")?
            .as_str()
            .map(str::to_owned)
    }

    /// `(field, code)` pairs of `error.fields`.
    pub fn error_fields(&self) -> Vec<(String, String)> {
        serde_json::from_slice::<Value>(&self.body)
            .ok()
            .and_then(|v| v.pointer("/error/fields").cloned())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .map(|f| {
                (
                    f["field"].as_str().unwrap_or_default().to_owned(),
                    f["code"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// Every `Set-Cookie` header.
    pub fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(str::to_owned)
            .collect()
    }

    /// The full `Set-Cookie` line for cookie `name`.
    pub fn set_cookie(&self, name: &str) -> Option<String> {
        self.set_cookies()
            .into_iter()
            .find(|c| c.starts_with(&format!("{name}=")))
    }

    /// The value set for cookie `name` (`Some("")` when cleared).
    pub fn cookie_value(&self, name: &str) -> Option<String> {
        self.set_cookie(name).map(|c| {
            c[name.len() + 1..]
                .split(';')
                .next()
                .unwrap_or_default()
                .to_owned()
        })
    }

    /// Asserts the status, printing the body on mismatch.
    #[track_caller]
    pub fn assert_status(&self, expected: u16) -> &Self {
        assert_eq!(
            self.status.as_u16(),
            expected,
            "unexpected status; body: {}",
            self.text()
        );
        self
    }

    /// Asserts an error envelope with `code` (and the matching HTTP status).
    #[track_caller]
    pub fn assert_error(&self, status: u16, code: &str) -> &Self {
        self.assert_status(status);
        assert_eq!(
            self.error_code().as_deref(),
            Some(code),
            "body: {}",
            self.text()
        );
        self
    }
}

/// A streaming (SSE) response.
pub struct TestStream {
    pub status: StatusCode,
    pub headers: HeaderMap,
    body: Body,
    buffer: String,
}

impl TestStream {
    /// The next `\n\n`-terminated frame, or `None` on timeout / end of stream.
    pub async fn next_frame(&mut self, timeout: Duration) -> Option<String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let frame = self.buffer[..end + 2].to_owned();
                self.buffer.drain(..end + 2);
                return Some(frame);
            }
            let next = tokio::time::timeout_at(deadline, self.body.frame())
                .await
                .ok()??;
            if let Ok(data) = next.ok()?.into_data() {
                self.buffer.push_str(&String::from_utf8_lossy(&data));
            }
        }
    }

    /// `true` when the stream ends within `timeout` (frames before the end
    /// are skipped); `false` when it is still open at the deadline.
    pub async fn ends_within(&mut self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            match tokio::time::timeout_at(deadline, self.body.frame()).await {
                Err(_) => return false,
                Ok(None | Some(Err(_))) => return true,
                Ok(Some(Ok(_))) => {}
            }
        }
    }

    /// Frames until one starts with `event: <name>` (others are skipped).
    pub async fn next_event(&mut self, name: &str, timeout: Duration) -> Option<String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let frame = self.next_frame(left).await?;
            if frame.starts_with(&format!("event: {name}\n")) {
                return Some(frame);
            }
        }
    }
}
