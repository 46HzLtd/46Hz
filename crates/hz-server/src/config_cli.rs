//! `hz-server config …`: the service environment file and the configuration
//! history, for operators and the server manager app (`Hz46.Mgr.exe`).
//!
//! ```text
//! hz-server config describe [--json]
//! hz-server config show --env-file <path> [--json]
//! hz-server config check --env-file <path> [--stdin] [--json]
//! hz-server config set --env-file <path> --stdin [--json]
//! hz-server config generate-secret <NAME> --env-file <path> [--replace] [--json]
//! hz-server config history [--limit <n>] [--env-file <path>] [--json]
//! hz-server config diff <record> [--env-file <path>] [--json]
//! hz-server config restore <record> --env-file <path> [--json]
//! hz-server config snapshot [--env-file <path>] [--json]
//! ```
//!
//! - `describe` lists every variable ([`crate::env_vars`]): the settings page
//!   is built from it, nothing is hard-coded in the app.
//! - `show` prints the file's values; a secret is only "set" or not.
//! - `check` runs the production validation the server runs at start-up
//!   (plus the seal keys, the settings file and the file permissions the
//!   service checks) without starting anything. With `--stdin` it checks the
//!   file as it would be after the changes on standard input. Exit 0 when the
//!   configuration is valid, 1 when it is not; the report is printed either
//!   way.
//! - `set` applies the changes on standard input (one JSON object: variable
//!   name to string value, `null` removes it), rewrites the file atomically
//!   keeping its permissions, records the configuration history and checks
//!   the result. Secrets therefore never appear on a command line.
//! - `generate-secret` makes a random session secret, pepper, settings
//!   encryption key or MCP token and writes it into the file; the value is
//!   printed nowhere. An existing value needs `--replace`.
//! - `history`, `diff` and `restore` read the configuration history
//!   ([`hz_platform::config_history`]); `restore` brings back the non-secret
//!   values of the environment file and `settings.toml` of a record (secrets
//!   are recorded as fingerprints only and are never restored).
//! - `snapshot` records the files as they are now plus the live settings the
//!   web console edits (read from the database without changing it).
//!
//! `set`, `generate-secret` and `restore` create a missing environment file
//! (private to Administrators and SYSTEM). A failure to record the history
//! never undoes or blocks the change: it is reported as a warning. Nothing
//! here prints, logs or records a secret value.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::Utc;
use hz_platform::config_history::{ConfigHistory, FileDiff, HistoryEntry, RecordRequest};
use hz_platform::env_file;
use hz_platform::private_fs::{Readers, broad_access, replace_file_contents};
use hz_storage::StorageConfig;
use serde::Serialize;
use serde_json::Value;

use crate::config::{HzEnv, ServerConfig};
use crate::env_vars::{self, ENV_VARS, EnvVar, GENERATED_SECRETS};
use crate::origin::OriginSeal;
use crate::secrets::SettingsCipher;
use crate::service::{
    LOG_RETENTION_VAR, absolute_in, log_retention_days, service_environment, service_home,
};
use crate::settings_store::{SettingsPaths, SettingsStore, check_settings_file};

pub const USAGE: &str = "hz-server config describe [--json]
       hz-server config show --env-file <path> [--json]
       hz-server config check --env-file <path> [--stdin] [--json]      exit 1 when the configuration is invalid
       hz-server config set --env-file <path> --stdin [--json]          changes as one JSON object on standard input: {\"NAME\": \"value\", \"OTHER\": null}
       hz-server config generate-secret <NAME> --env-file <path> [--replace] [--json]   HZ_SESSION_SECRET | HZ_MIGRATION_CODE_PEPPER | HZ_SETTINGS_ENCRYPTION_KEY | HZ_PENDING_TEXT_KEY | HZ_MCP_TOKEN
       hz-server config history [--limit <n>] [--env-file <path>] [--json]
       hz-server config diff <record> [--env-file <path>] [--json]
       hz-server config restore <record> --env-file <path> [--json]     non-secret values only
       hz-server config snapshot [--env-file <path>] [--json]";

/// Where the configuration history is kept, relative to the folder of the
/// environment file (`HZ_CONFIG_HISTORY_DIR` overrides it).
pub const DEFAULT_HISTORY_DIR: &str = "data/config-history";
pub const HISTORY_DIR_VAR: &str = "HZ_CONFIG_HISTORY_DIR";
pub const CADDYFILE_VAR: &str = "HZ_CADDYFILE_PATH";

/// The names files have inside the configuration history.
pub const ENV_RECORD: &str = "hz-server.env";
pub const SETTINGS_RECORD: &str = "settings.toml";
pub const OVERRIDE_RECORD: &str = "settings.override.json";
pub const CADDYFILE_RECORD: &str = "Caddyfile";
pub const EFFECTIVE_RECORD: &str = "effective-settings.json";

/// Records `config history` lists by default.
pub const DEFAULT_HISTORY_LIMIT: usize = 50;
pub const MAX_HISTORY_LIMIT: usize = 1000;
/// Largest standard input `--stdin` accepts.
const MAX_STDIN_BYTES: u64 = 1024 * 1024;

/// A command that could not do its job: what to print on stderr and the
/// exit code (1 failure, 2 usage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    pub exit_code: u8,
    pub message: String,
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            message: message.into(),
        }
    }

    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            message: message.into(),
        }
    }
}

/// What a command prints on stdout, and its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    pub text: String,
    pub exit_code: u8,
}

impl CliOutput {
    fn ok(text: String) -> Self {
        Self { text, exit_code: 0 }
    }
}

fn json<T: Serialize>(value: &T) -> Result<String, CliError> {
    serde_json::to_string_pretty(value).map_err(|e| CliError::failure(e.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigCommand {
    Describe,
    Show,
    Check { stdin: bool },
    Set,
    GenerateSecret { name: String, replace: bool },
    History { limit: usize },
    Diff { record: String },
    Restore { record: String },
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigArgs {
    pub command: ConfigCommand,
    pub env_file: Option<PathBuf>,
    pub json: bool,
}

/// Parses the arguments after `config`.
pub fn parse_args(args: &[String]) -> Result<ConfigArgs, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut env_file = None;
    let mut json = false;
    let mut stdin = false;
    let mut replace = false;
    let mut limit = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = |what: &str| -> Result<String, String> {
            let value = match &inline {
                Some(v) => v.clone(),
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{flag} needs {what}"))?,
            };
            if value.is_empty() {
                return Err(format!("{flag} needs {what}"));
            }
            Ok(value)
        };
        match flag {
            "--env-file" => {
                let path = value("a path")?;
                if env_file.replace(PathBuf::from(path)).is_some() {
                    return Err("--env-file is given twice".to_owned());
                }
            }
            "--limit" => {
                let raw = value("a number")?;
                let n = raw
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=MAX_HISTORY_LIMIT).contains(n))
                    .ok_or_else(|| format!("--limit must be 1 to {MAX_HISTORY_LIMIT}"))?;
                limit = Some(n);
            }
            "--json" if inline.is_none() => json = true,
            "--stdin" if inline.is_none() => stdin = true,
            "--replace" if inline.is_none() => replace = true,
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            _ => positional.push(arg.clone()),
        }
    }
    let command = match positional.as_slice() {
        [c] if c == "describe" => ConfigCommand::Describe,
        [c] if c == "show" => ConfigCommand::Show,
        [c] if c == "check" => ConfigCommand::Check { stdin },
        [c] if c == "set" => {
            if !stdin {
                return Err(
                    "config set reads the changes from standard input: add --stdin".to_owned(),
                );
            }
            ConfigCommand::Set
        }
        [c, name] if c == "generate-secret" => ConfigCommand::GenerateSecret {
            name: name.clone(),
            replace,
        },
        [c] if c == "generate-secret" => {
            return Err("config generate-secret needs the variable name".to_owned());
        }
        [c] if c == "history" => ConfigCommand::History {
            limit: limit.unwrap_or(DEFAULT_HISTORY_LIMIT),
        },
        [c, record] if c == "diff" => ConfigCommand::Diff {
            record: record.clone(),
        },
        [c, record] if c == "restore" => ConfigCommand::Restore {
            record: record.clone(),
        },
        [c] if c == "diff" || c == "restore" => {
            return Err(format!("config {c} needs a record id (see config history)"));
        }
        [c] if c == "snapshot" => ConfigCommand::Snapshot,
        [] => {
            return Err(
                "config needs a command: describe, show, check, set, generate-secret, history, diff, restore or snapshot"
                    .to_owned(),
            );
        }
        [c, extra, ..]
            if matches!(
                c.as_str(),
                "describe" | "show" | "check" | "set" | "history" | "snapshot"
            ) =>
        {
            return Err(format!("unexpected argument `{extra}`"));
        }
        [c, ..]
            if matches!(c.as_str(), "generate-secret" | "diff" | "restore")
                && positional.len() > 2 =>
        {
            return Err(format!("unexpected argument `{}`", positional[2]));
        }
        [c, ..] => return Err(format!("unknown config command `{c}`")),
    };
    if stdin && !matches!(command, ConfigCommand::Check { .. } | ConfigCommand::Set) {
        return Err("--stdin belongs to config check and config set".to_owned());
    }
    if replace && !matches!(command, ConfigCommand::GenerateSecret { .. }) {
        return Err("--replace belongs to config generate-secret".to_owned());
    }
    if limit.is_some() && !matches!(command, ConfigCommand::History { .. }) {
        return Err("--limit belongs to config history".to_owned());
    }
    let needs_file = matches!(
        command,
        ConfigCommand::Show
            | ConfigCommand::Check { .. }
            | ConfigCommand::Set
            | ConfigCommand::GenerateSecret { .. }
            | ConfigCommand::Restore { .. }
    );
    if needs_file && env_file.is_none() {
        return Err("this config command needs --env-file <path>".to_owned());
    }
    if matches!(command, ConfigCommand::Describe) && env_file.is_some() {
        return Err("config describe takes no --env-file".to_owned());
    }
    Ok(ConfigArgs {
        command,
        env_file,
        json,
    })
}

