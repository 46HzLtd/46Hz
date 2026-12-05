//! The server manager's commands as `Hz46.Mgr.exe` runs them: `config
//! describe|show|check|set|generate-secret|history|diff|restore|snapshot`,
//! `seal status`, `manage status`, `service status` and `staff … --json`.
//! Every `--json` output is one JSON document; no secret ever appears on
//! stdout or stderr.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const SECRET: &str = "46hz-test-only-session-secret-for-manage-0001";
const PEPPER: &str = "46hz-test-only-migration-pepper-manage-00001";

fn cli(dir: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hz-server"));
    command
        .args(args)
        .current_dir(dir)
        .env_remove("HZ_ENV")
        .env_remove("HZ_SESSION_SECRET")
        .env_remove("HZ_MIGRATION_CODE_PEPPER")
        .env_remove("HZ_CONFIG_HISTORY_DIR")
        .env_remove("HZ_DATABASE_PATH")
        .env_remove("HZ_DB_ENGINE")
        .env_remove("DATABASE_URL")
        .env_remove("RUST_LOG")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("run hz-server");
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    child.wait_with_output().expect("wait for hz-server")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "one JSON document on stdout ({e}): {}\nstderr: {}",
            text(&output.stdout),
            text(&output.stderr)
        )
    })
}

