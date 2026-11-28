//! The server manager's commands for the indexer (`Hz46.Mgr.exe` manages
//! `hz-indexer` next to `hz-server`):
//!
//! ```text
//! hz-indexer [--config <path>] manage status [--name <service>] [--json]
//! hz-indexer service start|stop|restart|status [--name <service>] [--json]
//! hz-indexer [--config <path>] config check [--json]
//! hz-indexer [--config <path>] config write indexer|servers --stdin [--dry-run] [--json]
//! hz-indexer [--config <path>] config history [--limit <n>] [--json]
//! hz-indexer [--config <path>] config diff <record> [--json]
//! hz-indexer [--config <path>] config restore <record> [--json]
//! hz-indexer [--config <path>] config snapshot [--json]
//! ```
//!
//! `config write` replaces `indexer.toml` or the servers file with the text
//! on standard input, but only when the result passes `config check`; the
//! file keeps its permissions (the service's read grant) and the change is
//! recorded in the configuration history `<config folder>/config-history`
//! (a local Git repository without a remote; see
//! [`hz_platform::config_history`]). Neither file holds a secret: the
//! signing key is a separate file the history never reads. A failure to
//! record is a warning, never a reason to undo the write.
//!
//! Paths in `indexer.toml` are relative to its folder (the service's working
//! directory), and so they are here. The health probe asks only this
//! machine's address.

use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use hz_platform::config_history::{
    ConfigHistory, FileDiff, HistoryEntry, HistoryError, RecordRequest,
};
use hz_platform::private_fs::{Readers, replace_file_contents};
use hz_platform::service::{self as platform, ServiceError, ServiceFiles, ServiceStatusReport};
use serde::Serialize;

use crate::config::{CONFIG_PATH_ENV, DEFAULT_CONFIG_PATH, IndexerConfig, process_env};
use crate::servers::{load_servers_file, parse_servers};
use crate::signing::{SigningKey, key_file_exposure};
use crate::{SERVICE_NAME, VERSION};

/// Log folder of a service whose config sets no `log_dir`, next to the config.
pub const SERVICE_LOG_DIR: &str = "logs";
/// Prefix of the daily log files.
pub const LOG_PREFIX: &str = "hz-indexer";
/// The configuration history, next to the config file.
pub const HISTORY_DIR: &str = "config-history";
/// The names of the files inside the history.
pub const INDEXER_RECORD: &str = "indexer.toml";
pub const SERVERS_RECORD: &str = "servers.toml";
/// How long the health probe waits.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(3);
/// How long `service start` waits.
pub const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long `service stop` waits (the connection drain plus the longest
/// probe timeout and slack, like `service uninstall`).
pub const STOP_TIMEOUT: Duration = Duration::from_secs(90);
/// Largest standard input `config write` accepts.
const MAX_STDIN_BYTES: u64 = 1024 * 1024;

/// A command that could not do its job (stderr) and its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManageError {
    pub exit_code: u8,
    pub message: String,
}

impl ManageError {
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

/// What a command prints (stdout) and its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManageOutput {
    pub text: String,
    pub exit_code: u8,
}

fn render<T: Serialize>(
    value: &T,
    json: bool,
    text: impl FnOnce(&T) -> String,
) -> Result<String, ManageError> {
    if json {
        serde_json::to_string_pretty(value).map_err(|e| ManageError::failure(e.to_string()))
    } else {
        Ok(text(value))
    }
}

fn absolute_in(home: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        home.join(path)
    }
}

/// The config file: `explicit`, else the installed service's `--config`
/// (when `service` names one), else `$HZ_INDEXER_CONFIG`, else
/// `./indexer.toml`; absolute.
pub fn config_path(explicit: Option<&Path>, service: Option<&str>) -> PathBuf {
    let from_service = service
        .and_then(|name| platform::query(name).ok().flatten())
        .and_then(|info| info.argument("--config"))
        .map(PathBuf::from);
    let path = explicit
        .map(Path::to_path_buf)
        .or(from_service)
        .or_else(|| {
            process_env(CONFIG_PATH_ENV)
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH));
    std::path::absolute(&path).unwrap_or(path)
}

/// The folder of the config file.
pub fn config_home(config: &Path) -> PathBuf {
    config
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The configuration history of the config at `config`.
pub fn history_for(config: &Path) -> ConfigHistory {
    ConfigHistory::new(config_home(config).join(HISTORY_DIR))
}

// ───────────────────────────── config check ─────────────────────────────

/// One problem found (`key` is the `indexer.toml` key, when there is one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerFinding {
    pub key: Option<String>,
    /// `CONFIG` | `SERVERS` | `SIGNING` | `SIGNING_KEY_READABLE` | `NO_SIGNING`.
    pub code: String,
    pub message: String,
}

