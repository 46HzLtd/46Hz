//! The server manager's view of a running installation: `hz-server manage
//! status`, `hz-server service start|stop|restart|status` and `hz-server seal
//! status`.
//!
//! ```text
//! hz-server manage status [--name <service>] [--env-file <path>] [--json]
//! hz-server service start|restart [--name <service>] [--env-file <path>] [--json]
//! hz-server service stop|status [--name <service>] [--json]
//! hz-server seal status [--env-file <path>] [--json]
//! ```
//!
//! `manage status` says whether the Windows service is installed and
//! running (process, account, command line), which environment file it uses
//! (from `--env-file`, else from the service's registered command line),
//! whether the server answers `GET /api/v1/health` on this machine (only the
//! address `HZ_BIND` names: nothing leaves the PC), its version and uptime,
//! and where today's log file and the configuration history are. It reads
//! only, never fails on a stopped or missing service (that is the answer) and
//! needs no elevation for most of it.
//!
//! `service start` and `restart` record a configuration snapshot (the files
//! and the live settings, see [`crate::config_cli`]) before the service
//! starts, so the history shows what each start ran with; a failed snapshot
//! is a warning, never a reason not to start.
//!
//! `seal status` shows the fingerprints the server signs with and seals to,
//! the representative's key expiry and whether the signing key file is
//! private. It opens nothing: the server has no key that could.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use hz_platform::service::{self as platform, ServiceError, ServiceStatusReport};
use serde::Serialize;

use crate::api::rfc3339;
use crate::config::{DEFAULT_BIND, HzEnv, ServerConfig, seal_key_paths};
use crate::config_cli::{
    CliError, CliOutput, EnvContext, Finding, SnapshotReport, history_for, snapshot,
};
use crate::origin::OriginSeal;
use crate::serve::{ShutdownTimings, health_url_from_bind, probe_health};
use crate::service::{
    DEFAULT_SERVICE_NAME, LOG_DIR_VAR, LOG_PREFIX, ServiceAction, ServiceArgs, absolute_in,
};

pub const MANAGE_USAGE: &str =
    "hz-server manage status [--name <service>] [--env-file <path>] [--json]";
pub const SEAL_USAGE: &str = "hz-server seal status [--env-file <path>] [--json]";

/// How long `service start` waits for the server to run (a start migrates
/// the database first).
pub const START_TIMEOUT: Duration = Duration::from_secs(120);
/// How long the health probe of `manage status` waits.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(3);

/// How long `service stop` waits: the server's shutdown drain bound plus
/// slack (the same bound the service reports to the service manager).
pub fn stop_timeout() -> Duration {
    let t = ShutdownTimings::default();
    t.drain * 2 + t.cancel_grace + t.pool_close + Duration::from_secs(35)
}

fn json<T: Serialize>(value: &T) -> Result<String, CliError> {
    serde_json::to_string_pretty(value).map_err(|e| CliError::failure(e.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManageArgs {
    pub name: String,
    pub env_file: Option<PathBuf>,
    pub json: bool,
}

/// Parses `status [--name N] [--env-file P] [--json]` (after `manage` or
/// `seal`); `allow_name` is false for `seal`.
fn parse_status_args(
    args: &[String],
    command: &str,
    allow_name: bool,
) -> Result<ManageArgs, String> {
    let mut positional = Vec::new();
    let mut name = None;
    let mut env_file = None;
    let mut json = false;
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
            "--name" if allow_name => name = Some(value("a service name")?),
            "--env-file" => env_file = Some(PathBuf::from(value("a path")?)),
            "--json" if inline.is_none() => json = true,
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            _ => positional.push(arg.as_str()),
        }
    }
    match positional.as_slice() {
        ["status"] => {}
        [] => return Err(format!("{command} needs a command: status")),
        ["status", extra, ..] => return Err(format!("unexpected argument `{extra}`")),
        [other, ..] => return Err(format!("unknown {command} command `{other}`")),
    }
    let name = name.unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_owned());
    if !platform::is_valid_name(&name) {
        return Err(format!(
            "invalid service name `{name}` (1-64 characters of [A-Za-z0-9._-])"
        ));
    }
    Ok(ManageArgs {
        name,
        env_file,
        json,
    })
}

