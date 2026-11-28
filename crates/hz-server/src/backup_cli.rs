//! `hz-server backup`: a consistent copy of the embedded database, made next
//! to a running server (compliance plan P13).
//!
//! ```text
//! hz-server backup --out <dir> [--env-file <path>] [--json]
//! ```
//!
//! The copy is `<out>/46hz-backup-<yyyymmddThhmmssZ>.db` with
//! `<copy>.sha256` beside it ([`hz_storage::backup`]): taken with SQLite's
//! `VACUUM INTO` from one read transaction (never a file copy of the WAL
//! database), private to the account that runs the command (on Windows also
//! SYSTEM and Administrators), checked with `PRAGMA integrity_check`, flushed
//! and hashed. stdout says where it went, its size and its SHA-256 (one JSON
//! object with `--json`, for `Backup-Hz46.ps1` and the server manager app);
//! errors go to stderr. Nothing is overwritten, and a failed copy leaves
//! nothing behind.
//!
//! The copy holds everything the database holds (letter text, sealed
//! origins, credential digests): keep it as private as the database, and no
//! longer than the retention the privacy policy promises (`Backup-Hz46.ps1`
//! prunes copies after 30 days by default), so a backup does not outlive a
//! record deleted on schedule. Keys and the environment file are never part
//! of it.
//!
//! Exit codes: 0 written, 1 the copy failed (a missing database included),
//! 2 a usage error or a PostgreSQL server (its backups are `pg_dump`'s job;
//! the connection URL is never printed). With `--env-file` (the Windows
//! service's environment file) the command works from that file's folder,
//! like `hz-server staff`; a relative `--out` still means the folder the
//! command was started in.

use std::path::{Path, PathBuf};

use chrono::Utc;
use hz_platform::private_fs::broad_access;
use hz_storage::StorageConfig;
use hz_storage::backup::{EmbeddedBackup, backup_embedded};
use serde::Serialize;

use crate::api::rfc3339;
use crate::config::ServerConfig;
use crate::staff_cli::ensure_database_exists;

pub const USAGE: &str = "hz-server backup --out <dir> [--env-file <path>] [--json]";

/// What a PostgreSQL server is told instead of a backup.
pub const POSTGRES_REFUSAL: &str = "hz-server backup copies the embedded SQLite database only, and this server uses PostgreSQL (HZ_DB_ENGINE=postgres), so nothing was written. Back PostgreSQL up with its own tool, as the database owner on the database host, for example `pg_dump --format=custom --file 46hz-<date>.dump <database>` (restore it with `pg_restore`); keep the dump as private as the database (it holds letters and sealed origins) and delete dumps after 30 days, like the embedded backups.";

/// `hz-server backup …`, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupArgs {
    /// The folder the copy is written to (created private when missing).
    pub out: PathBuf,
    pub env_file: Option<PathBuf>,
    /// Print the report as JSON (one object) instead of text.
    pub json: bool,
}

/// Parses the arguments after `backup`.
pub fn parse_args(args: &[String]) -> Result<BackupArgs, String> {
    let mut out = None;
    let mut env_file = None;
    let mut json = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "--out" | "--env-file" => {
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
                let slot = if flag == "--out" {
                    &mut out
                } else {
                    &mut env_file
                };
                if slot.replace(PathBuf::from(value)).is_some() {
                    return Err(format!("{flag} is given twice"));
                }
            }
            "--json" if inline.is_none() => json = true,
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    let out = out.ok_or("backup needs --out <dir>: the folder the copy is written to")?;
    Ok(BackupArgs {
        out,
        env_file,
        json,
    })
}

/// Makes `--out` absolute against the folder the command was started in,
/// before `--env-file` moves the process to the service's folder.
pub fn absolute_out(mut args: BackupArgs) -> Result<BackupArgs, String> {
    args.out = std::path::absolute(&args.out)
        .map_err(|error| format!("cannot resolve {}: {error}", args.out.display()))?;
    Ok(args)
}

/// Why no backup was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupFailure {
    /// The command does not apply (a PostgreSQL server, `--out` names a
    /// file): exit code 2.
    Refused(String),
    /// The copy could not be made: exit code 1.
    Failed(String),
}

impl BackupFailure {
    /// The process exit code for this failure.
    pub fn exit_code(&self) -> u8 {
        match self {
            BackupFailure::Refused(_) => 2,
            BackupFailure::Failed(_) => 1,
        }
    }

    /// What is printed on stderr.
    pub fn message(&self) -> &str {
        match self {
            BackupFailure::Refused(message) | BackupFailure::Failed(message) => message,
        }
    }
}

/// What `hz-server backup --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupReport {
    /// `embedded` (a PostgreSQL server is refused).
    pub engine: String,
    /// The copy (absolute path).
    pub path: String,
    /// Its file name (`46hz-backup-<yyyymmddThhmmssZ>.db`).
    pub file_name: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// Its SHA-256, lowercase hex.
    pub sha256: String,
    /// The checksum file beside it (`<path>.sha256`, `sha256sum` format).
    pub checksum_path: String,
    /// The schema version recorded in the copy.
    pub schema_version: i64,
    /// When it was taken (RFC 3339 UTC with milliseconds); the file name
    /// carries the same second.
    pub created_at: String,
    /// `ok`: the copy passed `PRAGMA integrity_check` (a copy that fails is
    /// removed and the command exits 1).
    pub integrity: String,
    /// Things the operator should know (an existing folder other users can
    /// read, a copy on the database's own drive); empty when there are none.
    pub warnings: Vec<String>,
}

