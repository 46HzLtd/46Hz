//! `hz-server` command line.
//!
//! ```text
//! hz-server [serve]                      run the API (default)
//! hz-server migrate [--env-file <path>]  apply pending migrations and exit
//! hz-server migrate --dry-run [--env-file <path>] [--json]   what migrate would do (reads only; see `hz_server::migrate_cli`)
//! hz-server seed-demo | seed             development demo data (wipes data; prints demo codes)
//! hz-server emit-openapi <path>          write the OpenAPI 3.1 document
//! hz-server healthcheck [--url U] [--timeout-ms N]   exit 0 iff /api/v1/health is ok
//! hz-server verify-contract              print the data-contract report; exit 1 if not ok
//! hz-server seal-signing-key <out.asc>   new origin signing key (+ <out>.public.asc); never overwrites
//! hz-server seal-existing [--env-file <path>] [--dry-run] [--no-vacuum] [--json]   seal and mask existing unsealed letters, replies and comments (see `hz_server::seal_existing_cli`)
//! hz-server origin stats [--env-file <path>] [--json]   counts of the origin records and the seal keys (reads only)
//! hz-server service install|uninstall|run   Windows service (see `hz_server::service`)
//! hz-server service start|stop|restart|status [--json]   control it (see `hz_server::manage_cli`)
//! hz-server manage status [--json]       service, health, logs and configuration of this installation
//! hz-server seal status [--json]         the origin seal keys (fingerprints, expiry; opens nothing)
//! hz-server config describe|show|check|set|generate-secret|history|diff|restore|snapshot …   (see `hz_server::config_cli`)
//! hz-server staff add|list|disable|enable|reset|representative … [--json]   staff accounts (see `hz_server::staff_cli`)
//! hz-server verify-register [--env-file <path>] [--json]   check the hash chain of the disclosure register; exit 1 if it is broken
//! hz-server compliance report --half <yyyy>-H1|H2 …   counts for the half-yearly report (see `hz_server::compliance_cli`)
//! hz-server backup --out <dir> [--env-file <path>] [--json]   consistent copy of the embedded database (see `hz_server::backup_cli`)
//! hz-server transfer [--from <sqlite file>] [--env-file <path>] [--dry-run] [--json]   move the embedded database into the empty PostgreSQL database of DATABASE_URL, once (see `hz_server::transfer_cli`)
//! hz-server --version | --help
//! ```
//!
//! Logging: `RUST_LOG` (filter), `HZ_LOG_FORMAT=json|pretty` (default: JSON
//! in production), `HZ_LOG_DIR` for daily log files instead of stdout and
//! `HZ_LOG_RETENTION_DAYS` (default 14) for how many days of them are kept.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use hz_ai::AiEnv;
use hz_platform::log_file::DailyLogFile;
use hz_server::ServerConfig;
use hz_server::serve::{self, AiSource};
use hz_server::service as svc;
use hz_storage::StorageEngine;

