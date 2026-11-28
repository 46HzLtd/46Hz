//! `hz-server transfer`: moves an embedded SQLite database into an empty
//! PostgreSQL database, once.
//!
//! ```text
//! hz-server transfer [--from <sqlite file>] [--env-file <path>] [--dry-run] [--json]
//! ```
//!
//! An operator who started on the embedded engine switches to PostgreSQL
//! without losing a row: every table is copied in one transaction, verified
//! (row counts, content digests, the order of the event tables, the head of
//! the disclosure register) and only then committed
//! ([`hz_storage::transfer`]). One direction only, into an empty database
//! only.
//!
//! - **Target**: the PostgreSQL URL in `DATABASE_URL`. With `--env-file` it
//!   is read from that file only, never from the process environment (a
//!   `DATABASE_URL` left in an administrator's shell must not decide where
//!   every letter goes); without `--env-file` (compose, containers) the
//!   process environment is the source. It is never taken from the command
//!   line and never printed: the report says only where it was read
//!   (`target.urlSource`). The operator stores it first with
//!   `hz-server config set --stdin`, while `HZ_DB_ENGINE` is still
//!   `embedded` (the embedded engine ignores it). A target on another host
//!   should use `sslmode=verify-full`: the copy carries every letter.
//! - **Source**: `--from <file>`, else the configured embedded database.
//!   With `HZ_DB_ENGINE=postgres` already set, `--from` is required. The
//!   file is only read (a `hz-server backup` copy keeps its `.sha256`).
//! - `--dry-run` makes every check that needs no write and reads the source
//!   once (row counts, values PostgreSQL would refuse); it writes nothing,
//!   not even the schema, and is allowed next to a running server.
//! - The transfer itself refuses while the server answers on `HZ_BIND`:
//!   rows written after the copy would be lost at the switch.
//!
//! stdout carries the report: text, or with `--json` one document
//! ([`TransferDocument`]) with table names, counts, the register head and
//! the checks: never a row's content, and nothing of the URL. Errors go to
//! stderr, and never repeat an argument that could be a URL typed by
//! mistake.
//!
//! Exit codes: 0 transferred and verified (with `--dry-run`: every check
//! passed); 1 a check refused or the copy failed, and nothing was committed
//! (a refusal still prints the report on stdout), with one exception that
//! says so itself: when `COMMIT` returned an error it is not known whether
//! the copy was committed, and the message tells the operator to look at
//! the database; 2 a usage or configuration error (no `DATABASE_URL`, an
//! unreadable environment file, `--from` missing when it is required, no
//! source file).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use hz_storage::StorageConfig;
use hz_storage::transfer::{self, Check, TransferError, TransferReport, UrlSource, check_code};
use serde::Serialize;

use crate::api::health::SERVICE_NAME;
use crate::config::ServerConfig;
use crate::config_cli::{CliError, CliOutput};
use crate::manage_cli::HEALTH_TIMEOUT;
use crate::serve::{health_url_from_bind, probe_health};
use crate::staff_cli::load_config_and_vars;

pub const USAGE: &str =
    "hz-server transfer [--from <sqlite file>] [--env-file <path>] [--dry-run] [--json]";

/// What the operator is told when no target is configured.
pub const NO_TARGET: &str = "DATABASE_URL is not set, so there is no PostgreSQL database to transfer to: store the URL first with `hz-server config set --env-file <path> --stdin` (a secret, never on a command line); HZ_DB_ENGINE stays `embedded` until the transfer is done";

/// What the operator is told when `--env-file` names a file that does not
/// set the target, whatever the process environment holds.
pub const NO_TARGET_IN_FILE: &str = "DATABASE_URL is not set in the environment file, so there is no PostgreSQL database to transfer to (with --env-file the URL is read from that file only, never from the process environment: the copy must go where the service will look): store it in the file first with `hz-server config set --env-file <path> --stdin` (a secret, never on a command line); HZ_DB_ENGINE stays `embedded` until the transfer is done";

/// Said instead of repeating an argument that cannot be right: a URL typed
/// on the command line by mistake must not come back on stderr, which
/// wrappers and scheduled tasks keep.
const URL_NOT_HERE: &str =
    "the PostgreSQL URL is read from DATABASE_URL, never from the command line";

/// An option is repeated in an error only when it looks like an option name
/// (`--dry-run`), never when it could carry a part of a URL.
fn is_option_name(option: &str) -> bool {
    option.len() <= 32
        && option
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// `hz-server transfer …`, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferArgs {
    /// The SQLite file to read instead of the configured embedded database.
    pub from: Option<PathBuf>,
    pub env_file: Option<PathBuf>,
    /// Check everything and write nothing.
    pub dry_run: bool,
    /// Print the report as JSON (one object) instead of text.
    pub json: bool,
}

/// Parses the arguments after `transfer`.
pub fn parse_args(args: &[String]) -> Result<TransferArgs, String> {
    let mut parsed = TransferArgs {
        from: None,
        env_file: None,
        dry_run: false,
        json: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "--from" | "--env-file" => {
                let value = match inline {
                    Some(value) => value,
                    None => iter
                        .next()
                        .cloned()
                        .ok_or_else(|| format!("{flag} needs a path"))?,
                };
                if value.is_empty() {
                    return Err(format!("{flag} needs a path"));
                }
                // No file path holds `://`; a URL does, and is not repeated
                // (not here, and not later in "no database at ...").
                if value.contains("://") {
                    return Err(format!("{flag} names a file, not a URL ({URL_NOT_HERE})"));
                }
                let slot = if flag == "--from" {
                    &mut parsed.from
                } else {
                    &mut parsed.env_file
                };
                if slot.replace(PathBuf::from(value)).is_some() {
                    return Err(format!("{flag} is given twice"));
                }
            }
            "--dry-run" | "--json" if inline.is_none() => {
                let slot = if flag == "--dry-run" {
                    &mut parsed.dry_run
                } else {
                    &mut parsed.json
                };
                if std::mem::replace(slot, true) {
                    return Err(format!("{flag} is given twice"));
                }
            }
            other if other.starts_with('-') && is_option_name(other) => {
                return Err(format!("unknown option `{other}`"));
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option ({URL_NOT_HERE})"));
            }
            // Never repeated: the likeliest stray argument is the URL.
            _ => return Err(format!("unexpected argument ({URL_NOT_HERE})")),
        }
    }
    Ok(parsed)
}

/// Makes `--from` absolute against the folder the command was started in,
/// before `--env-file` moves the process to the service's folder.
pub fn absolute_from(mut args: TransferArgs) -> Result<TransferArgs, String> {
    if let Some(from) = &args.from {
        args.from = Some(
            std::path::absolute(from)
                .map_err(|error| format!("cannot resolve {}: {error}", from.display()))?,
        );
    }
    Ok(args)
}

