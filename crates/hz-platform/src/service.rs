//! The Windows service host.
//!
//! [`install`] registers `<executable> <arguments>` with the Service Control
//! Manager:
//!
//! - automatic, delayed start (after the network is up);
//! - it runs as its own *virtual account* `NT SERVICE\<name>`: no password,
//!   no rights beyond the files it is granted, never LocalSystem;
//! - restart after 10 s, 30 s and 60 s when it fails or exits with an error
//!   (the failure count resets after a day);
//! - the account gets read access to the service folder, read access to the
//!   secret files that no one else but SYSTEM and Administrators keeps
//!   ([`ServiceFiles`]), and write access to its data and log directories.
//!
//! [`run`] is what the registered command line calls: it connects to the
//! Service Control Manager, reports the service as running, hands a
//! [`StopSignal`] to the body and reports the body's exit code when it
//! returns. A stop request, or the system preshutdown notification (which
//! gives the service time to drain), fires the signal.
//!
//! [`query`], [`start`], [`stop`] and [`restart`] are the controls the
//! server manager app and the `service start|stop|restart|status` commands
//! use; [`status_report`] is their machine-readable form.
//!
//! Other platforms compile the same API and get [`ServiceError::Unsupported`].

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::watch;

/// The exit code reported for a body that panicked.
pub const PANIC_EXIT_CODE: u32 = 101;

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("Windows services are only available on Windows")]
    Unsupported,
    #[error(
        "this command is run by the Windows service manager; install the service with `service install` and start it with `Start-Service <name>`"
    )]
    NotUnderServiceManager,
    #[error("a service named `{0}` already exists (run `service uninstall` first)")]
    AlreadyExists(String),
    #[error("no service named `{0}` is installed")]
    NotFound(String),
    #[error(
        "the service `{0}` is marked for deletion; close the Services console (services.msc) and try again"
    )]
    MarkedForDeletion(String),
    #[error("access denied: run this from an elevated (Run as administrator) prompt")]
    AccessDenied,
    #[error("invalid service name `{0}` (1-64 characters of [A-Za-z0-9._-])")]
    InvalidName(String),
    #[error("the service `{name}` did not stop within {} s", timeout.as_secs())]
    StopTimeout { name: String, timeout: Duration },
    #[error("the service `{name}` did not start within {} s", timeout.as_secs())]
    StartTimeout { name: String, timeout: Duration },
    #[error(
        "the service `{name}` stopped while starting ({exit}); its log file says why (see `manage status` for the folder)"
    )]
    StartFailed { name: String, exit: String },
    #[error(
        "the service `{0}` is disabled; enable it in the Services console (services.msc) first"
    )]
    Disabled(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{context}: {message}")]
    Api { context: String, message: String },
}

/// Service names: 1-64 characters of `[A-Za-z0-9._-]` (also the virtual
/// account name, so nothing that needs quoting).
pub fn is_valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The virtual account a service installed by [`install`] runs as.
pub fn virtual_account(name: &str) -> String {
    format!(r"NT SERVICE\{name}")
}

/// What [`install`] registers.
#[derive(Debug, Clone)]
pub struct InstallSpec {
    pub name: String,
    pub display_name: String,
    pub description: String,
    /// Absolute path of the program.
    pub executable: PathBuf,
    /// Arguments of the registered command line.
    pub arguments: Vec<OsString>,
}

/// The files the service account is granted access to (absolute paths).
#[derive(Debug, Clone, Default)]
pub struct ServiceFiles {
    /// The service folder: read and execute, inherited by everything below
    /// that inherits (secret files and private directories do not).
    pub home: PathBuf,
    /// Readable only by Administrators and SYSTEM (full control) and the
    /// service (read): their DACL is replaced.
    pub secret_files: Vec<PathBuf>,
    /// The service may read these; other entries are kept.
    pub readable_files: Vec<PathBuf>,
    /// The service may write here. A missing directory is created private
    /// (Administrators and SYSTEM: full control, the service: modify); an
    /// existing one gets the service added to its DACL.
    pub writable_dirs: Vec<PathBuf>,
    /// Files the service writes, granted modify when they already exist: a
    /// file made private does not inherit its directory's entry, so a
    /// database a trial run created before the install would stay closed to
    /// the service. Only these files, never the others in the directory.
    pub writable_files: Vec<PathBuf>,
}

/// Fires when the service manager asks the service to stop.
#[derive(Debug, Clone)]
pub struct StopSignal {
    rx: watch::Receiver<bool>,
}

impl StopSignal {
    /// A signal and the sender that fires it (tests and console mode).
    pub fn new() -> (watch::Sender<bool>, Self) {
        let (tx, rx) = watch::channel(false);
        (tx, Self { rx })
    }

    /// Resolves once a stop was requested (or the sender is gone).
    pub async fn wait(mut self) {
        let _ = self.rx.wait_for(|stop| *stop).await;
    }

    pub fn is_stopping(&self) -> bool {
        *self.rx.borrow()
    }
}

/// Tells the service manager that the service is up. Until the body calls
/// [`ServiceReady::ready`] (once it has read its configuration, migrated and
/// bound its port), the service reports `START_PENDING`, so `service start`
/// waits for it and sees a start that fails; a body that returns without
/// calling it never reported `RUNNING`. A start still pending after five
/// minutes is reported running anyway (the service manager cannot stop a
/// pending service); the body should watch its [`StopSignal`] while it
/// prepares.
pub struct ServiceReady(Option<Box<dyn FnOnce() + Send>>);