/// Parses the arguments after `manage`.
pub fn parse_manage_args(args: &[String]) -> Result<ManageArgs, String> {
    parse_status_args(args, "manage", true)
}

/// Parses the arguments after `seal`.
pub fn parse_seal_args(args: &[String]) -> Result<ManageArgs, String> {
    parse_status_args(args, "seal", false)
}

/// The variables of an installation: its environment file as the service
/// sees it, else the process environment. Returns the variables, the folder
/// relative paths mean, and the file when there is one.
fn installation(
    env_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> (Vec<(String, String)>, PathBuf, Option<EnvContext>) {
    if let Some(path) = env_file {
        match EnvContext::load(path, false) {
            Ok(env) => return (env.service_vars(), env.home.clone(), Some(env)),
            Err(error) => warnings.push(error.message),
        }
    }
    let vars = crate::env_vars::ENV_VARS
        .iter()
        .filter_map(|v| {
            std::env::var(v.name)
                .ok()
                .map(|value| (v.name.to_owned(), value))
        })
        .collect();
    (vars, PathBuf::from("."), None)
}

fn value_of(vars: &[(String, String)], key: &str) -> Option<String> {
    vars.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

// ───────────────────────────── manage status ─────────────────────────────

/// Whether the server answered on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    pub url: String,
    /// It answered `status: ok`.
    pub ok: bool,
    /// `ok` | `degraded` (database unreachable); `null` without an answer.
    pub status: Option<String>,
    pub version: Option<String>,
    pub server_id: Option<String>,
    pub db_engine: Option<String>,
    pub schema_version: Option<i64>,
    pub uptime_seconds: Option<u64>,
    pub latency_ms: Option<u64>,
    /// Why there was no answer (not running, another program on the port).
    pub error: Option<String>,
}

fn probe(bind: Option<String>) -> HealthReport {
    let raw = bind.unwrap_or_else(|| DEFAULT_BIND.to_owned());
    let mut report = HealthReport {
        url: String::new(),
        ok: false,
        status: None,
        version: None,
        server_id: None,
        db_engine: None,
        schema_version: None,
        uptime_seconds: None,
        latency_ms: None,
        error: None,
    };
    let Ok(bind) = raw.parse::<SocketAddr>() else {
        report.error = Some("HZ_BIND is not host:port".to_owned());
        return report;
    };
    report.url = health_url_from_bind(bind);
    let started = Instant::now();
    match probe_health(&report.url, HEALTH_TIMEOUT) {
        Ok(health) => {
            report.latency_ms = Some(started.elapsed().as_millis().try_into().unwrap_or(u64::MAX));
            if health.service != crate::api::health::SERVICE_NAME {
                report.error = Some(format!(
                    "another program answers there (service `{}`)",
                    health.service
                ));
                return report;
            }
            let status = match health.status {
                crate::api::health::HealthStatus::Ok => "ok",
                crate::api::health::HealthStatus::Degraded => "degraded",
            };
            report.ok = status == "ok";
            report.status = Some(status.to_owned());
            report.version = Some(health.version);
            report.server_id = health.server_id;
            report.db_engine = Some(health.db_engine);
            report.schema_version = health.schema_version;
            report.uptime_seconds = Some(health.uptime_seconds);
        }
        Err(error) => report.error = Some(error),
    }
    report
}

/// What `hz-server manage status --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManageStatus {
    pub program: &'static str,
    /// The version of this program (the files next to the manager).
    pub version: &'static str,
    pub service: ServiceStatusReport,
    /// The environment file used: `--env-file`, else the service's.
    pub env_file: Option<String>,
    /// `production` | `development`; `null` when `HZ_ENV` is invalid.
    pub environment: Option<String>,
    /// The first configuration error (all of them: `config check`).
    pub config_error: Option<Finding>,
    pub health: HealthReport,
    /// The daily log files' folder; `null` when the server logs to stdout.
    pub log_dir: Option<String>,
    /// Today's file in it (UTC date, as the server names it).
    pub today_log: Option<String>,
    pub config_history_dir: String,
    pub warnings: Vec<String>,
}

