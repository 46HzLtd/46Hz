//! Server configuration from the environment.
//!
//! Everything is parsed from an injectable lookup ([`ServerConfig::from_lookup`])
//! so tests never mutate the process environment.
//!
//! | variable | meaning | default |
//! |---|---|---|
//! | `HZ_BIND` | listen address | `127.0.0.1:4646` |
//! | `HZ_ENV` | `development` \| `production` | `development` |
//! | `HZ_SERVER_ID` | id reported by `/health` for the indexer (`[a-z0-9-]{1,64}`) | — |
//! | `HZ_SESSION_SECRET` | HMAC key for staff tokens, and the secret the staff key (which keys the digests of the staff enrollment words) and the passkey challenge key are derived from (≥ 32 bytes, raw or base64); rotating it signs every staff member out and makes unused enrollment words useless (an account still waiting to enroll then needs `hz-server staff reset`); passkeys keep working | required in production; ephemeral in development (warning) |
//! | `HZ_WEBAUTHN_RP_ID` | the passkey relying party id: the domain staff open the console at (e.g. `zetin.46hz.kr`); changing it makes every registered passkey useless | required in production (a domain with a dot, not localhost); `localhost` in development |
//! | `HZ_WEBAUTHN_ORIGINS` | comma list of the origins passkey ceremonies may come from (`https://zetin.46hz.kr`), each on the relying party id or a name below it | required in production (https only, no localhost); any `localhost` origin in development |
//! | `HZ_MIGRATION_CODE_PEPPER` | HMAC pepper for migration-code digests (≥ 32 bytes) | required in production; dev file otherwise |
//! | `HZ_SETTINGS_ENCRYPTION_KEY` | AES-256-GCM key for `aiApiKey` at rest (32 bytes, base64) | — (key kept in memory only) |
//! | `HZ_PENDING_TEXT_KEY` | AES-256-GCM key for `pending_text` while local PII masking is temporarily unavailable (32 bytes, base64) | required in production when `HZ_AI_PII_ENABLED=true`; ephemeral in development (warning) |
//! | `HZ_COOKIE_SECURE` | always mark cookies `Secure` | `false` |
//! | `HZ_CORS_ORIGINS` | comma list of credentialed CORS origins | — |
//! | `HZ_CLIENT_IP_HEADER` | `x-forwarded-for` (right-most entry) \| `cf-connecting-ip` \| `x-real-ip` \| `none`; believed only from a trusted proxy | `x-forwarded-for` |
//! | `HZ_CLIENT_PORT_HEADER` | header with the client's source port; set it only if the proxy overwrites that header (Caddy: `header_up X-Hz-Client-Port {remote_port}`), since most proxies pass a client's own value through | `none` (ignored with `HZ_CLIENT_IP_HEADER=none`) |
//! | `HZ_SERVER_IP_HEADER` | header with the address the proxy accepted the client on (the public listener), sealed with each origin as where the request arrived; set it only if the proxy overwrites that header (Caddy: `header_up X-Hz-Server-IP {http.request.local.host}`) | `none` (ignored with `HZ_CLIENT_IP_HEADER=none`); a direct connection uses the accepted socket's local address |
//! | `HZ_SERVER_PORT_HEADER` | header with the port the proxy accepted the client on (Caddy: `header_up X-Hz-Server-Port {http.request.local.port}`); same rule | `none` |
//! | `HZ_HTTP_PROTO_HEADER` | header with the client-facing HTTP protocol (Caddy: `header_up X-Hz-Http-Proto {http.request.proto}`); display-only on `/diagnosis`, same trusted-proxy rule | `none` |
//! | `HZ_TLS_VERSION_HEADER` | header with the client-facing TLS version (Caddy: `header_up X-Hz-Tls-Version {http.request.tls.version}`); display-only on `/diagnosis`, same rule | `none` |
//! | `HZ_TLS_CIPHER_HEADER` | header with the client-facing TLS cipher suite (Caddy: `header_up X-Hz-Tls-Cipher {http.request.tls.cipher_suite}`); display-only on `/diagnosis`, same rule | `none` |
//! | `HZ_TLS_ECH_HEADER` | header with whether Encrypted Client Hello was accepted (Caddy: `header_up X-Hz-Tls-Ech {http.request.tls.ech}`); display-only on `/diagnosis`, same rule | `none` |
//! | `HZ_TLS_GROUP_HEADER` | header with the client-facing TLS key exchange group, e.g. `X25519MLKEM768` (Caddy with the 46Hz module, `deploy/caddy`: `hz_tls_info` and `header_up X-Hz-Tls-Group {hz.tls.group}`); display-only on `/diagnosis`, same rule | `none` |
//! | `HZ_TRUSTED_PROXIES` | comma list of peers (`127.0.0.1`, `10.0.0.0/8`, `::1`) whose forwarding headers are believed; others use their socket address | this machine (`127.0.0.0/8`, `::1`); a `/0` range is refused in production |
//! | `HZ_MCP_TOKEN` | bearer token for `/api/v1/mcp` | — |
//! | `HZ_MCP_ALLOW_LOOPBACK` | allow unauthenticated MCP from a loopback peer without proxy marker headers (`X-Forwarded-*`, `Forwarded`, `Via`, client-IP headers); keep it off behind any reverse proxy, one that adds no header cannot be told from a local tool | `true` in development, `false` in production |
//! | `HZ_SETTINGS_PATH` | `settings.toml` | `./settings.toml` |
//! | `HZ_SETTINGS_OVERRIDE_PATH` | admin edits mirror | `./.settings.override.json` |
//! | `HZ_ASN_DATA_PATH` | offline iptoasn 5-column TSV (`ip2asn-combined.tsv`) | `data/ip2asn-combined.tsv` |
//! | `ADMIN_PASSCODE` / `MODERATOR_PASSCODE` | retired and ignored (a warning asks to delete them): staff sign in with personal accounts (`hz-server staff add`) | — |
//! | `HZ_ALLOW_SEED` | allow `seed-demo` in production | `false` |
//! | `HZ_SEAL_SIGNING_KEY` | the server's origin signing key file (`hz-server seal-signing-key <file>`); opens nothing | required in production; origins are `NO_KEY` otherwise |
//! | `HZ_SEAL_PUBLIC_KEYS` | one or two armored pure post-quantum v4 public key files of the representative made by `hz-unseal` on the key PC (FIPS 205 `SLH-DSA-SHAKE-256s` + FIPS 203 `ML-KEM-1024`; classical and OpenPGP keys are refused), `;`-separated | required with `HZ_SEAL_SIGNING_KEY` |
//! | storage | see [`hz_storage::config`] (`HZ_DB_ENGINE`, `HZ_DATABASE_PATH`, `DATABASE_URL`, …) | embedded |
//!
//! Production hardening: `HZ_SESSION_SECRET`, the pepper, the origin seal keys and the passkey
//! relying party (`HZ_WEBAUTHN_RP_ID`, `HZ_WEBAUTHN_ORIGINS`: https only, no localhost) are
//! mandatory, short secrets are refused, `HZ_ENV` typos are refused (they would silently enable the
//! development staff accounts),
//! loopback MCP defaults to off, and weak-but-legal choices are reported as
//! [`ConfigWarning`]s for the operator log.

use std::fmt;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Duration;

use hz_ai::LocalPiiConfig;
use hz_core::passkey::{RelyingParty, RpConfigError};
use hz_storage::StorageConfig;

use crate::client_ip::{ClientIpPolicy, IpNet};
use crate::secrets::{decode_key32, decode_secret};

pub const DEFAULT_BIND: &str = "127.0.0.1:4646";
pub const DEFAULT_SETTINGS_PATH: &str = "./settings.toml";
pub const DEFAULT_SETTINGS_OVERRIDE_PATH: &str = "./.settings.override.json";
pub const DEFAULT_ASN_DATA_PATH: &str = "data/ip2asn-combined.tsv";
/// Minimum length of session secrets, peppers and production MCP tokens.
pub const MIN_SECRET_LEN: usize = 32;
/// PBKDF2 iterations of the staff passphrase digests a production server writes.
pub const PRODUCTION_PASSPHRASE_ITERATIONS: u32 = hz_core::staff::PRODUCTION_PASSPHRASE_ITERATIONS;
/// PBKDF2 iterations of a development server (cheap on purpose).
pub const DEVELOPMENT_PASSPHRASE_ITERATIONS: u32 =
    hz_core::staff::DEVELOPMENT_PASSPHRASE_ITERATIONS;
/// PBKDF2 iterations of [`ServerConfig::for_tests`] (cheaper still).
pub const TEST_PASSPHRASE_ITERATIONS: u32 = 1_000;
/// The retired shared staff passcode variables (ignored, warned about).
pub const RETIRED_PASSCODE_VARS: [&str; 2] = ["ADMIN_PASSCODE", "MODERATOR_PASSCODE"];
/// SSE heartbeat cadence (contract §5).
pub const SSE_HEARTBEAT: Duration = Duration::from_secs(15);
/// Concurrent event streams one credential (device session or staff token)
/// may hold open (contract §11); beyond → `429 RATE_LIMITED`.
pub const SSE_MAX_STREAMS_PER_CREDENTIAL: usize = 4;
/// `Retry-After` of a refused stream: a slot frees when another stream of the
/// caller ends, which a client cannot predict; one heartbeat period.
pub const SSE_RETRY_AFTER_SECS: u64 = SSE_HEARTBEAT.as_secs();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HzEnv {
    Development,
    Production,
}

impl HzEnv {
    /// `HZ_ENV` as the server reads it: unset or blank is development;
    /// `None` for an unknown value (a typo must not silently mean
    /// development).
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("" | "development" | "dev" | "test" | "local") => Some(HzEnv::Development),
            Some("production" | "prod") => Some(HzEnv::Production),
            Some(_) => None,
        }
    }

    pub const fn is_production(self) -> bool {
        matches!(self, HzEnv::Production)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            HzEnv::Development => "development",
            HzEnv::Production => "production",
        }
    }
}

