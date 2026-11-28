//! Consistent copies of the embedded database (`hz-server backup`).
//!
//! The embedded engine runs SQLite in WAL mode, so the `.db` file alone is
//! not the database: committed transactions may still sit in `-wal`, and
//! copying the three files while the server writes can tear them. A backup
//! is therefore never a file copy. [`backup_embedded`] runs `VACUUM INTO`,
//! which writes a new database from one read transaction: a consistent
//! snapshot of everything committed up to that moment, taken next to a
//! running server (in WAL mode a reader and the writer do not wait for each
//! other). The copy is compacted: free pages of the live file, which may
//! still hold the bytes of deleted rows, are not carried over.
//!
//! The copy is created private through [`hz_platform::private_fs`] (an empty
//! private file that `VACUUM INTO` fills, in an output directory that is
//! created private when it is missing), switched to rollback-journal mode so
//! it is one self-contained file, checked with `PRAGMA integrity_check`,
//! flushed to disk and hashed. `<copy>.sha256` beside it (the `sha256sum`
//! format) lets a restore drill check the file later. A failed backup leaves
//! no partial copy behind, and an existing file is never overwritten.
//!
//! PostgreSQL is not copied here: its backups are `pg_dump`'s job.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use hz_core::crypto::sha256_hex_reader;
use hz_platform::private_fs::{
    Readers, create_private_dir_all, create_private_file, write_new_private_file,
};
use sqlx::{AnyConnection, Connection, Row};

use crate::config::{install_drivers, sqlite_url_with_mode};

/// Every backup file name starts with this
/// (`46hz-backup-20261116T013000Z.db`).
pub const BACKUP_FILE_PREFIX: &str = "46hz-backup-";
/// The extension of a backup file.
pub const BACKUP_FILE_EXTENSION: &str = ".db";
/// Appended to a backup's file name for its checksum file.
pub const CHECKSUM_FILE_EXTENSION: &str = ".sha256";
/// How many problems of a failed integrity check are reported.
const INTEGRITY_PROBLEMS_SHOWN: usize = 5;

/// A written backup of the embedded database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedBackup {
    /// The copy (`<out>/46hz-backup-<UTC>.db`).
    pub path: PathBuf,
    /// `<path>.sha256`: one line `<sha256>  <file name>` (`sha256sum -c`
    /// reads it; on Windows compare with `Get-FileHash`).
    pub checksum_path: PathBuf,
    /// Size of the copy in bytes.
    pub bytes: u64,
    /// SHA-256 of the copy, lowercase hex.
    pub sha256: String,
    /// The schema version recorded in the copy (0 for a database that was
    /// never migrated).
    pub schema_version: i64,
    /// The time the file is named after.
    pub created_at: DateTime<Utc>,
}

/// Why a backup was not written.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// The database file does not exist (it is never created here).
    #[error("no database at {}", .0.display())]
    MissingDatabase(PathBuf),
    /// The backup (or its checksum file) already exists.
    #[error("{} already exists: a backup is never overwritten (try again a second later)", .0.display())]
    Exists(PathBuf),
    /// SQLite takes the target as text.
    #[error("{} is not a valid Unicode path: choose another backup directory", .0.display())]
    NonUnicodePath(PathBuf),
    #[error("{}: {source}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// SQLite could not read the database or write the copy.
    #[error("the database could not be copied: {0}")]
    Copy(String),
    /// The copy is damaged, which points at the live database.
    #[error(
        "the copy failed SQLite's integrity check ({0}), so it was removed: the live database may be damaged; keep the older backups and check the database with the server stopped"
    )]
    Integrity(String),
}

/// The file name of a backup taken at `at` (UTC, to the second).
pub fn backup_file_name(at: DateTime<Utc>) -> String {
    format!(
        "{BACKUP_FILE_PREFIX}{}{BACKUP_FILE_EXTENSION}",
        at.format("%Y%m%dT%H%M%SZ")
    )
}

/// Where the checksum of the backup at `path` is written (`<path>.sha256`).
pub fn checksum_path(path: &Path) -> PathBuf {
    with_suffix(path, CHECKSUM_FILE_EXTENSION)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> BackupError + '_ {
    move |source| BackupError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn copy_error(error: sqlx::Error) -> BackupError {
    BackupError::Copy(error.to_string())
}

/// Writes a consistent copy of the embedded database at `database` into
/// `out_dir` (created private when missing), named after `now`, plus its
/// checksum file (see the module docs). Safe next to a running server: the
/// live database is only read.
pub async fn backup_embedded(
    database: &Path,
    out_dir: &Path,
    now: DateTime<Utc>,
) -> Result<EmbeddedBackup, BackupError> {
    if !database.is_file() {
        return Err(BackupError::MissingDatabase(database.to_path_buf()));
    }
    create_private_dir_all(out_dir, Readers::OwnerAndAdministrators).map_err(io_error(out_dir))?;
    let file_name = backup_file_name(now);
    let path = out_dir.join(&file_name);
    let checksum_path = checksum_path(&path);
    if checksum_path.exists() {
        return Err(BackupError::Exists(checksum_path));
    }
    let target = path
        .to_str()
        .ok_or_else(|| BackupError::NonUnicodePath(path.clone()))?
        .to_owned();
    // `VACUUM INTO` fills an existing empty file, so the copy is private
    // from its first byte.
    match create_private_file(&path, Readers::OwnerAndAdministrators) {
        Ok(file) => drop(file),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(BackupError::Exists(path));
        }
        Err(error) => return Err(io_error(&path)(error)),
    }
    let result = fill(database, &path, &target, &checksum_path, &file_name, now).await;
    if result.is_err() {
        // Only what this call created: a partial copy never looks like a
        // backup.
        remove_copy(&path);
    }
    result
}