impl ServiceReady {
    /// A handle that runs `on_ready` once (tests and console mode).
    pub fn new(on_ready: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(on_ready)))
    }

    /// A handle that does nothing (console mode).
    pub fn none() -> Self {
        Self(None)
    }

    /// Reports the service as running.
    pub fn ready(mut self) {
        if let Some(on_ready) = self.0.take() {
            on_ready();
        }
    }
}

impl std::fmt::Debug for ServiceReady {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ServiceReady")
            .field(&self.0.is_some())
            .finish()
    }
}

/// The work of a service: calls [`ServiceReady::ready`] once it serves, runs
/// until its [`StopSignal`] fires and returns the exit code (`0` for
/// success).
pub type ServiceBody = Box<dyn FnOnce(StopSignal, ServiceReady) -> u32 + Send>;

/// Registers the service and grants it its files; a failed grant removes the
/// service again. Returns warnings for the operator (for example a service
/// folder that ordinary users can modify).
pub fn install(spec: &InstallSpec, files: &ServiceFiles) -> Result<Vec<String>, ServiceError> {
    if !is_valid_name(&spec.name) {
        return Err(ServiceError::InvalidName(spec.name.clone()));
    }
    imp::install(spec, files)
}

/// Grants an installed service its files again, as [`install`] did: for a
/// key or database file made after the install (a rotated signing key, a
/// database a trial run created), whose private DACL the service account is
/// not in. Returns warnings for the operator.
pub fn grant_files(name: &str, files: &ServiceFiles) -> Result<Vec<String>, ServiceError> {
    if !is_valid_name(name) {
        return Err(ServiceError::InvalidName(name.to_owned()));
    }
    imp::grant_files(name, None, files)
}

/// Stops the service (waiting up to `timeout`) and deletes it.
pub fn uninstall(name: &str, timeout: Duration) -> Result<(), ServiceError> {
    if !is_valid_name(name) {
        return Err(ServiceError::InvalidName(name.to_owned()));
    }
    imp::uninstall(name, timeout)
}

/// Runs `body` as the service `name` and returns when it stopped.
/// `stop_wait_hint` is how long the body may take to stop once signalled.
/// Fails with [`ServiceError::NotUnderServiceManager`] when the process was
/// not started by the service manager.
pub fn run(name: &str, stop_wait_hint: Duration, body: ServiceBody) -> Result<(), ServiceError> {
    if !is_valid_name(name) {
        return Err(ServiceError::InvalidName(name.to_owned()));
    }
    imp::run(name, stop_wait_hint, body)
}

/// Where an installed service is in its life cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceRunState {
    Stopped,
    StartPending,
    StopPending,
    Running,
    ContinuePending,
    PausePending,
    Paused,
}

impl ServiceRunState {
    pub const fn as_str(self) -> &'static str {
        match self {
            ServiceRunState::Stopped => "stopped",
            ServiceRunState::StartPending => "start_pending",
            ServiceRunState::StopPending => "stop_pending",
            ServiceRunState::Running => "running",
            ServiceRunState::ContinuePending => "continue_pending",
            ServiceRunState::PausePending => "pause_pending",
            ServiceRunState::Paused => "paused",
        }
    }
}

/// An installed service as the service manager describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub name: String,
    pub display_name: String,
    pub state: ServiceRunState,
    /// The process of a running service.
    pub process_id: Option<u32>,
    /// The account it runs as (`NT SERVICE\<name>` for ours).
    pub account: Option<String>,
    /// `auto` | `manual` | `disabled` | `boot` | `system`.
    pub start_type: String,
    /// The registered command line (program and arguments).
    pub command_line: String,
    /// The Win32 exit code of the last stop (`0`; `1066` when the service
    /// reported its own code in `service_exit_code`).
    pub exit_code: u32,
    /// The service's own exit code (ours: `1` failed, `2` invalid
    /// configuration, `3` no log folder, `101` panic).
    pub service_exit_code: Option<u32>,
}

impl ServiceInfo {
    /// The registered command line split into program and arguments.
    pub fn arguments(&self) -> Vec<String> {
        split_command_line(&self.command_line)
    }

    /// The value of `flag` (`--env-file`, `--config`) on the registered
    /// command line.
    pub fn argument(&self, flag: &str) -> Option<String> {
        argument_value(&self.arguments(), flag)
    }

    /// The last exit code, for an operator.
    pub fn exit_text(&self) -> String {
        match self.service_exit_code {
            Some(code) => format!("service exit code {code}"),
            None => format!("exit code {}", self.exit_code),
        }
    }
}

/// What `service status` / `manage status` print about one service: never
/// fails, a problem goes into `error`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatusReport {
    pub name: String,
    /// `false` off Windows: there is no service manager to ask.
    pub supported: bool,
    pub installed: bool,
    pub state: Option<ServiceRunState>,
    pub process_id: Option<u32>,
    pub account: Option<String>,
    pub display_name: Option<String>,
    pub start_type: Option<String>,
    pub command_line: Option<String>,
    pub exit_code: Option<u32>,
    pub service_exit_code: Option<u32>,
    /// Why the service manager could not be asked (access denied, ...).
    pub error: Option<String>,
}

impl ServiceStatusReport {
    pub fn from_info(name: &str, info: Option<&ServiceInfo>) -> Self {
        Self {
            name: name.to_owned(),
            supported: true,
            installed: info.is_some(),
            state: info.map(|i| i.state),
            process_id: info.and_then(|i| i.process_id),
            account: info.and_then(|i| i.account.clone()),
            display_name: info.map(|i| i.display_name.clone()),
            start_type: info.map(|i| i.start_type.clone()),
            command_line: info.map(|i| i.command_line.clone()),
            exit_code: info.map(|i| i.exit_code),
            service_exit_code: info.and_then(|i| i.service_exit_code),
            error: None,
        }
    }

