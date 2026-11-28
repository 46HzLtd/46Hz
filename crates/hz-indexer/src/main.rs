//! `hz-indexer` binary.
//!
//! ```text
//! hz-indexer [--config <path>] [serve]     run the indexer (default)
//! hz-indexer [--config <path>] check-config
//! hz-indexer keygen <out.pk8>              new Ed25519 key; prints the public key
//! hz-indexer [--config <path>] service install [--name <name>]   Windows service
//! hz-indexer service uninstall [--name <name>]
//! hz-indexer --config <path> service run [--name <name>]        (called by the service manager)
//! hz-indexer service start|stop|restart|status [--name <name>] [--json]
//! hz-indexer [--config <path>] manage status [--name <name>] [--json]
//! hz-indexer [--config <path>] config check|write|history|diff|restore|snapshot … [--json]
//! ```

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use hz_indexer::config::{IndexerConfig, LoadedConfig, process_env};
use hz_indexer::manage::{self, ConfigCommand, ConfigFile, ControlAction};
use hz_indexer::servers::load_servers_file;
use hz_indexer::signing::{
    SigningKey, enclosing_git_work_tree, key_file_exposure, write_new_key_file,
};
use hz_indexer::{Indexer, VERSION};
use hz_platform::log_file::DailyLogFile;
use hz_platform::service::{self, InstallSpec, ServiceError, ServiceReady, StopSignal};

const USAGE: &str = "\
usage:
  hz-indexer [--config <path>] [serve]       run the indexer (default)
  hz-indexer [--config <path>] check-config  validate indexer.toml, servers file and signing key
  hz-indexer keygen <out.pk8>                write a new Ed25519 PKCS#8 key and print its
                                             base64url public key (embed it in the client)
  hz-indexer [--config <path>] service install [--name <name>]
                                             Windows: register a service (default name
                                             hz-indexer) that runs as NT SERVICE\\<name>
                                             with this config; run it elevated
  hz-indexer service uninstall [--name <name>]
                                             Windows: stop and remove that service
  hz-indexer service start|stop|restart|status [--name <name>] [--json]
                                             Windows: control that service (start and
                                             restart record a configuration snapshot)
  hz-indexer [--config <path>] manage status [--name <name>] [--json]
                                             service, health (this machine only),
                                             version, logs and configuration history
  hz-indexer [--config <path>] config check [--json]
                                             check-config as one JSON document (exit 1
                                             when invalid)
  hz-indexer [--config <path>] config write indexer|servers --stdin [--dry-run] [--json]
                                             replace indexer.toml or the servers file
                                             with standard input if the result passes
                                             the check, and record it
  hz-indexer [--config <path>] config history [--limit <n>] | diff <record> |
             restore <record> | snapshot [--json]
                                             the local configuration history
                                             (<config folder>/config-history)
  hz-indexer --help | --version

The config file is --config, else $HZ_INDEXER_CONFIG, else ./indexer.toml.
Every key can be overridden with HZ_INDEXER_<KEY>. Logging: HZ_INDEXER_LOG
(or RUST_LOG, default info), HZ_INDEXER_LOG_FORMAT=json for JSON lines,
log_dir / log_retention_days for daily log files (a service logs to `logs`
next to its config unless log_dir is set).";

