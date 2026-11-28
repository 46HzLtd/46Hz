//! `indexer.toml`: file values, then `HZ_INDEXER_*` environment overrides,
//! then validation.
//!
//! Every key can be overridden by the environment variable
//! `HZ_INDEXER_<KEY IN UPPER CASE>` (for example `HZ_INDEXER_BIND`). The config
//! file itself is located by `--config <path>`, else `HZ_INDEXER_CONFIG`, else
//! `./indexer.toml`; only the implicit default may be absent (built-in defaults
//! are used then). Relative paths resolve against the working directory.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

/// Environment variable naming the config file.
pub const CONFIG_PATH_ENV: &str = "HZ_INDEXER_CONFIG";
/// Config file used when neither `--config` nor `HZ_INDEXER_CONFIG` is given.
pub const DEFAULT_CONFIG_PATH: &str = "./indexer.toml";
/// Prefix of the per-key environment overrides.
pub const ENV_PREFIX: &str = "HZ_INDEXER_";

pub const DEFAULT_NAME: &str = "46hz-indexer";
pub const DEFAULT_BIND: &str = "0.0.0.0:4647";
pub const DEFAULT_SERVERS_FILE: &str = "./servers.toml";
pub const DEFAULT_PROBE_INTERVAL_SECONDS: u64 = 30;
pub const DEFAULT_PROBE_TIMEOUT_MS: u64 = 3000;
pub const DEFAULT_DEGRADED_LATENCY_MS: u64 = 1500;
pub const DEFAULT_MAX_CONCURRENT_PROBES: u64 = 16;
pub const DEFAULT_RATE_LIMIT_REQUESTS: u64 = 120;
pub const DEFAULT_RATE_LIMIT_WINDOW_SECONDS: u64 = 60;
pub const DEFAULT_MAX_CONNECTIONS: u64 = 1024;
pub const DEFAULT_LOG_RETENTION_DAYS: u64 = 14;

/// Every config key, in documentation order. Each one has an
/// `HZ_INDEXER_<KEY>` override.
pub const KEYS: [&str; 16] = [
    "name",
    "bind",
    "servers_file",
    "probe_interval_seconds",
    "probe_timeout_ms",
    "degraded_latency_ms",
    "max_concurrent_probes",
    "signing_key_file",
    "key_id",
    "cache_ttl_seconds",
    "rate_limit_requests",
    "rate_limit_window_seconds",
    "client_ip_header",
    "max_connections",
    "log_dir",
    "log_retention_days",
];

/// Environment variable that overrides `key`.
pub fn env_var_for(key: &str) -> String {
    format!("{ENV_PREFIX}{}", key.to_ascii_uppercase())
}

/// Reads the real process environment (non-UTF-8 values count as unset).
pub fn process_env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config file {} not found", path.display())]
    NotFound { path: PathBuf },
    #[error("cannot read config file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid TOML in {origin}: {message}")]
    Parse { origin: String, message: String },
    #[error("environment variable {var}: {message}")]
    Env { var: String, message: String },
    #[error("invalid `{key}`: {message}")]
    Invalid { key: &'static str, message: String },
}

impl ConfigError {
    /// The config key a validation error refers to.
    pub fn key(&self) -> Option<&'static str> {
        match self {
            ConfigError::Invalid { key, .. } => Some(key),
            _ => None,
        }
    }
}

/// Which request header carries the real client IP (for rate limiting only;
/// client IPs are never logged or stored beyond the in-memory window).
///
/// The default is the socket peer because the default `bind` exposes the
/// indexer directly, where any header is client-controlled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClientIpSource {
    /// Right-most `X-Forwarded-For` entry: the address appended by the one
    /// trusted reverse proxy in front of the indexer.
    XForwardedFor,
    CfConnectingIp,
    XRealIp,
    /// Socket peer only (`none`, default): the indexer is exposed directly.
    #[default]
    SocketPeer,
}