/// One environment file, read once.
#[derive(Debug, Clone)]
pub struct EnvContext {
    /// Absolute path of the file.
    pub path: PathBuf,
    /// Its folder: relative paths in the file are resolved against it (the
    /// service's working directory).
    pub home: PathBuf,
    /// The file's text (`""` for a file that does not exist yet).
    pub text: String,
    pub entries: Vec<(String, String)>,
    pub exists: bool,
}

impl EnvContext {
    /// Reads `path`; a missing file is an error unless `allow_missing`.
    pub fn load(path: &Path, allow_missing: bool) -> Result<Self, CliError> {
        let path = std::path::absolute(path)
            .map_err(|e| CliError::failure(format!("cannot resolve {}: {e}", path.display())))?;
        let home = service_home(&path);
        let (text, exists) = match std::fs::read_to_string(&path) {
            Ok(text) => (text, true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && allow_missing => {
                if !home.is_dir() {
                    return Err(CliError::failure(format!(
                        "the folder {} does not exist",
                        home.display()
                    )));
                }
                (String::new(), false)
            }
            Err(e) => {
                return Err(CliError::failure(format!(
                    "cannot read {}: {e}",
                    path.display()
                )));
            }
        };
        let entries = env_file::parse(&text)
            .map_err(|e| CliError::failure(format!("{}: {e}", path.display())))?;
        Ok(Self {
            path,
            home,
            text,
            entries,
            exists,
        })
    }

    /// The variables the service sees: the file's entries plus the service
    /// defaults (`HZ_LOG_DIR=logs`, the override file in `data`).
    pub fn service_vars(&self) -> Vec<(String, String)> {
        service_environment(self.entries.clone(), |_| None)
    }

    /// The value of `key` in the file (not the service defaults).
    pub fn value(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

fn lookup_in(vars: &[(String, String)], key: &str) -> Option<String> {
    vars.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// The configuration history of `env` (or of the process environment and
/// working directory without one).
pub fn history_for(env: Option<&EnvContext>) -> ConfigHistory {
    let (vars, home) = match env {
        Some(env) => (env.service_vars(), env.home.clone()),
        None => (
            std::env::var(HISTORY_DIR_VAR)
                .map(|v| vec![(HISTORY_DIR_VAR.to_owned(), v)])
                .unwrap_or_default(),
            PathBuf::from("."),
        ),
    };
    let dir = lookup_in(&vars, HISTORY_DIR_VAR).unwrap_or_else(|| DEFAULT_HISTORY_DIR.to_owned());
    let dir = absolute_in(&home, Path::new(&dir));
    ConfigHistory::new(std::path::absolute(&dir).unwrap_or(dir))
}

// ───────────────────────────── describe / show ─────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DescribeReport {
    pub program: &'static str,
    pub version: &'static str,
    pub variables: &'static [EnvVar],
}

pub fn describe() -> DescribeReport {
    DescribeReport {
        program: "hz-server",
        version: env!("CARGO_PKG_VERSION"),
        variables: ENV_VARS,
    }
}

fn describe_text(report: &DescribeReport) -> String {
    let mut out = String::new();
    let mut group = "";
    for v in report.variables {
        if v.group != group {
            group = v.group;
            out.push_str(&format!("[{group}]\n"));
        }
        let mut flags = vec![format!("{:?}", v.kind).to_ascii_lowercase()];
        if v.secret {
            flags.push("secret".to_owned());
        }
        if v.required_in_production {
            flags.push("required in production".to_owned());
        }
        if v.retired {
            flags.push("retired".to_owned());
        }
        if v.tools_only {
            flags.push("tools only".to_owned());
        }
        out.push_str(&format!("  {} ({})", v.name, flags.join(", ")));
        if let Some(default) = v.default {
            out.push_str(&format!(" default: {default}"));
        }
        if !v.choices.is_empty() {
            out.push_str(&format!(" one of: {}", v.choices.join(", ")));
        }
        out.push_str(&format!("\n      {}\n", v.description));
    }
    out.trim_end().to_owned()
}

/// One variable of `config show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownVariable {
    pub name: String,
    /// It is in the file with a non-empty value.
    pub set: bool,
    /// The value; always `null` for a secret or an unknown variable.
    pub value: Option<String>,
    pub secret: bool,
    /// `hz-server` reads it (it is in `config describe`).
    pub known: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShowReport {
    pub env_file: String,
    /// Every described variable (in `config describe` order), then the
    /// file's unknown ones.
    pub variables: Vec<ShownVariable>,
}

pub fn show(env: &EnvContext) -> ShowReport {
    let mut variables: Vec<ShownVariable> = ENV_VARS
        .iter()
        .map(|v| {
            let value = env.value(v.name).filter(|value| !value.trim().is_empty());
            ShownVariable {
                name: v.name.to_owned(),
                set: value.is_some(),
                value: if v.secret {
                    None
                } else {
                    value.map(str::to_owned)
                },
                secret: v.secret,
                known: true,
            }
        })
        .collect();
    for (key, value) in &env.entries {
        if env_vars::find(key).is_none() {
            variables.push(ShownVariable {
                name: key.clone(),
                set: !value.trim().is_empty(),
                value: None,
                secret: true,
                known: false,
            });
        }
    }
    ShowReport {
        env_file: env.path.display().to_string(),
        variables,
    }
}

fn show_text(report: &ShowReport) -> String {
    let mut out = format!("{}\n", report.env_file);
    for v in &report.variables {
        let shown = match (&v.value, v.set) {
            (Some(value), _) => value.clone(),
            (None, true) => "set".to_owned(),
            (None, false) => "-".to_owned(),
        };
        let note = if v.known {
            ""
        } else {
            "  (unknown to hz-server)"
        };
        out.push_str(&format!("  {:<30} {shown}{note}\n", v.name));
    }
    out.trim_end().to_owned()
}

// ───────────────────────────── check ─────────────────────────────

/// One problem `config check` found. `variable` names the setting to fix
/// (`null` when it is about the file as a whole).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub variable: Option<String>,
    /// A stable code (`INVALID`, `FILE_MISSING`, `SEAL_KEYS`, a warning code
    /// of [`crate::config::ConfigWarning::code`], ...).
    pub code: String,
    /// English text for the operator; never a value.
    pub message: String,
}

impl Finding {
    fn new(variable: Option<&str>, code: &str, message: impl Into<String>) -> Self {
        Self {
            variable: variable.map(str::to_owned),
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub env_file: String,
    /// `production` | `development`; `null` when `HZ_ENV` is invalid.
    pub environment: Option<String>,
    /// No error: the service would start with this configuration.
    pub valid: bool,
    /// The configuration errors. The server stops at the first error of its
    /// own validation, so fix it and check again to see the next one.
    pub errors: Vec<Finding>,
    pub warnings: Vec<Finding>,
    /// The variables `--stdin` changed (names only).
    pub proposed: Vec<String>,
}

impl CheckReport {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{}: {} ({})",
            self.env_file,
            if self.valid { "valid" } else { "INVALID" },
            self.environment.as_deref().unwrap_or("unknown environment")
        );
        if !self.proposed.is_empty() {
            out.push_str(&format!(
                "\nwith the proposed changes to: {}",
                self.proposed.join(", ")
            ));
        }
        for (label, list) in [("error", &self.errors), ("warning", &self.warnings)] {
            for finding in list {
                out.push_str(&format!(
                    "\n{label} {}: {}",
                    finding.variable.as_deref().unwrap_or("(file)"),
                    finding.message
                ));
            }
        }
        out
    }
}

/// Checks `entries` as the service at `path` would see them.
pub fn check_entries(
    path: &Path,
    home: &Path,
    entries: &[(String, String)],
    proposed: Vec<String>,
) -> CheckReport {
    let vars = service_environment(entries.to_vec(), |_| None);
    let lookup = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    let config = match ServerConfig::from_lookup(lookup) {
        Ok(config) => Some(config),
        Err(error) => {
            errors.push(Finding::new(Some(error.key), "INVALID", error.reason));
            None
        }
    };
    if let Err(message) = log_retention_days(lookup) {
        errors.push(Finding::new(Some(LOG_RETENTION_VAR), "INVALID", message));
    }
    if let Err(message) = crate::service::log_max_file_bytes(lookup) {
        errors.push(Finding::new(
            Some(crate::service::LOG_MAX_FILE_VAR),
            "INVALID",
            message,
        ));
    }
    let env = config
        .as_ref()
        .map(|c| c.env)
        .or_else(|| HzEnv::parse(lookup("HZ_ENV").as_deref()));
    let production = env.is_some_and(HzEnv::is_production);

    if let Some(config) = &config {
        for warning in &config.warnings {
            warnings.push(Finding::new(
                Some(warning.variable()),
                warning.code(),
                warning.message(),
            ));
        }
        if let Some(signing_key) = &config.seal_signing_key {
            let signing_key = absolute_in(home, signing_key);
            let public: Vec<PathBuf> = config
                .seal_public_keys
                .iter()
                .map(|p| absolute_in(home, p))
                .collect();
            let mut files_exist = true;
            if !signing_key.is_file() {
                files_exist = false;
                errors.push(Finding::new(
                    Some("HZ_SEAL_SIGNING_KEY"),
                    "FILE_MISSING",
                    format!("{} does not exist", signing_key.display()),
                ));
            }
            for key in &public {
                if !key.is_file() {
                    files_exist = false;
                    errors.push(Finding::new(
                        Some("HZ_SEAL_PUBLIC_KEYS"),
                        "FILE_MISSING",
                        format!("{} does not exist", key.display()),
                    ));
                }
            }
            if files_exist {
                let now = SystemTime::now();
                match OriginSeal::load(&signing_key, &public, now) {
                    Ok(seal) => {
                        for recipient in seal.keys().recipients() {
                            if recipient.is_expired(now) {
                                // The server still starts and seals to it (an
                                // error here would stop the manager's checks).
                                warnings.push(Finding::new(
                                    Some("HZ_SEAL_PUBLIC_KEYS"),
                                    "SEAL_KEY_EXPIRED",
                                    format!(
                                        "the representative's key {} expired on {}: origins are still sealed to it, but make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS now",
                                        recipient.fingerprint,
                                        recipient
                                            .expires_at
                                            .map(|at| at.format("%Y-%m-%d").to_string())
                                            .unwrap_or_default()
                                    ),
                                ));
                            } else if recipient.expires_within(now) {
                                warnings.push(Finding::new(
                                    Some("HZ_SEAL_PUBLIC_KEYS"),
                                    "SEAL_KEY_EXPIRES_SOON",
                                    format!(
                                        "the representative's key {} expires on {}: make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS",
                                        recipient.fingerprint,
                                        recipient
                                            .expires_at
                                            .map(|at| at.format("%Y-%m-%d").to_string())
                                            .unwrap_or_default()
                                    ),
                                ));
                            }
                        }
                    }
                    Err(error) => errors.push(Finding::new(
                        Some("HZ_SEAL_PUBLIC_KEYS"),
                        "SEAL_KEYS",
                        format!("the origin seal keys cannot be loaded: {error}"),
                    )),
                }
                if broad_access(&signing_key).is_ok_and(|access| access.read) {
                    let finding = Finding::new(
                        Some("HZ_SEAL_SIGNING_KEY"),
                        "SIGNING_KEY_READABLE",
                        "other users can read the origin signing key file; a production service refuses to start (reinstall the service or restrict the file to Administrators, SYSTEM and the service)",
                    );
                    if production {
                        errors.push(finding);
                    } else {
                        warnings.push(finding);
                    }
                }
            }
        }
        if let Some(settings) = &config.settings_path {
            let settings = absolute_in(home, settings);
            if settings.is_file()
                && let Err(message) = check_settings_file(&settings)
            {
                errors.push(Finding::new(
                    Some("HZ_SETTINGS_PATH"),
                    "SETTINGS_FILE",
                    format!("{}: {message}", settings.display()),
                ));
            }
        }
        if let StorageConfig::Embedded { path: database } = &config.storage
            && !absolute_in(home, database).is_file()
        {
            warnings.push(Finding::new(
                Some("HZ_DATABASE_PATH"),
                "DATABASE_MISSING",
                format!(
                    "there is no database at {} yet: the first start creates an empty one",
                    absolute_in(home, database).display()
                ),
            ));
        }
        if !config.asn_data_path.as_os_str().is_empty()
            && !absolute_in(home, &config.asn_data_path).is_file()
        {
            warnings.push(Finding::new(
                Some("HZ_ASN_DATA_PATH"),
                "ASN_DATA_MISSING",
                "the IP-to-ASN table is missing: /diagnosis shows an unknown network (download it with Update-AsnData.ps1)",
            ));
        }
    }
    if path.is_file() && broad_access(path).is_ok_and(|access| access.read) {
        let finding = Finding::new(
            None,
            "ENV_FILE_READABLE",
            "other users can read the environment file, which holds secrets; a production service refuses to start (reinstall the service or restrict it to Administrators, SYSTEM and the service)",
        );
        if production {
            errors.push(finding);
        } else {
            warnings.push(finding);
        }
    }
    for (key, _) in entries {
        match env_vars::find(key) {
            None => warnings.push(Finding::new(
                Some(key.as_str()),
                "UNKNOWN_VARIABLE",
                "hz-server does not read this variable (a typo?)",
            )),
            // The retired passcodes are reported by the configuration itself.
            Some(v) if v.retired && !key.ends_with("_PASSCODE") => warnings.push(Finding::new(
                Some(key.as_str()),
                "RETIRED_VARIABLE",
                v.description,
            )),
            Some(_) => {}
        }
    }
    CheckReport {
        env_file: path.display().to_string(),
        environment: env.map(|e| e.as_str().to_owned()),
        valid: errors.is_empty(),
        errors,
        warnings,
        proposed,
    }
}

/// The changes on standard input: `{"NAME": "value", "OTHER": null}`. Only
/// described variables may be changed.
pub fn read_changes(input: &mut dyn Read) -> Result<Vec<(String, Option<String>)>, CliError> {
    let mut text = String::new();
    input
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut text)
        .map_err(|e| CliError::usage(format!("cannot read standard input: {e}")))?;
    parse_changes(&text)
}

/// [`read_changes`] on text already read.
pub fn parse_changes(text: &str) -> Result<Vec<(String, Option<String>)>, CliError> {
    // Windows PowerShell 5.1 puts a UTF-8 byte order mark in front of piped
    // text when the console code page is 65001; it is not part of the JSON.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: Value = serde_json::from_str(text).map_err(|e| {
        CliError::usage(format!(
            "standard input must be one JSON object of variable names to string values or null ({e})"
        ))
    })?;
    let Value::Object(map) = value else {
        return Err(CliError::usage(
            "standard input must be one JSON object of variable names to string values or null",
        ));
    };
    let mut changes = Vec::new();
    for (key, value) in map {
        if env_vars::find(&key).is_none() {
            return Err(CliError::usage(format!(
                "unknown variable `{key}` (see hz-server config describe)"
            )));
        }
        match value {
            Value::String(value) => changes.push((key, Some(value))),
            Value::Null => changes.push((key, None)),
            _ => {
                return Err(CliError::usage(format!(
                    "the value of `{key}` must be a string or null"
                )));
            }
        }
    }
    if changes.is_empty() {
        return Err(CliError::usage("standard input names no variable"));
    }
    Ok(changes)
}

