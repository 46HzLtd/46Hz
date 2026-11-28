//! `hz-server transfer` as an operator runs it, without a PostgreSQL server:
//! usage and configuration errors (exit 2), a target nobody answers on and a
//! server that still runs (exit 1), the PostgreSQL URL never on either
//! stream, and a source that is only read. The copy itself needs a test
//! schema, which a spawned binary cannot be given: it is tested in process
//! (`hz_server::transfer_cli` and `hz-storage/tests/transfer.rs`).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output};

use hz_core::crypto::sha256_hex;
use hz_server::api::health::{HealthResponse, HealthStatus, SERVICE_NAME};
use hz_storage::StorageConfig;

/// A URL nobody answers on (port 9, discard), with parts that must never be
/// printed.
const SECRET_URL: &str =
    "postgres://transferuser:very-secret-password@127.0.0.1:9/transferdb?sslmode=disable";
const URL_PARTS: [&str; 4] = [
    "very-secret-password",
    "transferuser",
    "transferdb",
    "postgres://",
];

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
        .env("DATABASE_CONNECT_TIMEOUT_MS", "400")
        .env_remove("DATABASE_URL")
        .env_remove("DATABASE_POOL_MAX")
        .env_remove("HZ_BIND")
        .env_remove("RUST_LOG");
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run hz-server")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[track_caller]
fn assert_no_url(output: &Output) {
    for stream in [text(&output.stdout), text(&output.stderr)] {
        for part in URL_PARTS {
            assert!(!stream.contains(part), "{part} was printed: {stream}");
        }
    }
}

/// The names of the files under `dir`, sorted (one level of folders).
fn names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            for inner in std::fs::read_dir(entry.path()).unwrap() {
                names.push(format!(
                    "{name}/{}",
                    inner.unwrap().file_name().to_string_lossy()
                ));
            }
        } else {
            names.push(name);
        }
    }
    names.sort();
    names
}

/// A migrated embedded database at `<dir>/data/46hz.db`, as a stopped server
/// leaves it.
async fn stopped_server(dir: &Path) -> std::path::PathBuf {
    std::fs::create_dir_all(dir.join("data")).unwrap();
    let database = dir.join("data").join("46hz.db");
    let storage = hz_storage::connect(&StorageConfig::embedded(&database))
        .await
        .unwrap();
    hz_storage::testing::create_user(&storage, hz_storage::testing::base_time()).await;
    hz_storage::testing::close_and_settle(storage, &database).await;
    database
}

/// An address on this machine nothing listens on.
fn free_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

#[test]
fn usage_errors_exit_2_and_say_how() {
    let dir = tempfile::TempDir::new().unwrap();
    for (args, message) in [
        (
            &["transfer", "--to", SECRET_URL][..],
            "unknown option `--to`",
        ),
        // A stray argument is never repeated: the likeliest one is the URL,
        // typed where it does not belong, and stderr is what wrappers keep.
        (
            &["transfer", "now"][..],
            "unexpected argument (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
        ),
        (
            &["transfer", SECRET_URL][..],
            "unexpected argument (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
        ),
        (
            &["transfer", "--dry-run", "--json", SECRET_URL][..],
            "unexpected argument (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
        ),
        (
            &["transfer", "--from", SECRET_URL][..],
            "--from names a file, not a URL (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
        ),
        (
            &["transfer", "--env-file", SECRET_URL, "--dry-run"][..],
            "--env-file names a file, not a URL (the PostgreSQL URL is read from DATABASE_URL, never from the command line)",
        ),
        (&["transfer", "--from"][..], "--from needs a path"),
        (
            &["transfer", "--from", "a.db", "--from", "b.db"][..],
            "--from is given twice",
        ),
        (
            &["transfer", "--dry-run=1"][..],
            "unknown option `--dry-run`",
        ),
    ] {
        let output = cli(dir.path(), args, &[("DATABASE_URL", SECRET_URL)]);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains(&format!("hz-server: {message}")),
            "{stderr}"
        );
        assert!(
            stderr.contains("usage: hz-server transfer [--from <sqlite file>] [--env-file <path>] [--dry-run] [--json]"),
            "{stderr}"
        );
        assert!(output.stdout.is_empty());
        // A URL typed on the command line is not echoed back: not as the
        // value of an option nobody knows, not as a stray argument, not as
        // the value of `--from` or `--env-file`.
        assert_no_url(&output);
        // ... also when the environment does not hold it.
        let output = cli(dir.path(), args, &[]);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_no_url(&output);
    }
    assert!(names(dir.path()).is_empty(), "nothing was created");

    // The command is listed.
    let help = cli(dir.path(), &["--help"], &[]);
    assert!(help.status.success());
    assert!(text(&help.stdout).contains("hz-server transfer [--from <sqlite file>]"));
}

