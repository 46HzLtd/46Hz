//! The `hz-unseal` binary without a secret key: key-check, signer-check, the
//! OpenSSL 3.5+ fallback's `check`, selftest, usage and the `hz-unseal-v3` JSON envelope.

mod common;

use std::process::Output;

use hz_seal::SealedOrigin;

use common::{
    CLASSICAL_PUBLIC, fingerprints, fixture_arg, fixture_path, generate_key, json_of, signer,
    stderr, stdout, unseal, unsigned, unwrapped,
};

#[test]
fn key_check_prints_the_fingerprints() {
    let dir = tempfile::tempdir().unwrap();
    let output = unseal(dir.path(), &["key-check", &fixture_arg("good.asc")]);
    assert!(output.status.success(), "{}", stderr(&output));
    let (primary, encryption) = fingerprints("good.fpr");
    let text = stdout(&output);
    assert!(text.contains("key 1: ok"), "{text}");
    assert!(text.contains(&primary), "{text}");
    assert!(text.contains(&encryption), "{text}");
    assert!(text.contains("ML-KEM-1024"), "{text}");
    assert!(text.contains("expires:            never"), "{text}");

    let output = unseal(
        dir.path(),
        &[
            "key-check",
            &fixture_arg("good.asc"),
            &fixture_arg("second-good.asc"),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("key 2: ok"));

    std::fs::copy(fixture_path("good.asc"), dir.path().join("key=1.asc")).unwrap();
    let output = unseal(dir.path(), &["key-check", "key=1.asc"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&primary));
}

#[test]
fn key_check_explains_a_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let output = unseal(
        dir.path(),
        &["key-check", &fixture_arg("expired-primary.asc")],
    );
    assert_eq!(output.status.code(), Some(1));
    let errors = stderr(&output);
    assert!(errors.contains("expired-primary.asc"), "{errors}");
    assert!(errors.contains("expired on 2020-01-02"), "{errors}");

    let secret = dir.path().join("secret.asc");
    std::fs::write(
        &secret,
        "-----BEGIN 46HZ SEAL SECRET KEY V4-----\nAAAA\n-----END 46HZ SEAL SECRET KEY V4-----\n",
    )
    .unwrap();
    let output = unseal(dir.path(), &["key-check", "secret.asc"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SECRET key"),
        "{}",
        stderr(&output)
    );
}

struct CheckFolder {
    dir: tempfile::TempDir,
    record: SealedOrigin,
    generated: hz_seal::GeneratedSigner,
}

impl CheckFolder {
    fn new() -> Self {
        Self::with(SealedOrigin::sample(chrono::Utc::now()))
    }

    fn with(record: SealedOrigin) -> Self {
        let json = record.to_json().unwrap();
        Self::with_json(record, &json)
    }

    fn with_json(record: SealedOrigin, json: &[u8]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (_, generated) = signer();
        std::fs::write(
            dir.path().join("inner.json"),
            unwrapped(json, &generated.secret_armored),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("binding.json"),
            serde_json::to_vec_pretty(&record.binding).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join("signer.asc"), &generated.public_armored).unwrap();
        Self {
            dir,
            record,
            generated,
        }
    }

    fn check(&self, extra: &[&str]) -> Output {
        let mut args = vec![
            "check",
            "inner.json",
            "binding.json",
            "--signer",
            "signer.asc",
        ];
        args.extend_from_slice(extra);
        unseal(self.dir.path(), &args)
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }
}

#[test]
fn check_verifies_the_signature_target_binding_and_text() {
    let folder = CheckFolder::new();
    std::fs::write(folder.path("body.txt"), b"46Hz origin seal sample").unwrap();
    let output = folder.check(&[
        "--expect",
        "letter:sample-letter",
        "--body",
        "body.txt",
        "--out",
        "opened.json",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("match: the record was sealed for letter sample-letter"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "signed by the server key {}",
            folder.generated.fingerprint
        )),
        "{text}"
    );
    assert!(text.contains("the text matches"), "{text}");
    assert!(
        text.lines().any(|line| line == "format 46hz-origin-v4"),
        "check says which format it read: {text}"
    );
    for sealed in ["192.0.2.46", "192.0.2.1", "sample device", "Sample OS"] {
        assert!(!text.contains(sealed), "check prints no origin: {text}");
    }
    let opened = std::fs::read(folder.path("opened.json")).unwrap();
    assert_eq!(SealedOrigin::from_json(&opened).unwrap(), folder.record);

    let again = folder.check(&["--expect", "letter:sample-letter", "--out", "opened.json"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(
        stderr(&again).contains("never overwrites"),
        "{}",
        stderr(&again)
    );
}

#[test]
fn check_refuses_earlier_formats_and_reads_comments() {
    for old in ["46hz-origin-v1", "46hz-origin-v2", "46hz-origin-v3"] {
        let record = SealedOrigin::sample(chrono::Utc::now());
        let mut value: serde_json::Value =
            serde_json::from_slice(&record.to_json().unwrap()).unwrap();
        value["format"] = old.into();
        let folder = CheckFolder::with_json(record, value.to_string().as_bytes());
        let output = folder.check(&["--expect", "letter:sample-letter", "--json"]);
        assert_eq!(output.status.code(), Some(1), "{old}");
        let refused = json_of(&output);
        assert_eq!(refused["error"]["code"], "FORMAT", "{old}");
        assert!(
            refused["error"]["message"]
                .as_str()
                .unwrap()
                .contains("is not 46hz-origin-v4"),
            "{refused}"
        );
    }

    let mut record = SealedOrigin::sample(chrono::Utc::now());
    record.binding.kind = hz_seal::OriginKind::Comment;
    record.binding.target_id = "sample-comment".to_owned();
    let comment = CheckFolder::with(record);
    let output = comment.check(&["--expect", "comment:sample-comment"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).starts_with("match: the record was sealed for comment sample-comment"));
}

#[test]
fn check_refuses_what_the_server_did_not_sign() {
    let folder = CheckFolder::new();
    let json = folder.record.to_json().unwrap();
    let expect = ["--expect", "letter:sample-letter"];

    // Signed by another key.
    let (_, other) = signer();
    std::fs::write(
        folder.path("inner.json"),
        unwrapped(&json, &other.secret_armored),
    )
    .unwrap();
    let output = folder.check(&expect);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("server key"),
        "{}",
        stderr(&output)
    );

    // Not signed with a valid signature.
    std::fs::write(folder.path("inner.json"), unsigned(&json)).unwrap();
    let output = folder.check(&expect);
    assert_eq!(output.status.code(), Some(1));

    // Still-encrypted file instead of decrypted inner.json.
    let keys =
        hz_seal::SealKeys::load(&[fixture_path("good.asc")], std::time::SystemTime::now()).unwrap();
    let signer_obj = hz_seal::SealSigner::from_armored(&folder.generated.secret_armored).unwrap();
    std::fs::write(
        folder.path("inner.json"),
        keys.seal(&folder.record, &signer_obj).unwrap(),
    )
    .unwrap();
    let output = folder.check(&expect);
    assert_eq!(output.status.code(), Some(1));
    let errors = stderr(&output);
    assert!(errors.contains("still encrypted"), "{errors}");
    assert!(errors.contains("hz-unseal open"), "{errors}");
}

#[test]
fn check_refuses_another_target_binding_or_text() {
    let folder = CheckFolder::new();

    let output = folder.check(&["--expect", "letter:another-letter"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("not for letter another-letter"));

    let expect = ["--expect", "letter:sample-letter"];
    let mut other = folder.record.binding.clone();
    other.record_id = "someone-else".to_owned();
    std::fs::write(
        folder.path("binding.json"),
        serde_json::to_vec(&other).unwrap(),
    )
    .unwrap();
    let output = folder.check(&expect);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("MISMATCH in recordId"));

    std::fs::write(
        folder.path("binding.json"),
        serde_json::to_vec(&folder.record.binding).unwrap(),
    )
    .unwrap();
    std::fs::write(folder.path("body.txt"), b"another text").unwrap();
    let output = folder.check(&["--expect", "letter:sample-letter", "--body", "body.txt"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("bodySha256 differs"));
}

#[test]
fn selftest_passes() {
    let dir = tempfile::tempdir().unwrap();
    let output = unseal(dir.path(), &["selftest"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("selftest: ok"), "{text}");
    assert!(
        text.contains("46hz-origin-v4")
            && text.contains("46hz-copy-v4")
            && text.contains("46hz-text-v3")
            && text.contains("46hz-raw-v1"),
        "selftest runs all v4 formats: {text}"
    );
    assert!(text.contains("OpenSSL"), "{text}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn check_reads_sealed_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (_, generated) = signer();
    let copy = hz_seal::SealedCopy::sample(chrono::Utc::now());
    let json = copy.to_json().unwrap();
    std::fs::write(
        dir.path().join("inner.json"),
        unwrapped(&json, &generated.secret_armored),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("binding.json"),
        serde_json::to_vec_pretty(&copy.binding).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.path().join("signer.asc"), &generated.public_armored).unwrap();
    std::fs::write(dir.path().join("body.txt"), copy.raw_text.as_bytes()).unwrap();

    let output = unseal(
        dir.path(),
        &[
            "check",
            "inner.json",
            "binding.json",
            "--signer",
            "signer.asc",
            "--expect",
            "copy:sample-troubling-letter",
            "--body",
            "body.txt",
            "--out",
            "opened.json",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("format 46hz-copy-v4"), "{text}");
    let opened = std::fs::read(dir.path().join("opened.json")).unwrap();
    assert_eq!(hz_seal::SealedCopy::from_json(&opened).unwrap(), copy);
}

#[test]
fn key_check_and_signer_check_with_json() {
    let dir = tempfile::tempdir().unwrap();
    let output = unseal(
        dir.path(),
        &["--json", "key-check", &fixture_arg("good.asc")],
    );
    assert!(output.status.success());
    let value = json_of(&output);
    assert_eq!(value["command"], "key-check");
    assert_eq!(value["ok"], true);
    let (primary, encryption) = fingerprints("good.fpr");
    let key = &value["result"]["keys"][0];
    assert_eq!(key["fingerprint"], primary.as_str());
    assert_eq!(key["encryptionSubkey"], encryption.as_str());
    assert!(key["expiresAt"].is_null());

    for (name, code) in [
        ("classical-pgp.asc", "KEY_CLASSICAL"),
        ("revocation-block.asc", "KEY_REVOKED"),
        ("expired-primary.asc", "KEY_EXPIRED"),
        ("bad-binding.asc", "KEY_INVALID"),
    ] {
        let output = unseal(dir.path(), &["key-check", &fixture_arg(name), "--json"]);
        assert_eq!(output.status.code(), Some(1), "{name}");
        let value = json_of(&output);
        assert_eq!(value["error"]["code"], code, "{name}");
    }
    std::fs::write(dir.path().join("classical.asc"), CLASSICAL_PUBLIC).unwrap();
    let value = json_of(&unseal(
        dir.path(),
        &["key-check", "classical.asc", "--json"],
    ));
    assert_eq!(value["error"]["code"], "KEY_CLASSICAL");

    let (_, generated) = signer();
    std::fs::write(dir.path().join("signer.asc"), &generated.public_armored).unwrap();
    let value = json_of(&unseal(
        dir.path(),
        &["signer-check", "signer.asc", "--json"],
    ));
    assert_eq!(value["command"], "signer-check");
    assert_eq!(
        value["result"]["fingerprint"],
        generated.fingerprint.as_str()
    );

    // Representative key refused as signer.
    let rep = generate_key("rep");
    std::fs::write(dir.path().join("rep.asc"), &rep.public_armored).unwrap();
    let value = json_of(&unseal(dir.path(), &["signer-check", "rep.asc", "--json"]));
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SIGNER");
}

#[test]
fn json_usage_errors_selftest_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let output = unseal(dir.path(), &["no-such-command", "x.asc", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json_of(&output)["error"]["code"], "USAGE");

    let value = json_of(&unseal(dir.path(), &["--json", "--version"]));
    assert_eq!(value["command"], "version");
    assert_eq!(value["ok"], true);

    let output = unseal(dir.path(), &["selftest", "--json"]);
    assert!(output.status.success());
    let value = json_of(&output);
    assert_eq!(value["command"], "selftest");
    assert_eq!(
        value["result"]["formats"],
        serde_json::json!([
            "46hz-origin-v4",
            "46hz-copy-v4",
            "46hz-text-v3",
            "46hz-raw-v1"
        ])
    );
    assert_eq!(value["result"]["transferCopy"], true);

    let help = stdout(&unseal(dir.path(), &["--help"]));
    assert!(help.contains("never from an argument, a file or the environment"));
    assert!(help.contains("ML-KEM-1024"));
    assert!(help.contains("SLH-DSA-SHAKE-256s"));
    assert!(help.contains("secret-openssl.pem"));
}