const USAGE: &str = "usage: hz-server [serve | migrate [--env-file <path>] | seed-demo | emit-openapi <path> | healthcheck [--url U] [--timeout-ms N] | verify-contract | --version | --help]
       hz-server migrate --dry-run [--env-file <path>] [--json]      the schema version, the pending migrations and what they would delete (reads only; exit 1 when migrate would not finish)
       hz-server seal-signing-key <out.asc>                         write a new origin signing key and its public half <out>.public.asc
       hz-server seal-existing [--env-file <path>] [--dry-run] [--no-vacuum] [--json]   seal and mask existing unsealed letters, replies and comments, then vacuum raw tables
       hz-server origin stats [--env-file <path>] [--json]           counts of the origin records per seal state and the seal keys (reads only)
       hz-server service install --env-file <path> [--name <name>]   Windows, elevated: register a service (default name hz-server)
       hz-server service uninstall [--name <name>]                   Windows, elevated: stop and remove it
       hz-server service start|restart [--name <name>] [--env-file <path>] [--json]   Windows, elevated: start it (a configuration snapshot is recorded first)
       hz-server service stop|status [--name <name>] [--json]        Windows: stop it (elevated) or show its state
       hz-server manage status [--name <name>] [--env-file <path>] [--json]   service, health (this machine only), version, logs and configuration history
       hz-server seal status [--env-file <path>] [--json]            the origin seal keys: fingerprints, expiry, file permissions (opens nothing)
       hz-server config describe [--json]                            every environment variable (name, group, kind, secret, required in production, default, description)
       hz-server config show --env-file <path> [--json]              the file's values; secrets only as set / not set
       hz-server config check --env-file <path> [--stdin] [--json]   the production checks without starting the server; --stdin: as it would be after the changes (exit 1 when invalid)
       hz-server config set --env-file <path> --stdin [--json]       apply {\"NAME\": \"value\" | null, ...} from standard input (secrets never on the command line)
       hz-server config generate-secret <NAME> --env-file <path> [--replace] [--json]   a random HZ_SESSION_SECRET, HZ_MIGRATION_CODE_PEPPER, HZ_SETTINGS_ENCRYPTION_KEY, HZ_PENDING_TEXT_KEY or HZ_MCP_TOKEN (never printed)
       hz-server config history [--limit <n>] | diff <record> | snapshot   [--env-file <path>] [--json]   the local configuration history (no secret values)
       hz-server config restore <record> --env-file <path> [--json]  bring back the non-secret values of a record
       hz-server staff add <loginId> --role admin|moderator [--name <display name>] [--env-file <path>] [--json]
       hz-server staff list | disable <loginId> | enable <loginId> | reset <loginId>   [--env-file <path>] [--json]
       hz-server staff representative <loginId> [--clear] [--env-file <path>] [--json]   mark (or unmark) the one ADMIN account that may receive requests from authorities
       hz-server verify-register [--env-file <path>] [--json]        check the hash chain of the disclosure register (reads only; exit 1 if it is broken)
       hz-server compliance report (--half <yyyy>-H1|H2 | --from <RFC 3339> --to <RFC 3339>) [--env-file <path>] [--json]   counts for the half-yearly report
       hz-server backup --out <dir> [--env-file <path>] [--json]     consistent, private copy of the embedded database (+ <copy>.sha256) while the server runs; PostgreSQL: use pg_dump
       hz-server transfer [--from <sqlite file>] [--env-file <path>] [--dry-run] [--json]   copy every row of the embedded database into the empty PostgreSQL database of DATABASE_URL (one transaction, verified before it commits; stop the server first; --dry-run only checks; exit 1 when refused)";

/// Installs the global subscriber: stdout, or `log_file` without colours.
fn init_tracing(production: bool, log_file: Option<DailyLogFile>) {
    let filter = serve::log_filter(std::env::var("RUST_LOG").ok().as_deref());
    let json = match std::env::var("HZ_LOG_FORMAT").ok().as_deref() {
        Some("json") => true,
        Some("pretty") => false,
        _ => production,
    };
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let result = match (log_file, json) {
        (Some(file), true) => builder
            .json()
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .try_init(),
        (Some(file), false) => builder
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .try_init(),
        (None, true) => builder.json().try_init(),
        (None, false) => builder.try_init(),
    };
    if result.is_err() {
        eprintln!("hz-server: tracing was already initialized");
    }
}

/// The daily log file of `HZ_LOG_DIR` (else `default_dir`), resolved against
/// `home`; `None` logs to stdout.
fn open_log_file(home: &Path, default_dir: Option<&Path>) -> Result<Option<DailyLogFile>, String> {
    let env = |key: &str| std::env::var(key).ok();
    let retention = svc::log_retention_days(env)?;
    let max_bytes = svc::log_max_file_bytes(env)?;
    let Some(dir) = svc::log_dir(env).or_else(|| default_dir.map(Path::to_path_buf)) else {
        return Ok(None);
    };
    let dir = svc::absolute_in(home, &dir);
    DailyLogFile::open(&dir, svc::LOG_PREFIX, retention)
        .map(|log| Some(log.with_max_file_bytes(max_bytes)))
        .map_err(|e| format!("cannot open the log directory {}: {e}", dir.display()))
}

/// Runs the API until `stop` resolves; `false` when it failed. `ready` is
/// told once the port is bound (the Windows service reports RUNNING then).
fn run_server(
    config: ServerConfig,
    stop: impl Future<Output = ()> + Send,
    ready: hz_platform::service::ServiceReady,
) -> bool {
    // LlmMiddleware over the live settings + provider env
    // (GEMINI_* / OPENAI_* / AI_*). Without a key it runs the offline
    // safety net: PII scrub, every letter held SENSITIVE for review.
    let ai = AiSource::llm_middleware(AiEnv::from_env());
    // Shared: watched while the storage is prepared (a migration can wait
    // on a lock; a stop must end it) and then by the server.
    let stop = futures::FutureExt::shared(stop);
    let result = runtime().block_on(async {
        let sql = tokio::select! {
            prepared = serve::prepare_storage(&config) => prepared?,
            () = stop.clone() => {
                tracing::info!("stopped before the server started");
                return Ok(());
            }
        };
        serve::run_announcing(config, sql, ai, stop, move || ready.ready()).await
    });
    match result {
        Ok(()) => true,
        Err(e) => {
            tracing::error!(error = %e, "hz-server failed");
            false
        }
    }
}

fn load_config() -> Result<ServerConfig, ExitCode> {
    ServerConfig::from_env().map_err(|e| {
        eprintln!("hz-server: {e}");
        ExitCode::from(2)
    })
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
}

fn healthcheck(args: &[String]) -> ExitCode {
    let mut url = None;
    let mut timeout = Duration::from_millis(3000);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--url" => {
                url = args.get(i + 1).cloned();
                i += 1;
            }
            "--timeout-ms" => {
                if let Some(ms) = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()) {
                    timeout = Duration::from_millis(ms.max(1));
                }
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    let url = url.unwrap_or_else(|| {
        let bind = std::env::var("HZ_BIND")
            .ok()
            .and_then(|b| b.trim().parse().ok())
            .unwrap_or_else(|| {
                hz_server::config::DEFAULT_BIND
                    .parse()
                    .expect("valid default bind")
            });
        serve::health_url_from_bind(bind)
    });
    if serve::healthcheck(&url, timeout) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("serve");
    match command {
        "--version" | "-V" | "version" => {
            println!("hz-server {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "--help" | "-h" | "help" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        "emit-openapi" => {
            let Some(path) = args.get(1) else {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            };
            match hz_server::openapi::emit(&PathBuf::from(path)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("hz-server: cannot write {path}: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "healthcheck" => healthcheck(&args[1..]),
        "seal-signing-key" => seal_signing_key(&args[1..]),
        "seal-existing" => seal_existing_command(&args[1..]),
        "service" => service_command(&args[1..]),
        "staff" => staff_command(&args[1..]),
        "origin" => origin_command(&args[1..]),
        "config" => config_command(&args[1..]),
        "manage" => manage_command(&args[1..]),
        "seal" => seal_command(&args[1..]),
        "verify-register" => {
            compliance_command(hz_server::compliance_cli::parse_verify_args(&args[1..]))
        }
        "compliance" => compliance_command(hz_server::compliance_cli::parse_args(&args[1..])),
        "backup" => backup_command(&args[1..]),
        "transfer" => transfer_command(&args[1..]),
        "serve" => {
            let config = match load_config() {
                Ok(c) => c,
                Err(code) => return code,
            };
            match open_log_file(Path::new("."), None) {
                Ok(log_file) => init_tracing(config.env.is_production(), log_file),
                Err(message) => {
                    eprintln!("hz-server: {message}");
                    return ExitCode::from(2);
                }
            }
            if run_server(
                config,
                serve::shutdown_signal(),
                hz_platform::service::ServiceReady::none(),
            ) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "migrate" => migrate_command(&args[1..]),
        "verify-contract" => {
            let config = match load_config() {
                Ok(c) => c,
                Err(code) => return code,
            };
            runtime().block_on(async {
                let sql = match serve::connect(&config).await {
                    Ok(sql) => sql,
                    Err(e) => {
                        eprintln!("hz-server: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                let report = sql.verify_data_contract().await;
                sql.close().await;
                match report {
                    Ok(report) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&report).unwrap_or_default()
                        );
                        if report.ok {
                            ExitCode::SUCCESS
                        } else {
                            ExitCode::FAILURE
                        }
                    }
                    Err(e) => {
                        eprintln!("hz-server: {e}");
                        ExitCode::FAILURE
                    }
                }
            })
        }
        "seed-demo" | "seed" => {
            let config = match load_config() {
                Ok(c) => c,
                Err(code) => return code,
            };
            if config.env.is_production() && !config.allow_seed {
                eprintln!(
                    "hz-server: refusing to seed demo data in production (set HZ_ALLOW_SEED=1)"
                );
                return ExitCode::from(2);
            }
            runtime().block_on(async {
                match hz_server::serve::seed_demo(&config).await {
                    Ok(seed) => {
                        println!("demo data loaded (all previous data was wiped)");
                        for user in &seed.users {
                            println!(
                                "  {:<17} {}  {}",
                                user.role, user.anonymous_handle, user.migration_code
                            );
                        }
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("hz-server: {e}");
                        ExitCode::FAILURE
                    }
                }
            })
        }
        other => {
            eprintln!("hz-server: unknown command {other:?}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `hz-server staff …`: the enrollment words of `add` / `reset` go to stdout
/// only (never through tracing); errors go to stderr.
fn staff_command(args: &[String]) -> ExitCode {
    use hz_server::staff_cli;
    let parsed = match staff_cli::parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", staff_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let config = match staff_cli::load_config(parsed.env_file.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    match runtime().block_on(staff_cli::run(&config, parsed.command, parsed.json)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("hz-server: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Prints a command's output (stdout) or its error (stderr) with its exit
/// code. Errors never go to stdout, so `--json` output is always one
/// document or nothing.
fn finish(
    result: Result<hz_server::config_cli::CliOutput, hz_server::config_cli::CliError>,
) -> ExitCode {
    match result {
        Ok(output) => {
            println!("{}", output.text);
            ExitCode::from(output.exit_code)
        }
        Err(error) => {
            eprintln!("hz-server: {}", error.message);
            ExitCode::from(error.exit_code)
        }
    }
}

/// `hz-server config …` (see `hz_server::config_cli`): exit 0 done, 1 failed
/// (or `check` found the configuration invalid), 2 usage.
fn config_command(args: &[String]) -> ExitCode {
    use hz_server::config_cli;
    let parsed = match config_cli::parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", config_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let mut stdin = std::io::stdin().lock();
    finish(runtime().block_on(config_cli::run(&parsed, &mut stdin)))
}

/// `hz-server manage status` (see `hz_server::manage_cli`).
fn manage_command(args: &[String]) -> ExitCode {
    use hz_server::manage_cli;
    match manage_cli::parse_manage_args(args) {
        Ok(parsed) => finish(manage_cli::manage_command(&parsed)),
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", manage_cli::MANAGE_USAGE);
            ExitCode::from(2)
        }
    }
}

/// `hz-server seal status` (see `hz_server::manage_cli`).
fn seal_command(args: &[String]) -> ExitCode {
    use hz_server::manage_cli;
    match manage_cli::parse_seal_args(args) {
        Ok(parsed) => finish(manage_cli::seal_command(&parsed)),
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", manage_cli::SEAL_USAGE);
            ExitCode::from(2)
        }
    }
}

/// `hz-server migrate`: applies the pending migrations and prints the schema
/// version; with `--dry-run` only reads and prints what it would do (exit 1
/// when it would not finish). Errors go to stderr.
fn migrate_command(args: &[String]) -> ExitCode {
    use hz_server::{migrate_cli, staff_cli};
    let parsed = match migrate_cli::parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", migrate_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let config = match staff_cli::load_config(parsed.env_file.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    if parsed.dry_run {
        return match runtime().block_on(migrate_cli::dry_run(&config, &parsed)) {
            Ok((output, would_succeed)) => {
                println!("{output}");
                if would_succeed {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(message) => {
                eprintln!("hz-server: {message}");
                ExitCode::FAILURE
            }
        };
    }
    runtime().block_on(async {
        match serve::connect(&config).await {
            Ok(sql) => {
                let version = sql.schema_version().await.unwrap_or_default();
                println!("schema version {version} ({})", sql.kind().as_str());
                sql.close().await;
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("hz-server: {e}");
                ExitCode::FAILURE
            }
        }
    })
}

/// `hz-server seal-existing`: seals and masks pre-existing unsealed letters,
/// replies and comments, then reclaims dead tuples (unless `--no-vacuum`).
fn seal_existing_command(args: &[String]) -> ExitCode {
    use hz_server::{seal_existing_cli, staff_cli};
    let parsed = match seal_existing_cli::parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", seal_existing_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let config = match staff_cli::load_config(parsed.env_file.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    match runtime().block_on(seal_existing_cli::run(&config, &parsed)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("hz-server: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `hz-server origin stats`: the report goes to stdout (text, or one JSON
/// object with `--json`), errors to stderr. It reads only.
fn origin_command(args: &[String]) -> ExitCode {
    use hz_server::{origin_cli, staff_cli};
    let parsed = match origin_cli::parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", origin_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let config = match staff_cli::load_config(parsed.env_file.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    match runtime().block_on(origin_cli::run(&config, &parsed)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("hz-server: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `hz-server verify-register` and `hz-server compliance …`: the report goes
/// to stdout, errors to stderr. Exit 1 when the register does not verify
/// (or the command failed), 2 for a usage or configuration error. The
/// database is only read.
fn compliance_command(
    parsed: Result<hz_server::compliance_cli::ComplianceArgs, String>,
) -> ExitCode {
    use hz_server::{compliance_cli, staff_cli};
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", compliance_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let config = match staff_cli::load_config(parsed.env_file.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    match runtime().block_on(compliance_cli::run(&config, &parsed)) {
        Ok(outcome) => {
            println!("{}", outcome.output);
            if outcome.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            eprintln!("hz-server: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `hz-server backup`: where the copy went (text, or one JSON object with
/// `--json`) on stdout, errors on stderr. Exit 2 for a usage or
/// configuration error and for a PostgreSQL server (its backups are
/// `pg_dump`'s job), 1 when the copy failed. The live database is only read.
fn backup_command(args: &[String]) -> ExitCode {
    use hz_server::{backup_cli, staff_cli};
    // `--out` is resolved before `--env-file` moves the process to the
    // service's folder.
    let parsed = match backup_cli::parse_args(args).and_then(backup_cli::absolute_out) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", backup_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let config = match staff_cli::load_config(parsed.env_file.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    match runtime().block_on(backup_cli::run(&config, &parsed)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("hz-server: {}", failure.message());
            ExitCode::from(failure.exit_code())
        }
    }
}

/// `hz-server transfer` (see `hz_server::transfer_cli`): the report goes to
/// stdout (text, or one JSON object with `--json`), errors to stderr. Exit
/// 2 for a usage or configuration error, 1 when a check refused or the copy
/// failed (nothing was committed, unless the message says that the commit
/// itself failed: then it is not known). The PostgreSQL URL comes from
/// `DATABASE_URL` only (with `--env-file`: from that file only) and is
/// never printed; an argument that could be a URL is never repeated.
fn transfer_command(args: &[String]) -> ExitCode {
    use hz_server::transfer_cli;
    // `--from` is resolved before `--env-file` moves the process to the
    // service's folder.
    let parsed = match transfer_cli::parse_args(args).and_then(transfer_cli::absolute_from) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\nusage: {}", transfer_cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let ends = match transfer_cli::load(&parsed) {
        Ok(ends) => ends,
        Err(message) => {
            eprintln!("hz-server: {message}");
            return ExitCode::from(2);
        }
    };
    finish(runtime().block_on(transfer_cli::run(&ends, &parsed)))
}

/// `hz-server seal-signing-key <out.asc>`: stdout carries only the
/// fingerprint, so scripts can capture it.
fn seal_signing_key(args: &[String]) -> ExitCode {
    let [out] = args else {
        eprintln!("hz-server: seal-signing-key takes exactly one output path\n{USAGE}");
        return ExitCode::from(2);
    };
    let path = PathBuf::from(out);
    let label = std::env::var("HZ_SERVER_ID")
        .ok()
        .filter(|id| hz_server::config::is_valid_server_id(id))
        .unwrap_or_else(|| "hz-server".to_owned());
    match hz_server::origin::write_signing_key(&path, &label) {
        Ok(written) => {
            println!("{}", written.fingerprint);
            eprintln!(
                "wrote the origin signing key {} (secret: keep it on this server only) and its public half {}\nset HZ_SEAL_SIGNING_KEY to the key file; copy the public half to the representative's key PC for `hz-unseal check --signer`",
                path.display(),
                written.public_path.display()
            );
            if let Some(tree) = hz_server::origin::enclosing_git_work_tree(&path) {
                eprintln!(
                    "warning: the key is inside the git work tree {}; move it out of the checkout or make sure it is git-ignored before running `git add`",
                    tree.display()
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("hz-server seal-signing-key: {err}");
            ExitCode::FAILURE
        }
    }
}

/// How long a stopping service may take: the shutdown drain bound of
/// `serve::run_with` (`2 × drain + cancel_grace + pool_close`) plus slack.
#[cfg(windows)]
fn service_stop_wait() -> Duration {
    let t = serve::ShutdownTimings::default();
    t.drain * 2 + t.cancel_grace + t.pool_close + Duration::from_secs(5)
}

#[cfg(not(windows))]
fn service_command(args: &[String]) -> ExitCode {
    if let Err(message) = svc::parse_args(args) {
        eprintln!("hz-server: {message}\n{USAGE}");
    } else {
        eprintln!(
            "hz-server: {}",
            hz_platform::service::ServiceError::Unsupported
        );
    }
    ExitCode::from(2)
}

#[cfg(windows)]
fn service_command(args: &[String]) -> ExitCode {
    let parsed = match svc::parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("hz-server: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let env_file = parsed.env_file.as_deref();
    match (parsed.action, env_file) {
        (
            svc::ServiceAction::Start
            | svc::ServiceAction::Stop
            | svc::ServiceAction::Restart
            | svc::ServiceAction::Status,
            _,
        ) => finish(runtime().block_on(hz_server::manage_cli::service_control(&parsed))),
        (svc::ServiceAction::Install, Some(env_file)) => service_install(&parsed.name, env_file),
        (svc::ServiceAction::Run, Some(env_file)) => service_run(&parsed.name, env_file),
        (svc::ServiceAction::Uninstall, _) => {
            match hz_platform::service::uninstall(
                &parsed.name,
                service_stop_wait() + Duration::from_secs(30),
            ) {
                Ok(()) => {
                    println!(
                        "removed the service `{}`; its environment file, data and logs were left in place",
                        parsed.name
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => service_failure(err),
            }
        }
        // parse_args requires --env-file for install and run.
        (_, None) => ExitCode::from(2),
    }
}

#[cfg(windows)]
fn service_failure(err: hz_platform::service::ServiceError) -> ExitCode {
    use hz_platform::service::ServiceError;
    eprintln!("hz-server: {err}");
    match err {
        ServiceError::NotUnderServiceManager
        | ServiceError::InvalidName(_)
        | ServiceError::Unsupported => ExitCode::from(2),
        _ => ExitCode::FAILURE,
    }
}

#[cfg(windows)]
fn service_install(name: &str, env_file: &Path) -> ExitCode {
    let env_file = match std::path::absolute(env_file) {
        Ok(path) => path,
        Err(e) => {
            eprintln!("hz-server: cannot resolve {}: {e}", env_file.display());
            return ExitCode::from(2);
        }
    };
    let entries = match hz_platform::env_file::read(&env_file) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("hz-server: {}: {e}", env_file.display());
            return ExitCode::from(2);
        }
    };
    let home = svc::service_home(&env_file);
    // Validate what the service will see: the file plus the service
    // defaults (the system environment rarely sets HZ_* variables).
    let vars = svc::service_environment(entries, |_| None);
    let lookup = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let config = match ServerConfig::from_lookup(lookup) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("hz-server: {e} (in {})", env_file.display());
            return ExitCode::from(2);
        }
    };
    if let Err(message) =
        svc::log_retention_days(lookup).and_then(|_| svc::log_max_file_bytes(lookup))
    {
        eprintln!("hz-server: {message} (in {})", env_file.display());
        return ExitCode::from(2);
    }
    for warning in &config.warnings {
        eprintln!("warning: {}", warning.message());
    }
    // The service reads the seal keys relative to its home: check them now,
    // so a wrong file fails the install instead of the first start.
    if let Some(signing_key) = &config.seal_signing_key {
        let public: Vec<PathBuf> = config
            .seal_public_keys
            .iter()
            .map(|p| svc::absolute_in(&home, p))
            .collect();
        match hz_server::origin::OriginSeal::load_new(
            &svc::absolute_in(&home, signing_key),
            &public,
            std::time::SystemTime::now(),
        ) {
            Ok(seal) => {
                println!(
                    "origins are signed with {} and sealed to {}",
                    seal.signer_fingerprint(),
                    seal.recipient_fingerprints().join(", ")
                );
            }
            Err(e) => {
                eprintln!(
                    "hz-server: origin seal keys: {e} (in {})",
                    env_file.display()
                );
                return ExitCode::from(2);
            }
        }
    }
    let log_dir = svc::log_dir(lookup).unwrap_or_else(|| PathBuf::from("logs"));
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("hz-server: cannot locate the program: {e}");
            return ExitCode::FAILURE;
        }
    };
    let spec = hz_platform::service::InstallSpec {
        name: name.to_owned(),
        display_name: format!("46Hz server ({name})"),
        description: "46Hz API server and web UI (hz-server).".to_owned(),
        executable,
        arguments: [
            "service".into(),
            "run".into(),
            "--name".into(),
            name.into(),
            "--env-file".into(),
            env_file.clone().into_os_string(),
        ]
        .into(),
    };
    let files = svc::service_files(&home, &env_file, &config, &log_dir);
    match hz_platform::service::install(&spec, &files) {
        Ok(warnings) => {
            for warning in warnings {
                eprintln!("warning: {warning}");
            }
            println!(
                "installed the service `{name}` (account {}, automatic delayed start, restarts on failure)\nenvironment: {} (now readable only by Administrators, SYSTEM and the service)\nlogs:        {}\nstart it now with:  Start-Service {name}",
                hz_platform::service::virtual_account(name),
                env_file.display(),
                svc::absolute_in(&home, &log_dir).display()
            );
            ExitCode::SUCCESS
        }
        Err(err) => service_failure(err),
    }
}

#[cfg(windows)]
fn service_run(name: &str, env_file: &Path) -> ExitCode {
    use hz_platform::service::{ServiceReady, StopSignal};

    let env_file = env_file.to_path_buf();
    let service_name = name.to_owned();
    let body = Box::new(move |stop: StopSignal, ready: ServiceReady| -> u32 {
        let home = svc::service_home(&env_file);
        // The service starts in System32: work from the environment file's
        // folder so relative paths in it keep their meaning.
        let entered = std::env::set_current_dir(&home);
        let entries = hz_platform::env_file::read(&env_file);
        if let Ok(entries) = &entries {
            svc::apply_environment(&svc::service_environment(entries.clone(), |key| {
                std::env::var(key).ok()
            }));
        }
        let config = ServerConfig::from_env();
        let production = config.as_ref().is_ok_and(|c| c.env.is_production());
        // An unusable HZ_LOG_DIR or HZ_LOG_RETENTION_DAYS falls back to
        // `logs` with the default window, so the error below is recorded.
        let log_file = open_log_file(&home, Some(Path::new("logs")))
            .ok()
            .flatten()
            .or_else(|| {
                DailyLogFile::open(
                    home.join("logs"),
                    svc::LOG_PREFIX,
                    svc::DEFAULT_LOG_RETENTION_DAYS,
                )
                .ok()
            });
        let Some(log_file) = log_file else {
            // Nowhere to report it: the exit code tells the service manager.
            return 3;
        };
        init_tracing(production, Some(log_file));
        if let Err(e) = entered {
            tracing::error!(home = %home.display(), error = %e, "cannot enter the service folder");
            return 1;
        }
        if let Err(e) = entries {
            tracing::error!(error = %e, "cannot read the service environment file");
            return 2;
        }
        let env = |key: &str| std::env::var(key).ok();
        if let Err(message) =
            svc::log_retention_days(env).and_then(|_| svc::log_max_file_bytes(env))
        {
            tracing::error!("{message}");
            return 2;
        }
        let config = match config {
            Ok(config) => config,
            Err(e) => {
                tracing::error!(error = %e, "invalid configuration");
                return 2;
            }
        };
        if hz_platform::private_fs::broad_access(&env_file).is_ok_and(|a| a.read) {
            if production {
                tracing::error!(
                    file = %env_file.display(),
                    "the service environment file holds secrets but other users can read it; refusing to start (reinstall the service or restrict it to Administrators, SYSTEM and NT SERVICE\\<name>)"
                );
                return 2;
            }
            tracing::warn!(file = %env_file.display(), "other users can read the service environment file");
        }
        if let Some(signing_key) = &config.seal_signing_key
            && production
            && hz_platform::private_fs::broad_access(signing_key).is_ok_and(|a| a.read)
        {
            tracing::error!(
                file = %signing_key.display(),
                "other users can read the origin signing key file; refusing to start (reinstall the service or restrict it to Administrators, SYSTEM and NT SERVICE\\<name>)"
            );
            return 2;
        }
        tracing::info!(service = %service_name, "running as a Windows service");
        if run_server(config, stop.wait(), ready) {
            0
        } else {
            1
        }
    });
    match hz_platform::service::run(name, service_stop_wait(), body) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => service_failure(err),
    }
}