/// The file's text and entries after `changes`.
fn apply(
    env: &EnvContext,
    changes: &[(String, Option<String>)],
) -> Result<(String, Vec<(String, String)>), CliError> {
    let text = env_file::edit(&env.text, changes)
        .map_err(|e| CliError::usage(format!("{}: {e}", env.path.display())))?;
    let entries = env_file::parse(&text)
        .map_err(|e| CliError::failure(format!("{}: {e}", env.path.display())))?;
    Ok((text, entries))
}

/// The variables whose value differs between two entry lists.
fn changed_names(before: &[(String, String)], after: &[(String, String)]) -> Vec<String> {
    let get = |list: &[(String, String)], key: &str| {
        list.iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.trim().is_empty())
    };
    let mut names: Vec<String> = before
        .iter()
        .chain(after.iter())
        .map(|(k, _)| k.clone())
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter(|name| get(before, name) != get(after, name))
        .collect()
}

pub fn check(env: &EnvContext, stdin: Option<&mut dyn Read>) -> Result<CheckReport, CliError> {
    match stdin {
        None => Ok(check_entries(
            &env.path,
            &env.home,
            &env.entries,
            Vec::new(),
        )),
        Some(input) => {
            let changes = read_changes(input)?;
            let (_, entries) = apply(env, &changes)?;
            let proposed = changed_names(&env.entries, &entries);
            Ok(check_entries(&env.path, &env.home, &entries, proposed))
        }
    }
}

// ───────────────────────────── recording ─────────────────────────────

/// How a change was recorded in the configuration history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryOutcome {
    pub dir: String,
    /// A record was written (`false` when nothing changed or recording
    /// failed: see `warning`).
    pub recorded: bool,
    pub id: Option<String>,
    pub changed_files: Vec<String>,
    /// Why recording failed, or what was left out; the change itself stands.
    pub warning: Option<String>,
}

/// Reads one configuration file for the history: `Some(Some(bytes))`
/// present, `Some(None)` gone, `None` unreadable (left as recorded).
fn read_for_history(path: &Path, warnings: &mut Vec<String>) -> Option<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Some(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(e) => {
            warnings.push(format!("{} was not recorded: {e}", path.display()));
            None
        }
    }
}

/// The override file with the stored AI key replaced by its fingerprint
/// (the key is a secret even encrypted); `None` when it is not JSON.
fn redacted_override(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(bytes).ok()?;
    if let Some(map) = value.as_object_mut() {
        let fingerprint = map
            .get("aiApiKey")
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty())
            .map(env_file::fingerprint);
        if let Some(fingerprint) = fingerprint {
            map.insert("aiApiKey".to_owned(), Value::String(fingerprint));
        }
    }
    serde_json::to_string_pretty(&value)
        .ok()
        .map(|text| format!("{text}\n").into_bytes())
}