pub fn manage_status(args: &ManageArgs) -> ManageStatus {
    let service = platform::status_report(&args.name);
    let mut warnings = Vec::new();
    let service_env_file = service
        .command_line
        .as_deref()
        .and_then(|line| {
            platform::argument_value(&platform::split_command_line(line), "--env-file")
        })
        .map(PathBuf::from);
    if service.installed && service_env_file.is_none() {
        warnings.push(
            "the service's command line names no --env-file (reinstall it with `service install --env-file`)"
                .to_owned(),
        );
    }
    let env_file = args.env_file.clone().or(service_env_file);
    let (vars, home, env) = installation(env_file.as_deref(), &mut warnings);
    let lookup = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let (environment, config_error) = match ServerConfig::from_lookup(lookup) {
        Ok(config) => (Some(config.env.as_str().to_owned()), None),
        Err(error) => (
            HzEnv::parse(lookup("HZ_ENV").as_deref()).map(|e| e.as_str().to_owned()),
            Some(Finding {
                variable: Some(error.key.to_owned()),
                code: "INVALID".to_owned(),
                message: error.reason.to_owned(),
            }),
        ),
    };
    let health = probe(value_of(&vars, "HZ_BIND"));
    if let Some(running) = &health.version
        && running != env!("CARGO_PKG_VERSION")
    {
        warnings.push(format!(
            "the running server is version {running} and this program {}: restart the service to run the new version",
            env!("CARGO_PKG_VERSION")
        ));
    }
    let log_dir = value_of(&vars, LOG_DIR_VAR).map(|dir| {
        let dir = absolute_in(&home, Path::new(&dir));
        std::path::absolute(&dir).unwrap_or(dir)
    });
    let today_log = log_dir.as_ref().map(|dir| {
        dir.join(format!(
            "{LOG_PREFIX}.{}.log",
            Utc::now().date_naive().format("%Y-%m-%d")
        ))
    });
    ManageStatus {
        program: "hz-server",
        version: env!("CARGO_PKG_VERSION"),
        service,
        env_file: env.as_ref().map(|e| e.path.display().to_string()),
        environment,
        config_error,
        health,
        log_dir: log_dir.map(|d| d.display().to_string()),
        today_log: today_log.map(|f| f.display().to_string()),
        config_history_dir: history_for(env.as_ref()).dir().display().to_string(),
        warnings,
    }
}

