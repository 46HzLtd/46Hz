//! The `hz-indexer` binary: keygen output, check-config and usage errors.

use std::path::Path;
use std::process::{Command, Output};

use hz_indexer::config::{CONFIG_PATH_ENV, KEYS, env_var_for};
use hz_indexer::signing::{SigningKey, decode_public_key};

fn indexer(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hz-indexer"));
    command.args(args).current_dir(dir);
    command.env_remove(CONFIG_PATH_ENV);
    for key in KEYS {
        command.env_remove(env_var_for(key));
    }
    command.output().expect("run hz-indexer")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

const SERVERS: &str = "[[server]]\nid = \"kr-1\"\nurl = \"https://kr.example.com\"\nregion = \"KR\"\n[server.name]\nko_KR = \"한국 1\"\n\n[[server]]\nid = \"cn-1\"\nurl = \"https://cn.example.com\"\nregion = \"CN\"\nenabled = false\n[server.name]\nko_KR = \"중국 1\"\n";

#[test]
fn keygen_prints_the_base64url_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let output = indexer(dir.path(), &["keygen", "keys/indexer.pk8"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let printed = stdout(&output);
    let public_key = printed.trim();
    assert_eq!(printed.lines().count(), 1, "stdout is only the public key");
    assert_eq!(public_key.len(), 43);
    assert!(
        public_key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    assert!(decode_public_key(public_key).is_ok());

    let path = dir.path().join("keys").join("indexer.pk8");
    let key = SigningKey::load(&path, None).unwrap();
    assert_eq!(key.public_key_base64url(), public_key);
    assert!(stderr(&output).contains(key.key_id()));

    // Never overwrites an existing key.
    let before = std::fs::read(&path).unwrap();
    let again = indexer(dir.path(), &["keygen", "keys/indexer.pk8"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(stderr(&again).contains("already exists"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn keygen_warns_about_keys_inside_a_git_work_tree() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let output = indexer(dir.path(), &["keygen", "indexer.pk8"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let errors = stderr(&output);
    assert!(errors.contains("inside the git work tree"), "{errors}");
    assert_eq!(
        stdout(&output).lines().count(),
        1,
        "stdout stays the public key only"
    );
}

/// Makes a key file readable by everybody (as a careless copy would).
fn expose(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    #[cfg(windows)]
    {
        let granted = Command::new("icacls")
            .arg(path)
            .args(["/grant", "*S-1-1-0:R"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
    }
}

#[test]
fn check_config_warns_about_a_readable_key() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("servers.toml"), SERVERS).unwrap();
    assert!(
        indexer(dir.path(), &["keygen", "indexer.pk8"])
            .status
            .success()
    );
    std::fs::write(
        dir.path().join("indexer.toml"),
        "servers_file = \"servers.toml\"\nsigning_key_file = \"indexer.pk8\"\n",
    )
    .unwrap();
    let private = indexer(dir.path(), &["check-config"]);
    assert!(private.status.success());
    assert!(
        !stderr(&private).contains("warning"),
        "{}",
        stderr(&private)
    );

    expose(&dir.path().join("indexer.pk8"));
    let exposed = indexer(dir.path(), &["check-config"]);
    assert!(exposed.status.success(), "a warning, not a failure");
    let errors = stderr(&exposed);
    assert!(errors.contains("signing: warning:"), "{errors}");
}

#[test]
fn check_config_accepts_a_valid_setup() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("servers.toml"), SERVERS).unwrap();
    let keygen = indexer(dir.path(), &["keygen", "indexer.pk8"]);
    assert!(keygen.status.success());
    let public_key = stdout(&keygen).trim().to_owned();
    std::fs::write(
        dir.path().join("indexer.toml"),
        "servers_file = \"servers.toml\"\nsigning_key_file = \"indexer.pk8\"\nkey_id = \"kr-2026\"\n",
    )
    .unwrap();

    // ./indexer.toml is picked up implicitly; --config works too.
    for args in [
        &["check-config"][..],
        &["--config", "indexer.toml", "check-config"][..],
    ] {
        let output = indexer(dir.path(), args);
        assert!(output.status.success(), "{}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains("config: ok"), "{text}");
        assert!(text.contains("2 servers, 1 enabled"), "{text}");
        assert!(text.contains("key_id=kr-2026"), "{text}");
        assert!(text.contains(&public_key), "{text}");
    }
}

#[test]
fn check_config_reports_invalid_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("servers.toml"),
        SERVERS.replace("region = \"CN\"", "region = \"JP\""),
    )
    .unwrap();
    let output = indexer(dir.path(), &["check-config"]);
    assert_eq!(output.status.code(), Some(1));
    let errors = stderr(&output);
    assert!(errors.contains("cn-1"), "{errors}");
    assert!(errors.contains("region"), "{errors}");

    std::fs::write(dir.path().join("indexer.toml"), "probe_timeout_ms = 5\n").unwrap();
    let output = indexer(dir.path(), &["check-config"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("probe_timeout_ms"));

    let output = indexer(dir.path(), &["--config", "missing.toml", "check-config"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("not found"));
}

fn indexer_with_stdin(dir: &Path, args: &[&str], input: &str) -> Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut command = Command::new(env!("CARGO_BIN_EXE_hz-indexer"));
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.env_remove(CONFIG_PATH_ENV);
    for key in KEYS {
        command.env_remove(env_var_for(key));
    }
    let mut child = command.spawn().expect("run hz-indexer");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().expect("wait for hz-indexer")
}

fn json_of(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("one JSON document ({e}): {}", stdout(output)))
}

#[test]
fn the_manager_commands_check_write_and_record_the_configuration() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("servers.toml"), SERVERS).unwrap();
    std::fs::write(
        dir.path().join("indexer.toml"),
        "bind = \"127.0.0.1:4647\"\nservers_file = \"servers.toml\"\n",
    )
    .unwrap();

    let check = indexer(dir.path(), &["config", "check", "--json"]);
    assert!(check.status.success(), "{}", stderr(&check));
    let report = json_of(&check);
    assert_eq!(report["valid"], true);
    assert_eq!(report["servers"]["count"], 2);
    assert_eq!(report["servers"]["enabled"], 1);
    assert_eq!(report["signing"]["enabled"], false);

    // A broken servers file is refused (exit 1) and nothing changes.
    let broken = indexer_with_stdin(
        dir.path(),
        &["config", "write", "servers", "--stdin", "--json"],
        &SERVERS.replace("region = \"CN\"", "region = \"JP\""),
    );
    assert_eq!(broken.status.code(), Some(1), "{}", stderr(&broken));
    assert_eq!(json_of(&broken)["written"], serde_json::json!([]));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("servers.toml")).unwrap(),
        SERVERS
    );

    let renamed = SERVERS.replace("한국 1", "한국 하나");
    let written = indexer_with_stdin(
        dir.path(),
        &["config", "write", "servers", "--stdin", "--json"],
        &renamed,
    );
    assert!(written.status.success(), "{}", stderr(&written));
    let report = json_of(&written);
    assert_eq!(report["history"]["recorded"], true, "{report}");
    assert_eq!(report["restartRequired"], false);
    assert!(
        std::fs::read_to_string(dir.path().join("servers.toml"))
            .unwrap()
            .contains("한국 하나")
    );
    assert!(dir.path().join("config-history").join("HEAD").is_file());

    let history = indexer(dir.path(), &["config", "history", "--json"]);
    assert!(history.status.success(), "{}", stderr(&history));
    let entries = json_of(&history)["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 1);
    assert!(
        entries[0]["summary"]
            .as_str()
            .unwrap()
            .starts_with("config write servers")
    );

    let status = indexer(
        dir.path(),
        &[
            "manage",
            "status",
            "--name",
            "hz-test-no-such-indexer-46",
            "--json",
        ],
    );
    assert!(status.status.success(), "{}", stderr(&status));
    let report = json_of(&status);
    assert_eq!(report["program"], "hz-indexer");
    assert_eq!(report["service"]["installed"], false);
    assert_eq!(
        report["health"]["url"],
        "http://127.0.0.1:4647/api/v1/health"
    );
}

#[test]
fn usage_errors_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let output = indexer(dir.path(), &["frobnicate"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("usage:"));
    let output = indexer(dir.path(), &["keygen"]);
    assert_eq!(output.status.code(), Some(2));

    let output = indexer(dir.path(), &["--version"]);
    assert!(output.status.success());
    assert_eq!(
        stdout(&output).trim(),
        format!("hz-indexer {}", env!("CARGO_PKG_VERSION"))
    );
    let output = indexer(dir.path(), &["--help"]);
    assert!(stdout(&output).contains("keygen <out.pk8>"));
}