/// The files a recording takes: the environment file (redacted),
/// `settings.toml`, the override file (AI key redacted), the Caddyfile when
/// `HZ_CADDYFILE_PATH` names one, and `effective` (the live settings) when
/// given.
fn history_files(
    env: Option<&EnvContext>,
    effective: Option<String>,
    warnings: &mut Vec<String>,
) -> Vec<(String, Option<Vec<u8>>)> {
    let (vars, home) = match env {
        Some(env) => (env.service_vars(), env.home.clone()),
        None => (
            ENV_VARS
                .iter()
                .filter_map(|v| {
                    std::env::var(v.name)
                        .ok()
                        .map(|value| (v.name.to_owned(), value))
                })
                .collect(),
            PathBuf::from("."),
        ),
    };
    let mut files = Vec::new();
    if let Some(env) = env {
        files.push((
            ENV_RECORD.to_owned(),
            Some(
                env_file::redacted_rendering(ENV_RECORD, &env.entries, env_vars::is_secret)
                    .into_bytes(),
            ),
        ));
    }
    let settings = lookup_in(&vars, "HZ_SETTINGS_PATH")
        .unwrap_or_else(|| crate::config::DEFAULT_SETTINGS_PATH.to_owned());
    if let Some(contents) = read_for_history(&absolute_in(&home, Path::new(&settings)), warnings) {
        files.push((SETTINGS_RECORD.to_owned(), contents));
    }
    let override_path = lookup_in(&vars, "HZ_SETTINGS_OVERRIDE_PATH")
        .unwrap_or_else(|| crate::config::DEFAULT_SETTINGS_OVERRIDE_PATH.to_owned());
    let override_path = absolute_in(&home, Path::new(&override_path));
    match read_for_history(&override_path, warnings) {
        Some(Some(bytes)) => match redacted_override(&bytes) {
            Some(redacted) => files.push((OVERRIDE_RECORD.to_owned(), Some(redacted))),
            None => warnings.push(format!(
                "{} was not recorded: it is not valid JSON",
                override_path.display()
            )),
        },
        Some(None) => files.push((OVERRIDE_RECORD.to_owned(), None)),
        None => {}
    }
    if let Some(caddyfile) = lookup_in(&vars, CADDYFILE_VAR)
        && let Some(contents) =
            read_for_history(&absolute_in(&home, Path::new(&caddyfile)), warnings)
    {
        files.push((CADDYFILE_RECORD.to_owned(), contents));
    }
    if let Some(effective) = effective {
        files.push((EFFECTIVE_RECORD.to_owned(), Some(effective.into_bytes())));
    }
    files
}

/// Records the configuration as it is now. Never fails: a problem becomes
/// the outcome's warning.
pub fn record_now(
    env: Option<&EnvContext>,
    source: &str,
    changed_variables: Vec<String>,
    effective: Option<String>,
    extra_warnings: Vec<String>,
) -> HistoryOutcome {
    let history = history_for(env);
    let mut warnings = extra_warnings;
    let files = history_files(env, effective, &mut warnings);
    let result = history.record(&RecordRequest {
        source: source.to_owned(),
        updates: files,
        changed_variables,
        user: None,
        at: Utc::now(),
    });
    let mut outcome = HistoryOutcome {
        dir: history.dir().display().to_string(),
        recorded: false,
        id: None,
        changed_files: Vec::new(),
        warning: None,
    };
    match result {
        Ok(Some(recorded)) => {
            outcome.recorded = true;
            outcome.id = Some(recorded.id);
            outcome.changed_files = recorded.changed_files;
        }
        Ok(None) => {}
        Err(error) => warnings.insert(
            0,
            format!("the configuration history was not updated: {error}"),
        ),
    }
    if history.exists() && history.broad_access().read {
        warnings.push(format!(
            "other users can read {}; restrict it to Administrators and SYSTEM",
            history.dir().display()
        ));
    }
    if !warnings.is_empty() {
        outcome.warning = Some(warnings.join("; "));
    }
    outcome
}

/// The live settings (what the web console edits, layered over the files)
/// as JSON with the AI key redacted, read from the database without changing
/// it. `config` must be loaded from the server's folder.
pub async fn effective_settings(config: &ServerConfig) -> Result<String, String> {
    crate::staff_cli::ensure_database_exists(config)?;
    let sql = hz_storage::connect_existing(&config.storage)
        .await
        .map_err(|e| e.to_string())?;
    let store = SettingsStore::load(
        Arc::new(sql.clone()),
        SettingsPaths {
            toml: config.settings_path.clone(),
            override_json: config.settings_override_path.clone(),
        },
        SettingsCipher::from_config(config),
    )
    .await;
    sql.close().await;
    let store = store.map_err(|e| format!("settings: {e}"))?;
    serde_json::to_string_pretty(&store.redacted())
        .map(|text| format!("{text}\n"))
        .map_err(|e| e.to_string())
}

// ───────────────────────────── set / generate-secret / restore ─────────────────────────────

/// What `config set`, `config generate-secret` and `config restore` print.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteReport {
    pub env_file: String,
    /// The variables whose value changed (names only).
    pub changed: Vec<String>,
    /// The file was rewritten (`false` when nothing changed).
    pub written: bool,
    /// A running service picks the change up only after a restart.
    pub restart_required: bool,
    /// What the change means beyond itself (a replaced session secret
    /// invalidates every staff sign-in, ...).
    pub warnings: Vec<String>,
    /// The configuration after the change.
    pub check: CheckReport,
    pub history: HistoryOutcome,
}

impl WriteReport {
    pub fn to_text(&self) -> String {
        let mut out = if self.written {
            format!(
                "updated {}: {}",
                self.env_file,
                if self.changed.is_empty() {
                    "no value changed".to_owned()
                } else {
                    self.changed.join(", ")
                }
            )
        } else {
            format!("{}: nothing to change", self.env_file)
        };
        if self.restart_required {
            out.push_str("\nrestart the service to apply it");
        }
        for warning in &self.warnings {
            out.push_str(&format!("\nwarning: {warning}"));
        }
        if let Some(id) = &self.history.id {
            out.push_str(&format!(
                "\nrecorded in the configuration history as {}",
                &id[..7.min(id.len())]
            ));
        }
        if let Some(warning) = &self.history.warning {
            out.push_str(&format!("\nwarning: {warning}"));
        }
        out.push('\n');
        out.push_str(&self.check.to_text());
        out
    }
}

/// What changing these variables means beyond themselves. `before` and
/// `after` are the entries of the environment file around the change; no
/// warning repeats a value.
fn consequences(
    changed: &[String],
    before: &[(String, String)],
    after: &[(String, String)],
) -> Vec<String> {
    let set_in = |entries: &[(String, String)], key: &str| {
        entries
            .iter()
            .any(|(k, v)| k == key && !v.trim().is_empty())
    };
    let had = |key: &str| set_in(before, key);
    let has_changed = |key: &str| changed.iter().any(|c| c == key);
    // The engine as `StorageConfig::from_lookup` reads it.
    let postgres = |entries: &[(String, String)]| {
        entries.iter().any(|(k, v)| {
            k == "HZ_DB_ENGINE"
                && matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "postgres" | "postgresql"
                )
        })
    };
    let mut warnings = Vec::new();
    // Switching the engine moves no row: it only tells the server where to
    // look after the restart.
    if postgres(after) && !postgres(before) {
        warnings.push(
            "HZ_DB_ENGINE changed to postgres: after the restart the server uses the database of DATABASE_URL; an embedded database is not moved by this switch (run `hz-server transfer` first, or the server starts empty)".to_owned(),
        );
    } else if postgres(after)
        && has_changed("DATABASE_URL")
        && had("DATABASE_URL")
        && set_in(after, "DATABASE_URL")
    {
        warnings.push(
            "DATABASE_URL changed while HZ_DB_ENGINE is postgres: if the new URL names another database, the server uses that one after the restart, and no row is moved to it".to_owned(),
        );
    }
    if changed.iter().any(|c| c == "HZ_SESSION_SECRET") && had("HZ_SESSION_SECRET") {
        warnings.push(
            "HZ_SESSION_SECRET changed: after the restart every staff member is signed out (passkeys keep working) and enrollment words not used yet stop working; issue new ones with `hz-server staff reset <loginId>` for each account still waiting to enroll".to_owned(),
        );
    }
    for key in ["HZ_WEBAUTHN_RP_ID", "HZ_WEBAUTHN_ORIGINS"] {
        if changed.iter().any(|c| c == key) && had(key) {
            warnings.push(format!(
                "{key} changed: passkeys registered for another relying party id or origin stop working after the restart; if the relying party id changed, reset every staff account with `hz-server staff reset <loginId>` so each enrolls a new passkey"
            ));
        }
    }
    if changed.iter().any(|c| c == "HZ_MIGRATION_CODE_PEPPER") && had("HZ_MIGRATION_CODE_PEPPER") {
        warnings.push(
            "HZ_MIGRATION_CODE_PEPPER changed: every 46HZ- migration code users hold stops working after the restart".to_owned(),
        );
    }
    if changed.iter().any(|c| c == "HZ_SETTINGS_ENCRYPTION_KEY")
        && had("HZ_SETTINGS_ENCRYPTION_KEY")
    {
        warnings.push(
            "HZ_SETTINGS_ENCRYPTION_KEY changed: an AI API key stored by the web console can no longer be decrypted; enter it again in /admin/settings".to_owned(),
        );
    }
    if changed.iter().any(|c| c == "HZ_PENDING_TEXT_KEY") && had("HZ_PENDING_TEXT_KEY") {
        warnings.push(
            "HZ_PENDING_TEXT_KEY changed: any letters, replies or comments still waiting for local PII masking can no longer be decrypted".to_owned(),
        );
    }
    warnings
}