/// Default Windows service name.
const DEFAULT_SERVICE_NAME: &str = "hz-indexer";
/// Prefix of the daily log files.
const LOG_PREFIX: &str = "hz-indexer";
/// Log directory of a service whose config sets no `log_dir`, next to the
/// config file.
use hz_indexer::manage::SERVICE_LOG_DIR;
/// How long a stopping service may take: the connection drain plus the
/// longest probe timeout (`probe_timeout_ms` ≤ 60 s) and some slack.
const SERVICE_STOP_WAIT: Duration = Duration::from_secs(80);
/// How long `service uninstall` waits for the service to stop.
const UNINSTALL_STOP_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceAction {
    Install,
    Uninstall,
    Run,
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Serve,
    CheckConfig,
    Keygen(PathBuf),
    Service(ServiceAction),
    /// `service start|stop|restart|status`.
    Control(ControlAction),
    /// `manage status`.
    Manage,
    Config(ConfigCommand),
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
struct Cli {
    config: Option<PathBuf>,
    name: Option<String>,
    command: Command,
    /// One JSON document on stdout (`manage`, `config`, service control).
    json: bool,
}

/// Records `config history` lists by default, and at most.
const DEFAULT_HISTORY_LIMIT: usize = 50;
const MAX_HISTORY_LIMIT: usize = 1000;

fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut config = None;
    let mut name = None;
    let mut json = false;
    let mut stdin = false;
    let mut dry_run = false;
    let mut limit = None;
    let mut positional = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" | "help" => {
                return Ok(Cli {
                    config,
                    name,
                    command: Command::Help,
                    json: false,
                });
            }
            "-V" | "--version" => {
                return Ok(Cli {
                    config,
                    name,
                    command: Command::Version,
                    json: false,
                });
            }
            "--json" => json = true,
            "--stdin" => stdin = true,
            "--dry-run" => dry_run = true,
            "--limit" => {
                let raw = iter.next().ok_or("--limit needs a number")?;
                limit = Some(
                    raw.parse::<usize>()
                        .ok()
                        .filter(|n| (1..=MAX_HISTORY_LIMIT).contains(n))
                        .ok_or_else(|| format!("--limit must be 1 to {MAX_HISTORY_LIMIT}"))?,
                );
            }
            "-c" | "--config" => {
                let path = iter.next().ok_or("--config needs a path")?;
                config = Some(PathBuf::from(path));
            }
            other if other.starts_with("--config=") => {
                config = Some(PathBuf::from(&other["--config=".len()..]));
            }
            "--name" => {
                name = Some(iter.next().ok_or("--name needs a service name")?.clone());
            }
            other if other.starts_with("--name=") => {
                name = Some(other["--name=".len()..].to_owned());
            }
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other => positional.push(other.to_owned()),
        }
    }
    let command = match positional.as_slice() {
        [] => Command::Serve,
        [cmd] if cmd == "serve" => Command::Serve,
        [cmd] if cmd == "check-config" => Command::CheckConfig,
        [cmd, path] if cmd == "keygen" => Command::Keygen(PathBuf::from(path)),
        [cmd] if cmd == "keygen" => return Err("keygen needs an output path".to_owned()),
        [cmd, action] if cmd == "service" => match action.as_str() {
            "install" => Command::Service(ServiceAction::Install),
            "uninstall" => Command::Service(ServiceAction::Uninstall),
            "run" => Command::Service(ServiceAction::Run),
            other => match ControlAction::parse(other) {
                Some(control) => Command::Control(control),
                None => return Err(format!("unknown service command `{other}`")),
            },
        },
        [cmd] if cmd == "service" => {
            return Err(
                "service needs install, uninstall, run, start, stop, restart or status".to_owned(),
            );
        }
        [cmd, sub] if cmd == "manage" && sub == "status" => Command::Manage,
        [cmd, ..] if cmd == "manage" => return Err("manage needs a command: status".to_owned()),
        [cmd, sub] if cmd == "config" && sub == "check" => Command::Config(ConfigCommand::Check),
        [cmd, sub, file] if cmd == "config" && sub == "write" => {
            let file = ConfigFile::parse(file)
                .ok_or_else(|| format!("config write takes indexer or servers, not `{file}`"))?;
            if !stdin {
                return Err(
                    "config write reads the new file from standard input: add --stdin".to_owned(),
                );
            }
            Command::Config(ConfigCommand::Write { file, dry_run })
        }
        [cmd, sub] if cmd == "config" && sub == "history" => {
            Command::Config(ConfigCommand::History {
                limit: limit.unwrap_or(DEFAULT_HISTORY_LIMIT),
            })
        }
        [cmd, sub, record] if cmd == "config" && sub == "diff" => {
            Command::Config(ConfigCommand::Diff {
                record: record.clone(),
            })
        }
        [cmd, sub, record] if cmd == "config" && sub == "restore" => {
            Command::Config(ConfigCommand::Restore {
                record: record.clone(),
            })
        }
        [cmd, sub] if cmd == "config" && sub == "snapshot" => {
            Command::Config(ConfigCommand::Snapshot)
        }
        [cmd, ..] if cmd == "config" => {
            return Err(
                "config needs check, write indexer|servers, history, diff <record>, restore <record> or snapshot"
                    .to_owned(),
            );
        }
        [cmd, ..] => return Err(format!("unexpected arguments starting at `{cmd}`")),
    };
    if let Some(name) = &name {
        if !matches!(
            command,
            Command::Service(_) | Command::Control(_) | Command::Manage
        ) {
            return Err("--name only applies to `service` and `manage` commands".to_owned());
        }
        if !service::is_valid_name(name) {
            return Err(format!(
                "invalid service name `{name}` (1-64 characters of [A-Za-z0-9._-])"
            ));
        }
    }
    if json
        && !matches!(
            command,
            Command::Control(_) | Command::Manage | Command::Config(_)
        )
    {
        return Err(
            "--json applies to `manage`, `config` and service start|stop|restart|status".to_owned(),
        );
    }
    let writes = matches!(command, Command::Config(ConfigCommand::Write { .. }));
    if (stdin || dry_run) && !writes {
        return Err("--stdin and --dry-run belong to `config write`".to_owned());
    }
    if limit.is_some() && !matches!(command, Command::Config(ConfigCommand::History { .. })) {
        return Err("--limit belongs to `config history`".to_owned());
    }
    Ok(Cli {
        config,
        name,
        command,
        json,
    })
}