impl BackupReport {
    pub fn new(backup: &EmbeddedBackup, warnings: Vec<String>) -> Self {
        Self {
            engine: "embedded".to_owned(),
            path: backup.path.to_string_lossy().into_owned(),
            file_name: backup
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            bytes: backup.bytes,
            sha256: backup.sha256.clone(),
            checksum_path: backup.checksum_path.to_string_lossy().into_owned(),
            schema_version: backup.schema_version,
            created_at: rfc3339(backup.created_at),
            integrity: "ok".to_owned(),
            warnings,
        }
    }

    /// The report as an operator reads it.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "backed up the embedded database to {}\nsize:     {} bytes\nsha256:   {}\nchecksum: {}\nschema version {}, integrity check {}, taken {}",
            self.path,
            self.bytes,
            self.sha256,
            self.checksum_path,
            self.schema_version,
            self.integrity,
            self.created_at
        );
        for warning in &self.warnings {
            out.push_str(&format!("\nwarning: {warning}"));
        }
        out
    }
}

/// Whether `a` and `b` are on the same drive; `None` when it cannot be told.
#[cfg(unix)]
fn same_drive(a: &Path, b: &Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    Some(std::fs::metadata(a).ok()?.dev() == std::fs::metadata(b).ok()?.dev())
}

/// Whether `a` and `b` are on the same drive (the same drive letter or UNC
/// share); `None` when it cannot be told.
#[cfg(windows)]
fn same_drive(a: &Path, b: &Path) -> Option<bool> {
    use std::path::Component;
    let root = |path: &Path| -> Option<String> {
        match std::path::absolute(path).ok()?.components().next()? {
            Component::Prefix(prefix) => {
                Some(prefix.as_os_str().to_string_lossy().to_ascii_uppercase())
            }
            _ => None,
        }
    };
    Some(root(a)? == root(b)?)
}

#[cfg(not(any(unix, windows)))]
fn same_drive(_a: &Path, _b: &Path) -> Option<bool> {
    None
}

/// What the operator should know about where the copy went.
fn warnings(database: &Path, out: &Path, existed: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    if existed && broad_access(out).is_ok_and(|access| access.read) {
        warnings.push(format!(
            "other users can read {}: the backup files themselves are private, but keep backups in a folder only Administrators can open",
            out.display()
        ));
    }
    if same_drive(database, out) == Some(true) {
        warnings.push(
            "the backup is on the same drive as the database: also copy it to another disk or PC, or one disk failure loses both"
                .to_owned(),
        );
    }
    warnings
}