#[tokio::test]
async fn configuration_errors_exit_2_and_create_nothing() {
    let dir = tempfile::TempDir::new().unwrap();

    // No source: the configured database does not exist, and `--from` names
    // a file that does not exist.
    for args in [
        &["transfer", "--dry-run"][..],
        &["transfer"][..],
        &["transfer", "--from", "typo.db", "--json"][..],
    ] {
        let output = cli(dir.path(), args, &[("DATABASE_URL", SECRET_URL)]);
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        assert!(
            text(&output.stderr).contains("hz-server: no database at "),
            "{}",
            text(&output.stderr)
        );
        assert!(output.stdout.is_empty());
        assert_no_url(&output);
    }
    assert!(
        names(dir.path()).is_empty(),
        "no database and no folder was created"
    );

    let database = stopped_server(dir.path()).await;
    let before = (
        sha256_hex(std::fs::read(&database).unwrap()),
        names(dir.path()),
    );

    // No target: DATABASE_URL is not set.
    for args in [&["transfer", "--dry-run", "--json"][..], &["transfer"][..]] {
        let output = cli(dir.path(), args, &[]);
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains("hz-server: DATABASE_URL is not set"),
            "{stderr}"
        );
        assert!(stderr.contains("config set"), "{stderr}");
        assert!(output.stdout.is_empty());
    }
    // A URL that is not PostgreSQL's.
    let output = cli(
        dir.path(),
        &["transfer", "--dry-run"],
        &[(
            "DATABASE_URL",
            "mysql://transferuser:very-secret-password@db/transferdb",
        )],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("not a PostgreSQL connection URL"));
    assert_no_url(&output);

    // PostgreSQL already switched on (compose): the source must be named.
    let switched = [("HZ_DB_ENGINE", "postgres"), ("DATABASE_URL", SECRET_URL)];
    let output = cli(dir.path(), &["transfer", "--dry-run"], &switched);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("--from <file>"),
        "{}",
        text(&output.stderr)
    );
    assert_no_url(&output);
    // ... and without a URL the usual configuration check says so.
    let output = cli(dir.path(), &["transfer"], &[("HZ_DB_ENGINE", "postgres")]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("DATABASE_URL"));

    // An environment file that cannot be read.
    let output = cli(
        dir.path(),
        &["transfer", "--env-file", "service/hz-server.env"],
        &[("DATABASE_URL", SECRET_URL)],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("hz-server.env"));
    assert_no_url(&output);

    // The service's environment file does not name the target (the step
    // that stores the URL failed or was skipped) while the shell of whoever
    // runs the command holds a DATABASE_URL: with `--env-file` the URL comes
    // from that file only, so this is refused, before anything is opened,
    // and the shell's URL is neither used nor shown.
    let service = dir.path().join("service-without-url");
    std::fs::create_dir_all(&service).unwrap();
    let database_path = database.to_string_lossy().into_owned();
    std::fs::write(
        service.join("hz-server.env"),
        format!(
            "HZ_ENV=development\nHZ_DB_ENGINE=embedded\nHZ_DATABASE_PATH={database_path}\nHZ_SETTINGS_PATH=missing-settings.toml\n"
        ),
    )
    .unwrap();
    // A file that already says postgres and still names no URL: the usual
    // configuration check is satisfied by the shell's URL, the transfer is
    // not.
    std::fs::write(
        service.join("switched.env"),
        "HZ_ENV=development\nHZ_DB_ENGINE=postgres\nHZ_SETTINGS_PATH=missing-settings.toml\n",
    )
    .unwrap();
    let embedded = "service-without-url/hz-server.env";
    let switched = "service-without-url/switched.env";
    let shell = [("DATABASE_URL", SECRET_URL)];
    for args in [
        &["transfer", "--env-file", embedded, "--dry-run", "--json"][..],
        &["transfer", "--env-file", embedded][..],
        &["transfer", "--env-file", switched, "--from", "data/46hz.db"][..],
    ] {
        let output = cli(dir.path(), args, &shell);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&output.stderr)
        );
        let stderr = text(&output.stderr);
        assert!(
            stderr.starts_with("hz-server: DATABASE_URL is not set in the environment file"),
            "{stderr}"
        );
        assert!(
            stderr.contains("never from the process environment")
                && stderr.contains("`hz-server config set --env-file <path> --stdin`"),
            "{stderr}"
        );
        assert!(output.stdout.is_empty());
        assert_no_url(&output);
    }
    std::fs::remove_dir_all(&service).unwrap();

    assert_eq!(
        (
            sha256_hex(std::fs::read(&database).unwrap()),
            names(dir.path())
        ),
        before,
        "none of the refusals touched the database or left a file"
    );
}