/// Both ends of a transfer and the address the server answers on. `Debug`
/// shows no URL ([`StorageConfig`] redacts it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferEnds {
    /// The SQLite file that is read (absolute).
    pub source: PathBuf,
    /// The PostgreSQL database that is written.
    pub target: StorageConfig,
    /// Where the URL of `target` was read (the report says so; the URL
    /// itself is never shown).
    pub url_source: UrlSource,
    /// `HZ_BIND`: where a running server would answer.
    pub bind: SocketAddr,
}

/// Where the target's URL is read, and the lookup both ends are built from.
///
/// With an environment file (`file`: what it sets, plus the service
/// defaults) `DATABASE_URL` comes from THAT FILE only: there is no fall-back
/// to the process environment for this one variable, so a `DATABASE_URL`
/// some other tool left in the administrator's shell can never become the
/// database every letter is copied to. Every other variable falls back to
/// the process environment, as the server's own configuration does. Without
/// a file (compose, containers) the process environment is the only source.
pub fn target_lookup<'a>(
    file: Option<&'a [(String, String)]>,
    process: impl Fn(&str) -> Option<String> + 'a,
) -> (UrlSource, impl Fn(&str) -> Option<String> + 'a) {
    let source = match file {
        Some(_) => UrlSource::EnvironmentFile,
        None => UrlSource::ProcessEnvironment,
    };
    let get = move |key: &str| {
        let Some(file) = file else {
            return process(key);
        };
        let set = file.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        if key == "DATABASE_URL" {
            set
        } else {
            set.or_else(|| process(key))
        }
    };
    (source, get)
}

/// Both ends from a configuration and the lookup of [`target_lookup`] (the
/// configuration alone keeps only the engine in use: with
/// `HZ_DB_ENGINE=embedded` it has dropped `DATABASE_URL`). The target takes
/// the normal `DATABASE_*` pool options. Errors never repeat the URL.
pub fn ends(
    from: Option<&Path>,
    config: &ServerConfig,
    url_source: UrlSource,
    get: impl Fn(&str) -> Option<String>,
) -> Result<TransferEnds, String> {
    let no_target = || {
        match url_source {
            UrlSource::EnvironmentFile => NO_TARGET_IN_FILE,
            UrlSource::ProcessEnvironment => NO_TARGET,
        }
        .to_owned()
    };
    let target = StorageConfig::from_lookup(|key| {
        if key == "HZ_DB_ENGINE" {
            Some("postgres".to_owned())
        } else {
            get(key)
        }
    })
    .map_err(|_| no_target())?;
    let StorageConfig::Postgres { url, .. } = &target else {
        return Err(no_target());
    };
    if !["postgres://", "postgresql://"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
    {
        return Err("DATABASE_URL is not a PostgreSQL connection URL: the transfer writes to PostgreSQL only (the URL is not shown)".to_owned());
    }
    let source = match (from, &config.storage) {
        (Some(from), _) => from.to_path_buf(),
        (None, StorageConfig::Embedded { path }) => {
            std::path::absolute(path).unwrap_or_else(|_| path.clone())
        }
        (None, StorageConfig::Postgres { .. }) => {
            return Err("HZ_DB_ENGINE is already `postgres`, so no embedded database is configured: name the SQLite file to copy with --from <file>".to_owned());
        }
    };
    if !source.is_file() {
        return Err(format!(
            "no database at {}: run from the server's folder, pass --env-file, or name the file with --from",
            source.display()
        ));
    }
    Ok(TransferEnds {
        source,
        target,
        url_source,
        bind: config.bind,
    })
}

/// The ends the command works with: the environment file (plus the service
/// defaults, then the process environment; `DATABASE_URL` from the file
/// only, see [`target_lookup`]) from its own folder, or the process
/// environment as is. The normal configuration checks run first, so a
/// broken environment file is reported the usual way.
pub fn load(args: &TransferArgs) -> Result<TransferEnds, String> {
    let (config, vars) = load_config_and_vars(args.env_file.as_deref())?;
    let file = args.env_file.as_ref().map(|_| vars.as_slice());
    let (url_source, get) = target_lookup(file, |key| std::env::var(key).ok());
    ends(args.from.as_deref(), &config, url_source, get)
}

/// What `hz-server transfer --json` prints: the storage report and what the
/// operator does next. No URL, host, user or database name, no content of
/// any row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferDocument {
    #[serde(flatten)]
    pub report: TransferReport,
    /// After a transfer (or a dry run) whose every check passed: the switch
    /// to PostgreSQL, in order. Empty after a refusal.
    pub next_steps: Vec<String>,
}

/// What the operator does after the copy, in order.
fn next_steps(report: &TransferReport) -> Vec<String> {
    // `hz-server verify-register` prints no head for an empty register, so
    // there is none to compare: it says that the register is empty.
    let verify = match &report.register {
        Some(register) if register.entries == 0 => {
            "The disclosure register is empty: `hz-server verify-register` must say so too."
                .to_owned()
        }
        Some(register) => format!(
            "`hz-server verify-register` must print the same head as this report: entry {} {}.",
            register.head_seq, register.head_hash
        ),
        None => "`hz-server verify-register` must print the head this report prints.".to_owned(),
    };
    vec![
        "Set HZ_DB_ENGINE=postgres with `hz-server config set --stdin` (DATABASE_URL is already there). Change nothing else: HZ_MIGRATION_CODE_PEPPER, HZ_SESSION_SECRET, HZ_SETTINGS_ENCRYPTION_KEY, HZ_WEBAUTHN_RP_ID and the seal keys must stay as they are, or migration codes, staff sign-ins and stored settings stop working.".to_owned(),
        format!("Start the service. {verify}"),
        "`hz-server backup` refuses on PostgreSQL: replace the scheduled backup with `pg_dump` and redo the restore drill.".to_owned(),
        "The SQLite file is the rollback only until you trust the new database: rows written to PostgreSQL after the switch are lost on a rollback, and what was deleted or revoked there since the switch comes back. Delete 46hz.db, its -wal and -shm files and old 46hz-backup-*.db files within the backup retention period (they hold letters and sealed records).".to_owned(),
    ]
}

impl TransferDocument {
    pub fn new(report: TransferReport) -> Self {
        let next_steps = if report.ok() {
            next_steps(&report)
        } else {
            Vec::new()
        };
        Self { report, next_steps }
    }

    /// 0 when every check passed, 1 when one refused.
    pub fn exit_code(&self) -> u8 {
        if self.report.ok() { 0 } else { 1 }
    }