impl ManageStatus {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{} {}\n{}\n",
            self.program,
            self.version,
            self.service.to_text()
        );
        match &self.env_file {
            Some(path) => out.push_str(&format!(
                "environment file: {path} ({})\n",
                self.environment.as_deref().unwrap_or("invalid HZ_ENV")
            )),
            None => out.push_str("environment file: none (the process environment)\n"),
        }
        if let Some(error) = &self.config_error {
            out.push_str(&format!(
                "configuration: INVALID {}: {} (see `config check`)\n",
                error.variable.as_deref().unwrap_or("-"),
                error.message
            ));
        }
        let h = &self.health;
        if h.status.is_some() {
            out.push_str(&format!(
                "health: {} at {} (version {}, up {} s, {} schema {})\n",
                h.status.as_deref().unwrap_or("-"),
                h.url,
                h.version.as_deref().unwrap_or("-"),
                h.uptime_seconds.unwrap_or(0),
                h.db_engine.as_deref().unwrap_or("-"),
                h.schema_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".to_owned())
            ));
        } else {
            out.push_str(&format!(
                "health: no answer at {} ({})\n",
                if h.url.is_empty() { "-" } else { &h.url },
                h.error.as_deref().unwrap_or("unknown")
            ));
        }
        match (&self.log_dir, &self.today_log) {
            (Some(dir), Some(today)) => {
                out.push_str(&format!("logs: {dir} (today: {today})\n"));
            }
            _ => out.push_str("logs: standard output (HZ_LOG_DIR is not set)\n"),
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

pub fn manage_command(args: &ManageArgs) -> Result<CliOutput, CliError> {
    let report = manage_status(args);
    Ok(CliOutput {
        text: if args.json {
            json(&report)?
        } else {
            report.to_text()
        },
        exit_code: 0,
    })
}

// ───────────────────────────── service start / stop / restart / status ─────────────────────────────

/// What `hz-server service start|stop|restart|status --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceControlReport {
    /// `start` | `stop` | `restart` | `status`.
    pub action: &'static str,
    /// The service after the action.
    pub service: ServiceStatusReport,
    /// The configuration snapshot recorded before a start (`start`,
    /// `restart` only).
    pub snapshot: Option<SnapshotReport>,
    /// Problems granting the service its files again before a start (the
    /// start went ahead).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl ServiceControlReport {
    pub fn to_text(&self) -> String {
        let mut out = self.service.to_text();
        if let Some(snapshot) = &self.snapshot {
            match &snapshot.history.id {
                Some(id) => out.push_str(&format!(
                    "\nconfiguration snapshot {} recorded",
                    &id[..7.min(id.len())]
                )),
                None if snapshot.history.warning.is_none() => {
                    out.push_str("\nconfiguration unchanged since the last snapshot");
                }
                None => {}
            }
            if let Some(warning) = &snapshot.history.warning {
                out.push_str(&format!("\nwarning: {warning}"));
            }
        }
        for warning in &self.warnings {
            out.push_str(&format!("\nwarning: {warning}"));
        }
        out
    }
}

/// Grants the service its files again before a start ([`crate::service::service_files_for`]):
/// a signing key rotated or a database a trial run created after the
/// install is not readable by the service account otherwise, and the start
/// would fail. Problems are returned as warnings; the start goes ahead.
fn grant_service_files(args: &ServiceArgs) -> Vec<String> {
    let Some(env_file) = service_env_file(args) else {
        return vec![format!(
            "the environment file of `{}` is unknown, so its files were not granted again",
            args.name
        )];
    };
    let files = match crate::service::service_files_for(&env_file) {
        Ok(files) => files,
        Err(error) => {
            return vec![format!(
                "the service's files were not granted again: {error}"
            )];
        }
    };
    match platform::grant_files(&args.name, &files) {
        Ok(warnings) => warnings,
        Err(error) => vec![format!(
            "the service's files were not granted again: {error}"
        )],
    }
}

fn service_error(error: ServiceError) -> CliError {
    let exit_code = match error {
        ServiceError::NotUnderServiceManager
        | ServiceError::InvalidName(_)
        | ServiceError::Unsupported => 2,
        _ => 1,
    };
    CliError {
        exit_code,
        message: error.to_string(),
    }
}

/// `error` with the grant warnings of the start it ended (they often explain
/// it: a key file the service could not be granted).
fn with_warnings(mut error: CliError, warnings: &[String]) -> CliError {
    for warning in warnings {
        error.message.push_str(&format!("\nwarning: {warning}"));
    }
    error
}

/// The environment file of the installed service (for the snapshot).
fn service_env_file(args: &ServiceArgs) -> Option<PathBuf> {
    args.env_file.clone().or_else(|| {
        platform::query(&args.name)
            .ok()
            .flatten()
            .and_then(|info| info.argument("--env-file"))
            .map(PathBuf::from)
    })
}