impl IndexerFinding {
    fn new(key: Option<&str>, code: &str, message: impl Into<String>) -> Self {
        Self {
            key: key.map(str::to_owned),
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServersSummary {
    pub file: String,
    pub ok: bool,
    pub count: usize,
    pub enabled: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningSummary {
    /// `signing_key_file` is set.
    pub enabled: bool,
    pub ok: bool,
    pub key_id: Option<String>,
    /// The base64url public key the native clients pin.
    pub public_key: Option<String>,
}

/// What `hz-indexer config check --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerCheckReport {
    /// The config file; `null` when it is missing and built-in defaults
    /// apply.
    pub config: Option<String>,
    pub valid: bool,
    pub bind: Option<String>,
    pub servers: Option<ServersSummary>,
    pub signing: Option<SigningSummary>,
    pub errors: Vec<IndexerFinding>,
    pub warnings: Vec<IndexerFinding>,
}

impl IndexerCheckReport {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "config: {} ({})",
            if self.valid { "ok" } else { "INVALID" },
            self.config
                .as_deref()
                .unwrap_or("built-in defaults, no indexer.toml")
        );
        if let Some(bind) = &self.bind {
            out.push_str(&format!("\nbind: {bind}"));
        }
        if let Some(servers) = &self.servers {
            out.push_str(&format!(
                "\nservers: {} ({}): {} servers, {} enabled",
                if servers.ok { "ok" } else { "INVALID" },
                servers.file,
                servers.count,
                servers.enabled
            ));
        }
        match &self.signing {
            Some(s) if s.enabled => out.push_str(&format!(
                "\nsigning: {} key_id={} public_key={}",
                if s.ok { "ok" } else { "INVALID" },
                s.key_id.as_deref().unwrap_or("-"),
                s.public_key.as_deref().unwrap_or("-")
            )),
            Some(_) => out.push_str("\nsigning: disabled (no signing_key_file)"),
            None => {}
        }
        for (label, list) in [("error", &self.errors), ("warning", &self.warnings)] {
            for finding in list {
                out.push_str(&format!("\n{label}: {}", finding.message));
            }
        }
        out
    }
}

/// Checks the configuration at `config_file`, with `indexer_text` /
/// `servers_text` standing in for the files when given (a draft).
pub fn check(
    config_file: &Path,
    indexer_text: Option<&str>,
    servers_text: Option<&str>,
) -> IndexerCheckReport {
    let home = config_home(config_file);
    let mut report = IndexerCheckReport {
        config: None,
        valid: false,
        bind: None,
        servers: None,
        signing: None,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    let origin = config_file.display().to_string();
    let loaded = match indexer_text {
        Some(text) => {
            report.config = Some(origin.clone());
            IndexerConfig::from_toml_str(text, &origin, &process_env)
        }
        None => match std::fs::read_to_string(config_file) {
            Ok(text) => {
                report.config = Some(origin.clone());
                IndexerConfig::from_toml_str(&text, &origin, &process_env)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                IndexerConfig::from_toml_str("", "built-in defaults", &process_env)
            }
            Err(e) => {
                report.errors.push(IndexerFinding::new(
                    None,
                    "CONFIG",
                    format!("cannot read {origin}: {e}"),
                ));
                return report;
            }
        },
    };
    let config = match loaded {
        Ok(config) => config,
        Err(error) => {
            report.errors.push(IndexerFinding::new(
                error.key(),
                "CONFIG",
                error.to_string(),
            ));
            return report;
        }
    };
    report.bind = Some(config.bind.to_string());

    let servers_file = absolute_in(&home, &config.servers_file);
    let catalog = match servers_text {
        Some(text) => parse_servers(text),
        None => load_servers_file(&servers_file),
    };
    report.servers = Some(match catalog {
        Ok(catalog) => ServersSummary {
            file: servers_file.display().to_string(),
            ok: true,
            count: catalog.len(),
            enabled: catalog.enabled().count(),
        },
        Err(error) => {
            report.errors.push(IndexerFinding::new(
                Some("servers_file"),
                "SERVERS",
                format!("{}: {error}", servers_file.display()),
            ));
            ServersSummary {
                file: servers_file.display().to_string(),
                ok: false,
                count: 0,
                enabled: 0,
            }
        }
    });

    report.signing = Some(match &config.signing_key_file {
        None => {
            report.warnings.push(IndexerFinding::new(
                Some("signing_key_file"),
                "NO_SIGNING",
                "no signing_key_file: responses are unsigned and clients with a pinned key reject them",
            ));
            SigningSummary {
                enabled: false,
                ok: true,
                key_id: None,
                public_key: None,
            }
        }
        Some(path) => {
            let path = absolute_in(&home, path);
            match SigningKey::load(&path, config.key_id.as_deref()) {
                Ok(key) => {
                    if let Some(warning) = key_file_exposure(&path) {
                        report.warnings.push(IndexerFinding::new(
                            Some("signing_key_file"),
                            "SIGNING_KEY_READABLE",
                            warning,
                        ));
                    }
                    SigningSummary {
                        enabled: true,
                        ok: true,
                        key_id: Some(key.key_id().to_owned()),
                        public_key: Some(key.public_key_base64url().to_owned()),
                    }
                }
                Err(error) => {
                    report.errors.push(IndexerFinding::new(
                        Some("signing_key_file"),
                        "SIGNING",
                        error.to_string(),
                    ));
                    SigningSummary {
                        enabled: true,
                        ok: false,
                        key_id: None,
                        public_key: None,
                    }
                }
            }
        }
    });
    report.valid = report.errors.is_empty();
    report
}

// ───────────────────────────── history ─────────────────────────────

/// How a change was recorded in the configuration history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryOutcome {
    pub dir: String,
    pub recorded: bool,
    pub id: Option<String>,
    pub changed_files: Vec<String>,
    /// Why recording failed; the change itself stands.
    pub warning: Option<String>,
}

/// The servers file `indexer.toml` names (relative to its folder).
fn servers_file_of(config_file: &Path) -> PathBuf {
    let home = config_home(config_file);
    let servers = std::fs::read_to_string(config_file)
        .ok()
        .and_then(|text| IndexerConfig::from_toml_str(&text, "indexer.toml", &process_env).ok())
        .map(|config| config.servers_file)
        .unwrap_or_else(|| PathBuf::from(crate::config::DEFAULT_SERVERS_FILE));
    absolute_in(&home, &servers)
}

fn read_record(path: &Path, warnings: &mut Vec<String>) -> Option<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Some(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(e) => {
            warnings.push(format!("{} was not recorded: {e}", path.display()));
            None
        }
    }
}