/// `hz-server backup` against the configured database: what to print on
/// stdout. The live database is only read.
pub async fn run(config: &ServerConfig, args: &BackupArgs) -> Result<String, BackupFailure> {
    let StorageConfig::Embedded { path } = &config.storage else {
        return Err(BackupFailure::Refused(POSTGRES_REFUSAL.to_owned()));
    };
    if args.out.exists() && !args.out.is_dir() {
        return Err(BackupFailure::Refused(format!(
            "--out {} is a file: name the folder the copy is written to",
            args.out.display()
        )));
    }
    ensure_database_exists(config).map_err(BackupFailure::Failed)?;
    let database = std::path::absolute(path).unwrap_or_else(|_| path.clone());
    let existed = args.out.is_dir();
    let backup = backup_embedded(&database, &args.out, Utc::now())
        .await
        .map_err(|error| BackupFailure::Failed(error.to_string()))?;
    let report = BackupReport::new(&backup, warnings(&database, &args.out, existed));
    if args.json {
        serde_json::to_string_pretty(&report)
            .map_err(|error| BackupFailure::Failed(error.to_string()))
    } else {
        Ok(report.to_text())
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeZone};

    use super::*;

    fn parse(args: &[&str]) -> Result<BackupArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    fn config(pairs: &[(&'static str, String)]) -> ServerConfig {
        let pairs = pairs.to_vec();
        ServerConfig::from_lookup(move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
                .or_else(|| (key == "HZ_ENV").then(|| "development".to_owned()))
        })
        .unwrap()
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse(&["--out", "backups"]).unwrap(),
            BackupArgs {
                out: PathBuf::from("backups"),
                env_file: None,
                json: false,
            }
        );
        let full = BackupArgs {
            out: PathBuf::from(r"D:\46hz-backups"),
            env_file: Some(PathBuf::from("hz-server.env")),
            json: true,
        };
        assert_eq!(
            parse(&[
                "--json",
                "--out",
                r"D:\46hz-backups",
                "--env-file",
                "hz-server.env"
            ])
            .unwrap(),
            full
        );
        assert_eq!(
            parse(&[
                r"--out=D:\46hz-backups",
                "--env-file=hz-server.env",
                "--json"
            ])
            .unwrap(),
            full
        );
        for bad in [
            &[][..],
            &["--json"][..],
            &["--out"][..],
            &["--out="][..],
            &["--out", "a", "--out", "b"][..],
            &["--out", "a", "--env-file"][..],
            &["--out", "a", "--json=1"][..],
            &["--out", "a", "extra"][..],
            &["now", "--out", "a"][..],
            &["--out", "a", "--keep", "30"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(parse(&[]).unwrap_err().contains("--out <dir>"));
    }

    #[test]
    fn a_relative_out_is_made_absolute() {
        let args = absolute_out(parse(&["--out", "backups"]).unwrap()).unwrap();
        assert!(args.out.is_absolute(), "{:?}", args.out);
        assert!(args.out.ends_with("backups"));
    }

    fn written() -> EmbeddedBackup {
        let dir = PathBuf::from("backups");
        EmbeddedBackup {
            path: dir.join("46hz-backup-20261116T013000Z.db"),
            checksum_path: dir.join("46hz-backup-20261116T013000Z.db.sha256"),
            bytes: 409_600,
            sha256: "ab".repeat(32),
            schema_version: 11,
            created_at: Utc
                .with_ymd_and_hms(2026, 11, 16, 1, 30, 0)
                .single()
                .unwrap(),
        }
    }

    #[test]
    fn the_json_report_has_the_documented_shape() {
        let backup = written();
        let report = BackupReport::new(&backup, Vec::new());
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "engine": "embedded",
                "path": backup.path.to_string_lossy(),
                "fileName": "46hz-backup-20261116T013000Z.db",
                "bytes": 409_600,
                "sha256": "ab".repeat(32),
                "checksumPath": backup.checksum_path.to_string_lossy(),
                "schemaVersion": 11,
                "createdAt": "2026-11-16T01:30:00.000Z",
                "integrity": "ok",
                "warnings": [],
            })
        );
        let text = report.to_text();
        assert!(
            text.starts_with("backed up the embedded database to "),
            "{text}"
        );
        assert!(text.contains("size:     409600 bytes"), "{text}");
        assert!(
            text.contains(&format!("sha256:   {}", "ab".repeat(32))),
            "{text}"
        );
        assert!(
            text.contains("schema version 11, integrity check ok"),
            "{text}"
        );
        assert!(!text.contains("warning"), "{text}");
        let warned = BackupReport::new(&backup, vec!["the backup is on the same drive".into()]);
        assert!(
            warned
                .to_text()
                .ends_with("\nwarning: the backup is on the same drive"),
            "{}",
            warned.to_text()
        );
        // The file name carries the second the report gives.
        let created: DateTime<Utc> = report.created_at.parse().unwrap();
        assert_eq!(
            created.format("%Y%m%dT%H%M%SZ").to_string(),
            "20261116T013000Z"
        );
    }

    #[tokio::test]
    async fn postgres_is_refused_without_printing_its_url() {
        let config = config(&[
            ("HZ_DB_ENGINE", "postgres".to_owned()),
            (
                "DATABASE_URL",
                "postgres://hz:very-secret-password@127.0.0.1:9/none".to_owned(),
            ),
        ]);
        let dir = tempfile::TempDir::new().unwrap();
        let out = dir.path().join("backups");
        let args = BackupArgs {
            out: out.clone(),
            env_file: None,
            json: true,
        };
        let refused = run(&config, &args).await.unwrap_err();
        assert_eq!(refused.exit_code(), 2);
        assert!(refused.message().contains("pg_dump"), "{refused:?}");
        assert!(!refused.message().contains("very-secret"), "{refused:?}");
        assert!(!refused.message().contains("postgres://"), "{refused:?}");
        assert!(!out.exists(), "nothing was created");
    }

    #[tokio::test]
    async fn a_missing_database_or_a_file_as_out_writes_nothing() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("data").join("46hz.db");
        let config = config(&[("HZ_DATABASE_PATH", database.to_string_lossy().into_owned())]);
        let out = dir.path().join("backups");
        let args = BackupArgs {
            out: out.clone(),
            env_file: None,
            json: false,
        };
        let missing = run(&config, &args).await.unwrap_err();
        assert_eq!(missing.exit_code(), 1);
        assert!(missing.message().contains("no database at"), "{missing:?}");
        assert!(!database.exists() && !out.exists());

        let file = dir.path().join("not-a-folder");
        std::fs::write(&file, b"x").unwrap();
        let refused = run(
            &config,
            &BackupArgs {
                out: file.clone(),
                env_file: None,
                json: false,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refused.exit_code(), 2);
        assert!(refused.message().contains("is a file"), "{refused:?}");
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn a_copy_beside_the_database_is_pointed_out() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("46hz.db");
        std::fs::write(&database, b"").unwrap();
        let out = dir.path().join("backups");
        std::fs::create_dir(&out).unwrap();
        let notes = warnings(&database, &out, false);
        assert!(
            notes.iter().any(|note| note.contains("same drive")),
            "{notes:?}"
        );
    }
}