impl ClientIpSource {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "x-forwarded-for" => Some(Self::XForwardedFor),
            "cf-connecting-ip" => Some(Self::CfConnectingIp),
            "x-real-ip" => Some(Self::XRealIp),
            "none" => Some(Self::SocketPeer),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::XForwardedFor => "x-forwarded-for",
            Self::CfConnectingIp => "cf-connecting-ip",
            Self::XRealIp => "x-real-ip",
            Self::SocketPeer => "none",
        }
    }

    /// Lower-case header name, or `None` for socket-peer mode.
    pub fn header_name(self) -> Option<&'static str> {
        match self {
            Self::SocketPeer => None,
            other => Some(other.as_str()),
        }
    }
}

/// Validated indexer configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerConfig {
    /// Friendly indexer name echoed in responses (`indexer.name`).
    pub name: String,
    pub bind: SocketAddr,
    pub servers_file: PathBuf,
    pub probe_interval_seconds: u64,
    pub probe_timeout_ms: u64,
    pub degraded_latency_ms: u64,
    pub max_concurrent_probes: usize,
    /// PKCS#8 Ed25519 key (DER or PEM). `None` disables response signing.
    pub signing_key_file: Option<PathBuf>,
    /// Key id announced in `X-Hz-Signature`; derived from the public key when unset.
    pub key_id: Option<String>,
    /// `ttlSeconds` and `Cache-Control: max-age` (defaults to the probe interval).
    pub cache_ttl_seconds: u64,
    /// Requests per client IP per window; `0` disables rate limiting.
    pub rate_limit_requests: u32,
    pub rate_limit_window_seconds: u64,
    pub client_ip_header: ClientIpSource,
    /// Open client connections at most; further clients wait in the listen
    /// backlog until one closes.
    pub max_connections: usize,
    /// Daily log files go here (`<dir>/hz-indexer.<date>.log`); `None` logs to
    /// stdout. A Windows service without it logs to `logs` next to its config.
    pub log_dir: Option<PathBuf>,
    /// Days of daily log files kept, today included.
    pub log_retention_days: u32,
}

impl Default for IndexerConfig {
    fn default() -> Self {
        Self::from_raw(RawConfig::default()).expect("built-in defaults are valid")
    }
}

/// A loaded config plus the file it came from (`None` = built-in defaults).
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: IndexerConfig,
    pub source: Option<PathBuf>,
}