/// Records `indexer.toml` and the servers file as they are now. Never fails.
pub fn record_now(config_file: &Path, source: &str) -> HistoryOutcome {
    let history = history_for(config_file);
    let mut warnings = Vec::new();
    let mut updates = Vec::new();
    if let Some(contents) = read_record(config_file, &mut warnings) {
        updates.push((INDEXER_RECORD.to_owned(), contents));
    }
    if let Some(contents) = read_record(&servers_file_of(config_file), &mut warnings) {
        updates.push((SERVERS_RECORD.to_owned(), contents));
    }
    let mut outcome = HistoryOutcome {
        dir: history.dir().display().to_string(),
        recorded: false,
        id: None,
        changed_files: Vec::new(),
        warning: None,
    };
    match history.record(&RecordRequest {
        source: source.to_owned(),
        updates,
        changed_variables: Vec::new(),
        user: None,
        at: Utc::now(),
    }) {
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
    if !warnings.is_empty() {
        outcome.warning = Some(warnings.join("; "));
    }
    outcome
}

/// Which file `config write` replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFile {
    Indexer,
    Servers,
}

impl ConfigFile {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "indexer" => Some(ConfigFile::Indexer),
            "servers" => Some(ConfigFile::Servers),
            _ => None,
        }
    }
}

/// What `config write` and `config restore` print.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteReport {
    /// The files written (absolute paths); empty on a dry run, a refusal or
    /// when nothing changed.
    pub written: Vec<String>,
    pub dry_run: bool,
    /// A running service reads `indexer.toml` only at start; the servers
    /// file is reloaded while it runs.
    pub restart_required: bool,
    pub check: IndexerCheckReport,
    pub history: Option<HistoryOutcome>,
}