/// Neither stream carries `secret`.
fn assert_hidden(output: &Output, secret: &str) {
    assert!(
        !text(&output.stdout).contains(secret),
        "{}",
        text(&output.stdout)
    );
    assert!(
        !text(&output.stderr).contains(secret),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn describe_lists_every_variable_with_its_kind() {
    let dir = tempfile::TempDir::new().unwrap();
    let out = cli(dir.path(), &["config", "describe", "--json"], None);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let report = json_of(&out);
    assert_eq!(report["program"], "hz-server");
    let vars = report["variables"].as_array().unwrap();
    let find = |name: &str| {
        vars.iter()
            .find(|v| v["name"] == name)
            .unwrap_or_else(|| panic!("{name} described"))
    };
    let secret = find("HZ_SESSION_SECRET");
    assert_eq!(secret["kind"], "secret");
    assert_eq!(secret["secret"], true);
    assert_eq!(secret["requiredInProduction"], true);
    assert_eq!(secret["group"], "secrets");
    let env = find("HZ_ENV");
    assert_eq!(env["kind"], "choice");
    assert_eq!(
        env["choices"],
        serde_json::json!(["development", "production"])
    );
    assert_eq!(env["default"], "development");
    assert_eq!(find("HZ_CONFIG_HISTORY_DIR")["toolsOnly"], true);
    assert_eq!(find("ADMIN_PASSCODE")["retired"], true);
    assert!(
        vars.iter()
            .all(|v| v["description"].as_str().is_some_and(|d| !d.is_empty()))
    );

    // Text, and usage errors exit 2.
    let plain = cli(dir.path(), &["config", "describe"], None);
    assert!(text(&plain.stdout).contains("HZ_SEAL_PUBLIC_KEYS"));
    let usage = cli(dir.path(), &["config", "show"], None);
    assert_eq!(usage.status.code(), Some(2));
    assert!(text(&usage.stdout).is_empty());
}

#[test]
fn set_show_check_history_diff_and_restore_never_print_a_secret() {
    let dir = tempfile::TempDir::new().unwrap();
    let env = dir.path().join("hz-server.env");
    let env_arg = env.to_str().unwrap();
    std::fs::write(
        &env,
        "# service environment\nHZ_ENV=production\nHZ_BIND=127.0.0.1:4646\n",
    )
    .unwrap();

    // Invalid: exit 1 with the report on stdout.
    let check = cli(
        dir.path(),
        &["config", "check", "--env-file", env_arg, "--json"],
        None,
    );
    assert_eq!(check.status.code(), Some(1), "{}", text(&check.stderr));
    let report = json_of(&check);
    assert_eq!(report["valid"], false);
    assert_eq!(report["environment"], "production");
    assert_eq!(report["errors"][0]["variable"], "HZ_SESSION_SECRET");

    // "What would happen if": nothing is written.
    let proposal = format!(r#"{{"HZ_SESSION_SECRET": "{SECRET}"}}"#);
    let preview = cli(
        dir.path(),
        &[
            "config",
            "check",
            "--env-file",
            env_arg,
            "--stdin",
            "--json",
        ],
        Some(&proposal),
    );
    let report = json_of(&preview);
    assert_eq!(report["proposed"], serde_json::json!(["HZ_SESSION_SECRET"]));
    assert_eq!(report["errors"][0]["variable"], "HZ_MIGRATION_CODE_PEPPER");
    assert_hidden(&preview, SECRET);
    assert!(!std::fs::read_to_string(&env).unwrap().contains(SECRET));

    // Set: secrets come from standard input only.
    let changes = format!(
        r#"{{"HZ_SESSION_SECRET": "{SECRET}", "HZ_MIGRATION_CODE_PEPPER": "{PEPPER}", "HZ_ENV": "development", "HZ_BIND": "127.0.0.1:4700"}}"#
    );
    let set = cli(
        dir.path(),
        &["config", "set", "--env-file", env_arg, "--stdin", "--json"],
        Some(&changes),
    );
    assert!(set.status.success(), "{}", text(&set.stderr));
    assert_hidden(&set, SECRET);
    assert_hidden(&set, PEPPER);
    let report = json_of(&set);
    assert_eq!(report["written"], true);
    assert_eq!(report["restartRequired"], true);
    assert_eq!(report["history"]["recorded"], true, "{report}");
    assert_eq!(report["check"]["valid"], true, "{report}");
    let first_record = report["history"]["id"].as_str().unwrap().to_owned();
    let file = std::fs::read_to_string(&env).unwrap();
    assert!(file.starts_with("# service environment\n"), "{file}");
    assert!(file.contains(&format!("HZ_SESSION_SECRET={SECRET}\n")));
    assert!(file.contains("HZ_BIND=127.0.0.1:4700\n"));

    // Show: a secret is only "set".
    let show = cli(
        dir.path(),
        &["config", "show", "--env-file", env_arg, "--json"],
        None,
    );
    assert!(show.status.success());
    assert_hidden(&show, SECRET);
    let report = json_of(&show);
    let vars = report["variables"].as_array().unwrap();
    let secret = vars
        .iter()
        .find(|v| v["name"] == "HZ_SESSION_SECRET")
        .unwrap();
    assert_eq!(secret["set"], true);
    assert_eq!(secret["value"], Value::Null);
    let bind = vars.iter().find(|v| v["name"] == "HZ_BIND").unwrap();
    assert_eq!(bind["value"], "127.0.0.1:4700");

    // A generated secret is written, never printed.
    let generated = cli(
        dir.path(),
        &[
            "config",
            "generate-secret",
            "HZ_SETTINGS_ENCRYPTION_KEY",
            "--env-file",
            env_arg,
            "--json",
        ],
        None,
    );
    assert!(generated.status.success(), "{}", text(&generated.stderr));
    let key = std::fs::read_to_string(&env)
        .unwrap()
        .lines()
        .find_map(|l| {
            l.strip_prefix("HZ_SETTINGS_ENCRYPTION_KEY=")
                .map(str::to_owned)
        })
        .expect("written");
    assert_hidden(&generated, &key);
    let again = cli(
        dir.path(),
        &[
            "config",
            "generate-secret",
            "HZ_SETTINGS_ENCRYPTION_KEY",
            "--env-file",
            env_arg,
        ],
        None,
    );
    assert_eq!(
        again.status.code(),
        Some(1),
        "an existing value needs --replace"
    );

    // The history: records, a diff with fingerprints only, a restore.
    let history = cli(
        dir.path(),
        &["config", "history", "--env-file", env_arg, "--json"],
        None,
    );
    let report = json_of(&history);
    let entries = report["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{report}");
    assert!(
        entries[0]["summary"]
            .as_str()
            .unwrap()
            .starts_with("config generate-secret")
    );
    assert!(
        dir.path()
            .join("data")
            .join("config-history")
            .join("HEAD")
            .is_file(),
        "a bare Git repository next to the data"
    );
    let diff = cli(
        dir.path(),
        &[
            "config",
            "diff",
            &first_record[..10],
            "--env-file",
            env_arg,
            "--json",
        ],
        None,
    );
    assert!(diff.status.success(), "{}", text(&diff.stderr));
    assert_hidden(&diff, SECRET);
    assert_hidden(&diff, PEPPER);
    let report = json_of(&diff);
    assert_eq!(report["entry"]["id"], first_record.as_str());
    let unified = cli(
        dir.path(),
        &["config", "diff", &first_record[..10], "--env-file", env_arg],
        None,
    );
    assert!(text(&unified.stdout).contains("+HZ_BIND=127.0.0.1:4700"));

    let changed = cli(
        dir.path(),
        &["config", "set", "--env-file", env_arg, "--stdin"],
        Some(r#"{"HZ_BIND": "127.0.0.1:4800", "HZ_SERVER_ID": "kr-test"}"#),
    );
    assert!(changed.status.success(), "{}", text(&changed.stderr));
    let restore = cli(
        dir.path(),
        &[
            "config",
            "restore",
            &first_record,
            "--env-file",
            env_arg,
            "--json",
        ],
        None,
    );
    assert!(restore.status.success(), "{}", text(&restore.stderr));
    assert_hidden(&restore, SECRET);
    let report = json_of(&restore);
    assert_eq!(report["restoredVariables"], serde_json::json!(["HZ_BIND"]));
    assert_eq!(
        report["removedVariables"],
        serde_json::json!(["HZ_SERVER_ID"])
    );
    assert_eq!(
        report["secretsNotRestored"],
        serde_json::json!(["HZ_SETTINGS_ENCRYPTION_KEY"]),
        "a secret added later keeps its value: {report}"
    );
    let file = std::fs::read_to_string(&env).unwrap();
    assert!(file.contains("HZ_BIND=127.0.0.1:4700\n"));
    assert!(file.contains(&format!("HZ_SETTINGS_ENCRYPTION_KEY={key}\n")));
    assert!(!file.contains("HZ_SERVER_ID"));

    // Usage: an unknown variable on standard input, exit 2, nothing written.
    let unknown = cli(
        dir.path(),
        &["config", "set", "--env-file", env_arg, "--stdin"],
        Some(r#"{"NOT_A_VARIABLE": "x"}"#),
    );
    assert_eq!(unknown.status.code(), Some(2));
    assert!(
        !std::fs::read_to_string(&env)
            .unwrap()
            .contains("NOT_A_VARIABLE")
    );
}

#[test]
fn seal_and_manage_status_report_without_failing() {
    let dir = tempfile::TempDir::new().unwrap();
    let env = dir.path().join("hz-server.env");
    std::fs::write(
        &env,
        format!("HZ_ENV=development\nHZ_SESSION_SECRET={SECRET}\n"),
    )
    .unwrap();
    let env_arg = env.to_str().unwrap();

    let seal = cli(
        dir.path(),
        &["seal", "status", "--env-file", env_arg, "--json"],
        None,
    );
    assert!(seal.status.success(), "{}", text(&seal.stderr));
    let report = json_of(&seal);
    assert_eq!(report["configured"], false);
    assert_eq!(report["ok"], false);

    let manage = cli(
        dir.path(),
        &[
            "manage",
            "status",
            "--name",
            "hz-test-no-such-service-46",
            "--env-file",
            env_arg,
            "--json",
        ],
        None,
    );
    assert!(manage.status.success(), "{}", text(&manage.stderr));
    assert_hidden(&manage, SECRET);
    let report = json_of(&manage);
    assert_eq!(report["program"], "hz-server");
    assert_eq!(report["service"]["installed"], false);
    assert_eq!(report["environment"], "development");
    assert!(
        report["health"]["url"]
            .as_str()
            .unwrap()
            .ends_with("/api/v1/health")
    );
    assert!(report["logDir"].as_str().unwrap().ends_with("logs"));

    let service = cli(
        dir.path(),
        &[
            "service",
            "status",
            "--name",
            "hz-test-no-such-service-46",
            "--json",
        ],
        None,
    );
    if cfg!(windows) {
        assert!(service.status.success(), "{}", text(&service.stderr));
        let report = json_of(&service);
        assert_eq!(report["action"], "status");
        assert_eq!(report["service"]["installed"], false);
    } else {
        assert_eq!(service.status.code(), Some(2));
        assert!(text(&service.stderr).contains("only available on Windows"));
    }
}

#[tokio::test]
async fn staff_json_carries_the_words_once_and_nothing_else_secret() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let database = dir.path().join("data").join("46hz.db");
    hz_storage::connect(&hz_storage::StorageConfig::embedded(&database))
        .await
        .unwrap()
        .close()
        .await;
    let env = dir.path().join("hz-server.env");
    std::fs::write(
        &env,
        format!(
            "HZ_ENV=development\nHZ_SESSION_SECRET={SECRET}\nHZ_DATABASE_PATH=data/46hz.db\nHZ_SETTINGS_PATH=missing-settings.toml\n"
        ),
    )
    .unwrap();
    let env_arg = env.to_str().unwrap();

    let added = cli(
        dir.path(),
        &[
            "staff",
            "add",
            "lead",
            "--role",
            "admin",
            "--env-file",
            env_arg,
            "--json",
        ],
        None,
    );
    assert!(added.status.success(), "{}", text(&added.stderr));
    let report = json_of(&added);
    let words = report["words"].as_str().unwrap().to_owned();
    assert_eq!(words.split(' ').count(), 3, "{words}");
    assert_eq!(text(&added.stdout).matches(&words).count(), 1);
    assert!(!text(&added.stderr).contains(&words));
    assert_eq!(report["account"]["loginId"], "lead");
    assert_eq!(report["account"]["role"], "ADMIN");
    assert_eq!(report["account"]["status"], "ACTIVE");
    assert_eq!(report["account"]["hasWords"], true);
    assert_eq!(report["account"]["enrollmentPending"], true);
    let expires = report["account"]["enrollmentExpiresAt"]
        .as_str()
        .expect("the words' expiry");
    let expires = chrono::DateTime::parse_from_rfc3339(expires).unwrap();
    let days = (expires.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_hours();
    assert!(
        (7 * 24 - 2..=7 * 24).contains(&days),
        "staffEnrollmentDays: {days} h"
    );
    for retired in ["passkeys", "totpEnabled", "locked"] {
        assert!(report["account"].get(retired).is_none(), "{retired}");
    }
    assert_hidden(&added, SECRET);

    let listed = cli(
        dir.path(),
        &["staff", "list", "--env-file", env_arg, "--json"],
        None,
    );
    assert!(listed.status.success(), "{}", text(&listed.stderr));
    assert!(!text(&listed.stdout).contains(&words));
    let report = json_of(&listed);
    let accounts = report["accounts"].as_array().unwrap();
    let lead = accounts.iter().find(|a| a["loginId"] == "lead").unwrap();
    assert_eq!(lead["representative"], false);
    assert!(lead.get("passphraseDigest").is_none());

    let disabled = cli(
        dir.path(),
        &["staff", "disable", "lead", "--env-file", env_arg, "--json"],
        None,
    );
    // The last active admin cannot be disabled (exit 1, nothing on stdout).
    if disabled.status.success() {
        assert_eq!(json_of(&disabled)["changed"], true);
    } else {
        assert_eq!(disabled.status.code(), Some(1));
        assert!(text(&disabled.stdout).is_empty());
        assert!(text(&disabled.stderr).contains("last ACTIVE ADMIN"));
    }

    let reset = cli(
        dir.path(),
        &["staff", "reset", "lead", "--env-file", env_arg, "--json"],
        None,
    );
    assert!(reset.status.success(), "{}", text(&reset.stderr));
    let reset_report = json_of(&reset);
    let new_words = reset_report["words"].as_str().unwrap().to_owned();
    assert_ne!(new_words, words);
    assert_eq!(reset_report["account"]["hasWords"], true);
    assert!(reset_report["account"]["enrollmentExpiresAt"].is_string());
}