impl IndexerConfig {
    /// Locates, parses, env-overrides and validates the configuration.
    ///
    /// `explicit` is the `--config` argument. `env` looks up environment
    /// variables (use [`process_env`] in production; tests pass a map).
    pub fn load(
        explicit: Option<&Path>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<LoadedConfig, ConfigError> {
        let (path, required) = match explicit {
            Some(path) => (path.to_path_buf(), true),
            None => match env(CONFIG_PATH_ENV).filter(|v| !v.trim().is_empty()) {
                Some(path) => (PathBuf::from(path), true),
                None => (PathBuf::from(DEFAULT_CONFIG_PATH), false),
            },
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let config = Self::from_toml_str(&text, &path.display().to_string(), env)?;
                Ok(LoadedConfig {
                    config,
                    source: Some(path),
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if required {
                    return Err(ConfigError::NotFound { path });
                }
                let config = Self::from_toml_str("", "built-in defaults", env)?;
                Ok(LoadedConfig {
                    config,
                    source: None,
                })
            }
            Err(source) => Err(ConfigError::Io { path, source }),
        }
    }

    /// Parses TOML text, applies env overrides and validates.
    pub fn from_toml_str(
        text: &str,
        origin: &str,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let mut raw: RawConfig = toml::from_str(text).map_err(|err| ConfigError::Parse {
            origin: origin.to_owned(),
            message: err.to_string(),
        })?;
        raw.apply_env(env)?;
        Self::from_raw(raw)
    }

    pub fn probe_interval(&self) -> Duration {
        Duration::from_secs(self.probe_interval_seconds)
    }

    pub fn probe_timeout(&self) -> Duration {
        Duration::from_millis(self.probe_timeout_ms)
    }

    pub fn rate_limit_window(&self) -> Duration {
        Duration::from_secs(self.rate_limit_window_seconds)
    }

    fn from_raw(raw: RawConfig) -> Result<Self, ConfigError> {
        let name = raw
            .name
            .as_deref()
            .unwrap_or(DEFAULT_NAME)
            .trim()
            .to_owned();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(invalid("name", "must be 1-64 printable characters"));
        }

        let bind_text = raw.bind.as_deref().unwrap_or(DEFAULT_BIND).trim();
        let bind: SocketAddr = bind_text.parse().map_err(|_| {
            invalid(
                "bind",
                format!("`{bind_text}` is not an `ip:port` socket address"),
            )
        })?;

        let servers_file = raw.servers_file.as_deref().unwrap_or(DEFAULT_SERVERS_FILE);
        if servers_file.trim().is_empty() {
            return Err(invalid("servers_file", "must not be empty"));
        }
        let servers_file = PathBuf::from(servers_file.trim());

        let probe_interval_seconds = in_range(
            "probe_interval_seconds",
            raw.probe_interval_seconds
                .unwrap_or(DEFAULT_PROBE_INTERVAL_SECONDS),
            1,
            3600,
        )?;
        let probe_timeout_ms = in_range(
            "probe_timeout_ms",
            raw.probe_timeout_ms.unwrap_or(DEFAULT_PROBE_TIMEOUT_MS),
            100,
            60_000,
        )?;
        let degraded_latency_ms = raw
            .degraded_latency_ms
            .unwrap_or(DEFAULT_DEGRADED_LATENCY_MS);
        if degraded_latency_ms == 0 || degraded_latency_ms > probe_timeout_ms {
            return Err(invalid(
                "degraded_latency_ms",
                format!(
                    "must be between 1 and probe_timeout_ms ({probe_timeout_ms}), got {degraded_latency_ms}"
                ),
            ));
        }
        let max_concurrent_probes = in_range(
            "max_concurrent_probes",
            raw.max_concurrent_probes
                .unwrap_or(DEFAULT_MAX_CONCURRENT_PROBES),
            1,
            256,
        )?;
        let max_concurrent_probes = usize::try_from(max_concurrent_probes).unwrap_or(256);

        let signing_key_file = raw
            .signing_key_file
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let key_id = raw
            .key_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        if let Some(key_id) = &key_id {
            if !is_valid_key_id(key_id) {
                return Err(invalid(
                    "key_id",
                    "must be 1-64 characters of [A-Za-z0-9._-]",
                ));
            }
            if signing_key_file.is_none() {
                return Err(invalid("key_id", "requires signing_key_file"));
            }
        }

        let cache_ttl_seconds = in_range(
            "cache_ttl_seconds",
            raw.cache_ttl_seconds.unwrap_or(probe_interval_seconds),
            0,
            86_400,
        )?;
        let rate_limit_requests = in_range(
            "rate_limit_requests",
            raw.rate_limit_requests
                .unwrap_or(DEFAULT_RATE_LIMIT_REQUESTS),
            0,
            1_000_000,
        )?;
        let rate_limit_requests = u32::try_from(rate_limit_requests).unwrap_or(1_000_000);
        let rate_limit_window_seconds = in_range(
            "rate_limit_window_seconds",
            raw.rate_limit_window_seconds
                .unwrap_or(DEFAULT_RATE_LIMIT_WINDOW_SECONDS),
            1,
            3600,
        )?;
        let max_connections = in_range(
            "max_connections",
            raw.max_connections.unwrap_or(DEFAULT_MAX_CONNECTIONS),
            1,
            65_536,
        )?;
        let max_connections = usize::try_from(max_connections).unwrap_or(65_536);
        let log_dir = raw
            .log_dir
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let log_retention_days = in_range(
            "log_retention_days",
            raw.log_retention_days.unwrap_or(DEFAULT_LOG_RETENTION_DAYS),
            1,
            3650,
        )?;
        let log_retention_days = u32::try_from(log_retention_days).unwrap_or(3650);
        let client_ip_header = match raw.client_ip_header.as_deref() {
            None => ClientIpSource::default(),
            Some(value) => ClientIpSource::parse(value).ok_or_else(|| {
                invalid(
                    "client_ip_header",
                    format!(
                        "`{value}` is not one of x-forwarded-for, cf-connecting-ip, x-real-ip, none"
                    ),
                )
            })?,
        };

        Ok(Self {
            name,
            bind,
            servers_file,
            probe_interval_seconds,
            probe_timeout_ms,
            degraded_latency_ms,
            max_concurrent_probes,
            signing_key_file,
            key_id,
            cache_ttl_seconds,
            rate_limit_requests,
            rate_limit_window_seconds,
            client_ip_header,
            max_connections,
            log_dir,
            log_retention_days,
        })
    }
}

/// `[A-Za-z0-9._-]{1,64}`: safe inside the `X-Hz-Signature` header.
pub fn is_valid_key_id(key_id: &str) -> bool {
    (1..=64).contains(&key_id.len())
        && key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn invalid(key: &'static str, message: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        key,
        message: message.into(),
    }
}

fn in_range(key: &'static str, value: u64, min: u64, max: u64) -> Result<u64, ConfigError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(invalid(
            key,
            format!("must be between {min} and {max}, got {value}"),
        ))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    name: Option<String>,
    bind: Option<String>,
    servers_file: Option<String>,
    probe_interval_seconds: Option<u64>,
    probe_timeout_ms: Option<u64>,
    degraded_latency_ms: Option<u64>,
    max_concurrent_probes: Option<u64>,
    signing_key_file: Option<String>,
    key_id: Option<String>,
    cache_ttl_seconds: Option<u64>,
    rate_limit_requests: Option<u64>,
    rate_limit_window_seconds: Option<u64>,
    client_ip_header: Option<String>,
    max_connections: Option<u64>,
    log_dir: Option<String>,
    log_retention_days: Option<u64>,
}