#[tokio::test]
async fn a_target_nobody_answers_on_fails_without_printing_the_url() {
    let dir = tempfile::TempDir::new().unwrap();
    let database = stopped_server(dir.path()).await;
    let before = (
        sha256_hex(std::fs::read(&database).unwrap()),
        names(dir.path()),
    );
    let bind = free_address();
    let env = [("DATABASE_URL", SECRET_URL), ("HZ_BIND", bind.as_str())];

    for args in [
        &["transfer", "--dry-run", "--json"][..],
        &["transfer", "--dry-run"][..],
        &["transfer", "--json"][..],
        &["transfer"][..],
    ] {
        let output = cli(dir.path(), args, &env);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            text(&output.stderr)
        );
        let stderr = text(&output.stderr);
        assert!(
            stderr.starts_with(
                "hz-server: cannot connect to the PostgreSQL database of DATABASE_URL"
            ),
            "{stderr}"
        );
        assert!(stderr.contains("nothing was committed"), "{stderr}");
        assert!(output.stdout.is_empty(), "errors never go to stdout");
        assert_no_url(&output);
    }
    assert_eq!(
        (
            sha256_hex(std::fs::read(&database).unwrap()),
            names(dir.path())
        ),
        before,
        "the source was only read: its bytes stay, and no -wal or -shm file stays beside it"
    );

    // A backup copy named with a relative `--from`, and the service's own
    // environment file: `--from` means the folder the command was started
    // in, and the URL comes from the file although the embedded engine is
    // the one in use there.
    let service = dir.path().join("service");
    std::fs::create_dir_all(&service).unwrap();
    std::fs::write(
        service.join("hz-server.env"),
        format!(
            "HZ_ENV=development\nHZ_DB_ENGINE=embedded\nHZ_DATABASE_PATH=data/46hz.db\nHZ_SETTINGS_PATH=missing-settings.toml\nDATABASE_URL={SECRET_URL}\nHZ_BIND={bind}\n"
        ),
    )
    .unwrap();
    std::fs::copy(&database, dir.path().join("copy.db")).unwrap();
    let copy = sha256_hex(std::fs::read(dir.path().join("copy.db")).unwrap());
    let output = cli(
        dir.path(),
        &[
            "transfer",
            "--from",
            "copy.db",
            "--env-file",
            "service/hz-server.env",
            "--dry-run",
        ],
        &[("HZ_DATABASE_PATH", "nowhere/46hz.db")],
    );
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("cannot connect to the PostgreSQL database"),
        "the source was found and the file's URL was used: {}",
        text(&output.stderr)
    );
    assert_no_url(&output);
    assert_eq!(
        sha256_hex(std::fs::read(dir.path().join("copy.db")).unwrap()),
        copy
    );
    // Without `--from` the file's own database path is looked for in the
    // file's folder, where there is none.
    let output = cli(
        dir.path(),
        &[
            "transfer",
            "--env-file",
            "service/hz-server.env",
            "--dry-run",
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("no database at "));
    assert!(text(&output.stderr).contains("service"));
    assert!(!service.join("data").exists());
}