    /// The report as an operator reads it.
    pub fn to_text(&self) -> String {
        let report = &self.report;
        let failed = report.failed_codes().len();
        let mut out = match (report.dry_run, report.ok()) {
            (true, true) => "dry run: every check passed; nothing was written".to_owned(),
            (true, false) => format!(
                "dry run: {failed} of {} checks failed; nothing was written",
                report.checks.len()
            ),
            (false, true) if report.committed => format!(
                "transferred {} rows in {} tables to PostgreSQL: verified and committed",
                report.total_rows,
                report.tables.len()
            ),
            _ => format!(
                "the transfer was refused ({failed} of {} checks failed): nothing was committed",
                report.checks.len()
            ),
        };
        let version = |version: Option<i64>| match version {
            Some(version) => format!("schema version {version}"),
            None => "not read".to_owned(),
        };
        out.push_str(&format!(
            "\nsource: {} ({} bytes, {})",
            report.source.path,
            report.source.size_bytes,
            version(report.source.schema_version)
        ));
        // Where the URL was read, never the URL: which DATABASE_URL the
        // rows go to is the one thing about the target an operator can check.
        let url_source = match report.target.url_source {
            Some(source) => format!("DATABASE_URL from the {}, ", source.as_str()),
            None => String::new(),
        };
        out.push_str(&format!(
            "\ntarget: PostgreSQL ({url_source}{}{})",
            version(report.target.schema_version),
            if report.target.schema_created {
                ", schema created by this run"
            } else {
                ""
            }
        ));
        match &report.register {
            // No head to compare: `verify-register` prints none either.
            Some(register) if register.entries == 0 && register.verified => {
                out.push_str("\nregister: empty (0 entries)");
            }
            Some(register) => out.push_str(&format!(
                "\nregister: {} entries, head: entry {} {}{}",
                register.entries,
                register.head_seq,
                register.head_hash,
                if register.verified {
                    ""
                } else {
                    " (the entries after it do NOT continue the chain)"
                }
            )),
            None => {}
        }
        if !report.tables.is_empty() {
            out.push_str(&format!(
                "\nrows: {} in {} tables",
                report.total_rows,
                report.tables.len()
            ));
            for table in &report.tables {
                out.push_str(&format!("\n  {:<26}{:>10}", table.name, table.rows));
            }
        }
        out.push_str("\nchecks:");
        for check in &report.checks {
            out.push_str(&format!(
                "\n  {}  {}: {}",
                if check.ok { "ok  " } else { "FAIL" },
                check.code,
                check.detail
            ));
        }
        if !self.next_steps.is_empty() {
            out.push_str(if report.dry_run {
                "\nnext: stop the service and run the same command without --dry-run; after that:"
            } else {
                "\nnext steps:"
            });
            for (n, step) in self.next_steps.iter().enumerate() {
                out.push_str(&format!("\n  {}. {step}", n + 1));
            }
        }
        out
    }
}

/// Whether this installation's server answers on its health URL (ok or
/// degraded: it runs either way).
pub fn server_answers(bind: SocketAddr) -> bool {
    matches!(
        probe_health(&health_url_from_bind(bind), HEALTH_TIMEOUT),
        Ok(health) if health.service == SERVICE_NAME
    )
}

/// The `SERVER_STOPPED` check: a transfer needs the server stopped, a dry
/// run does not.
fn server_check(dry_run: bool, server_running: bool) -> Check {
    match (server_running, dry_run) {
        (false, _) => Check::new(
            check_code::SERVER_STOPPED,
            true,
            "no server answers on this installation's address",
        ),
        (true, true) => Check::new(
            check_code::SERVER_STOPPED,
            true,
            "the server is running, which a dry run allows: stop the service before the transfer itself",
        ),
        (true, false) => Check::new(
            check_code::SERVER_STOPPED,
            false,
            "the server is running: stop the service first; rows written after the copy would be lost",
        ),
    }
}

fn output(document: &TransferDocument, json: bool) -> Result<CliOutput, CliError> {
    let text = if json {
        serde_json::to_string_pretty(document)
            .map_err(|error| CliError::failure(error.to_string()))?
    } else {
        document.to_text()
    };
    Ok(CliOutput {
        text,
        exit_code: document.exit_code(),
    })
}

/// A transfer that ended without a report: what stderr says, and the exit
/// code.
fn failure(error: TransferError) -> CliError {
    match error {
        TransferError::MissingSource(path) => {
            CliError::usage(format!("no database at {}", path.display()))
        }
        TransferError::TargetNotPostgres => CliError::usage(error.to_string()),
        // Before COMMIT: the transaction was rolled back, or never begun.
        TransferError::Failed(message) => {
            CliError::failure(format!("{message}; nothing was committed"))
        }
        // COMMIT itself failed: whether the copy is in the target is not
        // known, the message says so, and nothing may be added that says
        // otherwise. (A refusal carries its report and is printed instead.)
        TransferError::CommitUnknown(_) | TransferError::Refused(_) => {
            CliError::failure(error.to_string())
        }
    }
}

/// The command over both ends: what to print on stdout and the exit code,
/// or the error for stderr. `server_running`: the server answers on its
/// health URL.
pub async fn execute(
    ends: &TransferEnds,
    args: &TransferArgs,
    server_running: bool,
) -> Result<CliOutput, CliError> {
    let (source, target) = (ends.source.as_path(), &ends.target);
    let stopped = server_check(args.dry_run, server_running);
    let mut report = if stopped.ok {
        let outcome = if args.dry_run {
            transfer::plan(source, target).await
        } else {
            transfer::run(source, target).await
        };
        match outcome {
            Ok(report) => report,
            Err(TransferError::Refused(report)) => *report,
            Err(error) => return Err(failure(error)),
        }
    } else {
        // Refused before either database is opened.
        let size_bytes = transfer::source_size(source).unwrap_or(0);
        TransferReport::new(source, size_bytes, false)
    };
    report.target.url_source = Some(ends.url_source);
    report.checks.insert(0, stopped);
    output(&TransferDocument::new(report), args.json)
}