impl WriteReport {
    fn to_text(&self) -> String {
        let mut out = if self.dry_run {
            "dry run: nothing written".to_owned()
        } else if self.written.is_empty() {
            if self.check.valid {
                "nothing changed".to_owned()
            } else {
                "refused: the result does not pass the check, nothing written".to_owned()
            }
        } else {
            format!("wrote {}", self.written.join(", "))
        };
        if self.restart_required {
            out.push_str("\nrestart the service to apply indexer.toml");
        }
        if let Some(history) = &self.history {
            if let Some(id) = &history.id {
                out.push_str(&format!(
                    "\nrecorded in the configuration history as {}",
                    &id[..7.min(id.len())]
                ));
            }
            if let Some(warning) = &history.warning {
                out.push_str(&format!("\nwarning: {warning}"));
            }
        }
        out.push('\n');
        out.push_str(&self.check.to_text());
        out
    }
}

/// Replaces one file with `text` when the result passes the check.
pub fn write(
    config_file: &Path,
    which: ConfigFile,
    text: &str,
    dry_run: bool,
) -> Result<WriteReport, ManageError> {
    let target = match which {
        ConfigFile::Indexer => config_file.to_path_buf(),
        ConfigFile::Servers => {
            // The servers file the draft (or the current) indexer.toml names.
            servers_file_of(config_file)
        }
    };
    // A draft indexer.toml that moves the servers file is checked against
    // the file it names.
    let check = match which {
        ConfigFile::Indexer => check(config_file, Some(text), None),
        ConfigFile::Servers => check(config_file, None, Some(text)),
    };
    let current = std::fs::read(&target).ok();
    let changed = current.as_deref() != Some(text.as_bytes());
    let mut written = Vec::new();
    let mut history = None;
    if check.valid && !dry_run && changed {
        replace_file_contents(&target, text.as_bytes(), Readers::OwnerAndAdministrators)
            .map_err(|e| ManageError::failure(format!("cannot write {}: {e}", target.display())))?;
        written.push(target.display().to_string());
        let source = match which {
            ConfigFile::Indexer => "config write indexer",
            ConfigFile::Servers => "config write servers",
        };
        history = Some(record_now(config_file, source));
    }
    Ok(WriteReport {
        restart_required: !written.is_empty() && which == ConfigFile::Indexer,
        written,
        dry_run,
        check,
        history,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryReport {
    pub history_dir: String,
    pub exists: bool,
    pub entries: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffReport {
    pub history_dir: String,
    pub entry: HistoryEntry,
    pub files: Vec<FileDiff>,
}

fn history_failure(error: HistoryError) -> ManageError {
    ManageError::failure(error.to_string())
}

pub fn history(config_file: &Path, limit: usize) -> Result<HistoryReport, ManageError> {
    let history = history_for(config_file);
    Ok(HistoryReport {
        history_dir: history.dir().display().to_string(),
        exists: history.exists(),
        entries: history.list(limit).map_err(history_failure)?,
    })
}

pub fn diff(config_file: &Path, record: &str) -> Result<DiffReport, ManageError> {
    let history = history_for(config_file);
    let id = history.resolve(record).map_err(history_failure)?;
    Ok(DiffReport {
        history_dir: history.dir().display().to_string(),
        entry: history.entry(&id).map_err(history_failure)?,
        files: history.diff(&id).map_err(history_failure)?,
    })
}

/// Writes back `indexer.toml` and the servers file of a record (when the
/// result passes the check).
pub fn restore(config_file: &Path, record: &str) -> Result<WriteReport, ManageError> {
    let history = history_for(config_file);
    let id = history.resolve(record).map_err(history_failure)?;
    let files = history.files_at(&id).map_err(history_failure)?;
    let indexer = files
        .get(INDEXER_RECORD)
        .map(|b| String::from_utf8_lossy(b).into_owned());
    let servers = files
        .get(SERVERS_RECORD)
        .map(|b| String::from_utf8_lossy(b).into_owned());
    if indexer.is_none() && servers.is_none() {
        return Err(ManageError::failure(
            "the record holds neither indexer.toml nor a servers file",
        ));
    }
    let check = check(config_file, indexer.as_deref(), servers.as_deref());
    let mut written = Vec::new();
    let mut history_outcome = None;
    if check.valid {
        let mut targets = Vec::new();
        if let Some(text) = &indexer {
            targets.push((config_file.to_path_buf(), text));
        }
        if let Some(text) = &servers {
            // The servers file the restored indexer.toml names.
            let home = config_home(config_file);
            let servers_file = indexer
                .as_deref()
                .and_then(|t| IndexerConfig::from_toml_str(t, "indexer.toml", &process_env).ok())
                .map(|c| absolute_in(&home, &c.servers_file))
                .unwrap_or_else(|| servers_file_of(config_file));
            targets.push((servers_file, text));
        }
        for (path, text) in targets {
            if std::fs::read(&path).ok().as_deref() == Some(text.as_bytes()) {
                continue;
            }
            replace_file_contents(&path, text.as_bytes(), Readers::OwnerAndAdministrators)
                .map_err(|e| {
                    ManageError::failure(format!("cannot write {}: {e}", path.display()))
                })?;
            written.push(path.display().to_string());
        }
        if !written.is_empty() {
            history_outcome = Some(record_now(
                config_file,
                &format!("config restore {}", &id[..7]),
            ));
        }
    }
    let restart_required = written.iter().any(|path| Path::new(path) == config_file);
    Ok(WriteReport {
        written,
        dry_run: false,
        restart_required,
        check,
        history: history_outcome,
    })
}

// ───────────────────────────── manage status ─────────────────────────────

/// Whether the indexer answered on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerHealth {
    pub url: String,
    /// It answered `status: ok` (the first probe round finished).
    pub ok: bool,
    pub http_status: Option<u16>,
    /// The health document as the indexer sent it (`status`, `ready`,
    /// `uptimeSeconds`, `generatedAt`, `servers` counts, `signing`, `keyId`).
    pub body: Option<serde_json::Value>,
    pub error: Option<String>,
}

/// The loopback URL of a bind address (unspecified → loopback).
pub fn health_url(bind: SocketAddr) -> String {
    let ip = match bind.ip() {
        ip if ip.is_unspecified() && ip.is_ipv4() => std::net::IpAddr::from([127, 0, 0, 1]),
        ip if ip.is_unspecified() => std::net::IpAddr::from(std::net::Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    format!(
        "http://{}{}",
        SocketAddr::new(ip, bind.port()),
        crate::api::HEALTH_PATH
    )
}

async fn probe(url: String) -> IndexerHealth {
    let mut health = IndexerHealth {
        url: url.clone(),
        ok: false,
        http_status: None,
        body: None,
        error: None,
    };
    let client = match reqwest::Client::builder()
        .no_proxy()
        .timeout(HEALTH_TIMEOUT)
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            health.error = Some(error.to_string());
            return health;
        }
    };
    match client.get(&url).send().await {
        Ok(response) => {
            health.http_status = Some(response.status().as_u16());
            match response.json::<serde_json::Value>().await {
                Ok(body) => {
                    if body["service"] != SERVICE_NAME {
                        health.error = Some("another program answers there".to_owned());
                    } else {
                        health.ok = body["status"] == "ok";
                    }
                    health.body = Some(body);
                }
                Err(error) => health.error = Some(format!("not a health document: {error}")),
            }
        }
        Err(error) => health.error = Some(error.to_string()),
    }
    health
}

/// What `hz-indexer manage status --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerStatus {
    pub program: &'static str,
    pub version: &'static str,
    pub service: ServiceStatusReport,
    /// The config file the service uses (or would use).
    pub config: String,
    pub config_exists: bool,
    pub config_error: Option<String>,
    pub bind: Option<String>,
    pub health: Option<IndexerHealth>,
    pub log_dir: Option<String>,
    pub today_log: Option<String>,
    pub config_history_dir: String,
    pub warnings: Vec<String>,
}

impl IndexerStatus {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{} {}\n{}\nconfig: {}{}\n",
            self.program,
            self.version,
            self.service.to_text(),
            self.config,
            if self.config_exists { "" } else { " (missing)" }
        );
        if let Some(error) = &self.config_error {
            out.push_str(&format!("configuration: INVALID: {error}\n"));
        }
        match &self.health {
            Some(h) if h.body.is_some() => out.push_str(&format!(
                "health: {} at {} (HTTP {})\n",
                if h.ok { "ok" } else { "not ready" },
                h.url,
                h.http_status.unwrap_or(0)
            )),
            Some(h) => out.push_str(&format!(
                "health: no answer at {} ({})\n",
                h.url,
                h.error.as_deref().unwrap_or("unknown")
            )),
            None => {}
        }
        match (&self.log_dir, &self.today_log) {
            (Some(dir), Some(today)) => out.push_str(&format!("logs: {dir} (today: {today})\n")),
            _ => out.push_str("logs: standard output\n"),
        }
        out.push_str(&format!(
            "configuration history: {}\n",
            self.config_history_dir
        ));
        for warning in &self.warnings {
            out.push_str(&format!("warning: {warning}\n"));
        }
        out.trim_end().to_owned()
    }
}

