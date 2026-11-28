//! `hz-server backup` as an operator (and `scripts/windows/Backup-Hz46.ps1`)
//! runs it: next to an open engine, with `--json`, with `--env-file`, and
//! refused for PostgreSQL without printing its URL.

use std::path::Path;
use std::process::{Command, Output};

use hz_core::crypto::sha256_hex;
use hz_platform::private_fs::{BroadAccess, broad_access};
use hz_storage::{Dialect, StorageConfig, StorageEngine};

fn cli(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hz-server"));
    command
        .args(args)
        .current_dir(dir)
        .env("HZ_ENV", "development")
        .env("HZ_DB_ENGINE", "embedded")
        .env("HZ_DATABASE_PATH", "data/46hz.db")
        .env("HZ_SETTINGS_PATH", "missing-settings.toml")
        .env("HZ_SETTINGS_OVERRIDE_PATH", "missing-override.json")
        .env_remove("DATABASE_URL")
        .env_remove("RUST_LOG");
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run hz-server")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The names of the files in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_backup_next_to_a_running_server_is_consistent_private_and_checked() {
    let dir = tempfile::TempDir::new().unwrap();

    // No database yet: refused (exit 1), and nothing is created.
    let missing = cli(dir.path(), &["backup", "--out", "backups", "--json"], &[]);
    assert_eq!(missing.status.code(), Some(1), "{}", text(&missing.stderr));
    assert!(text(&missing.stderr).contains("no database at"));
    assert!(text(&missing.stdout).is_empty());
    assert!(!dir.path().join("data").join("46hz.db").exists());
    assert!(!dir.path().join("backups").exists());

    // The server's database, held open the way a running server holds it.
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let database = dir.path().join("data").join("46hz.db");
    let storage = hz_storage::connect(&StorageConfig::embedded(&database))
        .await
        .unwrap();
    let user = hz_storage::testing::create_user(&storage, hz_storage::testing::base_time()).await;

    let output = cli(dir.path(), &["backup", "--out", "backups", "--json"], &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON object on stdout");
    let mut keys: Vec<&str> = report
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "bytes",
            "checksumPath",
            "createdAt",
            "engine",
            "fileName",
            "integrity",
            "path",
            "schemaVersion",
            "sha256",
            "warnings",
        ]
    );
    let file_name = report["fileName"].as_str().unwrap().to_owned();
    assert!(
        file_name.starts_with("46hz-backup-") && file_name.ends_with(".db"),
        "{file_name}"
    );
    let reported = Path::new(report["path"].as_str().unwrap());
    assert!(reported.is_absolute(), "{reported:?}");
    assert!(reported.ends_with(Path::new("backups").join(&file_name)));

    let copy = dir.path().join("backups").join(&file_name);
    let bytes = std::fs::read(&copy).unwrap();
    assert_eq!(report["engine"], "embedded");
    assert_eq!(report["bytes"], bytes.len() as u64);
    assert_eq!(report["sha256"], sha256_hex(&bytes));
    assert_eq!(report["integrity"], "ok");
    assert_eq!(
        report["schemaVersion"],
        hz_storage::migrate::latest_version(Dialect::Sqlite)
    );
    assert!(report["warnings"].is_array());
    assert!(report["createdAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        names(&dir.path().join("backups")),
        [file_name.clone(), format!("{file_name}.sha256")],
        "the copy and its checksum, nothing else"
    );
    assert_eq!(
        std::fs::read_to_string(
            dir.path()
                .join("backups")
                .join(format!("{file_name}.sha256"))
        )
        .unwrap(),
        format!("{}  {file_name}\n", sha256_hex(&bytes))
    );
    assert_eq!(broad_access(&copy).unwrap(), BroadAccess::default());

    // Plain text names the file, its size and its SHA-256.
    let plain = cli(dir.path(), &["backup", "--out=text-backups"], &[]);
    assert!(plain.status.success(), "{}", text(&plain.stderr));
    let stdout = text(&plain.stdout);
    assert!(
        stdout.starts_with("backed up the embedded database to "),
        "{stdout}"
    );
    assert!(stdout.contains("bytes\nsha256:   "), "{stdout}");
    assert!(stdout.contains("integrity check ok"), "{stdout}");
    assert_eq!(names(&dir.path().join("text-backups")).len(), 2);

    // The copy taken while the engine was open is a database of this
    // version with the committed row in it.
    storage.close().await;
    let restored = hz_storage::connect_existing(&StorageConfig::embedded(&copy))
        .await
        .unwrap();
    assert!(restored.get_user(&user.id).await.unwrap().is_some());
    restored.close().await;
}

#[tokio::test]
async fn with_an_env_file_the_database_is_the_services_and_out_stays_where_it_was_started() {
    let dir = tempfile::TempDir::new().unwrap();
    let service = dir.path().join("service");
    std::fs::create_dir_all(service.join("data")).unwrap();
    hz_storage::connect(&StorageConfig::embedded(
        service.join("data").join("46hz.db"),
    ))
    .await
    .unwrap()
    .close()
    .await;
    std::fs::write(
        service.join("hz-server.env"),
        "HZ_ENV=development\nHZ_DB_ENGINE=embedded\nHZ_DATABASE_PATH=data/46hz.db\nHZ_SETTINGS_PATH=missing-settings.toml\n",
    )
    .unwrap();
    // The process environment names a database that does not exist: the
    // environment file wins.
    let output = cli(
        dir.path(),
        &[
            "backup",
            "--out",
            "operator-backups",
            "--env-file",
            "service/hz-server.env",
            "--json",
        ],
        &[("HZ_DATABASE_PATH", "nowhere/46hz.db")],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let file_name = report["fileName"].as_str().unwrap();
    assert!(
        dir.path()
            .join("operator-backups")
            .join(file_name)
            .is_file(),
        "a relative --out is the folder the command was started in"
    );
    assert!(!service.join("operator-backups").exists());
}

#[test]
fn usage_errors_postgres_and_a_file_as_out_are_refused_with_exit_code_2() {
    let dir = tempfile::TempDir::new().unwrap();

    let usage = cli(dir.path(), &["backup"], &[]);
    assert_eq!(usage.status.code(), Some(2));
    assert!(
        text(&usage.stderr).contains("usage: hz-server backup --out <dir>"),
        "{}",
        text(&usage.stderr)
    );

    let postgres = cli(
        dir.path(),
        &["backup", "--out", "pg-backups", "--json"],
        &[
            ("HZ_DB_ENGINE", "postgres"),
            (
                "DATABASE_URL",
                "postgres://hz:very-secret-password@127.0.0.1:9/none",
            ),
        ],
    );
    assert_eq!(postgres.status.code(), Some(2));
    let stderr = text(&postgres.stderr);
    assert!(stderr.contains("pg_dump"), "{stderr}");
    assert!(!stderr.contains("very-secret"), "{stderr}");
    assert!(text(&postgres.stdout).is_empty());
    assert!(!dir.path().join("pg-backups").exists());

    std::fs::write(dir.path().join("a-file"), b"x").unwrap();
    let file = cli(dir.path(), &["backup", "--out", "a-file"], &[]);
    assert_eq!(file.status.code(), Some(2));
    assert!(
        text(&file.stderr).contains("is a file"),
        "{}",
        text(&file.stderr)
    );
    assert_eq!(std::fs::read(dir.path().join("a-file")).unwrap(), b"x");
}
