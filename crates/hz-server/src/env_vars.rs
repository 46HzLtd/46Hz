//! Every environment variable `hz-server` reads: the single list behind
//! `hz-server config describe`, the server manager's settings page, the
//! redaction of the configuration history and `config show`.
//!
//! A variable is a secret when its value must never be printed, logged or
//! recorded: `config show` says only whether it is set, the configuration
//! history keeps only its fingerprint, and `config set` / `config
//! generate-secret` take it from standard input or make it themselves.
//! Variables that are not in this list are treated like secrets wherever a
//! value would be shown.
//!
//! The descriptions are English operator text, like the command line help
//! (the server manager is an English-only operator tool).

use serde::Serialize;

/// What kind of value a variable takes (how the settings page edits it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VarKind {
    /// Free text (an address, a header name, a model name).
    Text,
    /// A file or folder; relative paths are resolved against the folder of
    /// the environment file.
    Path,
    /// A secret (write-only).
    Secret,
    /// `true` | `false`.
    Bool,
    /// One of `choices`.
    Choice,
    /// A whole number.
    Number,
    /// A list (comma- or `;`-separated, see the description).
    List,
}

/// One environment variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvVar {
    pub name: &'static str,
    /// The settings page section: `server`, `secrets`, `storage`, `paths`,
    /// `seal`, `proxy`, `mcp`, `ai`, `logging`, `retired`.
    pub group: &'static str,
    pub kind: VarKind,
    pub secret: bool,
    /// The server refuses to start in production without it.
    pub required_in_production: bool,
    /// The value used when it is unset (`None`: off / empty / computed).
    pub default: Option<&'static str>,
    /// The accepted values of a `choice`.
    pub choices: &'static [&'static str],
    /// Read only by the command line tools, not by the running server
    /// (changing it needs no restart).
    pub tools_only: bool,
    /// No longer used: the server ignores it (and may warn); delete it.
    pub retired: bool,
    pub description: &'static str,
}

const fn var(
    name: &'static str,
    group: &'static str,
    kind: VarKind,
    default: Option<&'static str>,
    description: &'static str,
) -> EnvVar {
    EnvVar {
        name,
        group,
        kind,
        secret: matches!(kind, VarKind::Secret),
        required_in_production: false,
        default,
        choices: &[],
        tools_only: false,
        retired: false,
        description,
    }
}

const fn required(mut v: EnvVar) -> EnvVar {
    v.required_in_production = true;
    v
}

const fn choices(mut v: EnvVar, values: &'static [&'static str]) -> EnvVar {
    v.choices = values;
    v
}

const fn tools_only(mut v: EnvVar) -> EnvVar {
    v.tools_only = true;
    v
}

const fn retired(mut v: EnvVar) -> EnvVar {
    v.retired = true;
    v
}

use VarKind::{Bool, Choice, List, Number, Path, Secret, Text};