pub async fn manage_status(explicit: Option<&Path>, name: &str) -> IndexerStatus {
    let service = platform::status_report(name);
    let config_file = config_path(explicit, Some(name));
    let home = config_home(&config_file);
    let mut warnings = Vec::new();
    let config_exists = config_file.is_file();
    let loaded = match std::fs::read_to_string(&config_file) {
        Ok(text) => {
            IndexerConfig::from_toml_str(&text, &config_file.display().to_string(), &process_env)
        }
        Err(_) => IndexerConfig::from_toml_str("", "built-in defaults", &process_env),
    };
    if service.installed && !config_exists {
        warnings.push(format!(
            "the service's config file {} is missing",
            config_file.display()
        ));
    }
    let (config_error, bind, health, log_dir) = match loaded {
        Ok(config) => {
            let health = probe(health_url(config.bind)).await;
            if let Some(running) = health.body.as_ref().and_then(|b| b["version"].as_str())
                && running != VERSION
            {
                warnings.push(format!(
                    "the running indexer is version {running} and this program {VERSION}: restart the service to run the new version"
                ));
            }
            let log_dir = config
                .log_dir
                .as_deref()
                .map(|dir| absolute_in(&home, dir))
                .or_else(|| service.installed.then(|| home.join(SERVICE_LOG_DIR)));
            (None, Some(config.bind.to_string()), Some(health), log_dir)
        }
        Err(error) => (Some(error.to_string()), None, None, None),
    };
    let today_log = log_dir.as_ref().map(|dir| {
        dir.join(format!(
            "{LOG_PREFIX}.{}.log",
            Utc::now().date_naive().format("%Y-%m-%d")
        ))
    });
    IndexerStatus {
        program: "hz-indexer",
        version: VERSION,
        service,
        config: config_file.display().to_string(),
        config_exists,
        config_error,
        bind,
        health,
        log_dir: log_dir.map(|d| d.display().to_string()),
        today_log: today_log.map(|f| f.display().to_string()),
        config_history_dir: history_for(&config_file).dir().display().to_string(),
        warnings,
    }
}

