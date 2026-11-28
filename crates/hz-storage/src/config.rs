//! Engine selection and connection bootstrap.
//!
//! | variable | meaning | default |
//! |---|---|---|
//! | `HZ_DB_ENGINE` | `embedded` (SQLite WAL file) or `postgres` | `embedded` |
//! | `HZ_DATABASE_PATH` | embedded database file (parent dir is created) | `./data/46hz.db` |
//! | `DATABASE_URL` | PostgreSQL connection URL (required for `postgres`) | — |
//! | `DATABASE_POOL_MAX` | PostgreSQL pool size | `10` |
//! | `DATABASE_CONNECT_TIMEOUT_MS` | PostgreSQL connect/acquire timeout | `5000` |
//! | `DATABASE_IDLE_TIMEOUT_MS` | PostgreSQL idle connection timeout | `30000` |
//!
//! Only the engine transfer ([`crate::transfer`], `hz-server transfer`) uses
//! `HZ_DATABASE_PATH` and `DATABASE_URL` together: it reads the embedded file
//! and writes the PostgreSQL database.
//!
//! Numeric values are used only when they parse to a positive integer
//! (v0.2.2 parity); anything else falls back to the default.
//!
//! The embedded database holds letter text, sealed origins and credential digests.
//! A data directory created here is private: mode `0700` on unix, and on
//! Windows a protected DACL for the server's account, SYSTEM and
//! Administrators, which the `-wal` / `-shm` files inherit. A new database
//! file is private too (`0600`; SQLite gives its `-wal` / `-shm` files the
//! database file's mode on unix). Existing paths keep their permissions
//! (a directory other users can read is logged as a warning): run the server
//! as the user that owns the data directory (in containers, `chown` the
//! volume to it; a Windows service installed by `hz-server service install`
//! gets its data directory set up).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use hz_platform::private_fs::{Readers, broad_access, create_private_dir_all};
use sqlx::any::AnyPoolOptions;
use sqlx::{AnyConnection, Connection, Executor};

use crate::engine::EngineKind;
use crate::error::{StorageError, StorageResult};
use crate::sql::{Dialect, SqlStorage};

pub const DEFAULT_DATABASE_PATH: &str = "./data/46hz.db";
pub const DEFAULT_POOL_MAX: u32 = 10;
pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_IDLE_TIMEOUT_MS: u64 = 30_000;

/// Connections kept by the embedded engine (readers run in parallel; writers
/// are serialized by the in-process write lock).
const EMBEDDED_POOL_MAX: u32 = 8;
const EMBEDDED_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(30);

/// Applied to every embedded connection.
///
/// `secure_delete` overwrites deleted content with zeros instead of leaving it
/// in free pages, so a letter deleted from now on cannot be read back from the
/// database file (pages freed before it was turned on keep their old bytes
/// until reused or the file is rebuilt, e.g. from a `VACUUM INTO` backup).
/// `journal_size_limit = 0` truncates the WAL each time it is reset after
/// a checkpoint, so old frames that still held deleted text do not linger at
/// the end of the WAL file either.
const SQLITE_PRAGMAS: &str = "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON; PRAGMA journal_size_limit = 0;";

#[derive(Clone, PartialEq, Eq)]
pub enum StorageConfig {
    /// Single-binary SQLite (WAL) appliance mode.
    Embedded { path: PathBuf },
    /// Cloud-scale PostgreSQL.
    Postgres {
        url: String,
        max_connections: u32,
        connect_timeout: Duration,
        idle_timeout: Duration,
        /// Optional schema placed first on `search_path` (created when
        /// missing). Used to isolate tests; production leaves it `None`.
        schema: Option<String>,
    },
}

impl fmt::Debug for StorageConfig {
    // Never print the connection URL: it may carry credentials.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageConfig::Embedded { path } => {
                f.debug_struct("Embedded").field("path", path).finish()
            }
            StorageConfig::Postgres {
                max_connections,
                connect_timeout,
                idle_timeout,
                schema,
                ..
            } => f
                .debug_struct("Postgres")
                .field("url", &"<redacted>")
                .field("max_connections", max_connections)
                .field("connect_timeout", connect_timeout)
                .field("idle_timeout", idle_timeout)
                .field("schema", schema)
                .finish(),
        }
    }
}