impl RawConfig {
    fn apply_env(&mut self, env: &dyn Fn(&str) -> Option<String>) -> Result<(), ConfigError> {
        let get = |key: &str| {
            let var = env_var_for(key);
            env(&var).map(|value| (var, value))
        };
        let number = |key: &str| -> Result<Option<u64>, ConfigError> {
            match get(key) {
                None => Ok(None),
                Some((var, value)) => {
                    value
                        .trim()
                        .parse::<u64>()
                        .map(Some)
                        .map_err(|_| ConfigError::Env {
                            var,
                            message: format!("`{value}` is not a non-negative integer"),
                        })
                }
            }
        };
        // Optional keys: an empty value clears the file value.
        let optional = |value: String| Some(value).filter(|v| !v.trim().is_empty());

        if let Some((_, value)) = get("name") {
            self.name = Some(value);
        }
        if let Some((_, value)) = get("bind") {
            self.bind = Some(value);
        }
        if let Some((_, value)) = get("servers_file") {
            self.servers_file = Some(value);
        }
        if let Some(value) = number("probe_interval_seconds")? {
            self.probe_interval_seconds = Some(value);
        }
        if let Some(value) = number("probe_timeout_ms")? {
            self.probe_timeout_ms = Some(value);
        }
        if let Some(value) = number("degraded_latency_ms")? {
            self.degraded_latency_ms = Some(value);
        }
        if let Some(value) = number("max_concurrent_probes")? {
            self.max_concurrent_probes = Some(value);
        }
        if let Some((_, value)) = get("signing_key_file") {
            self.signing_key_file = optional(value);
        }
        if let Some((_, value)) = get("key_id") {
            self.key_id = optional(value);
        }
        if let Some(value) = number("cache_ttl_seconds")? {
            self.cache_ttl_seconds = Some(value);
        }
        if let Some(value) = number("rate_limit_requests")? {
            self.rate_limit_requests = Some(value);
        }
        if let Some(value) = number("rate_limit_window_seconds")? {
            self.rate_limit_window_seconds = Some(value);
        }
        if let Some((_, value)) = get("client_ip_header") {
            self.client_ip_header = Some(value);
        }
        if let Some(value) = number("max_connections")? {
            self.max_connections = Some(value);
        }
        if let Some((_, value)) = get("log_dir") {
            self.log_dir = optional(value);
        }
        if let Some(value) = number("log_retention_days")? {
            self.log_retention_days = Some(value);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn parse(text: &str) -> Result<IndexerConfig, ConfigError> {
        IndexerConfig::from_toml_str(text, "test", &no_env)
    }

    fn parse_with_env(text: &str, vars: &[(&str, &str)]) -> Result<IndexerConfig, ConfigError> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        IndexerConfig::from_toml_str(text, "test", &move |key: &str| map.get(key).cloned())
    }

    fn invalid_key(result: Result<IndexerConfig, ConfigError>) -> &'static str {
        match result {
            Err(err) => err
                .key()
                .unwrap_or_else(|| panic!("expected a validation error, got {err}")),
            Ok(config) => panic!("expected a validation error, got {config:?}"),
        }
    }