    fn failed(name: &str, supported: bool, error: String) -> Self {
        Self {
            name: name.to_owned(),
            supported,
            installed: false,
            state: None,
            process_id: None,
            account: None,
            display_name: None,
            start_type: None,
            command_line: None,
            exit_code: None,
            service_exit_code: None,
            error: Some(error),
        }
    }

    /// One line for an operator.
    pub fn to_text(&self) -> String {
        if !self.supported {
            return format!("service {}: not available on this platform", self.name);
        }
        if let Some(error) = &self.error {
            return format!("service {}: {error}", self.name);
        }
        if !self.installed {
            return format!("service {}: not installed", self.name);
        }
        let mut out = format!(
            "service {}: {}",
            self.name,
            self.state.map(ServiceRunState::as_str).unwrap_or("unknown")
        );
        if let Some(pid) = self.process_id.filter(|pid| *pid != 0) {
            out.push_str(&format!(" (pid {pid})"));
        }
        if let Some(account) = &self.account {
            out.push_str(&format!(", account {account}"));
        }
        if let Some(start) = &self.start_type {
            out.push_str(&format!(", start {start}"));
        }
        if self.state == Some(ServiceRunState::Stopped)
            && let Some(code) = self.service_exit_code
        {
            out.push_str(&format!(", last exit: service exit code {code}"));
        }
        out
    }
}

/// The installed service `name`, or `None` when no such service exists.
pub fn query(name: &str) -> Result<Option<ServiceInfo>, ServiceError> {
    if !is_valid_name(name) {
        return Err(ServiceError::InvalidName(name.to_owned()));
    }
    imp::query(name)
}

/// [`query`] as a report that never fails.
pub fn status_report(name: &str) -> ServiceStatusReport {
    match query(name) {
        Ok(info) => ServiceStatusReport::from_info(name, info.as_ref()),
        Err(ServiceError::Unsupported) => {
            ServiceStatusReport::failed(name, false, ServiceError::Unsupported.to_string())
        }
        Err(error) => ServiceStatusReport::failed(name, true, error.to_string()),
    }
}

/// Starts the service and waits up to `timeout` until it runs. A running
/// service is left alone. A service that stops again while starting fails
/// with [`ServiceError::StartFailed`] (its exit code says why).
pub fn start(name: &str, timeout: Duration) -> Result<ServiceInfo, ServiceError> {
    if !is_valid_name(name) {
        return Err(ServiceError::InvalidName(name.to_owned()));
    }
    imp::start(name, timeout)
}

/// Asks the service to stop and waits up to `timeout` until it has. A
/// stopped service is left alone.
pub fn stop(name: &str, timeout: Duration) -> Result<ServiceInfo, ServiceError> {
    if !is_valid_name(name) {
        return Err(ServiceError::InvalidName(name.to_owned()));
    }
    imp::stop(name, timeout)
}

/// [`stop`], then [`start`].
pub fn restart(
    name: &str,
    stop_timeout: Duration,
    start_timeout: Duration,
) -> Result<ServiceInfo, ServiceError> {
    stop(name, stop_timeout)?;
    start(name, start_timeout)
}

/// Splits a Windows command line the way programs read their arguments
/// (`CommandLineToArgvW` rules): whitespace separates, `"` groups, `2n`
/// backslashes before a `"` are `n` backslashes and a quote that groups,
/// `2n+1` are `n` backslashes and a literal `"`, other backslashes are
/// literal. The service manager stores ours this way.
pub fn split_command_line(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_arg = false;
    let mut quoted = false;
    let mut backslashes = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                backslashes += 1;
                in_arg = true;
            }
            '"' => {
                current.extend(std::iter::repeat_n('\\', backslashes / 2));
                if backslashes % 2 == 1 {
                    current.push('"');
                } else if quoted && chars.peek() == Some(&'"') {
                    // `""` inside quotes is a literal quote.
                    chars.next();
                    current.push('"');
                } else {
                    quoted = !quoted;
                }
                backslashes = 0;
                in_arg = true;
            }
            ' ' | '\t' if !quoted => {
                current.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                if in_arg {
                    args.push(std::mem::take(&mut current));
                    in_arg = false;
                }
            }
            other => {
                current.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                current.push(other);
                in_arg = true;
            }
        }
    }
    current.extend(std::iter::repeat_n('\\', backslashes));
    if in_arg {
        args.push(current);
    }
    args
}