impl StorageConfig {
    pub fn embedded(path: impl Into<PathBuf>) -> Self {
        StorageConfig::Embedded { path: path.into() }
    }

    /// PostgreSQL with the default pool settings.
    pub fn postgres(url: impl Into<String>) -> Self {
        StorageConfig::Postgres {
            url: url.into(),
            max_connections: DEFAULT_POOL_MAX,
            connect_timeout: Duration::from_millis(DEFAULT_CONNECT_TIMEOUT_MS),
            idle_timeout: Duration::from_millis(DEFAULT_IDLE_TIMEOUT_MS),
            schema: None,
        }
    }

    pub fn kind(&self) -> EngineKind {
        match self {
            StorageConfig::Embedded { .. } => EngineKind::Embedded,
            StorageConfig::Postgres { .. } => EngineKind::Postgres,
        }
    }

    /// Reads the process environment (see the module docs).
    pub fn from_env() -> StorageResult<Self> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Same as [`StorageConfig::from_env`] with an injectable lookup (tests).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> StorageResult<Self> {
        let value = |key: &str| {
            get(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let engine = value("HZ_DB_ENGINE")
            .unwrap_or_else(|| "embedded".to_owned())
            .to_ascii_lowercase();
        match engine.as_str() {
            "embedded" | "sqlite" => Ok(StorageConfig::Embedded {
                path: PathBuf::from(
                    value("HZ_DATABASE_PATH").unwrap_or_else(|| DEFAULT_DATABASE_PATH.to_owned()),
                ),
            }),
            "postgres" | "postgresql" => {
                let url = value("DATABASE_URL")
                    .ok_or_else(|| StorageError::validation("DATABASE_URL", "required"))?;
                let positive = |key: &str, default: u64| {
                    value(key)
                        .and_then(|v| v.parse::<u64>().ok())
                        .filter(|v| *v > 0)
                        .unwrap_or(default)
                };
                Ok(StorageConfig::Postgres {
                    url,
                    max_connections: u32::try_from(positive(
                        "DATABASE_POOL_MAX",
                        u64::from(DEFAULT_POOL_MAX),
                    ))
                    .unwrap_or(DEFAULT_POOL_MAX),
                    connect_timeout: Duration::from_millis(positive(
                        "DATABASE_CONNECT_TIMEOUT_MS",
                        DEFAULT_CONNECT_TIMEOUT_MS,
                    )),
                    idle_timeout: Duration::from_millis(positive(
                        "DATABASE_IDLE_TIMEOUT_MS",
                        DEFAULT_IDLE_TIMEOUT_MS,
                    )),
                    schema: None,
                })
            }
            _ => Err(StorageError::validation(
                "HZ_DB_ENGINE",
                "unsupported_engine",
            )),
        }
    }
}

/// Registers the sqlx `Any` drivers exactly once per process.
pub(crate) fn install_drivers() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(sqlx::any::install_default_drivers);
}

/// Opens the configured engine and applies pending migrations (refusing to
/// start when an applied migration was modified).
pub async fn connect(config: &StorageConfig) -> StorageResult<SqlStorage> {
    let storage = open(config).await?;
    let version = storage.run_migrations().await?;
    tracing::debug!(
        engine = config.kind().as_str(),
        schema_version = version,
        "storage ready"
    );
    Ok(storage)
}

/// Opens the configured engine as it is, for a read-only tool that runs next
/// to the server (`hz-server origin stats`): nothing is migrated, so no write
/// lock is taken and a newer program never changes a running server's
/// database. Refused unless the schema is the one this build expects.
pub async fn connect_existing(config: &StorageConfig) -> StorageResult<SqlStorage> {
    let storage = open(config).await?;
    let expected = crate::migrate::latest_version(storage.dialect());
    // A database that was never migrated has no migrations table.
    let version = crate::engine::StorageEngine::schema_version(&storage)
        .await
        .unwrap_or(0);
    if version != expected {
        storage.close().await;
        return Err(StorageError::Database(format!(
            "the database is at schema version {version} and this program expects {expected}: start the server of this version (or run `hz-server migrate`) first"
        )));
    }
    Ok(storage)
}

/// What `hz-server migrate` would do to the configured database, read without
/// changing anything (`hz-server migrate --dry-run`): the engine is opened as
/// it is, with no migration and no schema check, and closed again. A missing
/// embedded database file is refused (opening it would create it).
pub async fn plan_migrations(
    config: &StorageConfig,
) -> StorageResult<crate::migrate::MigrationPlan> {
    if let StorageConfig::Embedded { path } = config
        && !path.is_file()
    {
        return Err(StorageError::Database(format!(
            "no database at {}",
            path.display()
        )));
    }
    let storage = open(config).await?;
    let plan = storage.migration_plan().await;
    storage.close().await;
    plan
}

/// Opens the configured engine without migrating it.
pub(crate) async fn open(config: &StorageConfig) -> StorageResult<SqlStorage> {
    install_drivers();
    Ok(match config {
        StorageConfig::Embedded { path } => connect_embedded(path).await?,
        StorageConfig::Postgres {
            url,
            max_connections,
            connect_timeout,
            idle_timeout,
            schema,
        } => {
            connect_postgres(
                url,
                *max_connections,
                *connect_timeout,
                *idle_timeout,
                schema.as_deref(),
            )
            .await?
        }
    })
}

async fn connect_embedded(path: &Path) -> StorageResult<SqlStorage> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        create_private_dir(parent).map_err(|e| {
            StorageError::Database(format!("cannot create the database directory: {e}"))
        })?;
    }
    create_private_file(path)
        .map_err(|e| StorageError::Database(format!("cannot create the database file: {e}")))?;
    let pool = AnyPoolOptions::new()
        .max_connections(EMBEDDED_POOL_MAX)
        .acquire_timeout(EMBEDDED_ACQUIRE_TIMEOUT)
        .after_connect(|conn, _meta| {
            Box::pin(async move {
                conn.execute(SQLITE_PRAGMAS).await?;
                Ok(())
            })
        })
        .connect(&sqlite_url(path))
        .await?;
    Ok(SqlStorage::new(pool, Dialect::Sqlite))
}