/// Which request header carries the real client IP (contract §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIpMode {
    /// Right-most entry of the last `X-Forwarded-For` line, i.e. the peer the
    /// nearest proxy saw (default). Earlier entries are client-controlled.
    XForwardedFor,
    CfConnectingIp,
    XRealIp,
    /// Socket peer only.
    None,
}

impl ClientIpMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "x-forwarded-for" => Some(ClientIpMode::XForwardedFor),
            "cf-connecting-ip" => Some(ClientIpMode::CfConnectingIp),
            "x-real-ip" => Some(ClientIpMode::XRealIp),
            "none" => Some(ClientIpMode::None),
            _ => None,
        }
    }

    /// The trusted header, if any.
    pub const fn header(self) -> Option<&'static str> {
        match self {
            ClientIpMode::XForwardedFor => Some("x-forwarded-for"),
            ClientIpMode::CfConnectingIp => Some("cf-connecting-ip"),
            ClientIpMode::XRealIp => Some("x-real-ip"),
            ClientIpMode::None => None,
        }
    }
}

/// Secret bytes with a redacted `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Legal but weak configuration choices, logged at startup (operator-facing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigWarning {
    /// `HZ_SESSION_SECRET` unset (development only): staff are logged out on
    /// restart, and unused enrollment words do not survive it (the
    /// development accounts' words are stored again at every start);
    /// passkeys do.
    EphemeralSessionSecret,
    /// `HZ_SESSION_SECRET` shorter than [`MIN_SECRET_LEN`] (development only).
    ShortSessionSecret,
    /// `ADMIN_PASSCODE` / `MODERATOR_PASSCODE` are still set: retired and ignored.
    RetiredStaffPasscode,
    /// `HZ_COOKIE_SECURE` off in production.
    InsecureCookiesInProduction,
    /// `HZ_MCP_ALLOW_LOOPBACK=true` in production.
    McpLoopbackInProduction,
    /// No `HZ_SETTINGS_ENCRYPTION_KEY`: an admin-entered AI key lives in memory only.
    NoSettingsEncryptionKey,
    /// No `HZ_MIGRATION_CODE_PEPPER` (development): a local pepper file is used.
    DevelopmentPepper,
    /// A client-IP header is trusted but no `HZ_CLIENT_PORT_HEADER`
    /// (production): proxied clients' source ports are not recorded.
    NoClientPortHeader,
    /// A client-IP header is trusted but `HZ_SERVER_IP_HEADER` or
    /// `HZ_SERVER_PORT_HEADER` is not set (production): the address and port
    /// proxied requests arrived at are not recorded.
    NoServerAddressHeaders,
    /// A client-IP header on a non-loopback bind while `HZ_TRUSTED_PROXIES`
    /// trusts only this machine: a proxy on another host or in another
    /// container is ignored, so every client looks like the proxy.
    ProxyTrustedOnThisMachineOnly,
    /// No origin seal keys (development): origin records are stored as `NO_KEY`.
    NoSealKeys,
    /// `HZ_PENDING_TEXT_KEY` unset while `HZ_AI_PII_ENABLED=true` (development
    /// only): an ephemeral key is used, so rows waiting for local PII masking
    /// cannot be drained after a restart.
    NoPendingTextKey,
}

impl ConfigWarning {
    /// Every warning (for tests and documentation).
    pub const ALL: [ConfigWarning; 12] = [
        ConfigWarning::EphemeralSessionSecret,
        ConfigWarning::ShortSessionSecret,
        ConfigWarning::RetiredStaffPasscode,
        ConfigWarning::InsecureCookiesInProduction,
        ConfigWarning::McpLoopbackInProduction,
        ConfigWarning::NoSettingsEncryptionKey,
        ConfigWarning::DevelopmentPepper,
        ConfigWarning::NoClientPortHeader,
        ConfigWarning::NoServerAddressHeaders,
        ConfigWarning::ProxyTrustedOnThisMachineOnly,
        ConfigWarning::NoSealKeys,
        ConfigWarning::NoPendingTextKey,
    ];