/// Writes `text` over the environment file (keeping its permissions; a new
/// file is private) when it differs, records the history and checks the
/// result.
fn write_and_record(
    env: &EnvContext,
    text: String,
    entries: Vec<(String, String)>,
    source: &str,
    mut warnings: Vec<String>,
) -> Result<WriteReport, CliError> {
    let changed = changed_names(&env.entries, &entries);
    let written = text != env.text || !env.exists;
    if written {
        replace_file_contents(&env.path, text.as_bytes(), Readers::OwnerAndAdministrators)
            .map_err(|e| CliError::failure(format!("cannot write {}: {e}", env.path.display())))?;
    }
    warnings.extend(consequences(&changed, &env.entries, &entries));
    let after = EnvContext {
        path: env.path.clone(),
        home: env.home.clone(),
        text,
        entries,
        exists: true,
    };
    let history = record_now(Some(&after), source, changed.clone(), None, Vec::new());
    let restart_required = changed
        .iter()
        .any(|name| env_vars::find(name).is_none_or(|v| !v.tools_only));
    Ok(WriteReport {
        env_file: env.path.display().to_string(),
        check: check_entries(&after.path, &after.home, &after.entries, Vec::new()),
        changed,
        written,
        restart_required,
        warnings,
        history,
    })
}

pub fn set(env: &EnvContext, input: &mut dyn Read) -> Result<WriteReport, CliError> {
    let changes = read_changes(input)?;
    let (text, entries) = apply(env, &changes)?;
    write_and_record(env, text, entries, "config set", Vec::new())
}

/// A new random value for one of [`GENERATED_SECRETS`] (base64; the MCP
/// token URL-safe, since it is typed into a header).
fn random_secret(name: &str, bytes: usize) -> Result<String, CliError> {
    use base64::Engine as _;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    use ring::rand::{SecureRandom, SystemRandom};
    let mut buffer = vec![0u8; bytes];
    SystemRandom::new()
        .fill(&mut buffer)
        .map_err(|_| CliError::failure("the system random number generator failed"))?;
    Ok(if name == "HZ_MCP_TOKEN" {
        URL_SAFE_NO_PAD.encode(&buffer)
    } else {
        STANDARD.encode(&buffer)
    })
}

pub fn generate_secret(
    env: &EnvContext,
    name: &str,
    replace: bool,
) -> Result<WriteReport, CliError> {
    let Some((_, bytes)) = GENERATED_SECRETS.iter().find(|(n, _)| *n == name) else {
        return Err(CliError::usage(format!(
            "config generate-secret makes {} only",
            GENERATED_SECRETS
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    let present = env.value(name).is_some_and(|v| !v.trim().is_empty());
    if present && !replace {
        return Err(CliError::failure(format!(
            "{name} is already set: add --replace to replace it (read what that invalidates in `hz-server config describe`)"
        )));
    }
    let value = random_secret(name, *bytes)?;
    let changes = vec![(name.to_owned(), Some(value))];
    let (text, entries) = apply(env, &changes)?;
    write_and_record(
        env,
        text,
        entries,
        if present {
            "config generate-secret --replace"
        } else {
            "config generate-secret"
        },
        Vec::new(),
    )
}

/// What `config restore` brought back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub record: String,
    /// Non-secret variables set back to the record's value.
    pub restored_variables: Vec<String>,
    /// Non-secret variables removed because the record did not have them.
    pub removed_variables: Vec<String>,
    /// Secrets whose fingerprint differs from the record: they keep their
    /// current value (a secret is never restored).
    pub secrets_not_restored: Vec<String>,
    /// `settings.toml` was written back.
    pub settings_file_restored: bool,
    #[serde(flatten)]
    pub write: WriteReport,
}

impl RestoreReport {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "restored record {}",
            &self.record[..7.min(self.record.len())]
        );
        if !self.restored_variables.is_empty() {
            out.push_str(&format!(
                "\nset back: {}",
                self.restored_variables.join(", ")
            ));
        }
        if !self.removed_variables.is_empty() {
            out.push_str(&format!("\nremoved: {}", self.removed_variables.join(", ")));
        }
        if self.settings_file_restored {
            out.push_str("\nsettings.toml written back");
        }
        if !self.secrets_not_restored.is_empty() {
            out.push_str(&format!(
                "\nsecrets keep their current value (never restored): {}",
                self.secrets_not_restored.join(", ")
            ));
        }
        out.push('\n');
        out.push_str(&self.write.to_text());
        out
    }
}

pub fn restore(env: &EnvContext, record: &str) -> Result<RestoreReport, CliError> {
    let history = history_for(Some(env));
    let id = history
        .resolve(record)
        .map_err(|e| CliError::failure(e.to_string()))?;
    let files = history
        .files_at(&id)
        .map_err(|e| CliError::failure(e.to_string()))?;
    let mut warnings = Vec::new();

    let mut changes: Vec<(String, Option<String>)> = Vec::new();
    let mut restored_variables = Vec::new();
    let mut removed_variables = Vec::new();
    let mut secrets_not_restored = Vec::new();
    match files.get(ENV_RECORD) {
        Some(bytes) => {
            let recorded = env_file::parse(&String::from_utf8_lossy(bytes)).map_err(|e| {
                CliError::failure(format!("the recorded environment file is damaged: {e}"))
            })?;
            let recorded_value = |key: &str| {
                recorded
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.clone())
            };
            for (key, value) in &recorded {
                if env_vars::is_secret(key) {
                    let now = env
                        .value(key)
                        .filter(|v| !v.is_empty())
                        .map(env_file::fingerprint)
                        .unwrap_or_default();
                    if now != *value {
                        secrets_not_restored.push(key.clone());
                    }
                } else if env.value(key) != Some(value.as_str()) {
                    restored_variables.push(key.clone());
                    changes.push((key.clone(), Some(value.clone())));
                }
            }
            for (key, value) in &env.entries {
                if recorded_value(key).is_some() {
                    continue;
                }
                if env_vars::is_secret(key) {
                    if !value.is_empty() {
                        secrets_not_restored.push(key.clone());
                    }
                } else {
                    removed_variables.push(key.clone());
                    changes.push((key.clone(), None));
                }
            }
        }
        None => warnings.push(
            "the record holds no environment file; only settings.toml was considered".to_owned(),
        ),
    }

    let mut settings_file_restored = false;
    if let Some(recorded) = files.get(SETTINGS_RECORD) {
        let vars = env.service_vars();
        let settings = lookup_in(&vars, "HZ_SETTINGS_PATH")
            .unwrap_or_else(|| crate::config::DEFAULT_SETTINGS_PATH.to_owned());
        let settings = absolute_in(&env.home, Path::new(&settings));
        let current = std::fs::read(&settings).ok();
        if current.as_deref() != Some(recorded.as_slice()) {
            replace_file_contents(&settings, recorded, Readers::OwnerAndAdministrators).map_err(
                |e| CliError::failure(format!("cannot write {}: {e}", settings.display())),
            )?;
            settings_file_restored = true;
        }
    }

    let (text, entries) = if changes.is_empty() {
        (env.text.clone(), env.entries.clone())
    } else {
        apply(env, &changes)?
    };
    let short = &id[..7];
    let mut write = write_and_record(
        env,
        text,
        entries,
        &format!("config restore {short}"),
        warnings,
    )?;
    if settings_file_restored {
        write.restart_required = true;
    }
    Ok(RestoreReport {
        record: id,
        restored_variables,
        removed_variables,
        secrets_not_restored,
        settings_file_restored,
        write,
    })
}

// ───────────────────────────── history / diff / snapshot ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReport {
    pub history_dir: String,
    /// The repository exists (it is created by the first recording).
    pub exists: bool,
    /// Newest first.
    pub entries: Vec<HistoryEntry>,
}

pub fn history(env: Option<&EnvContext>, limit: usize) -> Result<HistoryReport, CliError> {
    let history = history_for(env);
    let entries = history
        .list(limit)
        .map_err(|e| CliError::failure(e.to_string()))?;
    Ok(HistoryReport {
        history_dir: history.dir().display().to_string(),
        exists: history.exists(),
        entries,
    })
}

