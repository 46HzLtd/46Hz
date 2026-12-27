//! [`AppState`]: everything a handler needs, cheap to clone.

use std::sync::Arc;
use std::time::Instant;

use axum::http::{HeaderMap, Uri};
use chrono::{DateTime, Utc};
use hz_ai::LocalPiiClient;
use hz_core::EditableSystemSettings;
use hz_core::ai::AiMiddleware;
use hz_core::crypto::MigrationCodeHasher;
use hz_core::events::EventBus;
use hz_core::settings::{SharedSettings, snapshot};
use hz_scheduler::Clock;
use hz_storage::DynStorage;
use tokio::sync::watch;

use crate::ai_budget::AiBudget;
use crate::asn::AsnTable;
use crate::auth::StaffTokens;
use crate::config::ServerConfig;
use crate::cookies::{CookieNames, is_https};
use crate::origin::OriginSeal;
use crate::rate_limit::RateLimiter;
use crate::secrets::PendingTextCipher;
use crate::settings_store::SettingsStore;
use crate::spam_guard::SpamGuard;
use crate::sse::{Revocations, StreamSlots};
use crate::staff::StaffCrypto;
use crate::staff::alerts::StaffPush;
use crate::web::AssetSource;

#[derive(Clone)]
pub struct AppState {
    pub storage: DynStorage,
    pub ai: Arc<dyn AiMiddleware>,
    /// What the external AI cost this month, and its limit.
    pub ai_budget: Arc<AiBudget>,
    /// The live settings handle (same one the scheduler and AI read).
    pub settings: SharedSettings,
    pub settings_store: Arc<SettingsStore>,
    pub bus: EventBus,
    pub rate_limiter: Arc<RateLimiter>,
    /// Staff tokens: signer (`HZ_SESSION_SECRET`) and the logout revocation set.
    pub staff_tokens: Arc<StaffTokens>,
    /// The staff key (passphrase digests at the configured cost,
    /// derived from `HZ_SESSION_SECRET`).
    pub staff_crypto: Arc<StaffCrypto>,
    /// Alerts to staff whose console is closed.
    pub staff_push: Arc<StaffPush>,
    /// Peppered migration-code digests (`HZ_MIGRATION_CODE_PEPPER`).
    pub code_hasher: MigrationCodeHasher,
    pub config: Arc<ServerConfig>,
    /// Business time ("now" for leases, delivery delays, sessions).
    pub clock: Arc<dyn Clock>,
    pub started_at: Instant,
    /// Turns `true` on shutdown (SSE streams end).
    pub shutdown: watch::Receiver<bool>,
    /// Ended user sessions and staff tokens, so their open SSE streams end too.
    pub revocations: Revocations,
    /// Concurrent SSE streams per credential and (user sessions) per client IP key.
    pub stream_slots: Arc<StreamSlots>,
    /// The embedded web export (feature `embed-web`, or a test double).
    pub web: Option<Arc<dyn AssetSource>>,
    /// The origin seal keys (`HZ_SEAL_SIGNING_KEY`, `HZ_SEAL_PUBLIC_KEYS`);
    /// `None` only in development, where origins are stored as `NO_KEY`.
    pub seal: Option<Arc<OriginSeal>>,
    /// Stage 1 local PII masking client (`HZ_AI_PII_*`); `None` when disabled.
    pub local_pii: Option<Arc<LocalPiiClient>>,
    /// AES-256-GCM cipher for `pending_text` (`HZ_PENDING_TEXT_KEY`, or
    /// ephemeral in development/tests).
    pub pending_cipher: Arc<PendingTextCipher>,
    /// Offline IP-to-ASN lookup table (`HZ_ASN_DATA_PATH`).
    pub asn: Arc<AsnTable>,
    /// Process-local salted digest cache for recent duplicate-letter spam checks.
    pub spam_guard: Arc<SpamGuard>,
}

impl AppState {
    /// A snapshot of the live settings (never hold it across long awaits).
    pub fn settings(&self) -> EditableSystemSettings {
        snapshot(&self.settings)
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    /// The session cookie lifetime of the live settings (`cookieMaxAgeDays`),
    /// read without cloning the whole snapshot.
    pub fn cookie_max_age_seconds(&self) -> i64 {
        match self.settings.read() {
            Ok(guard) => guard.cookie_max_age_seconds(),
            Err(poisoned) => poisoned.into_inner().cookie_max_age_seconds(),
        }
    }

    /// Whether this request's cookies are `Secure` (`HZ_COOKIE_SECURE`, on in
    /// production, or an https request).
    pub fn secure_cookies(&self, headers: &HeaderMap, uri: &Uri) -> bool {
        self.config.cookie_secure || is_https(headers, uri)
    }

    /// How this request's credential cookies are named and read
    /// ([`CookieNames`]: `__Host-` names when `Secure`, the migration window).
    pub fn cookie_names(&self, headers: &HeaderMap, uri: &Uri) -> CookieNames {
        CookieNames::new(
            self.secure_cookies(headers, uri),
            self.now(),
            self.cookie_max_age_seconds(),
        )
    }

    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("engine", &self.storage.kind())
            .field("env", &self.config.env)
            .finish_non_exhaustive()
    }
}