async fn fill(
    database: &Path,
    path: &Path,
    target: &str,
    checksum_path: &Path,
    file_name: &str,
    now: DateTime<Utc>,
) -> Result<EmbeddedBackup, BackupError> {
    snapshot(database, target).await?;
    let schema_version = settle_and_check(path).await?;
    let hashed = path.to_path_buf();
    let (bytes, sha256) = tokio::task::spawn_blocking(move || flush_and_hash(&hashed))
        .await
        .map_err(|error| io_error(path)(io::Error::other(error.to_string())))?
        .map_err(io_error(path))?;
    let line = format!("{sha256}  {file_name}\n");
    write_new_private_file(
        checksum_path,
        line.as_bytes(),
        Readers::OwnerAndAdministrators,
    )
    .map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            BackupError::Exists(checksum_path.to_path_buf())
        } else {
            io_error(checksum_path)(error)
        }
    })?;
    Ok(EmbeddedBackup {
        path: path.to_path_buf(),
        checksum_path: checksum_path.to_path_buf(),
        bytes,
        sha256,
        schema_version,
        created_at: now,
    })
}

/// `VACUUM INTO` the (existing, empty) `target` from one read transaction of
/// the live database. The connection opens the database as it is (`rw`: a
/// missing file is not created) and runs no migration.
async fn snapshot(database: &Path, target: &str) -> Result<(), BackupError> {
    install_drivers();
    let mut source = AnyConnection::connect(&sqlite_url_with_mode(database, "rw"))
        .await
        .map_err(copy_error)?;
    let copied = async {
        sqlx::raw_sql("PRAGMA busy_timeout = 5000")
            .execute(&mut source)
            .await?;
        sqlx::query("VACUUM INTO $1")
            .bind(target)
            .execute(&mut source)
            .await?;
        Ok::<(), sqlx::Error>(())
    }
    .await;
    let closed = source.close().await;
    copied.map_err(copy_error)?;
    closed.map_err(copy_error)
}

/// Makes the copy one self-contained file (rollback journal, so no `-wal`
/// belongs to it), checks it with `PRAGMA integrity_check` and reads its
/// schema version.
async fn settle_and_check(path: &Path) -> Result<i64, BackupError> {
    let mut copy = AnyConnection::connect(&sqlite_url_with_mode(path, "rw"))
        .await
        .map_err(copy_error)?;
    let checked = async {
        sqlx::query("PRAGMA journal_mode = DELETE")
            .fetch_one(&mut copy)
            .await?;
        let problems = sqlx::query("PRAGMA integrity_check")
            .fetch_all(&mut copy)
            .await?
            .iter()
            .map(|row| row.try_get::<String, _>(0))
            .collect::<Result<Vec<_>, _>>()?;
        let migrated: i64 = sqlx::query(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_hz_schema_migrations'",
        )
        .fetch_one(&mut copy)
        .await?
        .try_get(0)?;
        let version = if migrated > 0 {
            sqlx::query("SELECT MAX(version) FROM _hz_schema_migrations")
                .fetch_one(&mut copy)
                .await?
                .try_get::<Option<i64>, _>(0)?
                .unwrap_or(0)
        } else {
            0
        };
        Ok::<_, sqlx::Error>((problems, version))
    }
    .await;
    let closed = copy.close().await;
    let (problems, version) = checked.map_err(copy_error)?;
    closed.map_err(copy_error)?;
    if problems != ["ok"] {
        let shown = problems
            .iter()
            .take(INTEGRITY_PROBLEMS_SHOWN)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        return Err(BackupError::Integrity(shown));
    }
    Ok(version)
}

/// Flushes the copy to disk, then reads its size and SHA-256.
fn flush_and_hash(path: &Path) -> io::Result<(u64, String)> {
    // Windows flushes only through a handle with write access.
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()?;
    let file = File::open(path)?;
    let bytes = file.metadata()?.len();
    let sha256 = sha256_hex_reader(file)?;
    Ok((bytes, sha256))
}