/// Every variable, in settings-page order.
pub const ENV_VARS: &[EnvVar] = &[
    // server
    choices(
        var(
            "HZ_ENV",
            "server",
            Choice,
            Some("development"),
            "production refuses weak configuration (secrets, seal keys) and disables the development staff accounts; development is for a test machine only.",
        ),
        &["development", "production"],
    ),
    var(
        "HZ_BIND",
        "server",
        Text,
        Some("127.0.0.1:4646"),
        "The address and port the API listens on (host:port). Behind Caddy on the same machine keep it on 127.0.0.1.",
    ),
    var(
        "HZ_SERVER_ID",
        "server",
        Text,
        None,
        "The id of this server in the indexer's servers.toml ([a-z0-9-]{1,64}); reported by /api/v1/health.",
    ),
    var(
        "HZ_COOKIE_SECURE",
        "server",
        Bool,
        Some("false"),
        "Always mark cookies Secure. Turn it on behind HTTPS (production warns while it is off).",
    ),
    var(
        "HZ_CORS_ORIGINS",
        "server",
        List,
        None,
        "Comma-separated http(s) origins allowed to call the API cross-origin with credentials (a separate web front end).",
    ),
    var(
        "HZ_TIMEZONE",
        "server",
        Text,
        Some("Asia/Seoul"),
        "The IANA time zone of the staff console's days and calendar, and of the reading hours ([reading] in settings.toml).",
    ),
    var(
        "HZ_ALLOW_SEED",
        "server",
        Bool,
        Some("false"),
        "Allow `hz-server seed-demo` (which wipes all data) in production. Leave it off.",
    ),
    // secrets
    required(var(
        "HZ_SESSION_SECRET",
        "secrets",
        Secret,
        None,
        "Signs staff sessions, keys the digests of staff three-word passphrases and seals the secrets of their authenticator apps (32 bytes or more). Replacing it signs every staff member out and invalidates every staff account's stored passphrase digest and app (each account then needs `hz-server staff reset <loginId>`).",
    )),
    required(var(
        "HZ_MIGRATION_CODE_PEPPER",
        "secrets",
        Secret,
        None,
        "Keys the digests of people's letterbox keys, 46HZ-XXXX-XXXX (32 bytes or more). Keep a copy offline: replacing or losing it invalidates every letterbox key users hold.",
    )),
    var(
        "HZ_SETTINGS_ENCRYPTION_KEY",
        "secrets",
        Secret,
        None,
        "Encrypts an AI API key entered in /admin/settings at rest (32 bytes, base64). Without it such a key is lost on restart.",
    ),
    var(
        "HZ_PENDING_TEXT_KEY",
        "secrets",
        Secret,
        None,
        "Encrypts pending-masking text at rest in the database while the local Stage 1 PII model is temporarily unavailable (32 bytes, base64). Required in production when HZ_AI_PII_ENABLED=true. Keep a copy offline: replacing or losing it makes rows still waiting to be masked unreadable until deleted.",
    ),
    // storage
    choices(
        var(
            "HZ_DB_ENGINE",
            "storage",
            Choice,
            Some("embedded"),
            "embedded: one SQLite file (WAL) next to the server; postgres: a PostgreSQL server (DATABASE_URL). Switching to postgres moves no data: run `hz-server transfer` first, or the server starts on an empty database.",
        ),
        &["embedded", "postgres"],
    ),
    var(
        "HZ_DATABASE_PATH",
        "storage",
        Path,
        Some("./data/46hz.db"),
        "The embedded database file; its folder is created private.",
    ),
    var(
        "DATABASE_URL",
        "storage",
        Secret,
        None,
        "The PostgreSQL connection URL (postgresql://user:password@host/db), required with HZ_DB_ENGINE=postgres. A secret because it carries the password.",
    ),
    var(
        "DATABASE_POOL_MAX",
        "storage",
        Number,
        Some("10"),
        "PostgreSQL connections at most.",
    ),
    var(
        "DATABASE_CONNECT_TIMEOUT_MS",
        "storage",
        Number,
        Some("5000"),
        "PostgreSQL connect and acquire timeout in milliseconds.",
    ),
    var(
        "DATABASE_IDLE_TIMEOUT_MS",
        "storage",
        Number,
        Some("30000"),
        "PostgreSQL idle connection timeout in milliseconds.",
    ),
    // paths
    var(
        "HZ_SETTINGS_PATH",
        "paths",
        Path,
        Some("./settings.toml"),
        "The operator's settings file (factory values it overrides; the web console's values override it).",
    ),
    var(
        "HZ_SETTINGS_OVERRIDE_PATH",
        "paths",
        Path,
        Some("./.settings.override.json"),
        "The mirror of the web console's settings edits. A Windows service uses data/.settings.override.json unless this is set.",
    ),
    var(
        "HZ_ASN_DATA_PATH",
        "paths",
        Path,
        Some("data/ip2asn-combined.tsv"),
        "The offline IP-to-ASN table (iptoasn 5-column TSV), used only by the /diagnosis self-echo; nothing is stored. A missing file shows an unknown network there.",
    ),
    tools_only(var(
        "HZ_CONFIG_HISTORY_DIR",
        "paths",
        Path,
        Some("data/config-history"),
        "The configuration history: a local Git repository (no remote) of the configuration files, secrets replaced by fingerprints. Only Administrators and SYSTEM can open it.",
    )),
    tools_only(var(
        "HZ_CADDYFILE_PATH",
        "paths",
        Path,
        None,
        "The Caddyfile in front of this server (for example C:\\Caddy\\Caddyfile), recorded in the configuration history when set.",
    )),
    // seal
    required(var(
        "HZ_SEAL_SIGNING_KEY",
        "seal",
        Path,
        None,
        "The server's origin signing key file (`hz-server seal-signing-key <file>`). It signs sealed origins and opens nothing.",
    )),
    required(var(
        "HZ_SEAL_PUBLIC_KEYS",
        "seal",
        List,
        None,
        "One or two armored pure post-quantum v4 public key files made by hz-unseal on the key PC (public.asc), separated by ;. Origins are sealed to them (FIPS 203 ML-KEM-1024 + FIPS 205 SLH-DSA-SHAKE-256s); classical and OpenPGP keys are refused, and never put a secret key here.",
    )),
    // proxy
    choices(
        var(
            "HZ_CLIENT_IP_HEADER",
            "proxy",
            Choice,
            Some("x-forwarded-for"),
            "Which header carries the client address, believed only from a trusted proxy (HZ_TRUSTED_PROXIES). none: the socket peer.",
        ),
        &["x-forwarded-for", "cf-connecting-ip", "x-real-ip", "none"],
    ),
    var(
        "HZ_CLIENT_PORT_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the client's source port (x-hz-client-port with the shipped Caddyfile). Set it only if the proxy overwrites that header.",
    ),
    var(
        "HZ_SERVER_IP_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the address the proxy accepted the client on (x-hz-server-ip with the shipped Caddyfile). Same rule as the port header.",
    ),
    var(
        "HZ_SERVER_PORT_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the port the proxy accepted the client on (x-hz-server-port with the shipped Caddyfile). Same rule as the port header.",
    ),
    var(
        "HZ_HTTP_PROTO_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the client-facing HTTP protocol (x-hz-http-proto with the shipped Caddyfile). Display-only on /diagnosis and believed only from trusted proxies; set it only if Caddy overwrites that header.",
    ),
    var(
        "HZ_TLS_VERSION_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the client-facing TLS version (x-hz-tls-version with the shipped Caddyfile). Display-only on /diagnosis and believed only from trusted proxies; set it only if Caddy overwrites that header.",
    ),
    var(
        "HZ_TLS_CIPHER_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the client-facing TLS cipher suite (x-hz-tls-cipher with the shipped Caddyfile). Display-only on /diagnosis and believed only from trusted proxies; set it only if Caddy overwrites that header.",
    ),
    var(
        "HZ_TLS_ECH_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with whether Encrypted Client Hello (ECH) was accepted (x-hz-tls-ech with the shipped Caddyfile). Display-only on /diagnosis and believed only from trusted proxies; set it only if Caddy overwrites that header.",
    ),
    var(
        "HZ_TLS_GROUP_HEADER",
        "proxy",
        Text,
        Some("none"),
        "The header with the client-facing TLS key exchange group, for example X25519MLKEM768 (x-hz-tls-group with the shipped Caddyfile; the value needs the 46Hz Caddy build with the hz_tls_info module). Display-only on /diagnosis and believed only from trusted proxies; set it only if Caddy overwrites that header.",
    ),
    var(
        "HZ_TRUSTED_PROXIES",
        "proxy",
        List,
        Some("127.0.0.0/8,::1"),
        "Comma-separated addresses or ranges whose forwarding headers are believed. A /0 range is refused in production.",
    ),
    // mcp
    var(
        "HZ_MCP_TOKEN",
        "mcp",
        Secret,
        None,
        "The bearer token of /api/v1/mcp (32 characters or more in production).",
    ),
    var(
        "HZ_MCP_ALLOW_LOOPBACK",
        "mcp",
        Bool,
        Some("false in production, true in development"),
        "Allow MCP without a token from this machine. Keep it off behind any reverse proxy.",
    ),
    // ai
    var(
        "HZ_AI_PII_ENABLED",
        "ai",
        Bool,
        Some("false"),
        "Run the local Stage 1 PII masking model (llama-server on loopback) before storing masked text or calling an external AI provider.",
    ),
    var(
        "HZ_AI_PII_REQUIRED",
        "ai",
        Bool,
        Some("false"),
        "Refuse to send text to any external AI provider when the local Stage 1 PII model is off or fails; letters and replies stay held as SENSITIVE.",
    ),
    var(
        "HZ_AI_PII_BASE_URL",
        "ai",
        Text,
        Some("http://127.0.0.1:9931"),
        "Loopback endpoint of the local Stage 1 PII masking server (must be 127.0.0.1, ::1 or localhost in production).",
    ),
    var(
        "HZ_AI_PII_API_KEY",
        "ai",
        Secret,
        None,
        "Bearer token sent to the local Stage 1 PII masking server (blocks other local processes and browsers from calling it).",
    ),
    var(
        "HZ_AI_PII_MODEL",
        "ai",
        Text,
        None,
        "Model identifier sent to the local Stage 1 PII masking server.",
    ),
    var(
        "HZ_AI_PII_TIMEOUT_MS",
        "ai",
        Number,
        Some("15000"),
        "Per-request timeout of the local Stage 1 PII masking server in milliseconds (1000 to 300000).",
    ),
    var(
        "HZ_AI_PII_MAX_CONCURRENCY",
        "ai",
        Number,
        Some("2"),
        "Maximum concurrent requests sent to the local Stage 1 PII masking server (1 to 16).",
    ),
    choices(
        var(
            "AI_PROVIDER",
            "ai",
            Choice,
            None,
            "The AI provider (overrides the web console's choice). Only locally masked text is sent to it; without a key every letter waits for a moderator.",
        ),
        &["gemini", "openai", "bedrock"],
    ),
    var("GEMINI_API_KEY", "ai", Secret, None, "The Gemini API key."),
    var(
        "GEMINI_BASE_URL",
        "ai",
        Text,
        None,
        "Another Gemini endpoint (the key is sent only there).",
    ),
    var(
        "GEMINI_MODEL",
        "ai",
        Text,
        None,
        "The Gemini model when the web console sets none.",
    ),
    var(
        "OPENAI_API_KEY",
        "ai",
        Secret,
        None,
        "The key of an OpenAI-compatible endpoint.",
    ),
    var(
        "OPENAI_BASE_URL",
        "ai",
        Text,
        None,
        "The OpenAI-compatible endpoint (the key is sent only there).",
    ),
    var(
        "OPENAI_MODEL",
        "ai",
        Text,
        None,
        "The OpenAI-compatible model when the web console sets none.",
    ),
    var(
        "BEDROCK_API_KEY",
        "ai",
        Secret,
        None,
        "The Amazon Bedrock API key (sent as Authorization: Bearer to the Converse API).",
    ),
    var(
        "AWS_BEARER_TOKEN_BEDROCK",
        "ai",
        Secret,
        None,
        "Standard AWS Bedrock API key variable (read when BEDROCK_API_KEY is unset).",
    ),
    var(
        "BEDROCK_REGION",
        "ai",
        Text,
        Some("ap-northeast-2"),
        "AWS region for the Amazon Bedrock Converse endpoint when BEDROCK_BASE_URL is unset (for example ap-northeast-2 or ap-southeast-2).",
    ),
    var(
        "BEDROCK_BASE_URL",
        "ai",
        Text,
        None,
        "Another Amazon Bedrock runtime endpoint (the key is sent only there).",
    ),
    var(
        "BEDROCK_MODEL",
        "ai",
        Text,
        None,
        "The Amazon Bedrock model or inference profile ID when the web console sets none (default amazon.nova-lite-v1:0, which Seoul serves only as apac.amazon.nova-lite-v1:0).",
    ),
    var(
        "AI_API_KEY",
        "ai",
        Secret,
        None,
        "A key for whichever provider is chosen, when the provider's own key is unset.",
    ),
    var(
        "AI_BASE_URL",
        "ai",
        Text,
        None,
        "An endpoint for whichever provider is chosen, when the provider's own is unset.",
    ),
    var(
        "AI_MODEL",
        "ai",
        Text,
        None,
        "A model for whichever provider is chosen, when the provider's own is unset.",
    ),
    // logging
    var(
        "HZ_LOG_DIR",
        "logging",
        Path,
        Some("logs (Windows service); standard output otherwise"),
        "Daily log files <dir>/hz-server.<YYYY-MM-DD>.log.",
    ),
    var(
        "HZ_LOG_RETENTION_DAYS",
        "logging",
        Number,
        Some("14"),
        "Days of daily log files kept, today included (1 to 3650).",
    ),
    var(
        "HZ_LOG_MAX_FILE_MB",
        "logging",
        Number,
        Some("256"),
        "Size cap of one day's log file in MiB (1 to 65536): past it the day's further lines are dropped, with one line that says so.",
    ),
    choices(
        var(
            "HZ_LOG_FORMAT",
            "logging",
            Choice,
            Some("json in production, pretty in development"),
            "The log line format.",
        ),
        &["json", "pretty"],
    ),
    var(
        "RUST_LOG",
        "logging",
        Text,
        Some("info"),
        "The log filter (for example info or hz_server=debug). Targets that could print addresses stay off.",
    ),
    // retired
    retired(var(
        "ADMIN_PASSCODE",
        "retired",
        Secret,
        None,
        "Retired: staff sign in with personal accounts. The server ignores it with a warning; delete it.",
    )),
    retired(var(
        "MODERATOR_PASSCODE",
        "retired",
        Secret,
        None,
        "Retired: staff sign in with personal accounts. The server ignores it with a warning; delete it.",
    )),
    retired(var(
        "HZ_WEBAUTHN_RP_ID",
        "retired",
        Text,
        None,
        "Retired: staff sign in with their three-word passphrase only. The server ignores it with a warning; delete it.",
    )),
    retired(var(
        "HZ_WEBAUTHN_ORIGINS",
        "retired",
        List,
        None,
        "Retired: staff sign in with their three-word passphrase only. The server ignores it with a warning; delete it.",
    )),
    retired(var(
        "HZ_MCP_ALLOW_LOCAL",
        "retired",
        Bool,
        None,
        "Retired spelling of HZ_MCP_ALLOW_LOOPBACK (still read when that is unset); rename it.",
    )),
];