    #[test]
    fn defaults_match_the_contract() {
        let config = parse("").unwrap();
        assert_eq!(config, IndexerConfig::default());
        assert_eq!(config.name, "46hz-indexer");
        assert_eq!(config.bind, "0.0.0.0:4647".parse().unwrap());
        assert_eq!(config.servers_file, PathBuf::from("./servers.toml"));
        assert_eq!(config.probe_interval_seconds, 30);
        assert_eq!(config.probe_timeout_ms, 3000);
        assert_eq!(config.degraded_latency_ms, 1500);
        assert_eq!(config.max_concurrent_probes, 16);
        assert_eq!(config.signing_key_file, None);
        assert_eq!(config.key_id, None);
        assert_eq!(
            config.cache_ttl_seconds, 30,
            "ttl follows the probe interval"
        );
        assert_eq!(config.rate_limit_requests, 120);
        assert_eq!(config.rate_limit_window_seconds, 60);
        assert_eq!(
            config.client_ip_header,
            ClientIpSource::SocketPeer,
            "the default bind is direct exposure: no header is trusted"
        );
        assert_eq!(config.max_connections, 1024);
        assert_eq!(config.log_dir, None, "stdout unless configured");
        assert_eq!(config.log_retention_days, 14);
    }

    #[test]
    fn shipped_example_config_is_valid_and_matches_the_defaults() {
        let config = parse(include_str!("../../../indexer.example.toml")).unwrap();
        assert_eq!(config, IndexerConfig::default());
    }

    #[test]
    fn file_values_are_used() {
        let config = parse(
            r#"
            name = "kr-indexer"
            bind = "127.0.0.1:9000"
            servers_file = "/etc/46hz/servers.toml"
            probe_interval_seconds = 10
            probe_timeout_ms = 2000
            degraded_latency_ms = 800
            max_concurrent_probes = 4
            signing_key_file = "indexer.pk8"
            key_id = "kr-2026"
            cache_ttl_seconds = 5
            rate_limit_requests = 0
            rate_limit_window_seconds = 30
            client_ip_header = "CF-Connecting-IP"
            max_connections = 64
            log_dir = "C:/46Hz/indexer/logs"
            log_retention_days = 30
            "#,
        )
        .unwrap();
        assert_eq!(config.name, "kr-indexer");
        assert_eq!(config.bind, "127.0.0.1:9000".parse().unwrap());
        assert_eq!(config.servers_file, PathBuf::from("/etc/46hz/servers.toml"));
        assert_eq!(config.probe_interval(), Duration::from_secs(10));
        assert_eq!(config.probe_timeout(), Duration::from_millis(2000));
        assert_eq!(config.degraded_latency_ms, 800);
        assert_eq!(config.max_concurrent_probes, 4);
        assert_eq!(config.signing_key_file, Some(PathBuf::from("indexer.pk8")));
        assert_eq!(config.key_id.as_deref(), Some("kr-2026"));
        assert_eq!(config.cache_ttl_seconds, 5);
        assert_eq!(config.rate_limit_requests, 0);
        assert_eq!(config.rate_limit_window(), Duration::from_secs(30));
        assert_eq!(config.client_ip_header, ClientIpSource::CfConnectingIp);
        assert_eq!(config.max_connections, 64);
        assert_eq!(config.log_dir, Some(PathBuf::from("C:/46Hz/indexer/logs")));
        assert_eq!(config.log_retention_days, 30);
    }