/// Removes a failed copy and anything SQLite left beside it.
fn remove_copy(path: &Path) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(with_suffix(path, suffix));
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use hz_core::crypto::sha256_hex;
    use hz_platform::private_fs::{BroadAccess, broad_access};

    use super::*;
    use crate::config::{StorageConfig, connect_existing};
    use crate::engine::StorageEngine;
    use crate::sql::Dialect;
    use crate::testing::{base_time, create_user, temp_storage};

    fn at(second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 16, 1, 30, second)
            .single()
            .expect("valid time")
    }

    #[test]
    fn file_names_carry_the_utc_second() {
        assert_eq!(backup_file_name(at(5)), "46hz-backup-20261116T013005Z.db");
        assert!(backup_file_name(at(5)).starts_with(BACKUP_FILE_PREFIX));
        assert_eq!(
            checksum_path(Path::new("backups/46hz-backup-20261116T013005Z.db")),
            PathBuf::from("backups/46hz-backup-20261116T013005Z.db.sha256")
        );
    }

    #[tokio::test]
    async fn a_copy_taken_next_to_an_open_engine_holds_everything_committed() {
        let (storage, dir) = temp_storage().await;
        let user = create_user(&storage, base_time()).await;
        let database = dir.path().join("46hz-test.db");
        // The engine is open, like a running server: what was just
        // committed may still be only in the WAL.
        assert!(with_suffix(&database, "-wal").exists());

        let out = dir.path().join("backups").join("daily");
        let backup = backup_embedded(&database, &out, at(0)).await.unwrap();
        assert_eq!(backup.path, out.join("46hz-backup-20261116T013000Z.db"));
        assert_eq!(backup.created_at, at(0));
        let bytes = std::fs::read(&backup.path).unwrap();
        assert_eq!(backup.bytes, bytes.len() as u64);
        assert_eq!(backup.sha256, sha256_hex(&bytes));
        // One self-contained file in rollback-journal mode (header bytes 18
        // and 19 are 1; a WAL database has 2).
        assert_eq!(&bytes[..16], b"SQLite format 3\0");
        assert_eq!((bytes[18], bytes[19]), (1, 1));
        for suffix in ["-wal", "-shm", "-journal"] {
            assert!(!with_suffix(&backup.path, suffix).exists(), "{suffix}");
        }
        assert_eq!(
            std::fs::read_to_string(&backup.checksum_path).unwrap(),
            format!("{}  46hz-backup-20261116T013000Z.db\n", backup.sha256)
        );
        assert_eq!(
            backup.schema_version,
            crate::migrate::latest_version(Dialect::Sqlite)
        );
        // Private like the database: the directories created and both files.
        for private in [
            dir.path().join("backups"),
            out.clone(),
            backup.path.clone(),
            backup.checksum_path.clone(),
        ] {
            assert_eq!(
                broad_access(&private).unwrap(),
                BroadAccess::default(),
                "{private:?}"
            );
        }

        // The live engine goes on working; the copy opens as a database of
        // this version with the committed row in it.
        create_user(&storage, base_time()).await;
        storage.close().await;
        let copy = connect_existing(&StorageConfig::embedded(&backup.path))
            .await
            .unwrap();
        assert_eq!(
            copy.get_user(&user.id).await.unwrap().map(|found| found.id),
            Some(user.id.clone())
        );
        copy.close().await;
    }

    #[tokio::test]
    async fn a_backup_never_overwrites_and_never_creates_a_database() {
        let (storage, dir) = temp_storage().await;
        let database = dir.path().join("46hz-test.db");
        let out = dir.path().join("backups");
        let first = backup_embedded(&database, &out, at(0)).await.unwrap();
        let before = std::fs::read(&first.path).unwrap();

        let again = backup_embedded(&database, &out, at(0)).await.unwrap_err();
        assert!(matches!(again, BackupError::Exists(_)), "{again}");
        assert!(again.to_string().contains("never overwritten"), "{again}");
        assert_eq!(std::fs::read(&first.path).unwrap(), before, "untouched");
        assert!(
            first.checksum_path.exists(),
            "the refused run removed nothing"
        );

        // A stray file of the same name is refused and left as it is.
        let stray = out.join(backup_file_name(at(3)));
        std::fs::write(&stray, b"keep").unwrap();
        let refused = backup_embedded(&database, &out, at(3)).await.unwrap_err();
        assert!(matches!(refused, BackupError::Exists(_)), "{refused}");
        assert_eq!(std::fs::read(&stray).unwrap(), b"keep");

        // A second later is a new file.
        let second = backup_embedded(&database, &out, at(1)).await.unwrap();
        assert_ne!(second.path, first.path);
        storage.close().await;

        let missing = dir.path().join("elsewhere").join("46hz.db");
        let error = backup_embedded(&missing, &out, at(2)).await.unwrap_err();
        assert!(matches!(error, BackupError::MissingDatabase(_)), "{error}");
        assert!(!missing.exists());
        assert!(!dir.path().join("elsewhere").exists());
        assert!(!out.join(backup_file_name(at(2))).exists());
    }

    #[tokio::test]
    async fn a_failed_copy_leaves_nothing_behind() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("46hz.db");
        std::fs::write(
            &database,
            "not a SQLite database: only text, long enough to fill the 100-byte header of a real one, and more",
        )
        .unwrap();
        let out = dir.path().join("backups");
        let error = backup_embedded(&database, &out, at(0)).await.unwrap_err();
        assert!(matches!(error, BackupError::Copy(_)), "{error}");
        let left: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