fn history_text(report: &HistoryReport) -> String {
    if report.entries.is_empty() {
        return format!("no configuration history yet ({})", report.history_dir);
    }
    report
        .entries
        .iter()
        .map(|e| {
            format!(
                "{}  {}  {:<20}  {}",
                e.short_id, e.recorded_at, e.user, e.summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffReport {
    pub history_dir: String,
    pub entry: HistoryEntry,
    /// Each file the record changed, compared with the record before it.
    pub files: Vec<FileDiff>,
}

pub fn diff(env: Option<&EnvContext>, record: &str) -> Result<DiffReport, CliError> {
    let history = history_for(env);
    let failure = |e: hz_platform::config_history::HistoryError| CliError::failure(e.to_string());
    let id = history.resolve(record).map_err(failure)?;
    Ok(DiffReport {
        history_dir: history.dir().display().to_string(),
        entry: history.entry(&id).map_err(failure)?,
        files: history.diff(&id).map_err(failure)?,
    })
}

fn diff_text(report: &DiffReport) -> String {
    let e = &report.entry;
    let mut out = format!(
        "record {}\nrecorded {} by {}\n{}\n",
        e.id, e.recorded_at, e.user, e.summary
    );
    for file in &report.files {
        out.push('\n');
        out.push_str(&file.to_unified());
    }
    out.trim_end().to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotReport {
    /// The live settings were read from the database and recorded.
    pub effective_settings: bool,
    #[serde(flatten)]
    pub history: HistoryOutcome,
}

/// Records the files and the live settings. With `--env-file` the database
/// and the settings files are the service's.
pub async fn snapshot(env_file: Option<&Path>, source: &str) -> SnapshotReport {
    let env = match env_file.map(|path| EnvContext::load(path, false)) {
        Some(Ok(env)) => Some(env),
        Some(Err(error)) => {
            return SnapshotReport {
                effective_settings: false,
                history: HistoryOutcome {
                    dir: String::new(),
                    recorded: false,
                    id: None,
                    changed_files: Vec::new(),
                    warning: Some(error.message),
                },
            };
        }
        None => None,
    };
    let mut warnings = Vec::new();
    let effective = match crate::staff_cli::load_config(env.as_ref().map(|e| e.path.as_path())) {
        Ok(config) => match effective_settings(&config).await {
            Ok(text) => Some(text),
            Err(error) => {
                warnings.push(format!("the live settings were not recorded: {error}"));
                None
            }
        },
        Err(error) => {
            warnings.push(format!("the live settings were not recorded: {error}"));
            None
        }
    };
    let effective_settings = effective.is_some();
    SnapshotReport {
        effective_settings,
        history: record_now(env.as_ref(), source, Vec::new(), effective, warnings),
    }
}

fn snapshot_text(report: &SnapshotReport) -> String {
    let mut out = match &report.history.id {
        Some(id) => format!(
            "recorded {} in {}: {}",
            &id[..7.min(id.len())],
            report.history.dir,
            report.history.changed_files.join(", ")
        ),
        None => format!("nothing new to record in {}", report.history.dir),
    };
    if let Some(warning) = &report.history.warning {
        out.push_str(&format!("\nwarning: {warning}"));
    }
    out
}

// ───────────────────────────── entry point ─────────────────────────────

/// Runs one `config` command; `stdin` is read by `check --stdin` and `set`.
pub async fn run(args: &ConfigArgs, stdin: &mut dyn Read) -> Result<CliOutput, CliError> {
    let load = |allow_missing: bool| -> Result<EnvContext, CliError> {
        let path = args
            .env_file
            .as_deref()
            .ok_or_else(|| CliError::usage("this config command needs --env-file <path>"))?;
        EnvContext::load(path, allow_missing)
    };
    let optional_env = || -> Result<Option<EnvContext>, CliError> {
        args.env_file
            .as_deref()
            .map(|path| EnvContext::load(path, false))
            .transpose()
    };
    match &args.command {
        ConfigCommand::Describe => {
            let report = describe();
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                describe_text(&report)
            }))
        }
        ConfigCommand::Show => {
            let report = show(&load(false)?);
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                show_text(&report)
            }))
        }
        ConfigCommand::Check { stdin: from_stdin } => {
            let env = load(false)?;
            let report = if *from_stdin {
                check(&env, Some(stdin))?
            } else {
                check(&env, None)?
            };
            let text = if args.json {
                json(&report)?
            } else {
                report.to_text()
            };
            Ok(CliOutput {
                text,
                exit_code: if report.valid { 0 } else { 1 },
            })
        }
        ConfigCommand::Set => {
            let report = set(&load(true)?, stdin)?;
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                report.to_text()
            }))
        }
        ConfigCommand::GenerateSecret { name, replace } => {
            let report = generate_secret(&load(true)?, name, *replace)?;
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                report.to_text()
            }))
        }
        ConfigCommand::Restore { record } => {
            let report = restore(&load(true)?, record)?;
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                report.to_text()
            }))
        }
        ConfigCommand::History { limit } => {
            let report = history(optional_env()?.as_ref(), *limit)?;
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                history_text(&report)
            }))
        }
        ConfigCommand::Diff { record } => {
            let report = diff(optional_env()?.as_ref(), record)?;
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                diff_text(&report)
            }))
        }
        ConfigCommand::Snapshot => {
            if let Some(path) = args.env_file.as_deref() {
                // Report a missing or broken file as a failure, not a warning.
                EnvContext::load(path, false)?;
            }
            let report = snapshot(args.env_file.as_deref(), "config snapshot").await;
            Ok(CliOutput::ok(if args.json {
                json(&report)?
            } else {
                snapshot_text(&report)
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<ConfigArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse(&["describe", "--json"]).unwrap(),
            ConfigArgs {
                command: ConfigCommand::Describe,
                env_file: None,
                json: true
            }
        );
        assert_eq!(
            parse(&["check", "--env-file", "a.env", "--stdin"])
                .unwrap()
                .command,
            ConfigCommand::Check { stdin: true }
        );
        assert_eq!(
            parse(&["set", "--stdin", "--env-file=a.env"])
                .unwrap()
                .command,
            ConfigCommand::Set
        );
        assert_eq!(
            parse(&[
                "generate-secret",
                "HZ_SESSION_SECRET",
                "--env-file",
                "a.env",
                "--replace"
            ])
            .unwrap()
            .command,
            ConfigCommand::GenerateSecret {
                name: "HZ_SESSION_SECRET".into(),
                replace: true
            }
        );
        assert_eq!(
            parse(&["history", "--limit", "5"]).unwrap().command,
            ConfigCommand::History { limit: 5 }
        );
        assert_eq!(
            parse(&["history"]).unwrap().command,
            ConfigCommand::History {
                limit: DEFAULT_HISTORY_LIMIT
            }
        );
        assert_eq!(
            parse(&["diff", "1a2b3c4"]).unwrap().command,
            ConfigCommand::Diff {
                record: "1a2b3c4".into()
            }
        );
        assert_eq!(
            parse(&["restore", "1a2b", "--env-file", "a.env"])
                .unwrap()
                .command,
            ConfigCommand::Restore {
                record: "1a2b".into()
            }
        );
        assert_eq!(
            parse(&["snapshot"]).unwrap().command,
            ConfigCommand::Snapshot
        );
        for bad in [
            &[][..],
            &["show"],
            &["check"],
            &["set", "--env-file", "a.env"],
            &["set", "--env-file", "a.env", "--stdin", "HZ_BIND=1"],
            &["generate-secret", "--env-file", "a.env"],
            &["describe", "--env-file", "a.env"],
            &["show", "--env-file", "a.env", "--stdin"],
            &["history", "--limit", "0"],
            &["history", "--limit", "x"],
            &["show", "--env-file", "a.env", "--limit", "3"],
            &["show", "--env-file", "a.env", "--replace"],
            &["diff"],
            &["diff", "a", "b"],
            &["restore", "1a2b"],
            &["wipe"],
            &["show", "--env-file"],
            &["show", "--env-file="],
            &["show", "--env-file", "a", "--env-file", "b"],
            &["describe", "--json=1"],
            &["describe", "--verbose"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn changes_from_standard_input() {
        let changes =
            parse_changes(r#"{"HZ_BIND": "127.0.0.1:4646", "HZ_MCP_TOKEN": null}"#).unwrap();
        assert!(changes.contains(&("HZ_BIND".to_owned(), Some("127.0.0.1:4646".to_owned()))));
        assert!(changes.contains(&("HZ_MCP_TOKEN".to_owned(), None)));
        // Windows PowerShell 5.1 on code page 65001 pipes a byte order mark
        // first: the same object is read, and a mark alone is still no JSON.
        let marked =
            read_changes(&mut &b"\xEF\xBB\xBF{\"HZ_BIND\": \"127.0.0.1:4646\"}"[..]).unwrap();
        assert_eq!(
            marked,
            vec![("HZ_BIND".to_owned(), Some("127.0.0.1:4646".to_owned()))]
        );
        assert_eq!(parse_changes("\u{feff}").unwrap_err().exit_code, 2);
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"NOT_A_VARIABLE": "x"}"#,
            r#"{"HZ_BIND": 4646}"#,
            r#"{"HZ_BIND": true}"#,
        ] {
            let error = parse_changes(bad).unwrap_err();
            assert_eq!(error.exit_code, 2, "{bad}");
        }
        // The message never echoes the input.
        let error = parse_changes(r#"{"HZ_SESSION_SECRET": ["hunter2-secret"]}"#).unwrap_err();
        assert!(
            !error.message.contains("hunter2-secret"),
            "{}",
            error.message
        );
    }

    fn env_in(dir: &Path, text: &str) -> EnvContext {
        let path = dir.join("hz-server.env");
        std::fs::write(&path, text).unwrap();
        EnvContext::load(&path, false).unwrap()
    }

    const SECRET: &str = "0123456789abcdef0123456789abcdef-secret";
    const PEPPER: &str = "0123456789abcdef0123456789abcdef-pepper";

    #[test]
    fn show_never_prints_a_secret() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_in(
            dir.path(),
            &format!(
                "HZ_BIND=127.0.0.1:4646\nHZ_SESSION_SECRET={SECRET}\nCUSTOM_TOKEN=custom-value\n"
            ),
        );
        let report = show(&env);
        let text = serde_json::to_string(&report).unwrap() + &show_text(&report);
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains("custom-value"), "{text}");
        let bind = report
            .variables
            .iter()
            .find(|v| v.name == "HZ_BIND")
            .unwrap();
        assert_eq!(bind.value.as_deref(), Some("127.0.0.1:4646"));
        let secret = report
            .variables
            .iter()
            .find(|v| v.name == "HZ_SESSION_SECRET")
            .unwrap();
        assert!(secret.set && secret.secret && secret.value.is_none());
        let custom = report
            .variables
            .iter()
            .find(|v| v.name == "CUSTOM_TOKEN")
            .unwrap();
        assert!(!custom.known && custom.value.is_none());
        let unset = report
            .variables
            .iter()
            .find(|v| v.name == "HZ_MCP_TOKEN")
            .unwrap();
        assert!(!unset.set);
    }

    #[test]
    fn check_reports_the_first_error_and_the_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_in(dir.path(), "HZ_ENV=production\nTYPO_VARIABLE=1\n");
        let report = check(&env, None).unwrap();
        assert!(!report.valid);
        assert_eq!(report.environment.as_deref(), Some("production"));
        assert_eq!(
            report.errors[0].variable.as_deref(),
            Some("HZ_SESSION_SECRET")
        );
        assert_eq!(report.errors[0].code, "INVALID");
        assert!(report.warnings.iter().any(
            |w| w.code == "UNKNOWN_VARIABLE" && w.variable.as_deref() == Some("TYPO_VARIABLE")
        ));

        // The proposed values fix it (seal keys are still missing files).
        let mut input = format!(
            r#"{{"HZ_SESSION_SECRET": "{SECRET}", "HZ_MIGRATION_CODE_PEPPER": "{PEPPER}", "HZ_SEAL_SIGNING_KEY": "keys/s.asc", "HZ_SEAL_PUBLIC_KEYS": "keys/r.asc", "HZ_WEBAUTHN_RP_ID": "zetin.46hz.kr", "HZ_WEBAUTHN_ORIGINS": "https://zetin.46hz.kr"}}"#
        )
        .into_bytes();
        let mut reader: &[u8] = &input;
        let proposed = check(&env, Some(&mut reader)).unwrap();
        assert_eq!(
            proposed.proposed,
            [
                "HZ_MIGRATION_CODE_PEPPER",
                "HZ_SEAL_PUBLIC_KEYS",
                "HZ_SEAL_SIGNING_KEY",
                "HZ_SESSION_SECRET",
                "HZ_WEBAUTHN_ORIGINS",
                "HZ_WEBAUTHN_RP_ID"
            ]
        );
        // Without the relying party a production check names it.
        let mut without_rp = format!(
            r#"{{"HZ_SESSION_SECRET": "{SECRET}", "HZ_MIGRATION_CODE_PEPPER": "{PEPPER}", "HZ_SEAL_SIGNING_KEY": "keys/s.asc", "HZ_SEAL_PUBLIC_KEYS": "keys/r.asc"}}"#
        )
        .into_bytes();
        let mut reader: &[u8] = &without_rp;
        let refused = check(&env, Some(&mut reader)).unwrap();
        assert_eq!(
            refused.errors[0].variable.as_deref(),
            Some("HZ_WEBAUTHN_RP_ID"),
            "{refused:?}"
        );
        without_rp.clear();
        assert!(
            proposed
                .errors
                .iter()
                .all(|e| e.code == "FILE_MISSING" || e.code == "ENV_FILE_READABLE"),
            "{proposed:?}"
        );
        assert!(
            proposed
                .errors
                .iter()
                .any(|e| e.variable.as_deref() == Some("HZ_SEAL_SIGNING_KEY"))
        );
        let text = serde_json::to_string(&proposed).unwrap() + &proposed.to_text();
        assert!(!text.contains(SECRET) && !text.contains(PEPPER), "{text}");
        // Nothing was written by a check.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("hz-server.env")).unwrap(),
            "HZ_ENV=production\nTYPO_VARIABLE=1\n"
        );
        input.clear();

        let development = env_in(dir.path(), "HZ_ENV=development\n");
        let report = check(&development, None).unwrap();
        assert!(report.valid, "{report:?}");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.code == "EPHEMERAL_SESSION_SECRET")
        );
    }

    #[test]
    fn set_writes_records_and_checks_without_printing_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_in(
            dir.path(),
            "# the service environment\nHZ_ENV=development\nHZ_BIND=127.0.0.1:4646\n",
        );
        let input = format!(r#"{{"HZ_BIND": "127.0.0.1:4700", "HZ_SESSION_SECRET": "{SECRET}"}}"#);
        let mut reader: &[u8] = input.as_bytes();
        let report = set(&env, &mut reader).unwrap();
        assert!(report.written);
        assert_eq!(report.changed, ["HZ_BIND", "HZ_SESSION_SECRET"]);
        assert!(report.restart_required);
        assert!(
            report.warnings.is_empty(),
            "a first secret invalidates nothing"
        );
        assert!(report.history.recorded, "{:?}", report.history);
        let text = std::fs::read_to_string(dir.path().join("hz-server.env")).unwrap();
        assert!(text.starts_with("# the service environment\n"), "{text}");
        assert!(text.contains("HZ_BIND=127.0.0.1:4700\n"));
        assert!(text.contains(&format!("HZ_SESSION_SECRET={SECRET}\n")));
        let printed = serde_json::to_string(&report).unwrap() + &report.to_text();
        assert!(!printed.contains(SECRET), "{printed}");

        // The history holds the fingerprint, never the secret.
        let history = history_for(Some(&EnvContext::load(&env.path, false).unwrap()));
        assert_eq!(
            history.dir(),
            std::path::absolute(dir.path().join("data").join("config-history")).unwrap()
        );
        let id = report.history.id.clone().unwrap();
        let files = history.files_at(&id).unwrap();
        let recorded = String::from_utf8(files[ENV_RECORD].clone()).unwrap();
        assert!(!recorded.contains(SECRET), "{recorded}");
        assert!(recorded.contains(&format!(
            "HZ_SESSION_SECRET={}",
            env_file::fingerprint(SECRET)
        )));
        assert!(!recorded.contains("the service environment"), "no comments");

        // Replacing the secret warns about what it invalidates.
        let env = EnvContext::load(&env.path, false).unwrap();
        let mut reader: &[u8] = br#"{"HZ_SESSION_SECRET": "another-secret-0123456789abcdef0123"}"#;
        let replaced = set(&env, &mut reader).unwrap();
        assert!(
            replaced.warnings.iter().any(|w| w.contains("staff reset")),
            "{:?}",
            replaced.warnings
        );

        // Nothing to change: nothing written, nothing recorded.
        let env = EnvContext::load(&env.path, false).unwrap();
        let mut reader: &[u8] = br#"{"HZ_BIND": "127.0.0.1:4700"}"#;
        let same = set(&env, &mut reader).unwrap();
        assert!(!same.written && same.changed.is_empty() && !same.history.recorded);
    }

    #[test]
    fn changing_the_relying_party_or_the_secret_says_what_stops_working() {
        let before = vec![
            ("HZ_WEBAUTHN_RP_ID".to_owned(), "zetin.46hz.kr".to_owned()),
            ("HZ_SESSION_SECRET".to_owned(), SECRET.to_owned()),
        ];
        let rp = consequences(&["HZ_WEBAUTHN_RP_ID".to_owned()], &before, &before);
        assert_eq!(rp.len(), 1);
        assert!(
            rp[0].contains("passkeys") && rp[0].contains("staff reset"),
            "{rp:?}"
        );
        let secret = consequences(&["HZ_SESSION_SECRET".to_owned()], &before, &before);
        assert!(
            secret[0].contains("passkeys keep working") && secret[0].contains("staff reset"),
            "{secret:?}"
        );
        assert!(
            consequences(&["HZ_WEBAUTHN_ORIGINS".to_owned()], &before, &before).is_empty(),
            "a first value invalidates nothing"
        );
    }

    /// Switching `HZ_DB_ENGINE` moves no row. The switch to PostgreSQL says
    /// so wherever it is made (`config set`, the manager's settings page),
    /// because a server started on an empty PostgreSQL database seeds rows
    /// there and `hz-server transfer` then refuses that database.
    #[test]
    fn switching_the_engine_says_that_no_row_is_moved() {
        const URL: &str = "postgres://hz46:database-password@127.0.0.1:5432/hz46";
        let entries = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let names = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let switch = "HZ_DB_ENGINE changed to postgres: after the restart the server uses the database of DATABASE_URL; an embedded database is not moved by this switch (run `hz-server transfer` first, or the server starts empty)";

        // embedded (written out, or the default) to postgres.
        let embedded = entries(&[("HZ_DB_ENGINE", "embedded"), ("DATABASE_URL", URL)]);
        let switched = entries(&[("HZ_DB_ENGINE", "postgres"), ("DATABASE_URL", URL)]);
        assert_eq!(
            consequences(&names(&["HZ_DB_ENGINE"]), &embedded, &switched),
            [switch]
        );
        let unset = entries(&[("DATABASE_URL", URL)]);
        for spelled in ["postgres", " PostgreSQL "] {
            let after = entries(&[("DATABASE_URL", URL), ("HZ_DB_ENGINE", spelled)]);
            assert_eq!(
                consequences(&names(&["HZ_DB_ENGINE"]), &unset, &after),
                [switch],
                "{spelled}"
            );
        }
        // The URL stored in the same change: one warning, the switch.
        let both = consequences(&names(&["DATABASE_URL", "HZ_DB_ENGINE"]), &[], &switched);
        assert_eq!(both, [switch]);

        // The documented first step, the URL while the engine is still
        // embedded, changes nothing the server uses: no warning.
        assert!(
            consequences(
                &names(&["DATABASE_URL"]),
                &entries(&[("HZ_DB_ENGINE", "embedded")]),
                &embedded
            )
            .is_empty()
        );
        // Back to the embedded engine (the rollback), or another spelling
        // of the same engine: not this warning.
        assert!(consequences(&names(&["HZ_DB_ENGINE"]), &switched, &embedded).is_empty());
        let respelled = entries(&[("HZ_DB_ENGINE", "postgresql"), ("DATABASE_URL", URL)]);
        assert!(consequences(&names(&["HZ_DB_ENGINE"]), &switched, &respelled).is_empty());

        // Another URL while PostgreSQL is the engine in use.
        let moved = entries(&[
            ("HZ_DB_ENGINE", "postgres"),
            (
                "DATABASE_URL",
                "postgres://hz46:database-password@127.0.0.1:5432/other",
            ),
        ]);
        let url = consequences(&names(&["DATABASE_URL"]), &switched, &moved);
        assert_eq!(
            url,
            [
                "DATABASE_URL changed while HZ_DB_ENGINE is postgres: if the new URL names another database, the server uses that one after the restart, and no row is moved to it"
            ]
        );
        // A first URL for an engine that had none invalidates nothing, and
        // a URL taken away names no other database (the check says that the
        // engine now has none).
        let no_url = entries(&[("HZ_DB_ENGINE", "postgres")]);
        assert!(consequences(&names(&["DATABASE_URL"]), &no_url, &switched).is_empty());
        assert!(consequences(&names(&["DATABASE_URL"]), &switched, &no_url).is_empty());
        // Something else changed: nothing about the database.
        assert!(consequences(&names(&["HZ_BIND"]), &switched, &switched).is_empty());

        // No warning repeats a value.
        for warning in [both, url].concat() {
            assert!(
                !warning.contains("database-password") && !warning.contains("postgres://"),
                "{warning}"
            );
        }
    }

    /// The same through `config set`, as the operator and the manager app
    /// run it: the warning is in the report, the URL is not.
    #[test]
    fn config_set_warns_when_the_engine_is_switched_to_postgres() {
        const URL: &str = "postgres://hz46:database-password@127.0.0.1:5432/hz46";
        let dir = tempfile::tempdir().unwrap();
        let env = env_in(dir.path(), "HZ_ENV=development\nHZ_BIND=127.0.0.1:4646\n");
        // Step one of the move: the URL, while the engine is still embedded.
        let input = format!(r#"{{"DATABASE_URL": "{URL}"}}"#);
        let stored = set(&env, &mut input.as_bytes()).unwrap();
        assert_eq!(stored.changed, ["DATABASE_URL"]);
        assert!(stored.warnings.is_empty(), "{:?}", stored.warnings);
        // The switch.
        let env = EnvContext::load(&env.path, false).unwrap();
        let switched = set(&env, &mut &br#"{"HZ_DB_ENGINE": "postgres"}"#[..]).unwrap();
        assert_eq!(switched.changed, ["HZ_DB_ENGINE"]);
        assert_eq!(switched.warnings.len(), 1, "{:?}", switched.warnings);
        assert!(
            switched.warnings[0].starts_with("HZ_DB_ENGINE changed to postgres:")
                && switched.warnings[0].contains("run `hz-server transfer` first"),
            "{:?}",
            switched.warnings
        );
        let printed = serde_json::to_string(&switched).unwrap() + &switched.to_text();
        assert!(printed.contains("warning: HZ_DB_ENGINE changed to postgres"));
        assert!(!printed.contains("database-password"), "{printed}");
    }

    #[test]
    fn generated_secrets_are_written_never_printed_and_never_replaced_silently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.env");
        // A missing file is created.
        let env = EnvContext::load(&path, true).unwrap();
        assert!(!env.exists);
        let report = generate_secret(&env, "HZ_SESSION_SECRET", false).unwrap();
        assert!(report.written);
        let text = std::fs::read_to_string(&path).unwrap();
        let value = env_file::parse(&text).unwrap()[0].1.clone();
        assert!(crate::secrets::decode_secret(&value).len() >= 48);
        let printed = serde_json::to_string(&report).unwrap() + &report.to_text();
        assert!(!printed.contains(&value), "{printed}");

        let env = EnvContext::load(&path, false).unwrap();
        let refused = generate_secret(&env, "HZ_SESSION_SECRET", false).unwrap_err();
        assert_eq!(refused.exit_code, 1);
        assert!(refused.message.contains("--replace"));
        let replaced = generate_secret(&env, "HZ_SESSION_SECRET", true).unwrap();
        assert!(replaced.warnings.iter().any(|w| w.contains("staff reset")));
        assert_ne!(
            env_file::parse(&std::fs::read_to_string(&path).unwrap()).unwrap()[0].1,
            value
        );

        let env = EnvContext::load(&path, false).unwrap();
        let key = generate_secret(&env, "HZ_SETTINGS_ENCRYPTION_KEY", false).unwrap();
        assert!(key.written);
        let entries = env_file::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let encryption = &entries
            .iter()
            .find(|(k, _)| k == "HZ_SETTINGS_ENCRYPTION_KEY")
            .unwrap()
            .1;
        assert!(crate::secrets::decode_key32(encryption).is_some());
        assert_eq!(
            generate_secret(&env, "HZ_BIND", false)
                .unwrap_err()
                .exit_code,
            2
        );
    }

    #[test]
    fn restore_brings_back_values_but_never_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_in(
            dir.path(),
            &format!("HZ_ENV=development\nHZ_BIND=127.0.0.1:4646\nHZ_SESSION_SECRET={SECRET}\n"),
        );
        std::fs::write(dir.path().join("settings.toml"), "# first\n").unwrap();
        let first = record_now(
            Some(&env),
            "config set",
            vec!["HZ_BIND".into()],
            None,
            Vec::new(),
        );
        let first_id = first.id.clone().expect("recorded");

        // Later: another port, a new variable, another secret, another settings file.
        let mut reader: &[u8] = br#"{"HZ_BIND": "127.0.0.1:4700", "HZ_SERVER_ID": "kr-1", "HZ_SESSION_SECRET": "second-secret-0123456789abcdef01234"}"#;
        set(&env, &mut reader).unwrap();
        std::fs::write(dir.path().join("settings.toml"), "# second\n").unwrap();

        let env = EnvContext::load(&env.path, false).unwrap();
        let report = restore(&env, &first_id[..8]).unwrap();
        assert_eq!(report.record, first_id);
        assert_eq!(report.restored_variables, ["HZ_BIND"]);
        assert_eq!(report.removed_variables, ["HZ_SERVER_ID"]);
        assert_eq!(report.secrets_not_restored, ["HZ_SESSION_SECRET"]);
        assert!(report.settings_file_restored);
        let text = std::fs::read_to_string(&env.path).unwrap();
        assert!(text.contains("HZ_BIND=127.0.0.1:4646\n"));
        assert!(!text.contains("HZ_SERVER_ID"));
        assert!(
            text.contains("HZ_SESSION_SECRET=second-secret-0123456789abcdef01234"),
            "the current secret stays"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("settings.toml")).unwrap(),
            "# first\n"
        );
        assert!(report.write.history.recorded);
        let entries = history(Some(&env), 10).unwrap().entries;
        assert!(
            entries[0].summary.starts_with("config restore "),
            "{entries:?}"
        );

        let diff = diff(Some(&env), &entries[0].short_id).unwrap();
        assert!(diff.files.iter().any(|f| f.file == ENV_RECORD));
        assert!(
            !serde_json::to_string(&diff)
                .unwrap()
                .contains("second-secret"),
            "a diff shows fingerprints only"
        );
        assert!(restore(&env, "ffffffff").is_err());
    }

    #[test]
    fn the_override_file_is_recorded_without_its_key() {
        let redacted =
            redacted_override(br#"{"aiApiKey": "enc:v1:AAAA", "aiModel": "x"}"#).unwrap();
        let text = String::from_utf8(redacted).unwrap();
        assert!(!text.contains("enc:v1:AAAA"), "{text}");
        assert!(text.contains(&env_file::fingerprint("enc:v1:AAAA")));
        assert!(text.contains("\"aiModel\": \"x\""));
        assert!(redacted_override(b"not json").is_none());
        let empty = String::from_utf8(redacted_override(br#"{"aiApiKey": ""}"#).unwrap()).unwrap();
        assert!(empty.contains("\"aiApiKey\": \"\""));
    }
}