/// `service start|stop|restart|status` (Windows; elsewhere the service
/// manager is missing and every action fails with exit code 2).
pub async fn service_control(args: &ServiceArgs) -> Result<CliOutput, CliError> {
    let mut snapshot_report = None;
    let mut warnings = Vec::new();
    match args.action {
        ServiceAction::Status => {
            let report = platform::status_report(&args.name);
            if !report.supported {
                return Err(service_error(ServiceError::Unsupported));
            }
        }
        ServiceAction::Start => {
            if platform::query(&args.name)
                .map_err(service_error)?
                .is_none()
            {
                return Err(service_error(ServiceError::NotFound(args.name.clone())));
            }
            snapshot_report =
                Some(snapshot(service_env_file(args).as_deref(), "service start").await);
            warnings = grant_service_files(args);
            platform::start(&args.name, START_TIMEOUT)
                .map_err(|error| with_warnings(service_error(error), &warnings))?;
        }
        ServiceAction::Stop => {
            platform::stop(&args.name, stop_timeout()).map_err(service_error)?;
        }
        ServiceAction::Restart => {
            platform::stop(&args.name, stop_timeout()).map_err(service_error)?;
            snapshot_report =
                Some(snapshot(service_env_file(args).as_deref(), "service restart").await);
            warnings = grant_service_files(args);
            platform::start(&args.name, START_TIMEOUT)
                .map_err(|error| with_warnings(service_error(error), &warnings))?;
        }
        ServiceAction::Install | ServiceAction::Uninstall | ServiceAction::Run => {
            return Err(CliError::usage(format!(
                "`service {}` is not a control action",
                args.action.as_str()
            )));
        }
    }
    let report = ServiceControlReport {
        action: args.action.as_str(),
        service: platform::status_report(&args.name),
        snapshot: snapshot_report,
        warnings,
    };
    Ok(CliOutput {
        text: if args.json {
            json(&report)?
        } else {
            report.to_text()
        },
        exit_code: 0,
    })
}

// ───────────────────────────── seal status ─────────────────────────────

/// The server's own signing key file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealSigningKey {
    pub path: String,
    pub exists: bool,
    /// Users other than Administrators, SYSTEM and the service can read it
    /// (a production service refuses to start then).
    pub readable_by_others: bool,
    /// Its fingerprint once the keys loaded.
    pub fingerprint: Option<String>,
}

/// One of the representative's public keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealPublicKey {
    pub path: String,
    pub exists: bool,
    /// Primary key fingerprint (uppercase hex) once the keys loaded.
    pub fingerprint: Option<String>,
    /// RFC 3339 UTC; `null` when it never expires (or did not load).
    pub expires_at: Option<String>,
    /// It expires within `hz_seal::EXPIRY_WARNING_DAYS` days.
    pub expires_soon: bool,
}

/// What `hz-server seal status --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealStatus {
    pub env_file: Option<String>,
    pub environment: Option<String>,
    /// `HZ_SEAL_SIGNING_KEY` or `HZ_SEAL_PUBLIC_KEYS` is set.
    pub configured: bool,
    /// The keys load as a starting server loads them (and, in production,
    /// the signing key file is private).
    pub ok: bool,
    pub signing_key: Option<SealSigningKey>,
    pub public_keys: Vec<SealPublicKey>,
    /// Why the keys do not load (an expired or revoked key, a missing file).
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