/// Prints a manager command's output or error with its exit code (errors
/// never on stdout, so `--json` prints one document or nothing).
fn finish(result: Result<manage::ManageOutput, manage::ManageError>) -> ExitCode {
    match result {
        Ok(output) => {
            println!("{}", output.text);
            ExitCode::from(output.exit_code)
        }
        Err(error) => {
            eprintln!("hz-indexer: {}", error.message);
            ExitCode::from(error.exit_code)
        }
    }
}

fn manage_status(explicit: Option<&Path>, name: &str, json: bool) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("hz-indexer: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let report = runtime.block_on(manage::manage_status(explicit, name));
    let text = if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => text,
            Err(err) => {
                eprintln!("hz-indexer: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        report.to_text()
    };
    println!("{text}");
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse_args(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("hz-indexer: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let service_name = cli
        .name
        .clone()
        .unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_owned());
    match cli.command {
        Command::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("hz-indexer {VERSION}");
            ExitCode::SUCCESS
        }
        Command::Keygen(path) => keygen(&path),
        Command::CheckConfig => check_config(cli.config.as_deref()),
        Command::Serve => serve(cli.config.as_deref()),
        Command::Service(ServiceAction::Install) => {
            service_install(cli.config.as_deref(), &service_name)
        }
        Command::Service(ServiceAction::Uninstall) => service_uninstall(&service_name),
        Command::Service(ServiceAction::Run) => service_run(cli.config.as_deref(), &service_name),
        Command::Control(action) => finish(manage::control(
            action,
            &service_name,
            cli.config.as_deref(),
            cli.json,
        )),
        Command::Manage => manage_status(cli.config.as_deref(), &service_name, cli.json),
        Command::Config(command) => {
            let mut stdin = std::io::stdin().lock();
            finish(manage::config_command(
                &command,
                cli.config.as_deref(),
                cli.json,
                &mut stdin,
            ))
        }
    }
}

fn keygen(path: &Path) -> ExitCode {
    match write_new_key_file(path) {
        Ok(generated) => {
            // stdout carries only the public key so scripts can capture it.
            println!("{}", generated.public_key_base64url);
            eprintln!(
                "wrote {} (keep it secret, never commit it)\nkey id: {}\nset signing_key_file (and optionally key_id) in indexer.toml and pin the public key above in the client",
                path.display(),
                generated.key_id
            );
            if let Some(tree) = enclosing_git_work_tree(path) {
                eprintln!(
                    "warning: the key is inside the git work tree {}; move it out of the checkout (e.g. /etc/46hz/) or make sure it is git-ignored before running `git add`",
                    tree.display()
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("hz-indexer keygen: {err}");
            ExitCode::FAILURE
        }
    }
}

fn check_config(explicit: Option<&Path>) -> ExitCode {
    let loaded = match IndexerConfig::load(explicit, &process_env) {
        Ok(loaded) => loaded,
        Err(err) => {
            eprintln!("config: {err}");
            return ExitCode::FAILURE;
        }
    };
    let config = loaded.config;
    match &loaded.source {
        Some(path) => println!("config: ok ({})", path.display()),
        None => println!("config: ok (built-in defaults, no indexer.toml)"),
    }
    println!(
        "bind: {}  probe: every {}s, timeout {}ms, degraded > {}ms, {} concurrent  ttl: {}s",
        config.bind,
        config.probe_interval_seconds,
        config.probe_timeout_ms,
        config.degraded_latency_ms,
        config.max_concurrent_probes,
        config.cache_ttl_seconds
    );
    let mut ok = true;
    match load_servers_file(&config.servers_file) {
        Ok(catalog) => println!(
            "servers: ok ({}): {} servers, {} enabled",
            config.servers_file.display(),
            catalog.len(),
            catalog.enabled().count()
        ),
        Err(err) => {
            eprintln!("servers: {err}");
            ok = false;
        }
    }
    match &config.signing_key_file {
        None => println!("signing: disabled (no signing_key_file)"),
        Some(path) => match SigningKey::load(path, config.key_id.as_deref()) {
            Ok(key) => {
                println!(
                    "signing: ok key_id={} public_key={}",
                    key.key_id(),
                    key.public_key_base64url()
                );
                if let Some(warning) = key_file_exposure(path) {
                    eprintln!("signing: warning: {warning}");
                }
            }
            Err(err) => {
                eprintln!("signing: {err}");
                ok = false;
            }
        },
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Installs the global subscriber: stdout, or `log_file` without colours.
fn init_tracing(log_file: Option<DailyLogFile>) {
    let spec = std::env::var("HZ_INDEXER_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok();
    // Address-logging targets stay off whatever the spec says.
    let filter = hz_indexer::log_filter(spec.as_deref());
    let json = std::env::var("HZ_INDEXER_LOG_FORMAT").is_ok_and(|v| v.eq_ignore_ascii_case("json"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match (log_file, json) {
        (Some(file), true) => builder
            .json()
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .init(),
        (Some(file), false) => builder
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .init(),
        (None, true) => builder.json().init(),
        (None, false) => builder.init(),
    }
}

/// Opens the configured log directory (`fallback` when `log_dir` is unset).
fn open_log_file(
    config: Option<&IndexerConfig>,
    fallback: Option<&Path>,
) -> Result<Option<DailyLogFile>, String> {
    let dir = config
        .and_then(|c| c.log_dir.as_deref())
        .or(fallback)
        .map(Path::to_path_buf);
    let Some(dir) = dir else {
        return Ok(None);
    };
    let retention = config.map_or(hz_indexer::config::DEFAULT_LOG_RETENTION_DAYS as u32, |c| {
        c.log_retention_days
    });
    DailyLogFile::open(&dir, LOG_PREFIX, retention)
        .map(Some)
        .map_err(|e| format!("cannot open the log directory {}: {e}", dir.display()))
}

fn serve(explicit: Option<&Path>) -> ExitCode {
    let loaded = IndexerConfig::load(explicit, &process_env);
    match open_log_file(loaded.as_ref().ok().map(|l| &l.config), None) {
        Ok(log_file) => init_tracing(log_file),
        Err(message) => {
            eprintln!("hz-indexer: {message}");
            return ExitCode::FAILURE;
        }
    }
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(err) => {
            tracing::error!(error = %err, "invalid configuration");
            return ExitCode::FAILURE;
        }
    };
    if run_indexer(loaded, shutdown_signal(), ServiceReady::none()) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Runs the indexer until `stop` resolves; `false` when it failed. `ready`
/// is told once the port is bound (the Windows service reports RUNNING then).
fn run_indexer<F>(loaded: LoadedConfig, stop: F, ready: ServiceReady) -> bool
where
    F: Future<Output = ()> + Send + 'static,
{
    match &loaded.source {
        Some(path) => tracing::info!(config = %path.display(), "configuration loaded"),
        None => tracing::info!("no indexer.toml found; using built-in defaults"),
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(error = %err, "cannot start the async runtime");
            return false;
        }
    };
    let result = runtime.block_on(async move {
        let indexer = Indexer::bind(loaded.config).await?;
        ready.ready();
        indexer.run(stop).await
    });
    match result {
        Ok(()) => true,
        Err(err) => {
            tracing::error!(error = %err, "hz-indexer failed");
            false
        }
    }
}

/// Ctrl-C everywhere, SIGTERM on Unix, console close/shutdown on Windows.
async fn shutdown_signal() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(windows)]
    let terminate = async {
        use tokio::signal::windows::{ctrl_close, ctrl_shutdown};
        match (ctrl_close(), ctrl_shutdown()) {
            (Ok(mut close), Ok(mut shutdown)) => {
                tokio::select! {
                    _ = close.recv() => {}
                    _ = shutdown.recv() => {}
                }
            }
            _ => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(any(unix, windows)))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    tracing::info!("shutdown signal received; draining connections");
}

/// The config file a service uses: `--config`, else `$HZ_INDEXER_CONFIG`,
/// else `./indexer.toml`, as an absolute path.
fn service_config_path(explicit: Option<&Path>) -> Result<PathBuf, String> {
    let path = explicit
        .map(Path::to_path_buf)
        .or_else(|| {
            process_env(hz_indexer::config::CONFIG_PATH_ENV)
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(hz_indexer::config::DEFAULT_CONFIG_PATH));
    let path = std::path::absolute(&path)
        .map_err(|e| format!("cannot resolve {}: {e}", path.display()))?;
    if !path.is_file() {
        return Err(format!(
            "{} not found; a service needs a config file (copy indexer.example.toml)",
            path.display()
        ));
    }
    Ok(path)
}

/// The folder of the config file: the service's working directory, so
/// relative paths in indexer.toml mean the same as when it is run there.
fn config_home(config: &Path) -> PathBuf {
    config
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn absolute_in(home: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        home.join(path)
    }
}

fn service_install(explicit: Option<&Path>, name: &str) -> ExitCode {
    let config_path = match service_config_path(explicit) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("hz-indexer: {message}");
            return ExitCode::from(2);
        }
    };
    let home = config_home(&config_path);
    if let Err(e) = std::env::set_current_dir(&home) {
        eprintln!("hz-indexer: cannot enter {}: {e}", home.display());
        return ExitCode::FAILURE;
    }
    // Validate the configuration the service will load, from its folder.
    if check_config(Some(&config_path)) != ExitCode::SUCCESS {
        eprintln!("hz-indexer: fix the configuration above before installing the service");
        return ExitCode::from(2);
    }
    let config = match IndexerConfig::load(Some(&config_path), &process_env) {
        Ok(loaded) => loaded.config,
        Err(err) => {
            eprintln!("hz-indexer: {err}");
            return ExitCode::from(2);
        }
    };
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("hz-indexer: cannot locate the program: {e}");
            return ExitCode::FAILURE;
        }
    };
    let log_dir = absolute_in(
        &home,
        config
            .log_dir
            .as_deref()
            .unwrap_or(Path::new(SERVICE_LOG_DIR)),
    );
    let files = hz_indexer::manage::service_files(&config_path, &config);
    let spec = InstallSpec {
        name: name.to_owned(),
        display_name: format!("46Hz indexer ({name})"),
        description: "46Hz server directory: probes the configured hz-server instances and serves a signed list to the native apps.".to_owned(),
        executable,
        arguments: vec![
            OsString::from("--config"),
            config_path.clone().into_os_string(),
            OsString::from("service"),
            OsString::from("run"),
            OsString::from("--name"),
            OsString::from(name),
        ],
    };
    match service::install(&spec, &files) {
        Ok(warnings) => {
            for warning in warnings {
                eprintln!("warning: {warning}");
            }
            println!(
                "installed the service `{name}` (account {}, automatic delayed start, restarts on failure)\nconfig: {}\nlogs:   {}\nstart it now with:  Start-Service {name}",
                service::virtual_account(name),
                config_path.display(),
                log_dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(err) => service_failure(err),
    }
}

fn service_uninstall(name: &str) -> ExitCode {
    match service::uninstall(name, UNINSTALL_STOP_TIMEOUT) {
        Ok(()) => {
            println!("removed the service `{name}`; its config, key and logs were left in place");
            ExitCode::SUCCESS
        }
        Err(err) => service_failure(err),
    }
}

fn service_failure(err: ServiceError) -> ExitCode {
    eprintln!("hz-indexer: {err}");
    match err {
        ServiceError::NotUnderServiceManager
        | ServiceError::InvalidName(_)
        | ServiceError::Unsupported => ExitCode::from(2),
        _ => ExitCode::FAILURE,
    }
}

fn service_run(explicit: Option<&Path>, name: &str) -> ExitCode {
    let Some(config_path) = explicit.map(Path::to_path_buf) else {
        eprintln!("hz-indexer: `service run` needs --config (use `service install`)");
        return ExitCode::from(2);
    };
    let service_name = name.to_owned();
    let body = Box::new(move |stop: StopSignal, ready: ServiceReady| -> u32 {
        let home = config_home(&config_path);
        // The service starts in System32: work from the config's folder.
        let entered = std::env::set_current_dir(&home);
        let loaded = IndexerConfig::load(Some(&config_path), &process_env);
        let fallback = home.join(SERVICE_LOG_DIR);
        match open_log_file(loaded.as_ref().ok().map(|l| &l.config), Some(&fallback)) {
            Ok(log_file) => init_tracing(log_file),
            // Nowhere to report it: the exit code tells the service manager.
            Err(_) => return 3,
        }
        if let Err(e) = entered {
            tracing::error!(home = %home.display(), error = %e, "cannot enter the service folder");
            return 1;
        }
        let loaded = match loaded {
            Ok(loaded) => loaded,
            Err(err) => {
                tracing::error!(error = %err, "invalid configuration");
                return 2;
            }
        };
        tracing::info!(service = %service_name, "running as a Windows service");
        if run_indexer(loaded, stop.wait(), ready) {
            0
        } else {
            1
        }
    });
    match service::run(name, SERVICE_STOP_WAIT, body) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => service_failure(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(parse(&[]).unwrap().command, Command::Serve);
        assert_eq!(parse(&["serve"]).unwrap().command, Command::Serve);
        let cli = parse(&["--config", "a.toml", "check-config"]).unwrap();
        assert_eq!(cli.config, Some(PathBuf::from("a.toml")));
        assert_eq!(cli.command, Command::CheckConfig);
        let cli = parse(&["check-config", "--config=b.toml"]).unwrap();
        assert_eq!(cli.config, Some(PathBuf::from("b.toml")));
        assert_eq!(
            parse(&["keygen", "k.pk8"]).unwrap().command,
            Command::Keygen(PathBuf::from("k.pk8"))
        );
        assert_eq!(parse(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(parse(&["-V"]).unwrap().command, Command::Version);
        assert!(parse(&["keygen"]).is_err());
        assert!(parse(&["--config"]).is_err());
        assert!(parse(&["--verbose"]).is_err());
        assert!(parse(&["probe"]).is_err());
        assert!(parse(&["keygen", "a", "b"]).is_err());
    }

    #[test]
    fn service_arguments() {
        let cli = parse(&["--config", "C:/46Hz/indexer.toml", "service", "install"]).unwrap();
        assert_eq!(cli.command, Command::Service(ServiceAction::Install));
        assert_eq!(cli.name, None);
        let cli = parse(&["service", "uninstall", "--name", "kr-indexer"]).unwrap();
        assert_eq!(cli.command, Command::Service(ServiceAction::Uninstall));
        assert_eq!(cli.name.as_deref(), Some("kr-indexer"));
        let cli = parse(&["--config=x.toml", "service", "run", "--name=hz-indexer"]).unwrap();
        assert_eq!(cli.command, Command::Service(ServiceAction::Run));
        assert!(parse(&["service"]).is_err());
        assert!(parse(&["service", "begin"]).is_err());
        let cli = parse(&["service", "start", "--json", "--name", "kr-indexer"]).unwrap();
        assert_eq!(cli.command, Command::Control(ControlAction::Start));
        assert!(cli.json);
        assert_eq!(
            parse(&["service", "status"]).unwrap().command,
            Command::Control(ControlAction::Status)
        );
        assert!(
            parse(&["service", "install", "--json"]).is_err(),
            "--json is for control"
        );
        assert!(parse(&["service", "install", "--name"]).is_err());
        assert!(parse(&["service", "install", "--name", "bad name"]).is_err());
        assert!(
            parse(&["serve", "--name", "x"]).is_err(),
            "--name is service-only"
        );
    }

    #[test]
    fn manager_arguments() {
        let cli = parse(&["--config", "a.toml", "manage", "status", "--json"]).unwrap();
        assert_eq!(cli.command, Command::Manage);
        assert!(cli.json);
        assert_eq!(
            parse(&["config", "check", "--json"]).unwrap().command,
            Command::Config(ConfigCommand::Check)
        );
        assert_eq!(
            parse(&["config", "write", "servers", "--stdin", "--dry-run"])
                .unwrap()
                .command,
            Command::Config(ConfigCommand::Write {
                file: ConfigFile::Servers,
                dry_run: true
            })
        );
        assert_eq!(
            parse(&["config", "history", "--limit", "5"])
                .unwrap()
                .command,
            Command::Config(ConfigCommand::History { limit: 5 })
        );
        assert_eq!(
            parse(&["config", "diff", "1a2b3c4"]).unwrap().command,
            Command::Config(ConfigCommand::Diff {
                record: "1a2b3c4".into()
            })
        );
        assert_eq!(
            parse(&["config", "restore", "1a2b"]).unwrap().command,
            Command::Config(ConfigCommand::Restore {
                record: "1a2b".into()
            })
        );
        assert_eq!(
            parse(&["config", "snapshot"]).unwrap().command,
            Command::Config(ConfigCommand::Snapshot)
        );
        for bad in [
            &["manage"][..],
            &["manage", "start"],
            &["config"],
            &["config", "write", "indexer"],
            &["config", "write", "other", "--stdin"],
            &["config", "check", "--stdin"],
            &["config", "check", "--limit", "3"],
            &["config", "history", "--limit", "0"],
            &["check-config", "--json"],
            &["config", "check", "--name", "x"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn service_paths() {
        let home = config_home(Path::new("C:/46Hz/indexer/indexer.toml"));
        assert_eq!(home, PathBuf::from("C:/46Hz/indexer"));
        assert_eq!(
            absolute_in(&home, Path::new("./servers.toml")),
            PathBuf::from("C:/46Hz/indexer/./servers.toml")
        );
        let elsewhere = std::path::absolute("elsewhere.pk8").unwrap();
        assert_eq!(absolute_in(&home, &elsewhere), elsewhere);
    }
}