// ───────────────────────────── service control ─────────────────────────────

/// `start` | `stop` | `restart` | `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlAction {
    Start,
    Stop,
    Restart,
    Status,
}

impl ControlAction {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "start" => Some(ControlAction::Start),
            "stop" => Some(ControlAction::Stop),
            "restart" => Some(ControlAction::Restart),
            "status" => Some(ControlAction::Status),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            ControlAction::Start => "start",
            ControlAction::Stop => "stop",
            ControlAction::Restart => "restart",
            ControlAction::Status => "status",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlReport {
    pub action: &'static str,
    pub service: ServiceStatusReport,
    /// The configuration recorded before a start (`start`, `restart`).
    pub snapshot: Option<HistoryOutcome>,
    /// Problems granting the service its files again before a start (the
    /// start went ahead).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What the indexer's service account may access, as `service install`
/// grants it: read its folder, the configuration, the servers file and the
/// signing key, and write its log folder. Relative paths are resolved
/// against the configuration's folder.
pub fn service_files(config_path: &Path, config: &IndexerConfig) -> ServiceFiles {
    let home = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let absolute = |path: &Path| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            home.join(path)
        }
    };
    let log_dir = absolute(
        config
            .log_dir
            .as_deref()
            .unwrap_or(Path::new(SERVICE_LOG_DIR)),
    );
    let mut readable_files = vec![config_path.to_path_buf(), absolute(&config.servers_file)];
    if let Some(key) = &config.signing_key_file {
        readable_files.push(absolute(key));
    }
    ServiceFiles {
        home: home.clone(),
        secret_files: Vec::new(),
        readable_files,
        writable_dirs: vec![log_dir],
        writable_files: Vec::new(),
    }
}

/// Grants the service its files again before a start: a signing key made
/// again or a servers file at a new path after the install is not readable
/// by the service account otherwise. Problems are returned as warnings.
fn grant_service_files(name: &str, config_path: &Path) -> Vec<String> {
    let config = match IndexerConfig::load(Some(config_path), &process_env) {
        Ok(loaded) => loaded.config,
        Err(error) => {
            return vec![format!(
                "the service's files were not granted again: {error}"
            )];
        }
    };
    match platform::grant_files(name, &service_files(config_path, &config)) {
        Ok(warnings) => warnings,
        Err(error) => vec![format!(
            "the service's files were not granted again: {error}"
        )],
    }
}