/// Why [`connect_postgres`] did not open the database. The driver's own
/// error is kept apart from [`StorageError`], so the engine transfer can say
/// what failed without repeating a name the server put in its message (the
/// user and the database of the connection URL).
#[derive(Debug)]
pub(crate) enum PostgresConnectError {
    /// The test schema name is not an identifier this crate accepts.
    Invalid(StorageError),
    Driver(sqlx::Error),
}

impl From<sqlx::Error> for PostgresConnectError {
    fn from(error: sqlx::Error) -> Self {
        PostgresConnectError::Driver(error)
    }
}

impl From<PostgresConnectError> for StorageError {
    fn from(error: PostgresConnectError) -> Self {
        match error {
            PostgresConnectError::Invalid(error) => error,
            PostgresConnectError::Driver(error) => error.into(),
        }
    }
}

pub(crate) async fn connect_postgres(
    url: &str,
    max_connections: u32,
    connect_timeout: Duration,
    idle_timeout: Duration,
    schema: Option<&str>,
) -> Result<SqlStorage, PostgresConnectError> {
    let schema = match schema {
        Some(name) => {
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            {
                return Err(PostgresConnectError::Invalid(StorageError::validation(
                    "schema",
                    "invalid_identifier",
                )));
            }
            let mut conn = AnyConnection::connect(url).await?;
            sqlx::raw_sql(&format!("CREATE SCHEMA IF NOT EXISTS \"{name}\""))
                .execute(&mut conn)
                .await?;
            conn.close().await?;
            Some(format!("SET search_path TO \"{name}\""))
        }
        None => None,
    };
    let mut options = AnyPoolOptions::new()
        .max_connections(max_connections.max(1))
        .acquire_timeout(connect_timeout)
        .idle_timeout(Some(idle_timeout));
    if let Some(set_path) = schema {
        options = options.after_connect(move |conn, _meta| {
            let set_path = set_path.clone();
            Box::pin(async move {
                conn.execute(set_path.as_str()).await?;
                Ok(())
            })
        });
    }
    let pool = options.connect(url).await?;
    Ok(SqlStorage::new(pool, Dialect::Postgres))
}