/// The value after `flag` in `args` (`--flag value` or `--flag=value`).
pub fn argument_value(args: &[String], flag: &str) -> Option<String> {
    let prefix = format!("{flag}=");
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().cloned();
        }
        if let Some(value) = arg.strip_prefix(&prefix) {
            return Some(value.to_owned());
        }
    }
    None
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsString;
    use std::path::Path;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows_service::service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
        ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
        ServiceInfo, ServiceSidType, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{
        self, ServiceControlHandlerResult, ServiceStatusHandle,
    };
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::{define_windows_service, service_dispatcher};

    // `ServiceInfo` is windows-service's (what `install` registers); the
    // status of an installed service is our `Installed`.
    use super::ServiceInfo as Installed;
    use super::{
        InstallSpec, PANIC_EXIT_CODE, ServiceBody, ServiceError, ServiceFiles, ServiceReady,
        ServiceRunState, StopSignal, virtual_account,
    };
    use crate::private_fs::broad_access;
    use crate::private_fs::windows::{
        Access, Grant, Sid, create_dir_with_dacl, grant, set_protected_dacl,
    };

    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;
    const ERROR_SERVICE_DISABLED: i32 = 1058;
    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
    const ERROR_SERVICE_CANNOT_ACCEPT_CTRL: i32 = 1061;
    const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;
    const ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: i32 = 1063;
    const ERROR_SERVICE_MARKED_FOR_DELETE: i32 = 1072;
    const ERROR_SERVICE_EXISTS: i32 = 1073;

    /// Restart delays after the first, second and later failures.
    const RESTART_DELAYS: [Duration; 3] = [
        Duration::from_secs(10),
        Duration::from_secs(30),
        Duration::from_secs(60),
    ];
    /// A day without failures resets the failure count.
    const FAILURE_RESET: Duration = Duration::from_secs(24 * 60 * 60);

    fn api_error(name: &str, context: &str, error: windows_service::Error) -> ServiceError {
        if let windows_service::Error::Winapi(io) = &error {
            match io.raw_os_error() {
                Some(ERROR_ACCESS_DENIED) => return ServiceError::AccessDenied,
                Some(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) => {
                    return ServiceError::NotUnderServiceManager;
                }
                Some(ERROR_SERVICE_EXISTS) => return ServiceError::AlreadyExists(name.to_owned()),
                Some(ERROR_SERVICE_DOES_NOT_EXIST) => {
                    return ServiceError::NotFound(name.to_owned());
                }
                Some(ERROR_SERVICE_MARKED_FOR_DELETE) => {
                    return ServiceError::MarkedForDeletion(name.to_owned());
                }
                Some(ERROR_SERVICE_DISABLED) => return ServiceError::Disabled(name.to_owned()),
                _ => {}
            }
        }
        let message = match error {
            windows_service::Error::Winapi(io) => io.to_string(),
            other => other.to_string(),
        };
        ServiceError::Api {
            context: context.to_owned(),
            message,
        }
    }

    fn io_error(context: String) -> impl FnOnce(std::io::Error) -> ServiceError {
        move |source| ServiceError::Io { context, source }
    }

    pub(super) fn install(
        spec: &InstallSpec,
        files: &ServiceFiles,
    ) -> Result<Vec<String>, ServiceError> {
        let name = spec.name.as_str();
        let manager = ServiceManager::local_computer(
            None::<&str>,
            ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
        )
        .map_err(|e| api_error(name, "cannot open the service manager", e))?;
        let info = ServiceInfo {
            name: OsString::from(name),
            display_name: OsString::from(&spec.display_name),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: spec.executable.clone(),
            launch_arguments: spec.arguments.clone(),
            dependencies: Vec::new(),
            account_name: Some(OsString::from(virtual_account(name))),
            account_password: None,
        };
        let service = manager
            .create_service(
                &info,
                ServiceAccess::CHANGE_CONFIG
                    | ServiceAccess::START
                    | ServiceAccess::QUERY_STATUS
                    | ServiceAccess::DELETE,
            )
            .map_err(|e| api_error(name, "cannot create the service", e))?;
        let configured = (|| {
            service
                .set_description(&spec.description)
                .map_err(|e| api_error(name, "cannot set the description", e))?;
            service
                .set_delayed_auto_start(true)
                .map_err(|e| api_error(name, "cannot set delayed start", e))?;
            service
                .set_config_service_sid_info(ServiceSidType::Unrestricted)
                .map_err(|e| api_error(name, "cannot set the service SID type", e))?;
            service
                .update_failure_actions(ServiceFailureActions {
                    reset_period: ServiceFailureResetPeriod::After(FAILURE_RESET),
                    reboot_msg: None,
                    command: None,
                    actions: Some(
                        RESTART_DELAYS
                            .iter()
                            .map(|&delay| ServiceAction {
                                action_type: ServiceActionType::Restart,
                                delay,
                            })
                            .collect(),
                    ),
                })
                .map_err(|e| api_error(name, "cannot set the recovery actions", e))?;
            service
                .set_failure_actions_on_non_crash_failures(true)
                .map_err(|e| api_error(name, "cannot set the recovery actions", e))?;
            grant_files(name, Some(&spec.executable), files)
        })();
        match configured {
            Ok(warnings) => Ok(warnings),
            Err(error) => {
                // Leave nothing half-installed behind.
                let _ = service.delete();
                Err(error)
            }
        }
    }

    pub(super) fn grant_files(
        name: &str,
        executable: Option<&Path>,
        files: &ServiceFiles,
    ) -> Result<Vec<String>, ServiceError> {
        let account = virtual_account(name);
        let service = Sid::lookup(&account)
            .map_err(io_error(format!("cannot resolve the account {account}")))?;
        let admins = Sid::administrators().map_err(io_error("Administrators".into()))?;
        let system = Sid::local_system().map_err(io_error("SYSTEM".into()))?;
        let mut warnings = Vec::new();

        grant(
            &files.home,
            &[Grant {
                sid: &service,
                access: Access::ReadExecute,
                inherit: true,
            }],
        )
        .map_err(io_error(format!(
            "cannot grant {account} read access to {}",
            files.home.display()
        )))?;

        for file in &files.secret_files {
            set_protected_dacl(
                file,
                &[
                    Grant {
                        sid: &admins,
                        access: Access::Full,
                        inherit: false,
                    },
                    Grant {
                        sid: &system,
                        access: Access::Full,
                        inherit: false,
                    },
                    Grant {
                        sid: &service,
                        access: Access::Read,
                        inherit: false,
                    },
                ],
            )
            .map_err(io_error(format!("cannot restrict {}", file.display())))?;
        }

        for file in &files.readable_files {
            grant(
                file,
                &[Grant {
                    sid: &service,
                    access: Access::Read,
                    inherit: false,
                }],
            )
            .map_err(io_error(format!(
                "cannot grant {account} read access to {}",
                file.display()
            )))?;
        }

        for dir in &files.writable_dirs {
            if dir.is_dir() {
                grant(
                    dir,
                    &[Grant {
                        sid: &service,
                        access: Access::Modify,
                        inherit: true,
                    }],
                )
                .map_err(io_error(format!(
                    "cannot grant {account} write access to {}",
                    dir.display()
                )))?;
                if broad_access(dir).is_ok_and(|a| a.read) {
                    warnings.push(format!(
                        "{} can be read by ordinary users; the database and logs inside it are not private (remove the Users / Authenticated Users / Everyone entries)",
                        dir.display()
                    ));
                }
            } else {
                if let Some(parent) = dir.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(io_error(format!("cannot create {}", parent.display())))?;
                }
                create_dir_with_dacl(
                    dir,
                    &[
                        Grant {
                            sid: &admins,
                            access: Access::Full,
                            inherit: true,
                        },
                        Grant {
                            sid: &system,
                            access: Access::Full,
                            inherit: true,
                        },
                        Grant {
                            sid: &service,
                            access: Access::Modify,
                            inherit: true,
                        },
                    ],
                )
                .map_err(io_error(format!("cannot create {}", dir.display())))?;
            }
        }

        for file in files.writable_files.iter().filter(|file| file.is_file()) {
            grant(
                file,
                &[Grant {
                    sid: &service,
                    access: Access::Modify,
                    inherit: false,
                }],
            )
            .map_err(io_error(format!(
                "cannot grant {account} write access to {}",
                file.display()
            )))?;
        }

        let mut checked: Vec<&Path> = vec![files.home.as_path()];
        if let Some(program_dir) = executable.and_then(Path::parent)
            && !checked.contains(&program_dir)
        {
            checked.push(program_dir);
        }
        for dir in checked {
            if broad_access(dir).is_ok_and(|a| a.write) {
                warnings.push(format!(
                    "{} can be modified by ordinary users, who could then replace the program or its settings; allow only Administrators to write there",
                    dir.display()
                ));
            }
        }
        Ok(warnings)
    }

    pub(super) fn uninstall(name: &str, timeout: Duration) -> Result<(), ServiceError> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .map_err(|e| api_error(name, "cannot open the service manager", e))?;
        let service = manager
            .open_service(
                name,
                ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
            )
            .map_err(|e| api_error(name, "cannot open the service", e))?;
        let status = service
            .query_status()
            .map_err(|e| api_error(name, "cannot query the service", e))?;
        if status.current_state != ServiceState::Stopped {
            if let Err(error) = service.stop() {
                let not_active = matches!(
                    &error,
                    windows_service::Error::Winapi(io)
                        if io.raw_os_error() == Some(ERROR_SERVICE_NOT_ACTIVE)
                );
                if !not_active {
                    return Err(api_error(name, "cannot stop the service", error));
                }
            }
            let deadline = Instant::now() + timeout;
            loop {
                let state = service
                    .query_status()
                    .map_err(|e| api_error(name, "cannot query the service", e))?
                    .current_state;
                if state == ServiceState::Stopped {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(ServiceError::StopTimeout {
                        name: name.to_owned(),
                        timeout,
                    });
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        service
            .delete()
            .map_err(|e| api_error(name, "cannot delete the service", e))
    }

    fn os_error_is(error: &windows_service::Error, code: i32) -> bool {
        matches!(error, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(code))
    }

    fn run_state(state: ServiceState) -> ServiceRunState {
        match state {
            ServiceState::Stopped => ServiceRunState::Stopped,
            ServiceState::StartPending => ServiceRunState::StartPending,
            ServiceState::StopPending => ServiceRunState::StopPending,
            ServiceState::Running => ServiceRunState::Running,
            ServiceState::ContinuePending => ServiceRunState::ContinuePending,
            ServiceState::PausePending => ServiceRunState::PausePending,
            ServiceState::Paused => ServiceRunState::Paused,
        }
    }

    fn start_type(start: ServiceStartType) -> &'static str {
        match start {
            ServiceStartType::AutoStart => "auto",
            ServiceStartType::OnDemand => "manual",
            ServiceStartType::Disabled => "disabled",
            ServiceStartType::BootStart => "boot",
            ServiceStartType::SystemStart => "system",
        }
    }

    /// Status and configuration of an open service.
    fn describe(
        name: &str,
        service: &windows_service::service::Service,
    ) -> Result<Installed, ServiceError> {
        let status = service
            .query_status()
            .map_err(|e| api_error(name, "cannot query the service", e))?;
        let config = service
            .query_config()
            .map_err(|e| api_error(name, "cannot read the service configuration", e))?;
        let (exit_code, service_exit_code) = match status.exit_code {
            ServiceExitCode::Win32(code) => (code, None),
            // ERROR_SERVICE_SPECIFIC_ERROR.
            ServiceExitCode::ServiceSpecific(code) => (1066, Some(code)),
        };
        Ok(Installed {
            name: name.to_owned(),
            display_name: config.display_name.to_string_lossy().into_owned(),
            state: run_state(status.current_state),
            process_id: status.process_id.filter(|pid| *pid != 0),
            account: config
                .account_name
                .map(|account| account.to_string_lossy().into_owned()),
            start_type: start_type(config.start_type).to_owned(),
            command_line: config.executable_path.to_string_lossy().into_owned(),
            exit_code,
            service_exit_code,
        })
    }

    fn open(
        name: &str,
        access: ServiceAccess,
    ) -> Result<windows_service::service::Service, ServiceError> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .map_err(|e| api_error(name, "cannot open the service manager", e))?;
        manager
            .open_service(name, access)
            .map_err(|e| api_error(name, "cannot open the service", e))
    }

    /// Polls until the service is in `target`, fails on `failure` (when
    /// given), or gives up after `timeout`.
    fn wait_for(
        name: &str,
        service: &windows_service::service::Service,
        target: ServiceState,
        failure: Option<ServiceState>,
        timeout: Duration,
    ) -> Result<Installed, ServiceError> {
        let deadline = Instant::now() + timeout;
        loop {
            let info = describe(name, service)?;
            let state = service
                .query_status()
                .map_err(|e| api_error(name, "cannot query the service", e))?
                .current_state;
            if state == target {
                return Ok(info);
            }
            if failure == Some(state) {
                return Err(ServiceError::StartFailed {
                    name: name.to_owned(),
                    exit: info.exit_text(),
                });
            }
            if Instant::now() >= deadline {
                return Err(if target == ServiceState::Running {
                    ServiceError::StartTimeout {
                        name: name.to_owned(),
                        timeout,
                    }
                } else {
                    ServiceError::StopTimeout {
                        name: name.to_owned(),
                        timeout,
                    }
                });
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    pub(super) fn query(name: &str) -> Result<Option<Installed>, ServiceError> {
        match open(
            name,
            ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG,
        ) {
            Ok(service) => describe(name, &service).map(Some),
            Err(ServiceError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn start(name: &str, timeout: Duration) -> Result<Installed, ServiceError> {
        let service = open(
            name,
            ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG | ServiceAccess::START,
        )?;
        let state = service
            .query_status()
            .map_err(|e| api_error(name, "cannot query the service", e))?
            .current_state;
        match state {
            ServiceState::Running => return describe(name, &service),
            // Still stopping from an earlier request: let it finish first.
            ServiceState::StopPending => {
                wait_for(name, &service, ServiceState::Stopped, None, timeout)?;
            }
            _ => {}
        }
        if state != ServiceState::StartPending
            && let Err(error) = service.start::<&std::ffi::OsStr>(&[])
            && !os_error_is(&error, ERROR_SERVICE_ALREADY_RUNNING)
        {
            return Err(api_error(name, "cannot start the service", error));
        }
        wait_for(
            name,
            &service,
            ServiceState::Running,
            Some(ServiceState::Stopped),
            timeout,
        )
    }

    pub(super) fn stop(name: &str, timeout: Duration) -> Result<Installed, ServiceError> {
        let service = open(
            name,
            ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG | ServiceAccess::STOP,
        )?;
        let state = service
            .query_status()
            .map_err(|e| api_error(name, "cannot query the service", e))?
            .current_state;
        if state == ServiceState::Stopped {
            return describe(name, &service);
        }
        if state != ServiceState::StopPending
            && let Err(error) = service.stop()
            && !os_error_is(&error, ERROR_SERVICE_NOT_ACTIVE)
            // Still starting: the stop request is refused until it runs.
            && !os_error_is(&error, ERROR_SERVICE_CANNOT_ACCEPT_CTRL)
        {
            return Err(api_error(name, "cannot stop the service", error));
        }
        // A service that refused the control while starting is asked again
        // once it runs.
        let deadline = Instant::now() + timeout;
        loop {
            let state = service
                .query_status()
                .map_err(|e| api_error(name, "cannot query the service", e))?
                .current_state;
            match state {
                ServiceState::Stopped => return describe(name, &service),
                ServiceState::Running => {
                    if let Err(error) = service.stop()
                        && !os_error_is(&error, ERROR_SERVICE_NOT_ACTIVE)
                        && !os_error_is(&error, ERROR_SERVICE_CANNOT_ACCEPT_CTRL)
                    {
                        return Err(api_error(name, "cannot stop the service", error));
                    }
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return Err(ServiceError::StopTimeout {
                    name: name.to_owned(),
                    timeout,
                });
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// How long the service manager is told a start step may take, and how
    /// often the start checkpoint moves.
    const START_WAIT_HINT: Duration = Duration::from_secs(30);
    const START_BEAT: Duration = Duration::from_secs(5);
    /// A start still pending after this long is reported running anyway, so
    /// that it can be stopped.
    const START_PENDING_LIMIT: Duration = Duration::from_secs(5 * 60);

    /// What `run` hands to the service main function (which the dispatcher
    /// calls on its own thread with no way to pass state).
    struct Pending {
        name: String,
        stop_wait_hint: Duration,
        body: ServiceBody,
    }

    static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

    define_windows_service!(ffi_service_main, service_main);

    pub(super) fn run(
        name: &str,
        stop_wait_hint: Duration,
        body: ServiceBody,
    ) -> Result<(), ServiceError> {
        *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = Some(Pending {
            name: name.to_owned(),
            stop_wait_hint,
            body,
        });
        let result = service_dispatcher::start(name, ffi_service_main)
            .map_err(|e| api_error(name, "cannot start the service dispatcher", e));
        // Not started by the service manager: drop the unused body.
        PENDING.lock().unwrap_or_else(|p| p.into_inner()).take();
        result
    }

    fn status(
        state: ServiceState,
        accept: ServiceControlAccept,
        exit_code: ServiceExitCode,
        checkpoint: u32,
        wait_hint: Duration,
    ) -> ServiceStatus {
        ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code,
            checkpoint,
            wait_hint,
            process_id: None,
        }
    }

    fn service_main(_arguments: Vec<OsString>) {
        let Some(pending) = PENDING.lock().unwrap_or_else(|p| p.into_inner()).take() else {
            return;
        };
        let (tx, signal) = StopSignal::new();
        let tx = Arc::new(tx);
        let handle_cell: Arc<OnceLock<ServiceStatusHandle>> = Arc::new(OnceLock::new());
        let handler = {
            let tx = Arc::clone(&tx);
            let handle_cell = Arc::clone(&handle_cell);
            let wait_hint = pending.stop_wait_hint;
            move |control| match control {
                ServiceControl::Stop | ServiceControl::Preshutdown | ServiceControl::Shutdown => {
                    if let Some(handle) = handle_cell.get() {
                        let _ = handle.set_service_status(status(
                            ServiceState::StopPending,
                            ServiceControlAccept::empty(),
                            ServiceExitCode::NO_ERROR,
                            1,
                            wait_hint,
                        ));
                    }
                    let _ = tx.send(true);
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                _ => ServiceControlHandlerResult::NotImplemented,
            }
        };
        let Ok(handle) = service_control_handler::register(&pending.name, handler) else {
            return;
        };
        let _ = handle_cell.set(handle);
        // START_PENDING until the body says it serves, with a checkpoint
        // that moves while it reads its configuration, migrates and binds.
        // `started` is set (under its lock) by the ready call and when the
        // body ends, so the beat never reports START_PENDING after either.
        let started = Arc::new(Mutex::new(false));
        let _ = handle.set_service_status(status(
            ServiceState::StartPending,
            ServiceControlAccept::empty(),
            ServiceExitCode::NO_ERROR,
            1,
            START_WAIT_HINT,
        ));
        let beat = {
            let started = Arc::clone(&started);
            std::thread::spawn(move || {
                let begun = Instant::now();
                let mut checkpoint = 1;
                loop {
                    // Woken early when the body ends.
                    std::thread::park_timeout(START_BEAT);
                    let mut done = started.lock().unwrap_or_else(|p| p.into_inner());
                    if *done {
                        return;
                    }
                    if begun.elapsed() >= START_PENDING_LIMIT {
                        // Still starting after this long (a migration waiting
                        // on a lock): the service manager refuses to stop a
                        // START_PENDING service, so it is reported running,
                        // and a stop reaches the body's StopSignal.
                        *done = true;
                        let _ = handle.set_service_status(status(
                            ServiceState::Running,
                            ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN,
                            ServiceExitCode::NO_ERROR,
                            0,
                            Duration::ZERO,
                        ));
                        return;
                    }
                    checkpoint += 1;
                    let _ = handle.set_service_status(status(
                        ServiceState::StartPending,
                        ServiceControlAccept::empty(),
                        ServiceExitCode::NO_ERROR,
                        checkpoint,
                        START_WAIT_HINT,
                    ));
                }
            })
        };
        let ready = {
            let started = Arc::clone(&started);
            ServiceReady::new(move || {
                let mut done = started.lock().unwrap_or_else(|p| p.into_inner());
                if !*done {
                    *done = true;
                    let _ = handle.set_service_status(status(
                        ServiceState::Running,
                        ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN,
                        ServiceExitCode::NO_ERROR,
                        0,
                        Duration::ZERO,
                    ));
                }
            })
        };
        let body = pending.body;
        let code =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || body(signal, ready)))
                .unwrap_or(PANIC_EXIT_CODE);
        *started.lock().unwrap_or_else(|p| p.into_inner()) = true;
        beat.thread().unpark();
        let _ = beat.join();
        let exit_code = if code == 0 {
            ServiceExitCode::NO_ERROR
        } else {
            ServiceExitCode::ServiceSpecific(code)
        };
        let _ = handle.set_service_status(status(
            ServiceState::Stopped,
            ServiceControlAccept::empty(),
            exit_code,
            0,
            Duration::ZERO,
        ));
        // The handler may still be called until the status above is
        // processed; keep its sender alive until here.
        drop(tx);
    }
}

#[cfg(not(windows))]
mod imp {
    use std::time::Duration;

    use super::{InstallSpec, ServiceBody, ServiceError, ServiceFiles, ServiceInfo};

    pub(super) fn query(_name: &str) -> Result<Option<ServiceInfo>, ServiceError> {
        Err(ServiceError::Unsupported)
    }

    pub(super) fn start(_name: &str, _timeout: Duration) -> Result<ServiceInfo, ServiceError> {
        Err(ServiceError::Unsupported)
    }

    pub(super) fn stop(_name: &str, _timeout: Duration) -> Result<ServiceInfo, ServiceError> {
        Err(ServiceError::Unsupported)
    }

    pub(super) fn install(
        _spec: &InstallSpec,
        _files: &ServiceFiles,
    ) -> Result<Vec<String>, ServiceError> {
        Err(ServiceError::Unsupported)
    }

    pub(super) fn uninstall(_name: &str, _timeout: Duration) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported)
    }

    pub(super) fn grant_files(
        _name: &str,
        _executable: Option<&std::path::Path>,
        _files: &ServiceFiles,
    ) -> Result<Vec<String>, ServiceError> {
        Err(ServiceError::Unsupported)
    }

    pub(super) fn run(
        _name: &str,
        _stop_wait_hint: Duration,
        _body: ServiceBody,
    ) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_accounts() {
        assert!(is_valid_name("hz-server"));
        assert!(is_valid_name("hz_indexer.kr-1"));
        for bad in ["", "a b", r"a\b", "a/b", "한글", &"x".repeat(65)] {
            assert!(!is_valid_name(bad), "{bad:?}");
        }
        assert_eq!(virtual_account("hz-server"), r"NT SERVICE\hz-server");
        let spec = InstallSpec {
            name: "bad name".into(),
            display_name: String::new(),
            description: String::new(),
            executable: PathBuf::new(),
            arguments: Vec::new(),
        };
        assert!(matches!(
            install(&spec, &ServiceFiles::default()),
            Err(ServiceError::InvalidName(_))
        ));
    }

    #[test]
    fn command_lines_split_like_windows_programs_read_them() {
        let line = r#""C:\Program Files\46Hz\hz-server.exe" service run --name hz-server --env-file "C:\46 Hz\hz-server.env""#;
        let args = split_command_line(line);
        assert_eq!(
            args,
            [
                r"C:\Program Files\46Hz\hz-server.exe",
                "service",
                "run",
                "--name",
                "hz-server",
                "--env-file",
                r"C:\46 Hz\hz-server.env",
            ]
        );
        assert_eq!(
            argument_value(&args, "--env-file").as_deref(),
            Some(r"C:\46 Hz\hz-server.env")
        );
        assert_eq!(argument_value(&args, "--config"), None);
        let inline =
            split_command_line(r"hz-indexer.exe --config=C:\46Hz\indexer.toml service run");
        assert_eq!(
            argument_value(&inline, "--config").as_deref(),
            Some(r"C:\46Hz\indexer.toml")
        );
        // Backslash and quote rules.
        assert_eq!(split_command_line(r#"a\\"b c" d"#), [r"a\b c", "d"]);
        assert_eq!(split_command_line(r#"a\"b"#), [r#"a"b"#]);
        assert_eq!(split_command_line(r"C:\dir\ x"), [r"C:\dir\", "x"]);
        assert_eq!(split_command_line(r#""a""b""#), [r#"a"b"#]);
        assert_eq!(split_command_line("  "), Vec::<String>::new());
        assert_eq!(split_command_line(r#""""#), [""]);
    }

    #[test]
    fn reports_say_what_they_know() {
        let info = ServiceInfo {
            name: "hz-server".into(),
            display_name: "46Hz server (hz-server)".into(),
            state: ServiceRunState::Stopped,
            process_id: None,
            account: Some(r"NT SERVICE\hz-server".into()),
            start_type: "auto".into(),
            command_line: r#""C:\46Hz\hz-server.exe" service run --name hz-server --env-file C:\46Hz\hz-server.env"#.into(),
            exit_code: 1066,
            service_exit_code: Some(2),
        };
        assert_eq!(
            info.argument("--env-file").as_deref(),
            Some(r"C:\46Hz\hz-server.env")
        );
        assert_eq!(info.exit_text(), "service exit code 2");
        let report = ServiceStatusReport::from_info("hz-server", Some(&info));
        assert!(report.installed && report.supported);
        let text = report.to_text();
        assert!(text.starts_with("service hz-server: stopped"), "{text}");
        assert!(text.contains("service exit code 2"), "{text}");
        let missing = ServiceStatusReport::from_info("hz-server", None);
        assert_eq!(missing.to_text(), "service hz-server: not installed");
        assert_eq!(ServiceRunState::StartPending.as_str(), "start_pending");
        assert!(matches!(
            query("bad name"),
            Err(ServiceError::InvalidName(_))
        ));
        assert!(matches!(
            start("bad name", Duration::from_secs(1)),
            Err(ServiceError::InvalidName(_))
        ));
    }

    /// No service by that name: `None`, not an error.
    #[cfg(windows)]
    #[test]
    fn a_missing_service_is_not_installed() {
        let report = status_report("hz-test-no-such-service-46");
        assert!(report.supported);
        assert!(!report.installed, "{report:?}");
        assert_eq!(report.error, None);
    }

    #[test]
    fn stop_signal_fires_once_sent() {
        let (tx, signal) = StopSignal::new();
        assert!(!signal.is_stopping());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        tx.send(true).unwrap();
        assert!(signal.is_stopping());
        runtime.block_on(signal.wait());
    }

    /// Run from a console (not by the service manager), the dispatcher
    /// refuses with a clear error instead of hanging.
    #[test]
    fn service_ready_runs_its_callback_once_when_ready() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ready = {
            let calls = std::sync::Arc::clone(&calls);
            ServiceReady::new(move || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        assert!(format!("{ready:?}").contains("true"));
        ready.ready();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Dropped without a ready call: nothing runs.
        drop(ServiceReady::new(|| panic!("never ready")));
        ServiceReady::none().ready();
    }

    #[cfg(windows)]
    #[test]
    fn run_outside_the_service_manager_fails_fast() {
        let result = run(
            "hz-test-not-a-service",
            Duration::from_secs(1),
            Box::new(|_, _| 0),
        );
        assert!(
            matches!(result, Err(ServiceError::NotUnderServiceManager)),
            "{result:?}"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn other_platforms_are_unsupported() {
        assert!(matches!(
            run("hz-server", Duration::from_secs(1), Box::new(|_, _| 0)),
            Err(ServiceError::Unsupported)
        ));
        assert!(matches!(
            uninstall("hz-server", Duration::from_secs(1)),
            Err(ServiceError::Unsupported)
        ));
    }
}