fn service_error(error: ServiceError) -> ManageError {
    let exit_code = match error {
        ServiceError::NotUnderServiceManager
        | ServiceError::InvalidName(_)
        | ServiceError::Unsupported => 2,
        _ => 1,
    };
    ManageError {
        exit_code,
        message: error.to_string(),
    }
}

pub fn control(
    action: ControlAction,
    name: &str,
    explicit: Option<&Path>,
    json: bool,
) -> Result<ManageOutput, ManageError> {
    let mut snapshot = None;
    let mut warnings = Vec::new();
    match action {
        ControlAction::Status => {
            if !platform::status_report(name).supported {
                return Err(service_error(ServiceError::Unsupported));
            }
        }
        ControlAction::Start => {
            if platform::query(name).map_err(service_error)?.is_none() {
                return Err(service_error(ServiceError::NotFound(name.to_owned())));
            }
            let config_file = config_path(explicit, Some(name));
            snapshot = Some(record_now(&config_file, "service start"));
            warnings = grant_service_files(name, &config_file);
            platform::start(name, START_TIMEOUT).map_err(|error| {
                let mut error = service_error(error);
                for warning in &warnings {
                    error.message.push_str(&format!("\nwarning: {warning}"));
                }
                error
            })?;
        }
        ControlAction::Stop => {
            platform::stop(name, STOP_TIMEOUT).map_err(service_error)?;
        }
        ControlAction::Restart => {
            platform::stop(name, STOP_TIMEOUT).map_err(service_error)?;
            let config_file = config_path(explicit, Some(name));
            snapshot = Some(record_now(&config_file, "service restart"));
            warnings = grant_service_files(name, &config_file);
            platform::start(name, START_TIMEOUT).map_err(|error| {
                let mut error = service_error(error);
                for warning in &warnings {
                    error.message.push_str(&format!("\nwarning: {warning}"));
                }
                error
            })?;
        }
    }
    let report = ControlReport {
        action: action.as_str(),
        service: platform::status_report(name),
        snapshot,
        warnings,
    };
    let text = render(&report, json, |r| {
        let mut out = r.service.to_text();
        if let Some(snapshot) = &r.snapshot
            && let Some(warning) = &snapshot.warning
        {
            out.push_str(&format!("\nwarning: {warning}"));
        }
        for warning in &r.warnings {
            out.push_str(&format!("\nwarning: {warning}"));
        }
        out
    })?;
    Ok(ManageOutput { text, exit_code: 0 })
}

// ───────────────────────────── config commands ─────────────────────────────

/// `hz-indexer config …`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigCommand {
    Check,
    Write { file: ConfigFile, dry_run: bool },
    History { limit: usize },
    Diff { record: String },
    Restore { record: String },
    Snapshot,
}