/// The described variable `name`.
pub fn find(name: &str) -> Option<&'static EnvVar> {
    ENV_VARS.iter().find(|v| v.name == name)
}

/// Whether a value of `name` must never be shown: a described secret, or a
/// variable this list does not know.
pub fn is_secret(name: &str) -> bool {
    find(name).is_none_or(|v| v.secret)
}

/// The secrets `config generate-secret` can make, and how many random bytes
/// each gets.
pub const GENERATED_SECRETS: [(&str, usize); 5] = [
    ("HZ_SESSION_SECRET", 48),
    ("HZ_MIGRATION_CODE_PEPPER", 48),
    ("HZ_SETTINGS_ENCRYPTION_KEY", 32),
    ("HZ_PENDING_TEXT_KEY", 32),
    ("HZ_MCP_TOKEN", 48),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_well_formed() {
        for (i, v) in ENV_VARS.iter().enumerate() {
            assert!(hz_platform::env_file::is_valid_key(v.name), "{}", v.name);
            assert!(
                ENV_VARS[i + 1..].iter().all(|w| w.name != v.name),
                "{} twice",
                v.name
            );
            assert!(!v.description.is_empty(), "{}", v.name);
            assert_eq!(
                v.kind == VarKind::Choice,
                !v.choices.is_empty(),
                "{}",
                v.name
            );
            assert_eq!(v.secret, v.kind == VarKind::Secret, "{}", v.name);
        }
        for (name, bytes) in GENERATED_SECRETS {
            assert!(find(name).is_some_and(|v| v.secret), "{name}");
            assert!(bytes >= 32);
        }
        assert!(is_secret("HZ_SESSION_SECRET"));
        assert!(is_secret("DATABASE_URL"));
        assert!(is_secret("SOMETHING_UNKNOWN"), "unknown means hidden");
        assert!(!is_secret("HZ_BIND"));
    }

    /// Every variable of the shipped service template (set or commented
    /// out) is described, so the settings page can show it.
    #[test]
    fn the_service_template_is_fully_described() {
        let template = include_str!("../../../hz-server.env.example");
        for line in template.lines() {
            let body = line.trim().trim_start_matches('#').trim();
            let Some((key, _)) = body.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && key.contains('_')
            {
                assert!(find(key).is_some(), "{key} is not described");
            }
        }
    }

    /// The variables production refuses to start without are the ones the
    /// configuration check names.
    #[test]
    fn production_requirements_match_the_configuration() {
        let required: Vec<&str> = ENV_VARS
            .iter()
            .filter(|v| v.required_in_production)
            .map(|v| v.name)
            .collect();
        assert_eq!(
            required,
            [
                "HZ_SESSION_SECRET",
                "HZ_MIGRATION_CODE_PEPPER",
                "HZ_SEAL_SIGNING_KEY",
                "HZ_SEAL_PUBLIC_KEYS"
            ]
        );
        let error = crate::config::ServerConfig::from_lookup(|key| {
            (key == "HZ_ENV").then(|| "production".to_owned())
        })
        .unwrap_err();
        assert!(required.contains(&error.key), "{}", error.key);
        for warning in crate::config::ConfigWarning::ALL {
            assert!(find(warning.variable()).is_some(), "{}", warning.code());
        }
    }
}