/// `hz-server transfer` against the loaded ends.
pub async fn run(ends: &TransferEnds, args: &TransferArgs) -> Result<CliOutput, CliError> {
    let bind = ends.bind;
    let server_running = tokio::task::spawn_blocking(move || server_answers(bind))
        .await
        .unwrap_or(false);
    execute(ends, args, server_running).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use hz_storage::transfer::{RegisterReport, TableRows};

    use super::*;

    const SECRET_URL: &str =
        "postgres://transferuser:very-secret-password@127.0.0.1:9/transferdb?sslmode=disable";
    /// What must never reach stdout or stderr.
    const URL_PARTS: [&str; 5] = [
        "very-secret-password",
        "transferuser",
        "transferdb",
        "postgres://",
        "127.0.0.1:9",
    ];

    fn parse(args: &[&str]) -> Result<TransferArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    fn lookup(pairs: &[(&'static str, String)]) -> impl Fn(&str) -> Option<String> {
        let pairs = pairs.to_vec();
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
                .or_else(|| (key == "HZ_ENV").then(|| "development".to_owned()))
        }
    }

    fn config(pairs: &[(&'static str, String)]) -> ServerConfig {
        ServerConfig::from_lookup(lookup(pairs)).unwrap()
    }

    fn assert_no_url(text: &str) {
        for part in URL_PARTS {
            assert!(!text.contains(part), "{part} is in: {text}");
        }
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse(&[]).unwrap(),
            TransferArgs {
                from: None,
                env_file: None,
                dry_run: false,
                json: false
            }
        );
        let all = parse(&[
            "--dry-run",
            "--from",
            "backups/46hz-backup-20261127T010000Z.db",
            "--json",
            "--env-file=C:\\46Hz\\hz-server.env",
        ])
        .unwrap();
        assert_eq!(
            all,
            TransferArgs {
                from: Some(PathBuf::from("backups/46hz-backup-20261127T010000Z.db")),
                env_file: Some(PathBuf::from("C:\\46Hz\\hz-server.env")),
                dry_run: true,
                json: true,
            }
        );
        // `--json` goes with and without `--dry-run`.
        assert!(parse(&["--json"]).unwrap().json);
        assert_eq!(
            parse(&["--from=a=b.db"]).unwrap().from,
            Some(PathBuf::from("a=b.db"))
        );
        for (args, message) in [
            (&["--from"][..], "--from needs a path"),
            (&["--from="][..], "--from needs a path"),
            (&["--env-file"][..], "--env-file needs a path"),
            (
                &["--from", "a.db", "--from=b.db"][..],
                "--from is given twice",
            ),
            (
                &["--env-file", "a", "--env-file", "b"][..],
                "--env-file is given twice",
            ),
            (&["--dry-run", "--dry-run"][..], "--dry-run is given twice"),
            (&["--json", "--json"][..], "--json is given twice"),
            (&["--dry-run=yes"][..], "unknown option `--dry-run`"),
            (&["--json=1"][..], "unknown option `--json`"),
            (&["--to", "postgres://x"][..], "unknown option `--to`"),
            (&["--to=postgres://x"][..], "unknown option `--to`"),
            (&["-n"][..], "unknown option `-n`"),
            // An argument that cannot be right is never repeated: the
            // likeliest one is the URL, typed where it does not belong.
            (
                &[SECRET_URL][..],
                "unexpected argument (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
            ),
            (
                &["--dry-run", "now"][..],
                "unexpected argument (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
            ),
            (
                &["--postgres://transferuser:very-secret-password@127.0.0.1:9/transferdb"][..],
                "unknown option (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
            ),
            (
                &["--from", SECRET_URL][..],
                "--from names a file, not a URL (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
            ),
            (
                &["--env-file=postgresql://transferuser@127.0.0.1:9/transferdb"][..],
                "--env-file names a file, not a URL (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
            ),
        ] {
            let refused = parse(args).unwrap_err();
            assert_eq!(refused, message, "{args:?}");
            assert_no_url(&refused);
        }
        // A Windows path is not a URL.
        assert_eq!(
            parse(&["--from", "C:/46Hz/data/46hz.db"]).unwrap().from,
            Some(PathBuf::from("C:/46Hz/data/46hz.db"))
        );
        assert!(
            is_option_name("--dry-run") && !is_option_name("--a:b") && !is_option_name("--a@b")
        );
    }

    #[test]
    fn from_is_resolved_where_the_command_was_started() {
        let args = absolute_from(parse(&["--from", "copy.db"]).unwrap()).unwrap();
        let from = args.from.unwrap();
        assert!(from.is_absolute(), "{}", from.display());
        assert_eq!(from, std::env::current_dir().unwrap().join("copy.db"));
        assert_eq!(absolute_from(parse(&[]).unwrap()).unwrap().from, None);
    }

    #[test]
    fn both_ends_come_from_one_lookup() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("46hz.db");
        std::fs::write(&database, b"").unwrap();
        let copy = dir.path().join("copy.db");
        std::fs::write(&copy, b"").unwrap();
        let embedded = [
            ("HZ_DATABASE_PATH", database.to_string_lossy().into_owned()),
            ("DATABASE_URL", SECRET_URL.to_owned()),
            ("DATABASE_POOL_MAX", "3".to_owned()),
            ("DATABASE_CONNECT_TIMEOUT_MS", "750".to_owned()),
            ("HZ_BIND", "127.0.0.1:4747".to_owned()),
        ];

        let from_file = UrlSource::EnvironmentFile;
        let from_process = UrlSource::ProcessEnvironment;

        // The embedded engine in use: the configuration has dropped the
        // URL, the lookup still has it.
        let both = ends(None, &config(&embedded), from_file, lookup(&embedded)).unwrap();
        assert_eq!(both.source, database);
        assert_eq!(both.url_source, UrlSource::EnvironmentFile);
        assert_eq!(both.bind.to_string(), "127.0.0.1:4747");
        assert_eq!(
            both.target,
            StorageConfig::Postgres {
                url: SECRET_URL.to_owned(),
                max_connections: 3,
                connect_timeout: Duration::from_millis(750),
                idle_timeout: Duration::from_millis(hz_storage::config::DEFAULT_IDLE_TIMEOUT_MS),
                schema: None,
            }
        );
        assert_no_url(&format!("{both:?}"));
        // `--from` wins over the configured path.
        let named = ends(
            Some(&copy),
            &config(&embedded),
            from_process,
            lookup(&embedded),
        )
        .unwrap();
        assert_eq!(named.source, copy);
        assert_eq!(named.url_source, UrlSource::ProcessEnvironment);

        // No URL anywhere: the message names the place that was looked at.
        let no_url = [("HZ_DATABASE_PATH", database.to_string_lossy().into_owned())];
        assert_eq!(
            ends(None, &config(&no_url), from_process, lookup(&no_url)).unwrap_err(),
            NO_TARGET
        );
        assert_eq!(
            ends(None, &config(&no_url), from_file, lookup(&no_url)).unwrap_err(),
            NO_TARGET_IN_FILE
        );
        // An empty value is no URL either.
        let blank = [
            ("HZ_DATABASE_PATH", database.to_string_lossy().into_owned()),
            ("DATABASE_URL", "  ".to_owned()),
        ];
        assert_eq!(
            ends(None, &config(&blank), from_file, lookup(&blank)).unwrap_err(),
            NO_TARGET_IN_FILE
        );
        for message in [NO_TARGET, NO_TARGET_IN_FILE] {
            assert!(message.starts_with("DATABASE_URL is not set"), "{message}");
            assert!(
                message.contains("`hz-server config set --env-file <path> --stdin`"),
                "{message}"
            );
        }
        assert!(NO_TARGET_IN_FILE.contains("never from the process environment"));
        // A URL that is not PostgreSQL's is refused and not repeated.
        let sqlite = [
            ("HZ_DATABASE_PATH", database.to_string_lossy().into_owned()),
            (
                "DATABASE_URL",
                "sqlite://very-secret-password/transferdb".to_owned(),
            ),
        ];
        let refused = ends(None, &config(&sqlite), from_file, lookup(&sqlite)).unwrap_err();
        assert!(
            refused.contains("not a PostgreSQL connection URL"),
            "{refused}"
        );
        assert_no_url(&refused);

        // PostgreSQL already in use (compose): the source must be named.
        let postgres = [
            ("HZ_DB_ENGINE", "postgres".to_owned()),
            ("HZ_DATABASE_PATH", database.to_string_lossy().into_owned()),
            ("DATABASE_URL", SECRET_URL.to_owned()),
        ];
        let unnamed = ends(None, &config(&postgres), from_process, lookup(&postgres)).unwrap_err();
        assert!(unnamed.contains("--from <file>"), "{unnamed}");
        assert_no_url(&unnamed);
        let named = ends(
            Some(&copy),
            &config(&postgres),
            from_process,
            lookup(&postgres),
        )
        .unwrap();
        assert_eq!(named.source, copy);

        // A source that does not exist is never created.
        let missing = dir.path().join("data").join("46hz.db");
        let absent = [
            ("HZ_DATABASE_PATH", missing.to_string_lossy().into_owned()),
            ("DATABASE_URL", SECRET_URL.to_owned()),
        ];
        let refused = ends(None, &config(&absent), from_file, lookup(&absent)).unwrap_err();
        assert!(refused.starts_with("no database at "), "{refused}");
        assert_no_url(&refused);
        let refused = ends(
            Some(&dir.path().join("typo.db")),
            &config(&embedded),
            from_file,
            lookup(&embedded),
        )
        .unwrap_err();
        assert!(refused.contains("typo.db"), "{refused}");
        assert!(!missing.exists() && !dir.path().join("typo.db").exists());
    }

    /// Where the URL is read. With `--env-file` it is that file and nothing
    /// else: a `DATABASE_URL` left in the shell of whoever runs the command
    /// never becomes the database every letter is copied to.
    #[test]
    fn the_url_comes_from_the_environment_file_or_from_the_process_never_both() {
        const SHELL_URL: &str = "postgres://shelluser:shell-secret@other-host:5432/shelldb";
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("46hz.db");
        std::fs::write(&database, b"").unwrap();
        let path = database.to_string_lossy().into_owned();
        let process = |key: &str| match key {
            "DATABASE_URL" => Some(SHELL_URL.to_owned()),
            "DATABASE_POOL_MAX" => Some("7".to_owned()),
            "HZ_ENV" => Some("development".to_owned()),
            _ => None,
        };
        let url_of = |ends: &TransferEnds| match &ends.target {
            StorageConfig::Postgres {
                url,
                max_connections,
                ..
            } => (url.clone(), *max_connections),
            StorageConfig::Embedded { .. } => panic!("the target is PostgreSQL"),
        };

        // The file names the target: the file's URL, whatever the shell has.
        let file = vec![
            ("HZ_DATABASE_PATH".to_owned(), path.clone()),
            ("DATABASE_URL".to_owned(), SECRET_URL.to_owned()),
        ];
        let settings = config(&[("HZ_DATABASE_PATH", path.clone())]);
        let (source, get) = target_lookup(Some(file.as_slice()), process);
        assert_eq!(source, UrlSource::EnvironmentFile);
        assert_eq!(get("DATABASE_URL").as_deref(), Some(SECRET_URL));
        let both = ends(None, &settings, source, get).unwrap();
        assert_eq!(both.url_source, UrlSource::EnvironmentFile);
        // Every other variable still falls back to the process environment.
        assert_eq!(url_of(&both), (SECRET_URL.to_owned(), 7));

        // The file does not name it (the step that stores it failed or was
        // skipped): refused, although the shell has a URL, and that URL is
        // neither used nor shown.
        let file = vec![("HZ_DATABASE_PATH".to_owned(), path.clone())];
        let (source, get) = target_lookup(Some(file.as_slice()), process);
        assert_eq!(source, UrlSource::EnvironmentFile);
        assert_eq!(get("DATABASE_URL"), None);
        assert_eq!(get("DATABASE_POOL_MAX").as_deref(), Some("7"));
        let refused = ends(None, &settings, source, get).unwrap_err();
        assert_eq!(refused, NO_TARGET_IN_FILE);
        for part in ["shell-secret", "shelluser", "shelldb", "other-host"] {
            assert!(!refused.contains(part), "{part} is in: {refused}");
        }
        // An empty value in the file does not fall back either.
        let file = vec![
            ("HZ_DATABASE_PATH".to_owned(), path.clone()),
            ("DATABASE_URL".to_owned(), String::new()),
        ];
        let (source, get) = target_lookup(Some(file.as_slice()), process);
        assert_eq!(
            ends(None, &settings, source, get).unwrap_err(),
            NO_TARGET_IN_FILE
        );

        // No file (compose, containers): the process environment it is.
        let (source, get) = target_lookup(None, process);
        assert_eq!(source, UrlSource::ProcessEnvironment);
        let both = ends(None, &settings, source, get).unwrap();
        assert_eq!(both.url_source, UrlSource::ProcessEnvironment);
        assert_eq!(url_of(&both), (SHELL_URL.to_owned(), 7));
        // ... and without a URL there, the message says where to put one.
        let (source, get) = target_lookup(None, |key: &str| {
            (key == "HZ_ENV").then(|| "development".to_owned())
        });
        assert_eq!(ends(None, &settings, source, get).unwrap_err(), NO_TARGET);
    }

    fn committed_report() -> TransferReport {
        let mut report = TransferReport::new(Path::new("C:\\46Hz\\data\\46hz.db"), 409_600, false);
        report.committed = true;
        report.source.schema_version = Some(17);
        report.target.url_source = Some(UrlSource::EnvironmentFile);
        report.target.schema_version = Some(17);
        report.target.schema_created = true;
        report.tables = vec![
            TableRows {
                name: "users".into(),
                rows: 12,
            },
            TableRows {
                name: "letters".into(),
                rows: 30,
            },
        ];
        report.total_rows = 42;
        report.register = Some(RegisterReport {
            entries: 2,
            head_seq: 2,
            head_hash: "ab".repeat(32),
            verified: true,
        });
        report.checks = vec![
            Check::new(
                check_code::SOURCE_SCHEMA_VERSION,
                true,
                "schema version 17, the one this build writes",
            ),
            Check::new(
                check_code::ROW_COUNTS,
                true,
                "42 rows in 24 tables, the same on both sides",
            ),
        ];
        report
    }

    #[test]
    fn the_json_report_has_the_documented_shape() {
        let mut report = committed_report();
        report.checks.insert(0, server_check(false, false));
        let document = TransferDocument::new(report);
        assert_eq!(document.exit_code(), 0);
        let json = serde_json::to_value(&document).unwrap();
        let steps = json["nextSteps"].as_array().unwrap().clone();
        assert_eq!(steps.len(), 4);
        assert_eq!(
            json,
            serde_json::json!({
                "dryRun": false,
                "committed": true,
                "source": {
                    "path": "C:\\46Hz\\data\\46hz.db",
                    "schemaVersion": 17,
                    "sizeBytes": 409_600,
                },
                "target": {
                    "engine": "postgres",
                    "urlSource": "environment file",
                    "schemaVersion": 17,
                    "schemaCreated": true,
                },
                "tables": [
                    { "name": "users", "rows": 12 },
                    { "name": "letters", "rows": 30 },
                ],
                "totalRows": 42,
                "register": {
                    "entries": 2,
                    "headSeq": 2,
                    "headHash": "ab".repeat(32),
                    "verified": true,
                },
                "checks": [
                    {
                        "code": "SERVER_STOPPED",
                        "ok": true,
                        "detail": "no server answers on this installation's address",
                    },
                    {
                        "code": "SOURCE_SCHEMA_VERSION",
                        "ok": true,
                        "detail": "schema version 17, the one this build writes",
                    },
                    {
                        "code": "ROW_COUNTS",
                        "ok": true,
                        "detail": "42 rows in 24 tables, the same on both sides",
                    },
                ],
                "nextSteps": steps,
            })
        );
        // The next steps: the switch, the check, the backup, the old file.
        let steps: Vec<&str> = steps.iter().map(|s| s.as_str().unwrap()).collect();
        assert!(
            steps[0].starts_with("Set HZ_DB_ENGINE=postgres with `hz-server config set --stdin`")
        );
        for name in [
            "HZ_MIGRATION_CODE_PEPPER",
            "HZ_SESSION_SECRET",
            "HZ_SETTINGS_ENCRYPTION_KEY",
            "HZ_WEBAUTHN_RP_ID",
            "seal keys",
        ] {
            assert!(steps[0].contains(name), "{name}");
        }
        assert_eq!(
            steps[1],
            format!(
                "Start the service. `hz-server verify-register` must print the same head as this report: entry 2 {}.",
                "ab".repeat(32)
            )
        );
        assert!(steps[2].contains("pg_dump") && steps[2].contains("restore drill"));
        assert!(steps[3].contains("rollback") && steps[3].contains("46hz-backup-*.db"));
        assert!(
            steps[3].contains("what was deleted or revoked there since the switch comes back"),
            "{}",
            steps[3]
        );

        let text = document.to_text();
        assert!(
            text.starts_with(
                "transferred 42 rows in 2 tables to PostgreSQL: verified and committed\n"
            ),
            "{text}"
        );
        assert!(text.contains("source: C:\\46Hz\\data\\46hz.db (409600 bytes, schema version 17)"));
        assert!(
            text.contains(
                "\ntarget: PostgreSQL (DATABASE_URL from the environment file, schema version 17, schema created by this run)\n"
            ),
            "{text}"
        );
        assert!(text.contains(&format!(
            "register: 2 entries, head: entry 2 {}",
            "ab".repeat(32)
        )));
        assert!(
            text.contains(&format!(
                "\n  {:<26}{:>10}\n  {:<26}{:>10}\n",
                "users", 12, "letters", 30
            )),
            "{text}"
        );
        assert!(text.contains("\n  ok    ROW_COUNTS: 42 rows in 24 tables"));
        assert!(text.contains("\nnext steps:\n  1. Set HZ_DB_ENGINE=postgres"));
        assert!(text.contains("\n  4. The SQLite file is the rollback"));
    }

    /// The likely state of a first transfer: no request from an authority
    /// yet, so the register is empty. `hz-server verify-register` prints no
    /// head then ("the disclosure register is empty (nothing to verify)"),
    /// and nothing may ask the operator to compare one.
    #[test]
    fn an_empty_register_asks_for_no_head_to_be_compared() {
        let empty = RegisterReport {
            entries: 0,
            head_seq: 0,
            head_hash: "0".repeat(64),
            verified: true,
        };
        for dry_run in [false, true] {
            let mut report = committed_report();
            report.dry_run = dry_run;
            report.committed = !dry_run;
            report.register = Some(empty.clone());
            let document = TransferDocument::new(report);
            assert_eq!(document.exit_code(), 0);
            assert_eq!(document.next_steps.len(), 4);
            assert_eq!(
                document.next_steps[1],
                "Start the service. The disclosure register is empty: `hz-server verify-register` must say so too."
            );
            let text = document.to_text();
            assert!(text.contains("\nregister: empty (0 entries)\n"), "{text}");
            let zeros = "0".repeat(64);
            for asked in ["head", zeros.as_str(), "entry 0"] {
                assert!(!text.contains(asked), "{asked} is in: {text}");
            }
            // The document still carries what the storage layer read.
            let json = serde_json::to_value(&document).unwrap();
            assert_eq!(
                json["register"],
                serde_json::json!({
                    "entries": 0,
                    "headSeq": 0,
                    "headHash": "0".repeat(64),
                    "verified": true,
                })
            );
            assert!(
                !json["nextSteps"][1].as_str().unwrap().contains("head"),
                "{json}"
            );
        }
        // A register whose first entry is broken counts no entry either,
        // and is not empty: the line says what does not verify.
        let mut report = committed_report();
        report.committed = false;
        report.register = Some(RegisterReport {
            verified: false,
            ..empty
        });
        report.checks.push(Check::new(
            check_code::SOURCE_REGISTER,
            false,
            "the disclosure register does not verify at entry 1",
        ));
        let text = TransferDocument::new(report).to_text();
        assert!(
            text.contains("register: 0 entries, head: entry 0")
                && text.contains("do NOT continue the chain"),
            "{text}"
        );
        assert!(!text.contains("register: empty"), "{text}");
    }

    /// What stderr says when a transfer ends without a report. "nothing was
    /// committed" is added to every failure before COMMIT and never to a
    /// failed COMMIT, whose outcome is not known.
    #[test]
    fn only_a_failure_before_the_commit_says_that_nothing_was_committed() {
        let before = failure(TransferError::Failed(
            "PostgreSQL: table letters could not be written: the connection failed (connection reset)"
                .to_owned(),
        ));
        assert_eq!(before.exit_code, 1);
        assert_eq!(
            before.message,
            "PostgreSQL: table letters could not be written: the connection failed (connection reset); nothing was committed"
        );

        let unknown = failure(TransferError::CommitUnknown(
            "database error: error communicating with database".to_owned(),
        ));
        assert_eq!(unknown.exit_code, 1);
        assert_eq!(
            unknown.message,
            "the commit of the copy failed (database error: error communicating with database), so it is not known whether the copy was committed: check the PostgreSQL database before another attempt (if it holds rows it holds the whole copy, every letter included: drop and recreate it first, since a transfer refuses a database that holds rows)"
        );
        assert!(
            !unknown.message.contains("nothing was committed"),
            "{}",
            unknown.message
        );

        // The two usage errors.
        let missing = failure(TransferError::MissingSource(PathBuf::from("data/46hz.db")));
        assert_eq!(missing.exit_code, 2);
        assert!(missing.message.starts_with("no database at "));
        assert_eq!(failure(TransferError::TargetNotPostgres).exit_code, 2);
    }

    #[test]
    fn a_refusal_and_a_dry_run_read_differently() {
        // A refusal: the report, the failed check, no next step, exit 1.
        let mut report = committed_report();
        report.committed = false;
        report.target.schema_created = false;
        report.checks.push(Check::new(
            check_code::TARGET_EMPTY,
            false,
            "the database already holds rows (support_resources: 10 rows)",
        ));
        let document = TransferDocument::new(report);
        assert_eq!(document.exit_code(), 1);
        assert!(document.next_steps.is_empty());
        let text = document.to_text();
        assert!(
            text.starts_with(
                "the transfer was refused (1 of 3 checks failed): nothing was committed\n"
            ),
            "{text}"
        );
        assert!(text.contains("\n  FAIL  TARGET_EMPTY: the database already holds rows"));
        assert!(!text.contains("next"), "{text}");
        assert_eq!(
            serde_json::to_value(&document).unwrap()["nextSteps"],
            serde_json::json!([])
        );

        // A dry run that passed: the same steps, after the transfer itself.
        let mut report = committed_report();
        report.dry_run = true;
        report.committed = false;
        report.target.schema_version = Some(0);
        report.target.schema_created = false;
        report.checks.insert(0, server_check(true, true));
        let document = TransferDocument::new(report);
        assert_eq!(
            document.exit_code(),
            0,
            "a dry run is allowed next to a running server"
        );
        assert_eq!(document.next_steps.len(), 4);
        let text = document.to_text();
        assert!(
            text.starts_with("dry run: every check passed; nothing was written\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "target: PostgreSQL (DATABASE_URL from the environment file, schema version 0)"
            ),
            "{text}"
        );
        assert!(text.contains("SERVER_STOPPED: the server is running, which a dry run allows"));
        assert!(text.contains(
            "\nnext: stop the service and run the same command without --dry-run; after that:\n  1. "
        ));

        // A dry run that found something.
        let mut report = committed_report();
        report.dry_run = true;
        report.committed = false;
        report.register = None;
        report.tables.clear();
        report.source.schema_version = Some(16);
        report.target.url_source = Some(UrlSource::ProcessEnvironment);
        report.target.schema_version = None;
        report.target.schema_created = false;
        report.checks = vec![Check::new(
            check_code::SOURCE_SCHEMA_VERSION,
            false,
            "schema version 16 is not the one this build writes",
        )];
        let text = TransferDocument::new(report).to_text();
        assert!(
            text.starts_with("dry run: 1 of 1 checks failed; nothing was written\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "\ntarget: PostgreSQL (DATABASE_URL from the process environment, not read)\n"
            ),
            "{text}"
        );
        assert!(
            !text.contains("register:") && !text.contains("rows:"),
            "{text}"
        );

        // The three answers of the server check.
        assert!(server_check(false, false).ok && server_check(true, false).ok);
        let running = server_check(false, true);
        assert!(!running.ok && running.code == "SERVER_STOPPED");
        assert!(running.detail.contains("stop the service first"));
        assert!(
            running
                .detail
                .contains("rows written after the copy would be lost")
        );
    }

    fn unreachable_target() -> StorageConfig {
        StorageConfig::Postgres {
            url: SECRET_URL.to_owned(),
            max_connections: 2,
            connect_timeout: Duration::from_millis(400),
            idle_timeout: Duration::from_secs(1),
            schema: None,
        }
    }

    fn args(dry_run: bool, json: bool) -> TransferArgs {
        TransferArgs {
            from: None,
            env_file: None,
            dry_run,
            json,
        }
    }

    /// Both ends as [`load`] hands them over, the URL read from the
    /// service's environment file.
    fn ends_of(source: &Path, target: StorageConfig) -> TransferEnds {
        TransferEnds {
            source: source.to_path_buf(),
            target,
            url_source: UrlSource::EnvironmentFile,
            bind: "127.0.0.1:4646".parse().unwrap(),
        }
    }

    #[tokio::test]
    async fn a_running_server_refuses_the_transfer_before_anything_is_opened() {
        let dir = tempfile::TempDir::new().unwrap();
        // Not even a database: the refusal comes first.
        let source = dir.path().join("46hz.db");
        std::fs::write(&source, b"not a database").unwrap();
        let mut ends = ends_of(&source, unreachable_target());
        let refused = execute(&ends, &args(false, true), true).await.unwrap();
        assert_eq!(refused.exit_code, 1);
        assert_no_url(&refused.text);
        let json: serde_json::Value = serde_json::from_str(&refused.text).unwrap();
        assert_eq!(json["committed"], false);
        assert_eq!(json["dryRun"], false);
        assert_eq!(json["source"]["sizeBytes"], 14);
        assert_eq!(json["source"]["schemaVersion"], serde_json::Value::Null);
        // Where the URL was read is said even when nothing was opened.
        assert_eq!(
            json["target"],
            serde_json::json!({
                "engine": "postgres",
                "urlSource": "environment file",
                "schemaVersion": null,
                "schemaCreated": false,
            })
        );
        assert_eq!(json["register"], serde_json::Value::Null);
        assert_eq!(json["tables"], serde_json::json!([]));
        assert_eq!(json["nextSteps"], serde_json::json!([]));
        assert_eq!(json["checks"].as_array().unwrap().len(), 1);
        assert_eq!(json["checks"][0]["code"], "SERVER_STOPPED");
        assert_eq!(json["checks"][0]["ok"], false);
        ends.url_source = UrlSource::ProcessEnvironment;
        let text = execute(&ends, &args(false, false), true).await.unwrap();
        assert_eq!(text.exit_code, 1);
        assert!(
            text.text
                .contains("FAIL  SERVER_STOPPED: the server is running")
        );
        assert!(
            text.text.contains(
                "\ntarget: PostgreSQL (DATABASE_URL from the process environment, not read)\n"
            ),
            "{}",
            text.text
        );
        assert_no_url(&text.text);
        assert_eq!(std::fs::read(&source).unwrap(), b"not a database");
    }

    #[tokio::test]
    async fn failures_name_nothing_of_the_url() {
        let dir = tempfile::TempDir::new().unwrap();
        // No source file: a usage error (exit 2), and nothing is created.
        let missing = dir.path().join("data").join("46hz.db");
        for dry_run in [true, false] {
            let ends = ends_of(&missing, unreachable_target());
            let error = execute(&ends, &args(dry_run, true), false)
                .await
                .unwrap_err();
            assert_eq!(error.exit_code, 2);
            assert!(
                error.message.starts_with("no database at "),
                "{}",
                error.message
            );
            assert_no_url(&error.message);
        }
        assert!(!missing.exists() && !dir.path().join("data").exists());

        // A migrated source and a target nobody answers on: the copy failed
        // (exit 1), and the error names no part of the URL.
        let (storage, source_dir) = hz_storage::testing::temp_storage().await;
        let source = source_dir.path().join("46hz-test.db");
        hz_storage::testing::close_and_settle(storage, &source).await;
        let before = std::fs::read(&source).unwrap();
        for dry_run in [true, false] {
            let ends = ends_of(&source, unreachable_target());
            let error = execute(&ends, &args(dry_run, false), false)
                .await
                .unwrap_err();
            assert_eq!(error.exit_code, 1);
            assert!(
                error
                    .message
                    .starts_with("cannot connect to the PostgreSQL database"),
                "{}",
                error.message
            );
            assert!(error.message.ends_with("; nothing was committed"));
            assert_no_url(&error.message);
        }
        // The embedded engine is not a target.
        let ends = ends_of(
            &source,
            StorageConfig::embedded(dir.path().join("other.db")),
        );
        let error = execute(&ends, &args(false, false), false)
            .await
            .unwrap_err();
        assert_eq!(error.exit_code, 2);
        assert!(!dir.path().join("other.db").exists());
        assert_eq!(std::fs::read(&source).unwrap(), before);
    }

    /// The command end to end, in process (a spawned binary cannot be given
    /// a test schema): a dry run, the transfer, and the refusal of a second
    /// one. Skipped without `HZ_TEST_DATABASE_URL`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_command_transfers_into_an_empty_postgres_schema() {
        let Some(target) = hz_storage::testing::postgres_test_config().await else {
            eprintln!(
                "skipped the_command_transfers_into_an_empty_postgres_schema: HZ_TEST_DATABASE_URL is not set"
            );
            return;
        };
        use hz_storage::StorageEngine;
        let StorageConfig::Postgres { url, .. } = &target else {
            unreachable!("a PostgreSQL test configuration");
        };
        let url = url.clone();
        let (storage, dir) = hz_storage::testing::temp_storage().await;
        let author =
            hz_storage::testing::create_user(&storage, hz_storage::testing::base_time()).await;
        hz_storage::testing::create_approved_letter(
            &storage,
            &author.id,
            hz_storage::testing::base_time(),
        )
        .await;
        let source = dir.path().join("46hz-test.db");
        hz_storage::testing::close_and_settle(storage, &source).await;
        let before = std::fs::read(&source).unwrap();

        let ends = ends_of(&source, target.clone());

        // The dry run, next to a running server.
        let planned = execute(&ends, &args(true, true), true).await.unwrap();
        assert_eq!(planned.exit_code, 0, "{}", planned.text);
        assert!(!planned.text.contains(&url));
        let json: serde_json::Value = serde_json::from_str(&planned.text).unwrap();
        assert_eq!(json["dryRun"], true);
        assert_eq!(json["committed"], false);
        assert_eq!(json["target"]["schemaVersion"], 0);
        assert_eq!(json["target"]["urlSource"], "environment file");
        // No request from an authority yet: nothing asks for a head.
        assert_eq!(json["register"]["entries"], 0);
        assert_eq!(
            json["nextSteps"][1],
            "Start the service. The disclosure register is empty: `hz-server verify-register` must say so too."
        );
        assert_eq!(json["checks"][0]["code"], "SERVER_STOPPED");
        assert_eq!(json["tables"].as_array().unwrap().len(), 24);
        assert_eq!(json["nextSteps"].as_array().unwrap().len(), 4);

        // The transfer, with the server stopped.
        let done = execute(&ends, &args(false, true), false).await.unwrap();
        assert_eq!(done.exit_code, 0, "{}", done.text);
        assert!(!done.text.contains(&url));
        let json: serde_json::Value = serde_json::from_str(&done.text).unwrap();
        assert_eq!(json["committed"], true);
        assert_eq!(json["target"]["schemaCreated"], true);
        assert_eq!(json["target"]["urlSource"], "environment file");
        assert_eq!(
            json["tables"][0],
            serde_json::json!({ "name": "users", "rows": 1 })
        );
        assert_eq!(json["register"]["verified"], true);
        assert_eq!(json["register"]["headSeq"], 0);
        let checks = json["checks"].as_array().unwrap();
        assert_eq!(checks.len(), 18, "{checks:?}");
        assert!(checks.iter().all(|check| check["ok"] == true));
        assert_eq!(
            std::fs::read(&source).unwrap(),
            before,
            "the source is only read"
        );

        // Again: refused, as text, with exit 1 and the report on stdout.
        let again = execute(&ends, &args(false, false), false).await.unwrap();
        assert_eq!(again.exit_code, 1);
        assert!(again.text.contains("FAIL  TARGET_EMPTY"), "{}", again.text);
        assert!(again.text.contains("users: 1 row"), "{}", again.text);
        assert!(
            again.text.contains(
                "target: PostgreSQL (DATABASE_URL from the environment file, schema version "
            ),
            "{}",
            again.text
        );
        assert!(
            again.text.contains("\nregister: empty (0 entries)\n"),
            "{}",
            again.text
        );
        assert!(!again.text.contains(&url) && !again.text.contains("next"));

        // The copied database serves.
        let copied = hz_storage::connect(&target).await.unwrap();
        assert!(copied.get_user(&author.id).await.unwrap().is_some());
        hz_storage::testing::drop_test_schema(copied).await;
    }
}