pub fn seal_status(args: &ManageArgs) -> SealStatus {
    let mut warnings = Vec::new();
    let (vars, home, env) = installation(args.env_file.as_deref(), &mut warnings);
    let lookup = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let environment = HzEnv::parse(lookup("HZ_ENV").as_deref());
    let production = environment.is_some_and(HzEnv::is_production);
    let (signing, public) = seal_key_paths(lookup);
    let signing = signing.map(|p| absolute_in(&home, &p));
    let public: Vec<PathBuf> = public.iter().map(|p| absolute_in(&home, p)).collect();
    let configured = signing.is_some() || !public.is_empty();
    let mut status = SealStatus {
        env_file: env.as_ref().map(|e| e.path.display().to_string()),
        environment: environment.map(|e| e.as_str().to_owned()),
        configured,
        ok: false,
        signing_key: signing.as_ref().map(|path| SealSigningKey {
            path: path.display().to_string(),
            exists: path.is_file(),
            readable_by_others: hz_platform::private_fs::broad_access(path)
                .is_ok_and(|access| access.read),
            fingerprint: None,
        }),
        public_keys: public
            .iter()
            .map(|path| SealPublicKey {
                path: path.display().to_string(),
                exists: path.is_file(),
                fingerprint: None,
                expires_at: None,
                expires_soon: false,
            })
            .collect(),
        error: None,
        warnings,
    };
    if !configured {
        status.error = Some(if production {
            "no seal keys are configured: a production server refuses to start".to_owned()
        } else {
            "no seal keys are configured: origin records are stored as NO_KEY".to_owned()
        });
        return status;
    }
    let (Some(signing), false) = (&signing, public.is_empty()) else {
        status.error =
            Some("HZ_SEAL_SIGNING_KEY and HZ_SEAL_PUBLIC_KEYS must be set together".to_owned());
        return status;
    };
    let now = SystemTime::now();
    match OriginSeal::load(signing, &public, now) {
        Ok(seal) => {
            if let Some(key) = &mut status.signing_key {
                key.fingerprint = Some(seal.signer_fingerprint().to_owned());
            }
            let recipients: Vec<_> = seal.keys().recipients().collect();
            if recipients.len() == status.public_keys.len() {
                for (shown, recipient) in status.public_keys.iter_mut().zip(recipients) {
                    shown.fingerprint = Some(recipient.fingerprint.clone());
                    shown.expires_at = recipient.expires_at.map(rfc3339);
                    shown.expires_soon = recipient.expires_within(now);
                    if recipient.is_expired(now) {
                        status.warnings.push(format!(
                            "the representative's key {} has expired: origins are still sealed to it, but make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS now",
                            recipient.fingerprint
                        ));
                    } else if shown.expires_soon {
                        status.warnings.push(format!(
                            "the representative's key {} expires soon: make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS",
                            recipient.fingerprint
                        ));
                    }
                }
            }
            status.ok = true;
        }
        Err(error) => status.error = Some(error.to_string()),
    }
    if status
        .signing_key
        .as_ref()
        .is_some_and(|key| key.readable_by_others)
    {
        status.warnings.push(
            "other users can read the signing key file; restrict it to Administrators, SYSTEM and the service".to_owned(),
        );
        if production {
            status.ok = false;
        }
    }
    status
}

impl SealStatus {
    pub fn to_text(&self) -> String {
        let mut out = format!("seal keys: {}\n", if self.ok { "ok" } else { "NOT OK" });
        if let Some(key) = &self.signing_key {
            out.push_str(&format!(
                "signing key: {} ({}{})\n",
                key.path,
                key.fingerprint.as_deref().unwrap_or(if key.exists {
                    "not loaded"
                } else {
                    "missing"
                }),
                if key.readable_by_others {
                    ", readable by other users"
                } else {
                    ""
                }
            ));
        }
        for key in &self.public_keys {
            out.push_str(&format!(
                "sealed to:   {} ({}, expires {}{})\n",
                key.path,
                key.fingerprint.as_deref().unwrap_or(if key.exists {
                    "not loaded"
                } else {
                    "missing"
                }),
                key.expires_at.as_deref().unwrap_or("never"),
                if key.expires_soon { ", soon" } else { "" }
            ));
        }
        if let Some(error) = &self.error {
            out.push_str(&format!("error: {error}\n"));
        }
        for warning in &self.warnings {
            out.push_str(&format!("warning: {warning}\n"));
        }
        out.trim_end().to_owned()
    }
}