/// Answers every request on `listener` the way a healthy hz-server does.
fn serve_health(listener: TcpListener) {
    let body = serde_json::to_string(&HealthResponse {
        status: HealthStatus::Ok,
        service: SERVICE_NAME.to_owned(),
        server_id: None,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        db_engine: "embedded".to_owned(),
        schema_version: Some(1),
        uptime_seconds: 60,
    })
    .unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            // The whole request first (the client writes it in pieces):
            // closing with unread bytes would reset the connection.
            let mut request = Vec::new();
            let mut piece = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut piece) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => request.extend_from_slice(&piece[..read]),
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.flush();
        }
    });
}

#[tokio::test]
async fn a_server_that_still_runs_refuses_the_transfer_with_the_report() {
    let dir = tempfile::TempDir::new().unwrap();
    let database = stopped_server(dir.path()).await;
    let before = (
        sha256_hex(std::fs::read(&database).unwrap()),
        names(dir.path()),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = listener.local_addr().unwrap().to_string();
    serve_health(listener);
    let env = [("DATABASE_URL", SECRET_URL), ("HZ_BIND", bind.as_str())];

    // Refused before either database is opened: exit 1, the report on
    // stdout (one JSON document), nothing on stderr.
    let output = cli(dir.path(), &["transfer", "--json"], &env);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    assert_no_url(&output);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["dryRun"], false);
    assert_eq!(report["committed"], false);
    assert_eq!(
        report["source"]["path"],
        database.to_string_lossy().as_ref()
    );
    // The database file plus its write-ahead log (the server is running, so
    // its rows may still sit in `-wal`): never less than the main file.
    assert!(
        report["source"]["sizeBytes"].as_u64().unwrap()
            >= std::fs::metadata(&database).unwrap().len(),
        "{report}"
    );
    // Nothing of the target but its engine and where its URL was read: here
    // the process environment, since no `--env-file` was given.
    assert_eq!(
        report["target"],
        serde_json::json!({
            "engine": "postgres",
            "urlSource": "process environment",
            "schemaVersion": null,
            "schemaCreated": false,
        })
    );
    assert_eq!(report["nextSteps"], serde_json::json!([]));
    assert_eq!(
        report["checks"],
        serde_json::json!([{
            "code": "SERVER_STOPPED",
            "ok": false,
            "detail": "the server is running: stop the service first; rows written after the copy would be lost",
        }])
    );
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
            "checks",
            "committed",
            "dryRun",
            "nextSteps",
            "register",
            "source",
            "tables",
            "target",
            "totalRows"
        ]
    );
    let output = cli(dir.path(), &["transfer"], &env);
    assert_eq!(output.status.code(), Some(1));
    let stdout = text(&output.stdout);
    assert!(
        stdout
            .starts_with("the transfer was refused (1 of 1 checks failed): nothing was committed"),
        "{stdout}"
    );
    assert!(
        stdout.contains("FAIL  SERVER_STOPPED: the server is running"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "\ntarget: PostgreSQL (DATABASE_URL from the process environment, not read)\n"
        ),
        "{stdout}"
    );
    assert_no_url(&output);

    // A dry run is allowed next to it: it goes on to the target (which
    // nobody answers on here).
    let output = cli(dir.path(), &["transfer", "--dry-run", "--json"], &env);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("cannot connect to the PostgreSQL database"),
        "{}",
        text(&output.stderr)
    );
    assert_no_url(&output);
    assert_eq!(
        (
            sha256_hex(std::fs::read(&database).unwrap()),
            names(dir.path())
        ),
        before
    );
}