    #[test]
    fn every_key_has_an_env_override() {
        let vars = [
            ("HZ_INDEXER_NAME", "env-indexer"),
            ("HZ_INDEXER_BIND", "127.0.0.1:1234"),
            ("HZ_INDEXER_SERVERS_FILE", "env-servers.toml"),
            ("HZ_INDEXER_PROBE_INTERVAL_SECONDS", "7"),
            ("HZ_INDEXER_PROBE_TIMEOUT_MS", "900"),
            ("HZ_INDEXER_DEGRADED_LATENCY_MS", "450"),
            ("HZ_INDEXER_MAX_CONCURRENT_PROBES", "3"),
            ("HZ_INDEXER_SIGNING_KEY_FILE", "env.pk8"),
            ("HZ_INDEXER_KEY_ID", "env-key"),
            ("HZ_INDEXER_CACHE_TTL_SECONDS", "11"),
            ("HZ_INDEXER_RATE_LIMIT_REQUESTS", "9"),
            ("HZ_INDEXER_RATE_LIMIT_WINDOW_SECONDS", "13"),
            ("HZ_INDEXER_CLIENT_IP_HEADER", "x-real-ip"),
            ("HZ_INDEXER_MAX_CONNECTIONS", "9"),
            ("HZ_INDEXER_LOG_DIR", "env-logs"),
            ("HZ_INDEXER_LOG_RETENTION_DAYS", "3"),
        ];
        assert_eq!(vars.len(), KEYS.len());
        for (key, (var, _)) in KEYS.iter().zip(vars.iter()) {
            assert_eq!(env_var_for(key), *var);
        }
        let config = parse_with_env(
            "bind = \"0.0.0.0:1\"\nprobe_interval_seconds = 60\nname = \"file\"",
            &vars,
        )
        .unwrap();
        assert_eq!(config.name, "env-indexer");
        assert_eq!(config.bind, "127.0.0.1:1234".parse().unwrap());
        assert_eq!(config.servers_file, PathBuf::from("env-servers.toml"));
        assert_eq!(config.probe_interval_seconds, 7);
        assert_eq!(config.probe_timeout_ms, 900);
        assert_eq!(config.degraded_latency_ms, 450);
        assert_eq!(config.max_concurrent_probes, 3);
        assert_eq!(config.signing_key_file, Some(PathBuf::from("env.pk8")));
        assert_eq!(config.key_id.as_deref(), Some("env-key"));
        assert_eq!(config.cache_ttl_seconds, 11);
        assert_eq!(config.rate_limit_requests, 9);
        assert_eq!(config.rate_limit_window_seconds, 13);
        assert_eq!(config.client_ip_header, ClientIpSource::XRealIp);
        assert_eq!(config.max_connections, 9);
        assert_eq!(config.log_dir, Some(PathBuf::from("env-logs")));
        assert_eq!(config.log_retention_days, 3);
    }