/// Runs one `config` command; `stdin` is read by `write`.
pub fn config_command(
    command: &ConfigCommand,
    explicit: Option<&Path>,
    json: bool,
    stdin: &mut dyn Read,
) -> Result<ManageOutput, ManageError> {
    let config_file = config_path(explicit, None);
    match command {
        ConfigCommand::Check => {
            let report = check(&config_file, None, None);
            let exit_code = if report.valid { 0 } else { 1 };
            Ok(ManageOutput {
                text: render(&report, json, IndexerCheckReport::to_text)?,
                exit_code,
            })
        }
        ConfigCommand::Write { file, dry_run } => {
            let mut text = String::new();
            stdin
                .take(MAX_STDIN_BYTES)
                .read_to_string(&mut text)
                .map_err(|e| ManageError::usage(format!("cannot read standard input: {e}")))?;
            if text.trim().is_empty() && *file == ConfigFile::Servers {
                return Err(ManageError::usage("standard input is empty"));
            }
            let report = write(&config_file, *file, &text, *dry_run)?;
            let exit_code = if report.check.valid { 0 } else { 1 };
            Ok(ManageOutput {
                text: render(&report, json, WriteReport::to_text)?,
                exit_code,
            })
        }
        ConfigCommand::History { limit } => {
            let report = history(&config_file, *limit)?;
            Ok(ManageOutput {
                text: render(&report, json, |r| {
                    if r.entries.is_empty() {
                        return format!("no configuration history yet ({})", r.history_dir);
                    }
                    r.entries
                        .iter()
                        .map(|e| {
                            format!(
                                "{}  {}  {:<20}  {}",
                                e.short_id, e.recorded_at, e.user, e.summary
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?,
                exit_code: 0,
            })
        }
        ConfigCommand::Diff { record } => {
            let report = diff(&config_file, record)?;
            Ok(ManageOutput {
                text: render(&report, json, |r| {
                    let mut out = format!(
                        "record {}\nrecorded {} by {}\n{}\n",
                        r.entry.id, r.entry.recorded_at, r.entry.user, r.entry.summary
                    );
                    for file in &r.files {
                        out.push('\n');
                        out.push_str(&file.to_unified());
                    }
                    out.trim_end().to_owned()
                })?,
                exit_code: 0,
            })
        }
        ConfigCommand::Restore { record } => {
            let report = restore(&config_file, record)?;
            let exit_code = if report.check.valid { 0 } else { 1 };
            Ok(ManageOutput {
                text: render(&report, json, WriteReport::to_text)?,
                exit_code,
            })
        }
        ConfigCommand::Snapshot => {
            let outcome = record_now(&config_file, "config snapshot");
            Ok(ManageOutput {
                text: render(&outcome, json, |o| {
                    let mut out = match &o.id {
                        Some(id) => format!(
                            "recorded {} in {}: {}",
                            &id[..7.min(id.len())],
                            o.dir,
                            o.changed_files.join(", ")
                        ),
                        None => format!("nothing new to record in {}", o.dir),
                    };
                    if let Some(warning) = &o.warning {
                        out.push_str(&format!("\nwarning: {warning}"));
                    }
                    out
                })?,
                exit_code: 0,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVERS: &str = "[[server]]\nid = \"kr-seoul-1\"\nurl = \"https://kr.example.com\"\nregion = \"KR\"\n[server.name]\nko_KR = \"서울 1\"\n";

    #[test]
    fn health_urls_stay_on_this_machine() {
        assert_eq!(
            health_url("0.0.0.0:4647".parse().unwrap()),
            "http://127.0.0.1:4647/api/v1/health"
        );
        assert_eq!(
            health_url("[::]:4647".parse().unwrap()),
            "http://[::1]:4647/api/v1/health"
        );
    }

    #[test]
    fn check_write_history_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("indexer.toml");
        std::fs::write(&config, "bind = \"127.0.0.1:4647\"\n").unwrap();
        std::fs::write(dir.path().join("servers.toml"), SERVERS).unwrap();

        let report = check(&config, None, None);
        assert!(report.valid, "{report:?}");
        assert_eq!(report.servers.as_ref().unwrap().count, 1);
        assert!(report.warnings.iter().any(|w| w.code == "NO_SIGNING"));

        // A broken draft is refused and nothing is written.
        let refused = write(&config, ConfigFile::Indexer, "bind = 4647\n", false).unwrap();
        assert!(!refused.check.valid && refused.written.is_empty());
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            "bind = \"127.0.0.1:4647\"\n"
        );
        // A dry run writes nothing either.
        let dry = write(
            &config,
            ConfigFile::Indexer,
            "bind = \"127.0.0.1:4648\"\n",
            true,
        )
        .unwrap();
        assert!(dry.check.valid && dry.written.is_empty() && dry.dry_run);

        let written = write(
            &config,
            ConfigFile::Indexer,
            "bind = \"127.0.0.1:4648\"\n",
            false,
        )
        .unwrap();
        assert_eq!(written.written.len(), 1);
        assert!(written.restart_required);
        let first = written.history.unwrap();
        assert!(first.recorded, "{first:?}");

        let servers = SERVERS.replace("kr-seoul-1", "kr-seoul-2");
        let servers_written = write(&config, ConfigFile::Servers, &servers, false).unwrap();
        assert!(!servers_written.restart_required, "reloaded while running");
        assert!(
            std::fs::read_to_string(dir.path().join("servers.toml"))
                .unwrap()
                .contains("kr-seoul-2")
        );

        let listed = history(&config, 10).unwrap();
        assert_eq!(listed.entries.len(), 2);
        assert!(
            listed.entries[0]
                .summary
                .starts_with("config write servers")
        );
        let changes = diff(&config, &listed.entries[0].short_id).unwrap();
        assert_eq!(changes.files.len(), 1);
        assert_eq!(changes.files[0].file, SERVERS_RECORD);

        let restored = restore(&config, first.id.as_deref().unwrap()).unwrap();
        assert!(restored.check.valid);
        assert_eq!(restored.written.len(), 1);
        assert!(
            std::fs::read_to_string(dir.path().join("servers.toml"))
                .unwrap()
                .contains("kr-seoul-1")
        );
        assert!(restore(&config, "ffffffff").is_err());
    }
}