/// Creates `dir` and missing parents, private to the server's account (and,
/// on Windows, SYSTEM and Administrators); existing directories are left
/// untouched, but one that ordinary users can read is reported.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    create_private_dir_all(dir, Readers::OwnerAndAdministrators)?;
    if broad_access(dir).is_ok_and(|access| access.read) {
        tracing::warn!(
            dir = %dir.display(),
            "the database directory can be read by other users; restrict it to the account that runs hz-server"
        );
    }
    Ok(())
}

/// Pre-creates a missing database file as private (`0600` on unix, a
/// protected DACL on Windows) so SQLite neither creates it nor (on unix) its
/// `-wal` / `-shm` siblings readable by others. An empty file is a valid new
/// SQLite database.
fn create_private_file(path: &Path) -> std::io::Result<()> {
    match hz_platform::private_fs::create_private_file(path, Readers::OwnerAndAdministrators) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// `sqlite:<path>?mode=rwc`. The opaque (`sqlite:` without `//`) form keeps
/// Windows drive letters out of the URL authority; `%`, `?`, `#` and spaces
/// are percent-encoded and decoded again by the SQLite driver.
fn sqlite_url(path: &Path) -> String {
    sqlite_url_with_mode(path, "rwc")
}

/// [`sqlite_url`] with another open mode (`rw`: an existing file only, never
/// created; `ro`: read only).
pub(crate) fn sqlite_url_with_mode(path: &Path, mode: &str) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            ' ' => encoded.push_str("%20"),
            _ => encoded.push(ch),
        }
    }
    format!("sqlite:{encoded}?mode={mode}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn defaults_to_embedded_engine() {
        let config = StorageConfig::from_lookup(lookup(&[])).unwrap();
        assert_eq!(config, StorageConfig::embedded(DEFAULT_DATABASE_PATH));
        assert_eq!(config.kind(), EngineKind::Embedded);
        let custom =
            StorageConfig::from_lookup(lookup(&[("HZ_DATABASE_PATH", "/srv/46hz/app.db")]))
                .unwrap();
        assert_eq!(custom, StorageConfig::embedded("/srv/46hz/app.db"));
    }

    #[test]
    fn postgres_requires_url_and_parses_pool_settings() {
        let missing = StorageConfig::from_lookup(lookup(&[("HZ_DB_ENGINE", "postgres")]));
        assert!(matches!(missing, Err(StorageError::Validation { .. })));

        let config = StorageConfig::from_lookup(lookup(&[
            ("HZ_DB_ENGINE", "postgres"),
            ("DATABASE_URL", "postgres://u:secret@db/46hz"),
            ("DATABASE_POOL_MAX", "25"),
            ("DATABASE_CONNECT_TIMEOUT_MS", "-3"),
            ("DATABASE_IDLE_TIMEOUT_MS", "abc"),
        ]))
        .unwrap();
        let StorageConfig::Postgres {
            max_connections,
            connect_timeout,
            idle_timeout,
            ..
        } = &config
        else {
            panic!("expected postgres config");
        };
        assert_eq!(*max_connections, 25);
        assert_eq!(
            *connect_timeout,
            Duration::from_millis(DEFAULT_CONNECT_TIMEOUT_MS)
        );
        assert_eq!(
            *idle_timeout,
            Duration::from_millis(DEFAULT_IDLE_TIMEOUT_MS)
        );
        assert!(
            !format!("{config:?}").contains("secret"),
            "debug output must redact the URL"
        );
    }

    #[test]
    fn rejects_unknown_engines() {
        let err = StorageConfig::from_lookup(lookup(&[("HZ_DB_ENGINE", "surreal")])).unwrap_err();
        assert!(matches!(err, StorageError::Validation { .. }));
    }

    #[tokio::test]
    async fn embedded_connections_use_wal_and_foreign_keys() {
        use sqlx::Row;
        let (storage, dir) = crate::testing::temp_storage().await;
        let mut conn = storage.pool().acquire().await.unwrap();
        let mode: String = sqlx::query("PRAGMA journal_mode")
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        let fk: i64 = sqlx::query("PRAGMA foreign_keys")
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(fk, 1);
        let busy: i64 = sqlx::query("PRAGMA busy_timeout")
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(busy, 5000);
        let secure: i64 = sqlx::query("PRAGMA secure_delete")
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(secure, 1, "deleted content is overwritten");
        let journal_limit: i64 = sqlx::query("PRAGMA journal_size_limit")
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(journal_limit, 0, "the WAL is truncated when it is reset");
        drop(conn);
        storage.close().await;
        assert!(dir.path().join("46hz-test.db").exists());
    }

    /// A deleted row's text is gone from the database file, not just unlinked:
    /// without `secure_delete` it would stay readable in a free block.
    #[tokio::test]
    async fn deleted_text_is_not_left_in_the_database_file() {
        let (storage, dir) = crate::testing::temp_storage().await;
        let marker = "HZ46-SECURE-DELETE-PROBE-7f3c9a1e-letter-text-that-must-vanish";
        let text = marker.repeat(40);
        let mut conn = storage.pool().acquire().await.unwrap();
        sqlx::raw_sql("CREATE TABLE secure_delete_probe (body TEXT NOT NULL)")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO secure_delete_probe (body) VALUES ($1)")
            .bind(&text)
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::raw_sql("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&mut *conn)
            .await
            .unwrap();
        let path = dir.path().join("46hz-test.db");
        let before = std::fs::read(&path).unwrap();
        assert!(
            before.windows(marker.len()).any(|w| w == marker.as_bytes()),
            "the probe text reached the database file"
        );
        sqlx::raw_sql("DELETE FROM secure_delete_probe")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::raw_sql("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&mut *conn)
            .await
            .unwrap();
        drop(conn);
        storage.close().await;
        for name in ["46hz-test.db", "46hz-test.db-wal"] {
            let file = dir.path().join(name);
            if let Ok(bytes) = std::fs::read(&file) {
                assert!(
                    !bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                    "deleted text is still readable in {name}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn embedded_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::TempDir::new().unwrap();
        let data = dir.path().join("nested").join("data");
        let path = data.join("46hz.db");
        let storage = connect(&StorageConfig::embedded(&path)).await.unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode();
        for created_dir in [dir.path().join("nested"), data.clone()] {
            assert_eq!(
                mode(created_dir.as_path()) & 0o077,
                0,
                "{created_dir:?} is owner-only"
            );
        }
        assert_eq!(
            mode(path.as_path()) & 0o077,
            0,
            "database file is owner-only"
        );
        let wal = data.join("46hz.db-wal");
        assert!(wal.exists(), "migrations wrote through the WAL");
        assert_eq!(
            mode(wal.as_path()) & 0o077,
            0,
            "the WAL inherits the database mode"
        );
        storage.close().await;
    }

    /// Regression: on Windows the database used to inherit its folder's ACL
    /// (a folder made under `C:\` lets every authenticated user read it).
    #[cfg(windows)]
    #[tokio::test]
    async fn embedded_files_are_private_on_windows() {
        let dir = tempfile::TempDir::new().unwrap();
        let data = dir.path().join("nested").join("data");
        let path = data.join("46hz.db");
        let storage = connect(&StorageConfig::embedded(&path)).await.unwrap();
        let wal = data.join("46hz.db-wal");
        assert!(wal.exists(), "migrations wrote through the WAL");
        for private in [dir.path().join("nested"), data.clone(), path.clone(), wal] {
            assert_eq!(
                broad_access(&private).unwrap(),
                hz_platform::private_fs::BroadAccess::default(),
                "{private:?} is private"
            );
        }
        storage.close().await;
    }

    #[test]
    fn sqlite_urls_are_opaque_and_escaped() {
        assert_eq!(
            sqlite_url(Path::new("./data/46hz.db")),
            "sqlite:./data/46hz.db?mode=rwc"
        );
        assert_eq!(
            sqlite_url(Path::new(r"C:\Users\a b\db?.sqlite")),
            "sqlite:C:/Users/a%20b/db%3F.sqlite?mode=rwc"
        );
        assert_eq!(
            sqlite_url_with_mode(Path::new(r"D:\backups\46hz-backup.db"), "rw"),
            "sqlite:D:/backups/46hz-backup.db?mode=rw"
        );
    }
}
