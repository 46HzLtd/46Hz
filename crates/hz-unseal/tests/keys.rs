//! Making and keeping the pure post-quantum v4 key: `generate`, `key-info`,
//! `export-public`, `practice`, `backup`, passphrase rules, and sentinel check.

mod common;

use std::path::Path;

use hz_seal::format::{ARMOR_SECRET_KEY, decode_single_armor, encode_armor};
use ml_kem::{DecapsulationKey, MlKem1024};
use pkcs8::DecodePrivateKey;

use common::{
    CLASSICAL_SECRET, PASSPHRASE, arg, generate_cli, json_of, line, stderr, stdout, twice, unseal,
    unseal_with,
};

const FILES: [&str; 5] = [
    "secret.asc",
    "secret-openssl.pem",
    "public.asc",
    "revocation.asc",
    "fingerprint.txt",
];

fn sha256(path: &Path) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, &std::fs::read(path).unwrap()).as_ref())
}

#[test]
fn generate_writes_five_pure_pqc_files_and_refuses_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let output = unseal_with(
        dir.path(),
        &[
            "generate",
            "--out",
            "key",
            "--user-id",
            "46Hz representative (throwaway)",
            "--passphrase-stdin",
            "--json",
        ],
        &twice(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let value = json_of(&output);
    assert_eq!(value["command"], "generate");
    let result = &value["result"];
    assert_eq!(result["files"]["secret"], "secret.asc");
    assert_eq!(result["files"]["transferCopy"], "secret-openssl.pem");
    assert_eq!(result["files"]["public"], "public.asc");
    assert_eq!(result["files"]["revocation"], "revocation.asc");
    assert_eq!(result["files"]["fingerprintCard"], "fingerprint.txt");
    assert_eq!(result["selfCheck"], true);
    assert_eq!(result["userId"], "46Hz representative (throwaway)");
    let fingerprint = result["fingerprint"].as_str().unwrap().to_owned();
    let subkey = result["encryptionSubkey"].as_str().unwrap().to_owned();
    assert_eq!(fingerprint.len(), 64);
    assert_eq!(subkey.len(), 64);
    assert_eq!(result["encryptionKeyId"], subkey.as_str());

    let key = dir.path().join("key");
    for name in FILES {
        assert!(key.join(name).is_file(), "{name}");
    }

    // public.asc loads cleanly through hz-seal.
    let keys =
        hz_seal::SealKeys::load(&[key.join("public.asc")], std::time::SystemTime::now()).unwrap();
    let recipient = keys.recipients().next().unwrap();
    assert_eq!(recipient.fingerprint, fingerprint);
    assert_eq!(recipient.encryption_fingerprint, subkey);
    assert!(recipient.expires_at.is_none());

    // secret-openssl.pem is a standard encrypted PKCS#8 ML-KEM-1024 key.
    let pem = std::fs::read_to_string(key.join("secret-openssl.pem")).unwrap();
    assert!(pem.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----"));
    assert!(
        DecapsulationKey::<MlKem1024>::from_pkcs8_encrypted_pem(&pem, b"wrong passphrase").is_err()
    );
    assert!(
        DecapsulationKey::<MlKem1024>::from_pkcs8_encrypted_pem(&pem, PASSPHRASE.as_bytes())
            .is_ok()
    );

    // revocation.asc is disarmed with `:` before `-----BEGIN 46HZ SEAL REVOCATION V4-----`.
    let revocation = std::fs::read_to_string(key.join("revocation.asc")).unwrap();
    assert!(revocation.contains(":-----BEGIN 46HZ SEAL REVOCATION V4-----"));

    // fingerprint.txt shows both 64-hex fingerprints grouped by 4 and pure PQC algorithms.
    let card = std::fs::read_to_string(key.join("fingerprint.txt")).unwrap();
    assert!(card.contains(&format!("{} {}", &fingerprint[..4], &fingerprint[4..8])));
    assert!(card.contains(&format!("{} {}", &subkey[..4], &subkey[4..8])));
    assert!(card.contains("SLH-DSA-SHAKE-256s"));
    assert!(card.contains("ML-KEM-1024"));

    // Never overwrites.
    let before: Vec<String> = FILES.iter().map(|name| sha256(&key.join(name))).collect();
    let output = unseal_with(
        dir.path(),
        &[
            "generate",
            "--out",
            "key",
            "--user-id",
            "another",
            "--passphrase-stdin",
            "--json",
        ],
        &twice(PASSPHRASE),
    );
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(json_of(&output)["error"]["code"], "EXISTS");
    let after: Vec<String> = FILES.iter().map(|name| sha256(&key.join(name))).collect();
    assert_eq!(before, after);
}

#[test]
fn passphrase_rules_are_enforced_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let generate = [
        "generate",
        "--out",
        "k",
        "--user-id",
        "x",
        "--passphrase-stdin",
        "--json",
    ];
    for (input, code) in [
        (twice("too short"), "PASSPHRASE_WEAK"),
        (twice(" a space at the start of it"), "PASSPHRASE_WEAK"),
        (
            format!("{PASSPHRASE}\n{PASSPHRASE}.\n").into_bytes(),
            "PASSPHRASE_MISMATCH",
        ),
        (line(PASSPHRASE), "PASSPHRASE_MISMATCH"),
        (Vec::new(), "PASSPHRASE_MISSING"),
        (b"\n".to_vec(), "PASSPHRASE_MISSING"),
    ] {
        let output = unseal_with(dir.path(), &generate, &input);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(json_of(&output)["error"]["code"], code);
        assert!(!dir.path().join("k").exists());
    }
    let value = json_of(&unseal(
        dir.path(),
        &["generate", "--out", "k", "--user-id", "x", "--json"],
    ));
    assert_eq!(value["error"]["code"], "PASSPHRASE_MISSING");

    let crlf = format!("\u{feff}{PASSPHRASE}\r\n{PASSPHRASE}\r\n").into_bytes();
    let output = unseal_with(dir.path(), &generate, &crlf);
    assert!(output.status.success(), "{}", stdout(&output));
    let output = unseal_with(
        dir.path(),
        &["practice", "k/secret.asc", "--passphrase-stdin", "--json"],
        &line(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stdout(&output));
}

#[test]
fn key_info_export_practice_and_backup_work_and_detect_damage() {
    let dir = tempfile::tempdir().unwrap();
    let key = generate_cli(dir.path(), "key", PASSPHRASE);
    let secret = key.join("secret.asc");
    let secret_arg = arg(&secret);

    // key-info reports Argon2id + AES-256-GCM + SLH-DSA + ML-KEM-1024.
    let value = json_of(&unseal(dir.path(), &["key-info", &secret_arg, "--json"]));
    assert_eq!(value["command"], "key-info");
    let result = &value["result"];
    assert_eq!(result["protection"]["kdf"], "Argon2id");
    assert_eq!(result["protection"]["memoryKib"], 65_536);
    assert_eq!(result["protection"]["iterations"], 3);
    assert_eq!(result["protection"]["parallelism"], 1);
    assert_eq!(result["protection"]["cipher"], "AES-256-GCM");
    assert_eq!(result["transferCopy"], "PRESENT");
    assert!(
        result["algorithms"]["primary"]
            .as_str()
            .unwrap()
            .starts_with("SLH-DSA-SHAKE-256s")
    );
    assert!(
        result["algorithms"]["encryption"]
            .as_str()
            .unwrap()
            .starts_with("ML-KEM-1024")
    );

    let info = |path: &Path| json_of(&unseal(dir.path(), &["key-info", &arg(path), "--json"]));

    // (a) Flipping a byte in secret.asc is caught as KEY_DAMAGED by integritySha256.
    let text = std::fs::read_to_string(&secret).unwrap();
    let raw = decode_single_armor(&text, ARMOR_SECRET_KEY).unwrap();
    let mut doc: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let mut ct = doc["ciphertext"].as_str().unwrap().to_owned();
    let first = if ct.starts_with('A') { 'B' } else { 'A' };
    ct.replace_range(0..1, &first.to_string());
    doc["ciphertext"] = serde_json::json!(ct);
    let flipped = dir.path().join("flipped.asc");
    std::fs::write(
        &flipped,
        encode_armor(ARMOR_SECRET_KEY, &serde_json::to_vec(&doc).unwrap()),
    )
    .unwrap();
    assert_eq!(info(&flipped)["error"]["code"], "KEY_DAMAGED");

    // (b) Wrong file kinds.
    assert_eq!(
        info(&key.join("public.asc"))["error"]["code"],
        "KEY_NOT_SECRET"
    );
    assert_eq!(
        info(&key.join("secret-openssl.pem"))["error"]["code"],
        "KEY_NOT_SECRET"
    );
    assert_eq!(
        info(&key.join("fingerprint.txt"))["error"]["code"],
        "KEY_DAMAGED"
    );
    let classical = dir.path().join("classical.asc");
    std::fs::write(&classical, CLASSICAL_SECRET).unwrap();
    assert_eq!(info(&classical)["error"]["code"], "KEY_CLASSICAL");

    // export-public writes public.asc again and never overwrites.
    let output = unseal(
        dir.path(),
        &["export-public", &secret_arg, "--out", "again.asc", "--json"],
    );
    assert!(output.status.success(), "{}", stdout(&output));
    assert_eq!(
        json_of(&unseal(
            dir.path(),
            &["export-public", &secret_arg, "--out", "again.asc", "--json"],
        ))["error"]["code"],
        "EXISTS"
    );

    // practice checks all 3 v4 formats + secret-openssl.pem.
    let practice = |s: &str, input: &[u8]| {
        json_of(&unseal_with(
            dir.path(),
            &["practice", s, "--passphrase-stdin", "--json"],
            input,
        ))
    };
    let val = practice(&secret_arg, &line(PASSPHRASE));
    assert_eq!(val["ok"], true, "{val}");
    assert_eq!(
        val["result"]["formats"],
        serde_json::json!([
            "46hz-origin-v4",
            "46hz-copy-v4",
            "46hz-text-v3",
            "46hz-raw-v1"
        ])
    );
    assert_eq!(val["result"]["transferCopy"], "CHECKED");
    assert_eq!(
        practice(&secret_arg, &line("wrong passphrase for this key"))["error"]["code"],
        "BAD_PASSPHRASE"
    );

    // Missing or wrong secret-openssl.pem -> TRANSFER_COPY.
    let own_pem = std::fs::read(key.join("secret-openssl.pem")).unwrap();
    std::fs::remove_file(key.join("secret-openssl.pem")).unwrap();
    assert_eq!(
        practice(&secret_arg, &line(PASSPHRASE))["error"]["code"],
        "TRANSFER_COPY"
    );
    std::fs::write(key.join("secret-openssl.pem"), own_pem).unwrap();

    // backup copies all 5 files, verifies SHA-256, and drills the copy.
    let output = unseal_with(
        dir.path(),
        &[
            "backup",
            &secret_arg,
            "--out",
            "drive-b",
            "--passphrase-stdin",
            "--json",
        ],
        &line(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let val = json_of(&output);
    assert_eq!(val["result"]["transferCopy"], "COPIED");
    for name in FILES {
        assert_eq!(
            sha256(&dir.path().join("drive-b").join(name)),
            sha256(&key.join(name))
        );
    }

    // backup from lone secret.asc regenerates secret-openssl.pem, public.asc, revocation.asc, fingerprint.txt.
    let lone = dir.path().join("lone");
    std::fs::create_dir(&lone).unwrap();
    std::fs::copy(&secret, lone.join("secret.asc")).unwrap();
    let output = unseal_with(
        dir.path(),
        &[
            "backup",
            &arg(&lone.join("secret.asc")),
            "--out",
            "drive-d",
            "--passphrase-stdin",
            "--json",
        ],
        &line(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let val = json_of(&output);
    assert_eq!(val["result"]["transferCopy"], "WRITTEN");
    let statuses: Vec<&str> = val["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        ["COPIED", "WRITTEN", "WRITTEN", "WRITTEN", "WRITTEN"]
    );
}

#[test]
fn a_sentinel_passphrase_never_leaves_stdin() {
    const SENTINEL: &str = "Sentinel-Passphrase-ζ46Hz-7Q2W";
    let dir = tempfile::tempdir().unwrap();
    let output = unseal_with(
        dir.path(),
        &[
            "generate",
            "--out",
            "key-json",
            "--user-id",
            "sentinel test (throwaway)",
            "--passphrase-stdin",
            "--json",
        ],
        &twice(SENTINEL),
    );
    assert!(output.status.success(), "{}", stderr(&output));
    for stream in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(!text.contains("Sentinel"), "{text}");
        assert!(!text.contains("7Q2W"), "{text}");
    }
    for name in FILES {
        let bytes = std::fs::read(dir.path().join("key-json").join(name)).unwrap();
        assert!(
            !bytes.windows(8).any(|w| w == b"Sentinel"),
            "{name} leaked sentinel passphrase"
        );
    }
}