    #[test]
    fn non_numeric_env_value_names_the_variable() {
        let err = parse_with_env("", &[("HZ_INDEXER_PROBE_TIMEOUT_MS", "fast")]).unwrap_err();
        match err {
            ConfigError::Env { var, .. } => assert_eq!(var, "HZ_INDEXER_PROBE_TIMEOUT_MS"),
            other => panic!("unexpected {other}"),
        }
    }

    #[test]
    fn empty_env_value_clears_optional_signing_keys() {
        let config = parse_with_env(
            "signing_key_file = \"a.pk8\"\nkey_id = \"k1\"",
            &[
                ("HZ_INDEXER_SIGNING_KEY_FILE", ""),
                ("HZ_INDEXER_KEY_ID", " "),
            ],
        )
        .unwrap();
        assert_eq!(config.signing_key_file, None);
        assert_eq!(config.key_id, None);
    }

    #[test]
    fn unknown_keys_and_bad_toml_are_rejected() {
        assert!(matches!(
            parse("probe_intervall_seconds = 3"),
            Err(ConfigError::Parse { .. })
        ));
        assert!(matches!(
            parse("bind = 4647"),
            Err(ConfigError::Parse { .. })
        ));
        assert!(matches!(
            parse("probe_timeout_ms = -1"),
            Err(ConfigError::Parse { .. })
        ));
    }

    #[test]
    fn name_must_be_printable_and_short() {
        assert_eq!(invalid_key(parse("name = \"  \"")), "name");
        assert_eq!(
            invalid_key(parse(&format!("name = \"{}\"", "n".repeat(65)))),
            "name"
        );
        assert_eq!(invalid_key(parse("name = \"a\\nb\"")), "name");
    }

    #[test]
    fn bind_must_be_a_socket_address() {
        assert_eq!(invalid_key(parse("bind = \"localhost:4647\"")), "bind");
        assert_eq!(invalid_key(parse("bind = \"0.0.0.0\"")), "bind");
        assert_eq!(
            parse("bind = \"[::1]:4647\"").unwrap().bind,
            "[::1]:4647".parse().unwrap()
        );
    }

    #[test]
    fn servers_file_must_not_be_empty() {
        assert_eq!(invalid_key(parse("servers_file = \" \"")), "servers_file");
    }

    #[test]
    fn probe_interval_range() {
        assert_eq!(
            invalid_key(parse("probe_interval_seconds = 0")),
            "probe_interval_seconds"
        );
        assert_eq!(
            invalid_key(parse("probe_interval_seconds = 3601")),
            "probe_interval_seconds"
        );
        assert!(parse("probe_interval_seconds = 1").is_ok());
        assert!(parse("probe_interval_seconds = 3600").is_ok());
    }

    #[test]
    fn probe_timeout_range() {
        assert_eq!(
            invalid_key(parse("probe_timeout_ms = 99")),
            "probe_timeout_ms"
        );
        assert_eq!(
            invalid_key(parse("probe_timeout_ms = 60001")),
            "probe_timeout_ms"
        );
    }

    #[test]
    fn degraded_threshold_must_not_exceed_timeout() {
        assert_eq!(
            invalid_key(parse("degraded_latency_ms = 0")),
            "degraded_latency_ms"
        );
        assert_eq!(
            invalid_key(parse("probe_timeout_ms = 1000\ndegraded_latency_ms = 1001")),
            "degraded_latency_ms"
        );
        assert!(parse("probe_timeout_ms = 1000\ndegraded_latency_ms = 1000").is_ok());
    }

    #[test]
    fn max_concurrent_probes_range() {
        assert_eq!(
            invalid_key(parse("max_concurrent_probes = 0")),
            "max_concurrent_probes"
        );
        assert_eq!(
            invalid_key(parse("max_concurrent_probes = 257")),
            "max_concurrent_probes"
        );
    }