pub fn seal_command(args: &ManageArgs) -> Result<CliOutput, CliError> {
    let report = seal_status(args);
    Ok(CliOutput {
        text: if args.json {
            json(&report)?
        } else {
            report.to_text()
        },
        exit_code: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn argument_parsing() {
        let parsed = parse_manage_args(&args(&["status", "--json", "--name", "kr-1"])).unwrap();
        assert_eq!(
            parsed,
            ManageArgs {
                name: "kr-1".into(),
                env_file: None,
                json: true
            }
        );
        let parsed = parse_seal_args(&args(&["status", "--env-file=a.env"])).unwrap();
        assert_eq!(parsed.env_file, Some(PathBuf::from("a.env")));
        assert_eq!(parsed.name, "hz-server");
        for bad in [
            &[][..],
            &["start"],
            &["status", "extra"],
            &["status", "--name", "bad name"],
            &["status", "--env-file"],
            &["status", "--json=yes"],
        ] {
            assert!(parse_manage_args(&args(bad)).is_err(), "{bad:?}");
        }
        assert!(parse_seal_args(&args(&["status", "--name", "x"])).is_err());
    }

    #[test]
    fn manage_status_reports_a_stopped_installation_without_failing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hz-server.env");
        // A port nothing listens on (bound and released).
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(
            &path,
            format!("HZ_ENV=production\nHZ_BIND=127.0.0.1:{port}\nHZ_SESSION_SECRET=0123456789abcdef0123456789abcdef-x\n"),
        )
        .unwrap();
        let status = manage_status(&ManageArgs {
            name: "hz-test-no-such-service-46".into(),
            env_file: Some(path.clone()),
            json: true,
        });
        assert!(!status.service.installed);
        assert_eq!(status.environment.as_deref(), Some("production"));
        assert_eq!(
            status
                .config_error
                .as_ref()
                .and_then(|e| e.variable.as_deref()),
            Some("HZ_MIGRATION_CODE_PEPPER")
        );
        assert!(!status.health.ok);
        assert!(status.health.error.is_some());
        assert_eq!(
            status.health.url,
            format!("http://127.0.0.1:{port}/api/v1/health")
        );
        // A service logs to `logs` next to its environment file.
        let log_dir = status.log_dir.clone().unwrap();
        assert!(log_dir.ends_with("logs"), "{log_dir}");
        assert!(status.today_log.as_deref().unwrap().contains("hz-server."));
        assert!(status.config_history_dir.contains("config-history"));
        let printed = serde_json::to_string(&status).unwrap() + &status.to_text();
        assert!(
            !printed.contains("0123456789abcdef0123456789abcdef-x"),
            "{printed}"
        );
    }

    #[test]
    fn seal_status_without_keys_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hz-server.env");
        std::fs::write(&path, "HZ_ENV=development\n").unwrap();
        let status = seal_status(&ManageArgs {
            name: "hz-server".into(),
            env_file: Some(path.clone()),
            json: false,
        });
        assert!(!status.configured && !status.ok);
        assert!(status.error.as_deref().unwrap().contains("NO_KEY"));

        std::fs::write(
            &path,
            "HZ_ENV=production\nHZ_SEAL_SIGNING_KEY=keys/s.asc\nHZ_SEAL_PUBLIC_KEYS=keys/a.asc;keys/b.asc\n",
        )
        .unwrap();
        let status = seal_status(&ManageArgs {
            name: "hz-server".into(),
            env_file: Some(path),
            json: false,
        });
        assert!(status.configured && !status.ok);
        let signing = status.signing_key.as_ref().unwrap();
        assert!(!signing.exists && signing.fingerprint.is_none());
        assert_eq!(status.public_keys.len(), 2);
        assert!(status.error.is_some());
        assert!(status.to_text().contains("missing"));
    }

    #[test]
    fn stop_waits_longer_than_the_drain() {
        let t = ShutdownTimings::default();
        assert!(stop_timeout() > t.drain * 2 + t.cancel_grace + t.pool_close);
    }
}