    /// Stable machine-readable code (`hz-server config check --json`).
    pub const fn code(self) -> &'static str {
        match self {
            ConfigWarning::EphemeralSessionSecret => "EPHEMERAL_SESSION_SECRET",
            ConfigWarning::ShortSessionSecret => "SHORT_SESSION_SECRET",
            ConfigWarning::RetiredStaffPasscode => "RETIRED_STAFF_PASSCODE",
            ConfigWarning::InsecureCookiesInProduction => "INSECURE_COOKIES_IN_PRODUCTION",
            ConfigWarning::McpLoopbackInProduction => "MCP_LOOPBACK_IN_PRODUCTION",
            ConfigWarning::NoSettingsEncryptionKey => "NO_SETTINGS_ENCRYPTION_KEY",
            ConfigWarning::DevelopmentPepper => "DEVELOPMENT_PEPPER",
            ConfigWarning::NoClientPortHeader => "NO_CLIENT_PORT_HEADER",
            ConfigWarning::NoServerAddressHeaders => "NO_SERVER_ADDRESS_HEADERS",
            ConfigWarning::ProxyTrustedOnThisMachineOnly => "PROXY_TRUSTED_ON_THIS_MACHINE_ONLY",
            ConfigWarning::NoSealKeys => "NO_SEAL_KEYS",
            ConfigWarning::NoPendingTextKey => "NO_PENDING_TEXT_KEY",
        }
    }

    /// The variable the warning is about (what the settings page marks).
    pub const fn variable(self) -> &'static str {
        match self {
            ConfigWarning::EphemeralSessionSecret | ConfigWarning::ShortSessionSecret => {
                "HZ_SESSION_SECRET"
            }
            ConfigWarning::RetiredStaffPasscode => "ADMIN_PASSCODE",
            ConfigWarning::InsecureCookiesInProduction => "HZ_COOKIE_SECURE",
            ConfigWarning::McpLoopbackInProduction => "HZ_MCP_ALLOW_LOOPBACK",
            ConfigWarning::NoSettingsEncryptionKey => "HZ_SETTINGS_ENCRYPTION_KEY",
            ConfigWarning::DevelopmentPepper => "HZ_MIGRATION_CODE_PEPPER",
            ConfigWarning::NoClientPortHeader => "HZ_CLIENT_PORT_HEADER",
            ConfigWarning::NoServerAddressHeaders => "HZ_SERVER_IP_HEADER",
            ConfigWarning::ProxyTrustedOnThisMachineOnly => "HZ_TRUSTED_PROXIES",
            ConfigWarning::NoSealKeys => "HZ_SEAL_SIGNING_KEY",
            ConfigWarning::NoPendingTextKey => "HZ_PENDING_TEXT_KEY",
        }
    }

    /// English operator log line (never shown to end users).
    pub const fn message(self) -> &'static str {
        match self {
            ConfigWarning::EphemeralSessionSecret => {
                "HZ_SESSION_SECRET is not set: an ephemeral key is used, so staff sessions end on restart and unused enrollment words of every staff account but the development ones stop working then; passkeys keep working (refused in production)"
            }
            ConfigWarning::ShortSessionSecret => {
                "HZ_SESSION_SECRET is shorter than 32 bytes (refused in production)"
            }
            ConfigWarning::RetiredStaffPasscode => {
                "ADMIN_PASSCODE / MODERATOR_PASSCODE are retired and ignored: staff log in with personal accounts (hz-server staff add)"
            }
            ConfigWarning::InsecureCookiesInProduction => {
                "HZ_COOKIE_SECURE is off in production: cookies are Secure only on https requests"
            }
            ConfigWarning::McpLoopbackInProduction => {
                "HZ_MCP_ALLOW_LOOPBACK is on in production: loopback peers reach MCP without a token"
            }
            ConfigWarning::NoSettingsEncryptionKey => {
                "HZ_SETTINGS_ENCRYPTION_KEY is not set: an AI API key entered by an admin is kept in memory only"
            }
            ConfigWarning::DevelopmentPepper => {
                "HZ_MIGRATION_CODE_PEPPER is not set: using a generated development pepper file next to the database"
            }
            ConfigWarning::NoClientPortHeader => {
                "HZ_CLIENT_PORT_HEADER is not set: the source ports of clients behind the proxy are not recorded in their sealed origins; set it to x-hz-client-port only if the proxy overwrites that header (deploy/windows/Caddyfile.example does)"
            }
            ConfigWarning::NoServerAddressHeaders => {
                "HZ_SERVER_IP_HEADER and HZ_SERVER_PORT_HEADER are not both set: the address and port that requests behind the proxy arrived at are not recorded in their sealed origins; set them to x-hz-server-ip and x-hz-server-port only if the proxy overwrites those headers (deploy/windows/Caddyfile.example does)"
            }
            ConfigWarning::ProxyTrustedOnThisMachineOnly => {
                "HZ_CLIENT_IP_HEADER is set and HZ_BIND is not loopback, but HZ_TRUSTED_PROXIES trusts only this machine: a proxy on another host or in another container is ignored and every client looks like the proxy; list its address in HZ_TRUSTED_PROXIES"
            }
            ConfigWarning::NoSealKeys => {
                "HZ_SEAL_SIGNING_KEY and HZ_SEAL_PUBLIC_KEYS are not set: origin records are stored as NO_KEY (refused in production)"
            }
            ConfigWarning::NoPendingTextKey => {
                "HZ_PENDING_TEXT_KEY is not set while HZ_AI_PII_ENABLED=true: an ephemeral key is used, so rows waiting for local PII masking cannot be drained after a restart (refused in production)"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid configuration {key}: {reason}")]
pub struct ConfigError {
    pub key: &'static str,
    pub reason: &'static str,
}

impl ConfigError {
    const fn new(key: &'static str, reason: &'static str) -> Self {
        Self { key, reason }
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub env: HzEnv,
    pub server_id: Option<String>,
    pub session_secret: Option<Secret>,
    pub migration_code_pepper: Option<Secret>,
    /// Exactly 32 bytes when present.
    pub settings_encryption_key: Option<Secret>,
    /// Exactly 32 bytes when present (`HZ_PENDING_TEXT_KEY`, AES-256-GCM for
    /// `pending_text` while local PII masking is temporarily unavailable).
    pub pending_text_key: Option<Secret>,
    pub cookie_secure: bool,
    /// Normalized `scheme://host[:port]` origins (lowercase, no trailing slash).
    pub cors_origins: Vec<String>,
    /// Client address and port policy (`HZ_CLIENT_IP_HEADER`,
    /// `HZ_CLIENT_PORT_HEADER`, `HZ_SERVER_IP_HEADER`,
    /// `HZ_SERVER_PORT_HEADER`, `HZ_TRUSTED_PROXIES`).
    pub client_ip: ClientIpPolicy,
    pub mcp_token: Option<Secret>,
    pub mcp_allow_loopback: bool,
    pub settings_path: Option<PathBuf>,
    pub settings_override_path: Option<PathBuf>,
    /// PBKDF2 iterations of new staff passphrase digests (production
    /// [`PRODUCTION_PASSPHRASE_ITERATIONS`], development
    /// [`DEVELOPMENT_PASSPHRASE_ITERATIONS`]; tests lower it). A digest
    /// stored at another count is re-stored at this one on a successful
    /// sign-in.
    pub staff_passphrase_iterations: NonZeroU32,
    pub storage: StorageConfig,
    pub sse_heartbeat: Duration,
    pub allow_seed: bool,
    /// `HZ_SEAL_SIGNING_KEY`: set exactly when `seal_public_keys` is non-empty.
    pub seal_signing_key: Option<PathBuf>,
    /// `HZ_SEAL_PUBLIC_KEYS`: zero, one or two key files.
    pub seal_public_keys: Vec<PathBuf>,
    /// `HZ_ASN_DATA_PATH`: offline iptoasn 5-column TSV path (`data/ip2asn-combined.tsv` by default).
    pub asn_data_path: PathBuf,
    /// The passkey relying party (`HZ_WEBAUTHN_RP_ID`, `HZ_WEBAUTHN_ORIGINS`):
    /// required in production; a development server uses `localhost` with
    /// any localhost origin.
    pub webauthn: RelyingParty,
    /// Stage 1 local PII masking (`HZ_AI_PII_*`); loopback-only in production.
    pub local_pii: LocalPiiConfig,
    pub warnings: Vec<ConfigWarning>,
}

impl ServerConfig {
    /// Reads the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Parses the configuration from `get` (tests pass a map lookup).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let value = |key: &str| {
            get(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let mut warnings = Vec::new();

        let env = HzEnv::parse(value("HZ_ENV").as_deref()).ok_or(ConfigError::new(
            "HZ_ENV",
            "expected development or production",
        ))?;
        let production = env.is_production();

        let bind = value("HZ_BIND")
            .unwrap_or_else(|| DEFAULT_BIND.to_owned())
            .parse::<SocketAddr>()
            .map_err(|_| ConfigError::new("HZ_BIND", "expected host:port"))?;

        let server_id = match value("HZ_SERVER_ID") {
            Some(id) if is_valid_server_id(&id) => Some(id),
            Some(_) => return Err(ConfigError::new("HZ_SERVER_ID", "expected [a-z0-9-]{1,64}")),
            None => None,
        };

        let session_secret = value("HZ_SESSION_SECRET").map(|v| Secret::new(decode_secret(&v)));
        match &session_secret {
            // Staff tokens, the key of the enrollment word digests and the
            // passkey challenge key derive from it: an ephemeral key would
            // sign everyone out and void unused enrollment words on each
            // restart.
            None if production => {
                return Err(ConfigError::new(
                    "HZ_SESSION_SECRET",
                    "required in production (at least 32 bytes)",
                ));
            }
            None => warnings.push(ConfigWarning::EphemeralSessionSecret),
            Some(s) if s.len() < MIN_SECRET_LEN => {
                if production {
                    return Err(ConfigError::new(
                        "HZ_SESSION_SECRET",
                        "must be at least 32 bytes",
                    ));
                }
                warnings.push(ConfigWarning::ShortSessionSecret);
            }
            Some(_) => {}
        }

        let migration_code_pepper = match value("HZ_MIGRATION_CODE_PEPPER") {
            Some(raw) => {
                let bytes = decode_secret(&raw);
                if bytes.len() < MIN_SECRET_LEN {
                    return Err(ConfigError::new(
                        "HZ_MIGRATION_CODE_PEPPER",
                        "must be at least 32 bytes",
                    ));
                }
                Some(Secret::new(bytes))
            }
            None if production => {
                return Err(ConfigError::new(
                    "HZ_MIGRATION_CODE_PEPPER",
                    "required in production",
                ));
            }
            None => {
                warnings.push(ConfigWarning::DevelopmentPepper);
                None
            }
        };

        let settings_encryption_key = match value("HZ_SETTINGS_ENCRYPTION_KEY") {
            Some(raw) => Some(Secret::new(decode_key32(&raw).ok_or(ConfigError::new(
                "HZ_SETTINGS_ENCRYPTION_KEY",
                "expected 32 bytes, base64",
            ))?)),
            None => {
                warnings.push(ConfigWarning::NoSettingsEncryptionKey);
                None
            }
        };

        let pending_text_key = match value("HZ_PENDING_TEXT_KEY") {
            Some(raw) => Some(Secret::new(decode_key32(&raw).ok_or(ConfigError::new(
                "HZ_PENDING_TEXT_KEY",
                "expected 32 bytes, base64",
            ))?)),
            None => None,
        };

        let cookie_secure = parse_bool(value("HZ_COOKIE_SECURE"), false).ok_or(
            ConfigError::new("HZ_COOKIE_SECURE", "expected true or false"),
        )?;
        if production && !cookie_secure {
            warnings.push(ConfigWarning::InsecureCookiesInProduction);
        }

        let cors_origins = match value("HZ_CORS_ORIGINS") {
            Some(list) => parse_origins(&list)?,
            None => Vec::new(),
        };

        let client_ip_mode = match value("HZ_CLIENT_IP_HEADER") {
            Some(v) => ClientIpMode::parse(&v).ok_or(ConfigError::new(
                "HZ_CLIENT_IP_HEADER",
                "expected x-forwarded-for, cf-connecting-ip, x-real-ip or none",
            ))?,
            None => ClientIpMode::XForwardedFor,
        };
        // Opt-in: a port header is safe only behind a proxy that overwrites
        // it (the shipped Caddyfile does); most proxies pass it through.
        let port_header_raw = value("HZ_CLIENT_PORT_HEADER").map(|v| v.to_ascii_lowercase());
        let client_port_header = match port_header_raw.as_deref() {
            None | Some("none") => None,
            // Read only together with a proxy's client address.
            Some(_) if client_ip_mode == ClientIpMode::None => None,
            Some("x-forwarded-port") => {
                return Err(ConfigError::new(
                    "HZ_CLIENT_PORT_HEADER",
                    "X-Forwarded-Port is the proxy's listening port, not the client's (use x-hz-client-port)",
                ));
            }
            Some(name) if !is_valid_header_name(name) => {
                return Err(ConfigError::new(
                    "HZ_CLIENT_PORT_HEADER",
                    "expected a header name ([a-z0-9-]{1,64}) or none",
                ));
            }
            Some(name) if client_ip_mode.header() == Some(name) => {
                return Err(ConfigError::new(
                    "HZ_CLIENT_PORT_HEADER",
                    "must differ from HZ_CLIENT_IP_HEADER",
                ));
            }
            Some(name) => Some(name.to_owned()),
        };
        if production && client_ip_mode != ClientIpMode::None && client_port_header.is_none() {
            warnings.push(ConfigWarning::NoClientPortHeader);
        }
        // Where the proxy accepted the client (the public listener): opt-in
        // like the port header, and read only with a proxy's client address.
        let server_header = |key: &'static str| -> Result<Option<String>, ConfigError> {
            let raw = value(key).map(|v| v.to_ascii_lowercase());
            match raw.as_deref() {
                None | Some("none") => Ok(None),
                Some(_) if client_ip_mode == ClientIpMode::None => Ok(None),
                Some(name) if !is_valid_header_name(name) => Err(ConfigError::new(
                    key,
                    "expected a header name ([a-z0-9-]{1,64}) or none",
                )),
                Some(name)
                    if client_ip_mode.header() == Some(name)
                        || client_port_header.as_deref() == Some(name) =>
                {
                    Err(ConfigError::new(
                        key,
                        "must differ from HZ_CLIENT_IP_HEADER and HZ_CLIENT_PORT_HEADER",
                    ))
                }
                Some(name) => Ok(Some(name.to_owned())),
            }
        };
        let server_ip_header = server_header("HZ_SERVER_IP_HEADER")?;
        let server_port_header = server_header("HZ_SERVER_PORT_HEADER")?;
        if server_ip_header.is_some() && server_ip_header == server_port_header {
            return Err(ConfigError::new(
                "HZ_SERVER_PORT_HEADER",
                "must differ from HZ_SERVER_IP_HEADER",
            ));
        }
        if production
            && client_ip_mode != ClientIpMode::None
            && (server_ip_header.is_none() || server_port_header.is_none())
        {
            warnings.push(ConfigWarning::NoServerAddressHeaders);
        }
        let mut seen_headers: Vec<String> = Vec::new();
        if let Some(ip_hdr) = client_ip_mode.header() {
            seen_headers.push(ip_hdr.to_owned());
        }
        for existing in [&client_port_header, &server_ip_header, &server_port_header]
            .into_iter()
            .flatten()
        {
            seen_headers.push(existing.clone());
        }
        let mut connection_header = |key: &'static str| -> Result<Option<String>, ConfigError> {
            let raw = value(key).map(|v| v.to_ascii_lowercase());
            match raw.as_deref() {
                None | Some("none") => Ok(None),
                Some(_) if client_ip_mode == ClientIpMode::None => Ok(None),
                Some(name) if !is_valid_header_name(name) => Err(ConfigError::new(
                    key,
                    "expected a header name ([a-z0-9-]{1,64}) or none",
                )),
                Some(name) if seen_headers.iter().any(|h| h == name) => Err(ConfigError::new(
                    key,
                    "must differ from the other configured proxy headers",
                )),
                Some(name) => {
                    seen_headers.push(name.to_owned());
                    Ok(Some(name.to_owned()))
                }
            }
        };
        let http_proto_header = connection_header("HZ_HTTP_PROTO_HEADER")?;
        let tls_version_header = connection_header("HZ_TLS_VERSION_HEADER")?;
        let tls_cipher_header = connection_header("HZ_TLS_CIPHER_HEADER")?;
        let tls_ech_header = connection_header("HZ_TLS_ECH_HEADER")?;
        let tls_group_header = connection_header("HZ_TLS_GROUP_HEADER")?;
        let trusted_raw = value("HZ_TRUSTED_PROXIES");
        if trusted_raw.is_none() && client_ip_mode != ClientIpMode::None && !bind.ip().is_loopback()
        {
            warnings.push(ConfigWarning::ProxyTrustedOnThisMachineOnly);
        }
        let trusted_proxies = match trusted_raw {
            None => IpNet::loopback(),
            Some(list) => {
                let mut nets = Vec::new();
                for entry in list.split(',').map(str::trim).filter(|e| !e.is_empty()) {
                    nets.push(entry.parse::<IpNet>().map_err(|_| {
                        ConfigError::new(
                            "HZ_TRUSTED_PROXIES",
                            "expected a comma list of IP addresses or address/prefix ranges",
                        )
                    })?);
                }
                if nets.is_empty() {
                    return Err(ConfigError::new(
                        "HZ_TRUSTED_PROXIES",
                        "expected at least one address (unset it to trust this machine only)",
                    ));
                }
                nets
            }
        };
        if production && trusted_proxies.iter().any(|net| net.prefix() == 0) {
            return Err(ConfigError::new(
                "HZ_TRUSTED_PROXIES",
                "a /0 range trusts every peer, so any client could forge its address; list the proxy's addresses",
            ));
        }
        let client_ip = ClientIpPolicy {
            mode: client_ip_mode,
            port_header: client_port_header,
            server_ip_header,
            server_port_header,
            http_proto_header,
            tls_version_header,
            tls_cipher_header,
            tls_ech_header,
            tls_group_header,
            trusted_proxies,
        };

        let mcp_token = value("HZ_MCP_TOKEN").map(|v| Secret::new(v.into_bytes()));
        if production && mcp_token.as_ref().is_some_and(|t| t.len() < MIN_SECRET_LEN) {
            return Err(ConfigError::new(
                "HZ_MCP_TOKEN",
                "must be at least 32 characters in production",
            ));
        }
        let loopback_raw = value("HZ_MCP_ALLOW_LOOPBACK").or_else(|| value("HZ_MCP_ALLOW_LOCAL"));
        let mcp_allow_loopback = parse_bool(loopback_raw, !production).ok_or(ConfigError::new(
            "HZ_MCP_ALLOW_LOOPBACK",
            "expected true or false",
        ))?;
        if production && mcp_allow_loopback {
            warnings.push(ConfigWarning::McpLoopbackInProduction);
        }

        let settings_path = Some(PathBuf::from(
            value("HZ_SETTINGS_PATH").unwrap_or_else(|| DEFAULT_SETTINGS_PATH.to_owned()),
        ));
        let settings_override_path = Some(PathBuf::from(
            value("HZ_SETTINGS_OVERRIDE_PATH")
                .unwrap_or_else(|| DEFAULT_SETTINGS_OVERRIDE_PATH.to_owned()),
        ));
        let asn_data_path = PathBuf::from(
            value("HZ_ASN_DATA_PATH").unwrap_or_else(|| DEFAULT_ASN_DATA_PATH.to_owned()),
        );

        // The shared passcodes are retired: personal accounts replaced them.
        // A leftover variable (even an empty one) is ignored and reported, so
        // the operator deletes the secret from the environment file.
        if RETIRED_PASSCODE_VARS.iter().any(|key| get(key).is_some()) {
            warnings.push(ConfigWarning::RetiredStaffPasscode);
        }
        let staff_passphrase_iterations = NonZeroU32::new(if production {
            PRODUCTION_PASSPHRASE_ITERATIONS
        } else {
            DEVELOPMENT_PASSPHRASE_ITERATIONS
        })
        .expect("passphrase iterations are non-zero");

        let allow_seed = parse_bool(value("HZ_ALLOW_SEED"), false)
            .ok_or(ConfigError::new("HZ_ALLOW_SEED", "expected true or false"))?;

        // Paths only: the key files are read and checked at start-up
        // (`serve::build_state`). `;` separates, since Windows paths hold `:`.
        let (seal_signing_key, seal_public_keys) = seal_key_paths(&get);
        if seal_public_keys.len() > hz_seal::MAX_KEYS {
            return Err(ConfigError::new(
                "HZ_SEAL_PUBLIC_KEYS",
                "expected one or two key files separated by ;",
            ));
        }
        match (seal_signing_key.is_some(), !seal_public_keys.is_empty()) {
            (true, true) => {}
            (true, false) => {
                return Err(ConfigError::new(
                    "HZ_SEAL_PUBLIC_KEYS",
                    "required with HZ_SEAL_SIGNING_KEY",
                ));
            }
            (false, true) => {
                return Err(ConfigError::new(
                    "HZ_SEAL_SIGNING_KEY",
                    "required with HZ_SEAL_PUBLIC_KEYS",
                ));
            }
            (false, false) if production => {
                return Err(ConfigError::new(
                    "HZ_SEAL_SIGNING_KEY",
                    "required in production, with HZ_SEAL_PUBLIC_KEYS",
                ));
            }
            (false, false) => warnings.push(ConfigWarning::NoSealKeys),
        }

        // The passkey relying party: every passkey is bound to its id, so it
        // is a deployment setting, never a live one.
        let webauthn = RelyingParty::from_env(
            value("HZ_WEBAUTHN_RP_ID").as_deref(),
            value("HZ_WEBAUTHN_ORIGINS").as_deref(),
            production,
        )
        .map_err(webauthn_error)?;

        let storage = StorageConfig::from_lookup(&get).map_err(|e| match e {
            hz_storage::StorageError::Validation { field, .. } if field == "DATABASE_URL" => {
                ConfigError::new("DATABASE_URL", "required for HZ_DB_ENGINE=postgres")
            }
            _ => ConfigError::new("HZ_DB_ENGINE", "expected embedded or postgres"),
        })?;

        parse_bool(value("HZ_AI_PII_ENABLED"), false).ok_or(ConfigError::new(
            "HZ_AI_PII_ENABLED",
            "expected true or false",
        ))?;
        parse_bool(value("HZ_AI_PII_REQUIRED"), false).ok_or(ConfigError::new(
            "HZ_AI_PII_REQUIRED",
            "expected true or false",
        ))?;
        if let Some(raw) = value("HZ_AI_PII_TIMEOUT_MS")
            && raw.parse::<u64>().is_err()
        {
            return Err(ConfigError::new(
                "HZ_AI_PII_TIMEOUT_MS",
                "expected a positive integer (milliseconds)",
            ));
        }
        if let Some(raw) = value("HZ_AI_PII_MAX_CONCURRENCY")
            && raw.parse::<usize>().is_err()
        {
            return Err(ConfigError::new(
                "HZ_AI_PII_MAX_CONCURRENCY",
                "expected a positive integer",
            ));
        }
        let local_pii = LocalPiiConfig::from_lookup(&get);
        local_pii.validate(production).map_err(|reason| {
            if reason.contains("credentials") {
                ConfigError::new(
                    "HZ_AI_PII_BASE_URL",
                    "must not carry credentials; use HZ_AI_PII_API_KEY",
                )
            } else if reason.contains("loopback") {
                ConfigError::new(
                    "HZ_AI_PII_BASE_URL",
                    "must point to a loopback address (127.0.0.1, ::1, or localhost) in production",
                )
            } else {
                ConfigError::new(
                    "HZ_AI_PII_BASE_URL",
                    "expected an http:// or https:// URL with a host",
                )
            }
        })?;

        if local_pii.enabled && pending_text_key.is_none() {
            if production {
                return Err(ConfigError::new(
                    "HZ_PENDING_TEXT_KEY",
                    "required in production when HZ_AI_PII_ENABLED=true (32 bytes, base64)",
                ));
            }
            warnings.push(ConfigWarning::NoPendingTextKey);
        }

        Ok(Self {
            bind,
            env,
            server_id,
            session_secret,
            migration_code_pepper,
            settings_encryption_key,
            pending_text_key,
            cookie_secure,
            cors_origins,
            client_ip,
            mcp_token,
            mcp_allow_loopback,
            settings_path,
            settings_override_path,
            staff_passphrase_iterations,
            storage,
            sse_heartbeat: SSE_HEARTBEAT,
            allow_seed,
            seal_signing_key,
            seal_public_keys,
            asn_data_path,
            webauthn,
            local_pii,
            warnings,
        })
    }

    /// A development configuration over `storage` with no files, a fixed
    /// session secret and cheap passphrase digests (tests and tools).
    pub fn for_tests(storage: StorageConfig) -> Self {
        let mut config = Self::from_lookup(|key| match key {
            "HZ_MIGRATION_CODE_PEPPER" => Some("46hz-test-only-migration-code-pepper-0001".into()),
            "HZ_SESSION_SECRET" => Some("46hz-test-only-session-secret-000000001".into()),
            _ => None,
        })
        .expect("test configuration is valid");
        config.storage = storage;
        config.settings_path = None;
        config.settings_override_path = None;
        config.asn_data_path = PathBuf::new();
        config.staff_passphrase_iterations =
            NonZeroU32::new(TEST_PASSPHRASE_ITERATIONS).expect("non-zero");
        config.warnings.clear();
        config
    }
}

/// The variable and the operator reason of a refused relying party (the
/// value itself is not repeated: the check output is recorded).
fn webauthn_error(error: RpConfigError) -> ConfigError {
    const RP_ID: &str = "HZ_WEBAUTHN_RP_ID";
    const ORIGINS: &str = "HZ_WEBAUTHN_ORIGINS";
    match error {
        RpConfigError::MissingRpId => ConfigError::new(
            RP_ID,
            "required in production: the domain staff open the console at (e.g. zetin.46hz.kr)",
        ),
        RpConfigError::MissingOrigins => ConfigError::new(
            ORIGINS,
            "required in production, or with a relying party id other than localhost: the comma-separated origins of the staff console (e.g. https://zetin.46hz.kr)",
        ),
        RpConfigError::InvalidRpId(_) => ConfigError::new(
            RP_ID,
            "expected a domain name without scheme, port or path (not an IP address; production needs a name with a dot)",
        ),
        RpConfigError::LocalhostRpId => {
            ConfigError::new(RP_ID, "localhost is refused in production")
        }
        RpConfigError::InvalidOrigin(_) => ConfigError::new(
            ORIGINS,
            "expected comma-separated scheme://host[:port] origins (no path)",
        ),
        RpConfigError::InsecureOrigin(_) => {
            ConfigError::new(ORIGINS, "every origin must use https in production")
        }
        RpConfigError::LocalhostOrigin(_) => {
            ConfigError::new(ORIGINS, "localhost origins are refused in production")
        }
        RpConfigError::ForeignOrigin(..) => ConfigError::new(
            ORIGINS,
            "every origin must be on HZ_WEBAUTHN_RP_ID itself or a name below it",
        ),
    }
}

/// `HZ_SEAL_SIGNING_KEY` and the `;`-separated `HZ_SEAL_PUBLIC_KEYS`, as
/// paths (blank entries dropped). Shared with `hz-server seal status`, which
/// reports on the keys even when the rest of the configuration is invalid.
pub fn seal_key_paths(get: impl Fn(&str) -> Option<String>) -> (Option<PathBuf>, Vec<PathBuf>) {
    let value = |key: &str| {
        get(key)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let signing_key = value("HZ_SEAL_SIGNING_KEY").map(PathBuf::from);
    let public_keys = value("HZ_SEAL_PUBLIC_KEYS")
        .map(|list| {
            list.split(';')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    (signing_key, public_keys)
}

/// A lowercase HTTP header name: `[a-z0-9-]{1,64}`, not starting with `-`.
fn is_valid_header_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `[a-z0-9-]{1,64}` (same rule as the indexer's server ids).
pub fn is_valid_server_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse_bool(raw: Option<String>, default: bool) -> Option<bool> {
    match raw.map(|v| v.to_ascii_lowercase()).as_deref() {
        None => Some(default),
        Some("1" | "true" | "yes" | "on") => Some(true),
        Some("0" | "false" | "no" | "off") => Some(false),
        Some(_) => None,
    }
}

/// Validates and normalizes a comma list of `http(s)://host[:port]` origins.
fn parse_origins(list: &str) -> Result<Vec<String>, ConfigError> {
    let invalid = ConfigError::new(
        "HZ_CORS_ORIGINS",
        "expected comma-separated http(s) origins",
    );
    let mut origins = Vec::new();
    for raw in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = raw.trim_end_matches('/').to_ascii_lowercase();
        let rest = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"))
            .ok_or(invalid.clone())?;
        if rest.is_empty()
            || rest.contains(['/', '?', '#', '@', '*', ' '])
            || !rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
        {
            return Err(invalid);
        }
        if !origins.contains(&lower) {
            origins.push(lower);
        }
    }
    Ok(origins)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |key| owned.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    const PEPPER: &str = "0123456789abcdef0123456789abcdef-pepper";
    /// Seal key paths (only parsed here; the files are read at start-up).
    const SIGNER: (&str, &str) = ("HZ_SEAL_SIGNING_KEY", r"keys\seal-signer.asc");
    const RECIPIENTS: (&str, &str) = ("HZ_SEAL_PUBLIC_KEYS", r"keys\representative.asc");
    /// The passkey relying party a production server needs.
    const RP_ID: (&str, &str) = ("HZ_WEBAUTHN_RP_ID", "zetin.46hz.kr");
    const RP_ORIGINS: (&str, &str) = ("HZ_WEBAUTHN_ORIGINS", "https://zetin.46hz.kr");
    const SECRET: (&str, &str) = (
        "HZ_SESSION_SECRET",
        "0123456789abcdef0123456789abcdef-secret",
    );

    #[test]
    fn seal_keys_come_in_pairs_and_are_required_in_production() {
        let dev = ServerConfig::from_lookup(lookup(&[])).unwrap();
        assert!(dev.seal_signing_key.is_none() && dev.seal_public_keys.is_empty());
        assert!(dev.warnings.contains(&ConfigWarning::NoSealKeys));

        let both = ServerConfig::from_lookup(lookup(&[
            SIGNER,
            (
                "HZ_SEAL_PUBLIC_KEYS",
                r" C:\46hz\keys\a.asc ; D:\backup\b.asc ;",
            ),
        ]))
        .unwrap();
        assert_eq!(
            both.seal_signing_key,
            Some(PathBuf::from(r"keys\seal-signer.asc"))
        );
        assert_eq!(
            both.seal_public_keys,
            vec![
                PathBuf::from(r"C:\46hz\keys\a.asc"),
                PathBuf::from(r"D:\backup\b.asc")
            ],
            "`;` separates, drive letters stay whole"
        );
        assert!(!both.warnings.contains(&ConfigWarning::NoSealKeys));

        let only_signer = ServerConfig::from_lookup(lookup(&[SIGNER])).unwrap_err();
        assert_eq!(only_signer.key, "HZ_SEAL_PUBLIC_KEYS");
        let only_keys = ServerConfig::from_lookup(lookup(&[RECIPIENTS])).unwrap_err();
        assert_eq!(only_keys.key, "HZ_SEAL_SIGNING_KEY");
        let three = ServerConfig::from_lookup(lookup(&[
            SIGNER,
            ("HZ_SEAL_PUBLIC_KEYS", "a.asc;b.asc;c.asc"),
        ]))
        .unwrap_err();
        assert_eq!(three.key, "HZ_SEAL_PUBLIC_KEYS");

        let production = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SECRET,
        ]))
        .unwrap_err();
        assert_eq!(production.key, "HZ_SEAL_SIGNING_KEY");
        let production = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SECRET,
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
        ]))
        .unwrap();
        assert!(!production.warnings.contains(&ConfigWarning::NoSealKeys));
    }

    #[test]
    fn development_defaults() {
        let c = ServerConfig::from_lookup(lookup(&[])).unwrap();
        assert_eq!(c.bind.to_string(), DEFAULT_BIND);
        assert_eq!(c.env, HzEnv::Development);
        assert_eq!(
            c.client_ip,
            ClientIpPolicy {
                mode: ClientIpMode::XForwardedFor,
                port_header: None,
                server_ip_header: None,
                server_port_header: None,
                http_proto_header: None,
                tls_version_header: None,
                tls_cipher_header: None,
                tls_ech_header: None,
                tls_group_header: None,
                trusted_proxies: IpNet::loopback(),
            },
            "headers only from this machine's proxy; the port, server and connection headers are opt-in"
        );
        assert!(!c.warnings.contains(&ConfigWarning::NoClientPortHeader));
        assert!(!c.warnings.contains(&ConfigWarning::NoServerAddressHeaders));
        assert!(
            !c.warnings
                .contains(&ConfigWarning::ProxyTrustedOnThisMachineOnly)
        );
        assert!(c.mcp_allow_loopback);
        assert!(!c.cookie_secure);
        assert_eq!(
            c.staff_passphrase_iterations.get(),
            DEVELOPMENT_PASSPHRASE_ITERATIONS
        );
        assert!(!c.warnings.contains(&ConfigWarning::RetiredStaffPasscode));
        assert_eq!(
            c.storage,
            StorageConfig::embedded(hz_storage::config::DEFAULT_DATABASE_PATH)
        );
        assert_eq!(c.settings_path, Some(PathBuf::from(DEFAULT_SETTINGS_PATH)));
        assert!(c.warnings.contains(&ConfigWarning::EphemeralSessionSecret));
        assert!(c.warnings.contains(&ConfigWarning::DevelopmentPepper));
        assert!(c.warnings.contains(&ConfigWarning::NoSealKeys));
        assert_eq!(c.sse_heartbeat, Duration::from_secs(15));
        assert!(c.server_id.is_none());
    }

    #[test]
    fn production_requires_a_session_secret_a_pepper_and_long_secrets() {
        // Staff tokens, enrollment word digests and passkey challenges depend on it.
        let err = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
        ]))
        .unwrap_err();
        assert_eq!(err.key, "HZ_SESSION_SECRET");
        let err =
            ServerConfig::from_lookup(lookup(&[("HZ_ENV", "production"), SECRET])).unwrap_err();
        assert_eq!(err.key, "HZ_MIGRATION_CODE_PEPPER");
        let short = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            SECRET,
            ("HZ_MIGRATION_CODE_PEPPER", "too-short"),
        ]))
        .unwrap_err();
        assert_eq!(short.key, "HZ_MIGRATION_CODE_PEPPER");
        let secret = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            ("HZ_SESSION_SECRET", "short"),
        ]))
        .unwrap_err();
        assert_eq!(secret.key, "HZ_SESSION_SECRET");
        let mcp = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SECRET,
            ("HZ_MCP_TOKEN", "short"),
        ]))
        .unwrap_err();
        assert_eq!(mcp.key, "HZ_MCP_TOKEN");
        // Development accepts a short or missing secret with a warning.
        let dev = ServerConfig::from_lookup(lookup(&[("HZ_SESSION_SECRET", "short")])).unwrap();
        assert!(dev.warnings.contains(&ConfigWarning::ShortSessionSecret));
        let dev = ServerConfig::from_lookup(lookup(&[])).unwrap();
        assert!(
            dev.warnings
                .contains(&ConfigWarning::EphemeralSessionSecret)
        );
    }

    #[test]
    fn production_hardening_defaults() {
        let c = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SECRET,
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
        ]))
        .unwrap();
        assert!(c.env.is_production());
        assert!(!c.mcp_allow_loopback);
        assert_eq!(
            c.staff_passphrase_iterations.get(),
            PRODUCTION_PASSPHRASE_ITERATIONS
        );
        assert!(
            c.warnings
                .contains(&ConfigWarning::InsecureCookiesInProduction)
        );
        assert!(!c.warnings.contains(&ConfigWarning::DevelopmentPepper));
        assert!(!c.warnings.contains(&ConfigWarning::EphemeralSessionSecret));

        let weak = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "prod"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SECRET,
            ("HZ_MCP_ALLOW_LOOPBACK", "true"),
            ("HZ_COOKIE_SECURE", "true"),
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
        ]))
        .unwrap();
        assert!(
            weak.warnings
                .contains(&ConfigWarning::McpLoopbackInProduction)
        );
        assert!(weak.cookie_secure);
    }

    #[test]
    fn the_passkey_relying_party_is_required_in_production_and_https_only() {
        // Development: localhost with any localhost origin.
        let dev = ServerConfig::from_lookup(lookup(&[])).unwrap();
        assert_eq!(dev.webauthn, RelyingParty::development());
        assert!(dev.webauthn.allows_origin("http://localhost:3000"));
        assert!(dev.webauthn.allows_origin("http://localhost"));
        assert!(!dev.webauthn.allows_origin("http://127.0.0.1:4646"));
        assert_eq!(
            ServerConfig::for_tests(StorageConfig::embedded("x.db")).webauthn,
            RelyingParty::development(),
            "tests run their ceremonies at http://localhost"
        );

        let production = |extra: &[(&'static str, &'static str)]| {
            let mut pairs = vec![
                ("HZ_ENV", "production"),
                ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
                SECRET,
                SIGNER,
                RECIPIENTS,
            ];
            pairs.extend_from_slice(extra);
            ServerConfig::from_lookup(lookup(&pairs))
        };
        assert_eq!(production(&[]).unwrap_err().key, "HZ_WEBAUTHN_RP_ID");
        assert_eq!(production(&[RP_ID]).unwrap_err().key, "HZ_WEBAUTHN_ORIGINS");
        let ok = production(&[
            ("HZ_WEBAUTHN_RP_ID", " Zetin.46hz.kr "),
            (
                "HZ_WEBAUTHN_ORIGINS",
                "https://zetin.46hz.kr, https://www.zetin.46hz.kr:8443",
            ),
        ])
        .unwrap();
        assert_eq!(ok.webauthn.rp_id(), "zetin.46hz.kr");
        assert!(ok.webauthn.allows_origin("https://zetin.46hz.kr"));
        assert!(ok.webauthn.allows_origin("https://www.zetin.46hz.kr:8443"));
        assert!(!ok.webauthn.allows_origin("http://zetin.46hz.kr"));
        for (pairs, key, reason) in [
            (
                [("HZ_WEBAUTHN_RP_ID", "localhost"), RP_ORIGINS],
                "HZ_WEBAUTHN_RP_ID",
                "localhost",
            ),
            (
                [("HZ_WEBAUTHN_RP_ID", "203.0.113.5"), RP_ORIGINS],
                "HZ_WEBAUTHN_RP_ID",
                "domain",
            ),
            (
                [("HZ_WEBAUTHN_RP_ID", "https://zetin.46hz.kr"), RP_ORIGINS],
                "HZ_WEBAUTHN_RP_ID",
                "domain",
            ),
            (
                [RP_ID, ("HZ_WEBAUTHN_ORIGINS", "http://zetin.46hz.kr")],
                "HZ_WEBAUTHN_ORIGINS",
                "https",
            ),
            (
                [RP_ID, ("HZ_WEBAUTHN_ORIGINS", "https://evil.example")],
                "HZ_WEBAUTHN_ORIGINS",
                "below",
            ),
            (
                [
                    RP_ID,
                    ("HZ_WEBAUTHN_ORIGINS", "https://zetin.46hz.kr/admin"),
                ],
                "HZ_WEBAUTHN_ORIGINS",
                "origins",
            ),
        ] {
            let err = production(&pairs).unwrap_err();
            assert_eq!(err.key, key, "{pairs:?}");
            assert!(err.reason.contains(reason), "{pairs:?}: {}", err.reason);
            assert!(!err.to_string().contains("evil.example"), "{err}");
        }

        // Development accepts another id with its own origins (http too).
        let named = ServerConfig::from_lookup(lookup(&[
            ("HZ_WEBAUTHN_RP_ID", "staging.46hz.kr"),
            ("HZ_WEBAUTHN_ORIGINS", "http://staging.46hz.kr:3000"),
        ]))
        .unwrap();
        assert!(named.webauthn.allows_origin("http://staging.46hz.kr:3000"));
        let no_origins =
            ServerConfig::from_lookup(lookup(&[("HZ_WEBAUTHN_RP_ID", "staging.46hz.kr")]))
                .unwrap_err();
        assert_eq!(no_origins.key, "HZ_WEBAUTHN_ORIGINS");
    }

    #[test]
    fn retired_staff_passcodes_are_ignored_with_a_warning() {
        // Any value, the old development defaults and an empty one alike: the
        // variables no longer mean anything, in production or development.
        for value in ["a-strong-admin-passcode", "local-admin", ""] {
            let production = ServerConfig::from_lookup(lookup(&[
                ("HZ_ENV", "production"),
                ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
                SECRET,
                ("ADMIN_PASSCODE", value),
                SIGNER,
                RECIPIENTS,
                RP_ID,
                RP_ORIGINS,
            ]))
            .unwrap();
            assert!(
                production
                    .warnings
                    .contains(&ConfigWarning::RetiredStaffPasscode),
                "{value:?}"
            );
            let dev = ServerConfig::from_lookup(lookup(&[("MODERATOR_PASSCODE", value)])).unwrap();
            assert!(dev.warnings.contains(&ConfigWarning::RetiredStaffPasscode));
        }
        assert!(
            ConfigWarning::RetiredStaffPasscode
                .message()
                .contains("hz-server staff add")
        );
    }
    #[test]
    fn env_typos_and_bad_values_are_refused() {
        for (key, value) in [
            ("HZ_ENV", "prodution"),
            ("HZ_BIND", "not-an-address"),
            ("HZ_SERVER_ID", "Seoul_1"),
            ("HZ_COOKIE_SECURE", "maybe"),
            ("HZ_CLIENT_IP_HEADER", "forwarded"),
            ("HZ_CORS_ORIGINS", "*"),
            ("HZ_CORS_ORIGINS", "https://a.example/path"),
            ("HZ_SETTINGS_ENCRYPTION_KEY", "c2hvcnQ="),
            ("HZ_DB_ENGINE", "mysql"),
            ("HZ_CLIENT_PORT_HEADER", "x forwarded"),
            ("HZ_CLIENT_PORT_HEADER", "-leading"),
            ("HZ_CLIENT_PORT_HEADER", "X-Forwarded-Port"),
            ("HZ_CLIENT_PORT_HEADER", "x-forwarded-for"),
            ("HZ_TRUSTED_PROXIES", "proxy.local"),
            ("HZ_TRUSTED_PROXIES", "10.0.0.0/33"),
            ("HZ_TRUSTED_PROXIES", " , "),
        ] {
            let err = ServerConfig::from_lookup(lookup(&[(key, value)])).unwrap_err();
            assert_eq!(err.key, key, "{key}={value}");
        }
        let pg = ServerConfig::from_lookup(lookup(&[("HZ_DB_ENGINE", "postgres")])).unwrap_err();
        assert_eq!(pg.key, "DATABASE_URL");
    }

    #[test]
    fn server_address_headers_are_opt_in_and_distinct() {
        let config =
            |pairs: &[(&'static str, &'static str)]| ServerConfig::from_lookup(lookup(pairs));
        let on = config(&[
            ("HZ_CLIENT_PORT_HEADER", "x-hz-client-port"),
            ("HZ_SERVER_IP_HEADER", "X-Hz-Server-IP"),
            ("HZ_SERVER_PORT_HEADER", "X-Hz-Server-Port"),
        ])
        .unwrap();
        assert_eq!(
            on.client_ip.server_ip_header.as_deref(),
            Some("x-hz-server-ip")
        );
        assert_eq!(
            on.client_ip.server_port_header.as_deref(),
            Some("x-hz-server-port")
        );
        // Each one alone is accepted (only what is set is read).
        let ip_only = config(&[("HZ_SERVER_IP_HEADER", "x-hz-server-ip")]).unwrap();
        assert_eq!(ip_only.client_ip.server_port_header, None);
        assert!(ip_only.client_ip.server_ip_header.is_some());
        // `none`, and any value without a client address header, turn it off.
        let off = config(&[
            ("HZ_SERVER_IP_HEADER", "NONE"),
            ("HZ_SERVER_PORT_HEADER", "none"),
        ])
        .unwrap();
        assert_eq!(off.client_ip.server_ip_header, None);
        assert_eq!(off.client_ip.server_port_header, None);
        let direct = config(&[
            ("HZ_CLIENT_IP_HEADER", "none"),
            ("HZ_SERVER_IP_HEADER", "x-hz-server-ip"),
            ("HZ_SERVER_PORT_HEADER", "x-hz-server-port"),
        ])
        .unwrap();
        assert_eq!(direct.client_ip.server_ip_header, None);
        assert_eq!(direct.client_ip.server_port_header, None);

        for (pairs, key) in [
            (
                &[("HZ_SERVER_IP_HEADER", "x server")][..],
                "HZ_SERVER_IP_HEADER",
            ),
            (
                &[("HZ_SERVER_PORT_HEADER", "-leading")][..],
                "HZ_SERVER_PORT_HEADER",
            ),
            // The client's own headers cannot double as the server's.
            (
                &[("HZ_SERVER_IP_HEADER", "X-Forwarded-For")][..],
                "HZ_SERVER_IP_HEADER",
            ),
            (
                &[
                    ("HZ_CLIENT_PORT_HEADER", "x-hz-client-port"),
                    ("HZ_SERVER_PORT_HEADER", "x-hz-client-port"),
                ][..],
                "HZ_SERVER_PORT_HEADER",
            ),
            (
                &[
                    ("HZ_SERVER_IP_HEADER", "x-hz-server"),
                    ("HZ_SERVER_PORT_HEADER", "X-Hz-Server"),
                ][..],
                "HZ_SERVER_PORT_HEADER",
            ),
        ] {
            assert_eq!(config(pairs).unwrap_err().key, key, "{pairs:?}");
        }

        // Production notes a proxy setup that does not pass both on.
        let production = |extra: &[(&'static str, &'static str)]| {
            let mut pairs = vec![
                ("HZ_ENV", "production"),
                ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
                SECRET,
                SIGNER,
                RECIPIENTS,
                RP_ID,
                RP_ORIGINS,
            ];
            pairs.extend_from_slice(extra);
            ServerConfig::from_lookup(lookup(&pairs))
                .unwrap()
                .warnings
                .contains(&ConfigWarning::NoServerAddressHeaders)
        };
        assert!(production(&[]));
        assert!(production(&[("HZ_SERVER_IP_HEADER", "x-hz-server-ip")]));
        assert!(!production(&[
            ("HZ_SERVER_IP_HEADER", "x-hz-server-ip"),
            ("HZ_SERVER_PORT_HEADER", "x-hz-server-port"),
        ]));
        assert!(
            !production(&[("HZ_CLIENT_IP_HEADER", "none")]),
            "a direct server needs no header: the socket tells"
        );
        assert!(
            !off.warnings
                .contains(&ConfigWarning::NoServerAddressHeaders),
            "development only notes it in production"
        );
        assert!(
            ConfigWarning::NoServerAddressHeaders
                .message()
                .contains("x-hz-server-port")
        );
    }

    #[test]
    fn connection_headers_are_opt_in_and_distinct() {
        let config =
            |pairs: &[(&'static str, &'static str)]| ServerConfig::from_lookup(lookup(pairs));
        let on = config(&[
            ("HZ_CLIENT_PORT_HEADER", "x-hz-client-port"),
            ("HZ_SERVER_IP_HEADER", "x-hz-server-ip"),
            ("HZ_SERVER_PORT_HEADER", "x-hz-server-port"),
            ("HZ_HTTP_PROTO_HEADER", "X-Hz-Http-Proto"),
            ("HZ_TLS_VERSION_HEADER", "X-Hz-Tls-Version"),
            ("HZ_TLS_CIPHER_HEADER", "X-Hz-Tls-Cipher"),
            ("HZ_TLS_ECH_HEADER", "X-Hz-Tls-Ech"),
            ("HZ_TLS_GROUP_HEADER", "X-Hz-Tls-Group"),
        ])
        .unwrap();
        assert_eq!(
            on.client_ip.http_proto_header.as_deref(),
            Some("x-hz-http-proto")
        );
        assert_eq!(
            on.client_ip.tls_version_header.as_deref(),
            Some("x-hz-tls-version")
        );
        assert_eq!(
            on.client_ip.tls_cipher_header.as_deref(),
            Some("x-hz-tls-cipher")
        );
        assert_eq!(on.client_ip.tls_ech_header.as_deref(), Some("x-hz-tls-ech"));
        assert_eq!(
            on.client_ip.tls_group_header.as_deref(),
            Some("x-hz-tls-group")
        );

        let off = config(&[
            ("HZ_HTTP_PROTO_HEADER", "NONE"),
            ("HZ_TLS_VERSION_HEADER", "none"),
            ("HZ_TLS_CIPHER_HEADER", "none"),
            ("HZ_TLS_ECH_HEADER", "none"),
            ("HZ_TLS_GROUP_HEADER", "None"),
        ])
        .unwrap();
        assert_eq!(off.client_ip.http_proto_header, None);
        assert_eq!(off.client_ip.tls_version_header, None);
        assert_eq!(off.client_ip.tls_cipher_header, None);
        assert_eq!(off.client_ip.tls_ech_header, None);
        assert_eq!(off.client_ip.tls_group_header, None);
        // Unset is off as well.
        assert_eq!(config(&[]).unwrap().client_ip.tls_group_header, None);

        let direct = config(&[
            ("HZ_CLIENT_IP_HEADER", "none"),
            ("HZ_HTTP_PROTO_HEADER", "x-hz-http-proto"),
            ("HZ_TLS_VERSION_HEADER", "x-hz-tls-version"),
            ("HZ_TLS_CIPHER_HEADER", "x-hz-tls-cipher"),
            ("HZ_TLS_ECH_HEADER", "x-hz-tls-ech"),
            ("HZ_TLS_GROUP_HEADER", "x-hz-tls-group"),
        ])
        .unwrap();
        assert_eq!(direct.client_ip.http_proto_header, None);
        assert_eq!(direct.client_ip.tls_version_header, None);
        assert_eq!(direct.client_ip.tls_cipher_header, None);
        assert_eq!(direct.client_ip.tls_ech_header, None);
        assert_eq!(direct.client_ip.tls_group_header, None);

        for (pairs, key) in [
            (
                &[("HZ_HTTP_PROTO_HEADER", "bad header")][..],
                "HZ_HTTP_PROTO_HEADER",
            ),
            (
                &[("HZ_TLS_VERSION_HEADER", "-leading")][..],
                "HZ_TLS_VERSION_HEADER",
            ),
            (
                &[("HZ_TLS_CIPHER_HEADER", "x_bad")][..],
                "HZ_TLS_CIPHER_HEADER",
            ),
            (
                &[("HZ_TLS_ECH_HEADER", "")][..],
                // Blank is ignored (None); test invalid non-empty name below.
                "__unused__",
            ),
        ] {
            if key != "__unused__" {
                assert_eq!(config(pairs).unwrap_err().key, key, "{pairs:?}");
            }
        }
        assert_eq!(
            config(&[("HZ_TLS_ECH_HEADER", "bad!ech")]).unwrap_err().key,
            "HZ_TLS_ECH_HEADER"
        );
        assert_eq!(
            config(&[("HZ_TLS_GROUP_HEADER", "x-hz-tls-group{}")])
                .unwrap_err()
                .key,
            "HZ_TLS_GROUP_HEADER"
        );
        for (pairs, key) in [
            (
                &[("HZ_HTTP_PROTO_HEADER", "x-forwarded-for")][..],
                "HZ_HTTP_PROTO_HEADER",
            ),
            (
                &[
                    ("HZ_CLIENT_PORT_HEADER", "x-hz-client-port"),
                    ("HZ_TLS_VERSION_HEADER", "x-hz-client-port"),
                ][..],
                "HZ_TLS_VERSION_HEADER",
            ),
            (
                &[
                    ("HZ_SERVER_IP_HEADER", "x-hz-server-ip"),
                    ("HZ_TLS_CIPHER_HEADER", "x-hz-server-ip"),
                ][..],
                "HZ_TLS_CIPHER_HEADER",
            ),
            (
                &[
                    ("HZ_TLS_VERSION_HEADER", "x-hz-tls"),
                    ("HZ_TLS_ECH_HEADER", "X-Hz-Tls"),
                ][..],
                "HZ_TLS_ECH_HEADER",
            ),
            (
                &[
                    ("HZ_TLS_CIPHER_HEADER", "x-hz-tls-cipher"),
                    ("HZ_TLS_GROUP_HEADER", "X-Hz-Tls-Cipher"),
                ][..],
                "HZ_TLS_GROUP_HEADER",
            ),
            (
                &[("HZ_TLS_GROUP_HEADER", "x-forwarded-for")][..],
                "HZ_TLS_GROUP_HEADER",
            ),
        ] {
            assert_eq!(config(pairs).unwrap_err().key, key, "{pairs:?}");
        }
    }

    #[test]
    fn port_header_and_trusted_proxies() {
        // A port header is read only with a proxy's client address: ignored
        // (not refused) when HZ_CLIENT_IP_HEADER is none.
        let no_ip = ServerConfig::from_lookup(lookup(&[
            ("HZ_CLIENT_IP_HEADER", "none"),
            ("HZ_CLIENT_PORT_HEADER", "x-hz-client-port"),
        ]))
        .unwrap();
        assert_eq!(no_ip.client_ip.port_header, None);
        let on =
            ServerConfig::from_lookup(lookup(&[("HZ_CLIENT_PORT_HEADER", "X-Hz-Client-Port")]))
                .unwrap();
        assert_eq!(
            on.client_ip.port_header.as_deref(),
            Some("x-hz-client-port")
        );
        let off = ServerConfig::from_lookup(lookup(&[("HZ_CLIENT_PORT_HEADER", "NONE")])).unwrap();
        assert_eq!(off.client_ip.port_header, None);
        assert!(
            !off.warnings.contains(&ConfigWarning::NoClientPortHeader),
            "development only notes it in production"
        );
        let production = |extra: &[(&'static str, &'static str)]| {
            let mut pairs = vec![
                ("HZ_ENV", "production"),
                ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
                SECRET,
                SIGNER,
                RECIPIENTS,
                RP_ID,
                RP_ORIGINS,
            ];
            pairs.extend_from_slice(extra);
            ServerConfig::from_lookup(lookup(&pairs))
        };
        for unset in [&[][..], &[("HZ_CLIENT_PORT_HEADER", "none")][..]] {
            assert!(
                production(unset)
                    .unwrap()
                    .warnings
                    .contains(&ConfigWarning::NoClientPortHeader),
                "{unset:?}"
            );
        }
        assert!(
            !production(&[("HZ_CLIENT_PORT_HEADER", "x-hz-client-port")])
                .unwrap()
                .warnings
                .contains(&ConfigWarning::NoClientPortHeader)
        );
        // A /0 range would let any client forge its address: refused in production.
        for catch_all in ["0.0.0.0/0", "127.0.0.1, ::/0"] {
            let err = production(&[("HZ_TRUSTED_PROXIES", catch_all)]).unwrap_err();
            assert_eq!(err.key, "HZ_TRUSTED_PROXIES", "{catch_all}");
        }
        let dev =
            ServerConfig::from_lookup(lookup(&[("HZ_TRUSTED_PROXIES", "0.0.0.0/0")])).unwrap();
        assert_eq!(
            dev.client_ip.trusted_proxies[0].prefix(),
            0,
            "development allows it"
        );
        // A public bind is safe (headers still need a trusted peer), but a proxy
        // elsewhere would then be ignored: warned unless the proxies are listed.
        let public = production(&[("HZ_BIND", "0.0.0.0:4646")]).unwrap();
        assert_eq!(public.client_ip.trusted_proxies, IpNet::loopback());
        assert!(
            public
                .warnings
                .contains(&ConfigWarning::ProxyTrustedOnThisMachineOnly)
        );
        let listed = production(&[
            ("HZ_BIND", "0.0.0.0:4646"),
            ("HZ_TRUSTED_PROXIES", "172.16.0.0/12"),
        ])
        .unwrap();
        assert!(
            !listed
                .warnings
                .contains(&ConfigWarning::ProxyTrustedOnThisMachineOnly)
        );
        let direct = ServerConfig::from_lookup(lookup(&[
            ("HZ_BIND", "0.0.0.0:4646"),
            ("HZ_CLIENT_IP_HEADER", "none"),
        ]))
        .unwrap();
        assert!(
            !direct
                .warnings
                .contains(&ConfigWarning::ProxyTrustedOnThisMachineOnly),
            "no proxy header, nothing to trust"
        );
    }

    #[test]
    fn the_removed_origin_probe_variables_are_ignored() {
        // The UDP origin probe is gone: a value left in an environment file
        // never stops a server (`config check` reports it as unknown).
        let base = [
            ("HZ_ENV", "production"),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SECRET,
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
        ];
        let plain = ServerConfig::from_lookup(lookup(&base)).unwrap();
        let mut pairs = base.to_vec();
        pairs.push(("HZ_ORIGIN_PROBE_BIND", "not an address"));
        pairs.push(("HZ_ORIGIN_PROBE_HOST", "turn:46hz.kr"));
        let leftover = ServerConfig::from_lookup(lookup(&pairs)).unwrap();
        assert_eq!(leftover.warnings, plain.warnings);
    }
    #[test]
    fn parses_every_option() {
        let key = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        let c = ServerConfig::from_lookup(lookup(&[
            ("HZ_BIND", "0.0.0.0:7000"),
            ("HZ_SERVER_ID", "kr-seoul-1"),
            ("HZ_SETTINGS_ENCRYPTION_KEY", key),
            (
                "HZ_CORS_ORIGINS",
                " http://localhost:3000/, HTTPS://Web.Example ,http://localhost:3000",
            ),
            ("HZ_CLIENT_IP_HEADER", "CF-Connecting-IP"),
            ("HZ_CLIENT_PORT_HEADER", "X-Caddy-Port"),
            ("HZ_TRUSTED_PROXIES", " 172.16.0.0/12, ,[fd00::]/8 "),
            ("HZ_MCP_TOKEN", "token"),
            ("HZ_MCP_ALLOW_LOOPBACK", "0"),
            ("HZ_SETTINGS_PATH", "/etc/46hz/settings.toml"),
            ("HZ_SETTINGS_OVERRIDE_PATH", "/data/.settings.override.json"),
            ("HZ_ASN_DATA_PATH", "/data/ip2asn-combined.tsv"),
            ("ADMIN_PASSCODE", ""),
            ("MODERATOR_PASSCODE", " spaced "),
            ("HZ_ALLOW_SEED", "1"),
            ("HZ_DB_ENGINE", "postgres"),
            ("DATABASE_URL", "postgres://u:p@db/46hz"),
        ]))
        .unwrap();
        assert_eq!(c.bind.port(), 7000);
        assert_eq!(c.server_id.as_deref(), Some("kr-seoul-1"));
        assert_eq!(c.settings_encryption_key.as_ref().unwrap().len(), 32);
        assert_eq!(
            c.cors_origins,
            vec!["http://localhost:3000", "https://web.example"]
        );
        assert_eq!(c.client_ip.mode, ClientIpMode::CfConnectingIp);
        assert_eq!(c.client_ip.port_header.as_deref(), Some("x-caddy-port"));
        assert_eq!(
            c.client_ip
                .trusted_proxies
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["172.16.0.0/12", "fd00::/8"]
        );
        assert_eq!(c.mcp_token.as_ref().unwrap().expose(), b"token");
        assert!(!c.mcp_allow_loopback);
        assert_eq!(
            c.settings_path,
            Some(PathBuf::from("/etc/46hz/settings.toml"))
        );
        assert_eq!(c.asn_data_path, PathBuf::from("/data/ip2asn-combined.tsv"));
        let default_dev = ServerConfig::from_lookup(lookup(&[])).unwrap();
        assert_eq!(
            default_dev.asn_data_path,
            PathBuf::from(DEFAULT_ASN_DATA_PATH)
        );
        assert!(c.warnings.contains(&ConfigWarning::RetiredStaffPasscode));
        assert!(c.allow_seed);
        assert_eq!(c.storage.kind(), hz_storage::EngineKind::Postgres);
        assert!(!c.warnings.contains(&ConfigWarning::NoSettingsEncryptionKey));
        assert!(
            !format!("{c:?}").contains("u:p@"),
            "debug output redacts secrets"
        );
        assert!(!format!("{c:?}").contains("token\""));
    }

    #[test]
    fn server_ids_follow_the_indexer_rule() {
        assert!(is_valid_server_id("kr-seoul-1"));
        assert!(!is_valid_server_id(""));
        assert!(!is_valid_server_id(&"a".repeat(65)));
        assert!(!is_valid_server_id("KR"));
    }

    #[test]
    fn test_config_is_quiet() {
        let c = ServerConfig::for_tests(StorageConfig::embedded("x.db"));
        assert!(c.warnings.is_empty());
        assert!(c.settings_path.is_none());
        assert!(c.migration_code_pepper.is_some());
        assert_eq!(
            c.staff_passphrase_iterations.get(),
            TEST_PASSPHRASE_ITERATIONS
        );
        assert!(c.session_secret.is_some());
        assert!(!c.local_pii.enabled);
        assert!(!c.local_pii.required);
    }

    #[test]
    fn local_pii_url_must_be_loopback_in_production() {
        let err = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_SESSION_SECRET", PEPPER),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
            ("HZ_AI_PII_ENABLED", "true"),
            ("HZ_AI_PII_BASE_URL", "http://192.0.2.10:9931"),
        ]))
        .unwrap_err();
        assert_eq!(err.key, "HZ_AI_PII_BASE_URL");
        assert!(err.reason.contains("loopback"), "{}", err.reason);

        let ok = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_SESSION_SECRET", PEPPER),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
            ("HZ_AI_PII_ENABLED", "true"),
            ("HZ_AI_PII_REQUIRED", "true"),
            ("HZ_AI_PII_BASE_URL", "http://127.0.0.1:9931"),
            ("HZ_AI_PII_API_KEY", "local-only-token"),
            ("HZ_AI_PII_MODEL", "qwen3.5-9b"),
            ("HZ_AI_PII_TIMEOUT_MS", "20000"),
            ("HZ_AI_PII_MAX_CONCURRENCY", "4"),
            (
                "HZ_PENDING_TEXT_KEY",
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
        ]))
        .unwrap();
        assert!(ok.local_pii.enabled);
        assert!(ok.local_pii.required);
        assert!(ok.local_pii.has_api_key());
        assert_eq!(ok.local_pii.model, "qwen3.5-9b");
        assert_eq!(ok.local_pii.timeout_ms, 20_000);
        assert_eq!(ok.local_pii.max_concurrency, 4);
        assert_eq!(ok.pending_text_key.as_ref().unwrap().len(), 32);
        assert!(!ok.warnings.contains(&ConfigWarning::NoPendingTextKey));
        assert!(
            !format!("{ok:?}").contains("local-only-token"),
            "debug must redact HZ_AI_PII_API_KEY"
        );
    }

    #[test]
    fn pending_text_key_is_required_in_production_when_local_pii_is_enabled() {
        let missing_prod = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_SESSION_SECRET", PEPPER),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
            ("HZ_AI_PII_ENABLED", "true"),
            ("HZ_AI_PII_BASE_URL", "http://127.0.0.1:9931"),
        ]))
        .unwrap_err();
        assert_eq!(missing_prod.key, "HZ_PENDING_TEXT_KEY");

        let bad_len =
            ServerConfig::from_lookup(lookup(&[("HZ_PENDING_TEXT_KEY", "c2hvcnQ=")])).unwrap_err();
        assert_eq!(bad_len.key, "HZ_PENDING_TEXT_KEY");

        let dev_missing = ServerConfig::from_lookup(lookup(&[
            ("HZ_AI_PII_ENABLED", "true"),
            ("HZ_AI_PII_BASE_URL", "http://127.0.0.1:9931"),
        ]))
        .unwrap();
        assert!(dev_missing.pending_text_key.is_none());
        assert!(
            dev_missing
                .warnings
                .contains(&ConfigWarning::NoPendingTextKey)
        );

        let prod_disabled = ServerConfig::from_lookup(lookup(&[
            ("HZ_ENV", "production"),
            ("HZ_SESSION_SECRET", PEPPER),
            ("HZ_MIGRATION_CODE_PEPPER", PEPPER),
            SIGNER,
            RECIPIENTS,
            RP_ID,
            RP_ORIGINS,
        ]))
        .unwrap();
        assert!(prod_disabled.pending_text_key.is_none());
        assert!(
            !prod_disabled
                .warnings
                .contains(&ConfigWarning::NoPendingTextKey)
        );
    }
}