    #[test]
    fn key_id_must_be_header_safe_and_needs_a_key_file() {
        assert_eq!(
            invalid_key(parse(
                "signing_key_file = \"a.pk8\"\nkey_id = \"has space\""
            )),
            "key_id"
        );
        assert_eq!(
            invalid_key(parse("signing_key_file = \"a.pk8\"\nkey_id = \"a;b\"")),
            "key_id"
        );
        assert_eq!(
            invalid_key(parse(&format!(
                "signing_key_file = \"a.pk8\"\nkey_id = \"{}\"",
                "k".repeat(65)
            ))),
            "key_id"
        );
        assert_eq!(invalid_key(parse("key_id = \"k1\"")), "key_id");
        assert!(is_valid_key_id("kr.2026_v-1"));
    }

    #[test]
    fn cache_ttl_and_rate_limit_ranges() {
        assert_eq!(
            invalid_key(parse("cache_ttl_seconds = 86401")),
            "cache_ttl_seconds"
        );
        assert_eq!(parse("cache_ttl_seconds = 0").unwrap().cache_ttl_seconds, 0);
        assert_eq!(
            invalid_key(parse("rate_limit_requests = 1000001")),
            "rate_limit_requests"
        );
        assert_eq!(
            invalid_key(parse("rate_limit_window_seconds = 0")),
            "rate_limit_window_seconds"
        );
        assert_eq!(invalid_key(parse("max_connections = 0")), "max_connections");
        assert_eq!(
            invalid_key(parse("max_connections = 65537")),
            "max_connections"
        );
        assert_eq!(parse("max_connections = 1").unwrap().max_connections, 1);
        assert_eq!(
            invalid_key(parse("log_retention_days = 0")),
            "log_retention_days"
        );
        assert_eq!(
            invalid_key(parse("log_retention_days = 3651")),
            "log_retention_days"
        );
        assert_eq!(parse("log_dir = \"  \"").unwrap().log_dir, None);
    }

    #[test]
    fn client_ip_header_values() {
        for (text, expected) in [
            ("x-forwarded-for", ClientIpSource::XForwardedFor),
            ("cf-connecting-ip", ClientIpSource::CfConnectingIp),
            ("X-Real-IP", ClientIpSource::XRealIp),
            ("none", ClientIpSource::SocketPeer),
        ] {
            let config = parse(&format!("client_ip_header = \"{text}\"")).unwrap();
            assert_eq!(config.client_ip_header, expected);
        }
        assert_eq!(
            invalid_key(parse("client_ip_header = \"forwarded\"")),
            "client_ip_header"
        );
        assert_eq!(ClientIpSource::SocketPeer.header_name(), None);
        assert_eq!(
            ClientIpSource::XForwardedFor.header_name(),
            Some("x-forwarded-for")
        );
    }

    #[test]
    fn load_locates_the_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("indexer.toml");
        std::fs::write(&path, "probe_interval_seconds = 12\n").unwrap();

        let loaded = IndexerConfig::load(Some(&path), &no_env).unwrap();
        assert_eq!(loaded.config.probe_interval_seconds, 12);
        assert_eq!(loaded.source.as_deref(), Some(path.as_path()));

        let via_env = path.display().to_string();
        let env = move |key: &str| (key == CONFIG_PATH_ENV).then(|| via_env.clone());
        let loaded = IndexerConfig::load(None, &env).unwrap();
        assert_eq!(loaded.config.probe_interval_seconds, 12);

        let missing = dir.path().join("missing.toml");
        assert!(matches!(
            IndexerConfig::load(Some(&missing), &no_env),
            Err(ConfigError::NotFound { .. })
        ));
        let missing_text = missing.display().to_string();
        let env = move |key: &str| (key == CONFIG_PATH_ENV).then(|| missing_text.clone());
        assert!(matches!(
            IndexerConfig::load(None, &env),
            Err(ConfigError::NotFound { .. })
        ));

        std::fs::write(&path, "probe_interval_seconds = \"x\"\n").unwrap();
        assert!(matches!(
            IndexerConfig::load(Some(&path), &no_env),
            Err(ConfigError::Parse { .. })
        ));
    }
}
