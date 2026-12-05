//! `open`: one pure post-quantum v4 sealed value opened in memory.

mod common;

use std::time::SystemTime;

use hz_seal::{ALG_KEM, SealKeys, SealedCopy, SealedOrigin, SealedRaw};

use common::{
    CLASSICAL_SEALED, PASSPHRASE, arg, generate_cli, generate_key, json_of, line, seal_raw_v4,
    signer, stderr, stdout, unseal_with,
};

#[test]
fn open_verifies_a_record_and_a_copy_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let key = generate_cli(dir.path(), "key", PASSPHRASE);
    let secret = arg(&key.join("secret.asc"));
    let keys = SealKeys::load(&[key.join("public.asc")], SystemTime::now()).unwrap();
    let encryption_key_id = keys
        .recipients()
        .next()
        .unwrap()
        .encryption_fingerprint
        .clone();
    let (server, generated) = signer();
    std::fs::write(dir.path().join("signer.asc"), &generated.public_armored).unwrap();

    let record = SealedOrigin::sample(chrono::Utc::now());
    std::fs::write(
        dir.path().join("origin.asc"),
        keys.seal(&record, &server).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("binding.json"),
        serde_json::to_vec_pretty(&record.binding).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.path().join("body.txt"), b"46Hz origin seal sample").unwrap();
    let open = |extra: &[&str], input: &[u8]| {
        let mut args = vec![
            "open",
            "origin.asc",
            "--secret",
            secret.as_str(),
            "--signer",
            "signer.asc",
            "--passphrase-stdin",
        ];
        args.extend_from_slice(extra);
        unseal_with(dir.path(), &args, input)
    };

    let output = open(
        &[
            "--expect",
            "letter:sample-letter",
            "--binding",
            "binding.json",
            "--body",
            "body.txt",
            "--out",
            "opened.json",
            "--json",
        ],
        &line(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let text = stdout(&output);
    let value = json_of(&output);
    assert_eq!(value["command"], "open");
    let result = &value["result"];
    assert_eq!(result["kind"], "origin");
    assert_eq!(result["format"], "46hz-origin-v4");
    assert_eq!(result["signerFingerprint"], generated.fingerprint.as_str());
    assert_eq!(result["bindingChecked"], true);
    assert_eq!(result["textChecked"], true);
    assert_eq!(result["out"], "opened.json");
    assert_eq!(
        result["encryptedTo"][0]["keyId"],
        encryption_key_id.as_str()
    );
    assert_eq!(result["encryptedTo"][0]["algorithm"], ALG_KEM);
    assert_eq!(result["encryptedTo"][0]["postQuantum"], true);
    for sealed in ["192.0.2.46", "192.0.2.1", "sample device", "Sample OS"] {
        assert!(!text.contains(sealed), "open prints no origin: {text}");
    }
    let opened = std::fs::read(dir.path().join("opened.json")).unwrap();
    assert_eq!(SealedOrigin::from_json(&opened).unwrap(), record);

    let output = open(&["--expect", "letter:sample-letter"], &line(PASSPHRASE));
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).starts_with("opened in memory with the key"));
    assert!(!stdout(&output).contains("192.0.2.46"));

    // Never overwrites (before passphrase).
    assert_eq!(
        json_of(&open(
            &[
                "--expect",
                "letter:sample-letter",
                "--out",
                "opened.json",
                "--json",
            ],
            &line(PASSPHRASE),
        ))["error"]["code"],
        "EXISTS"
    );

    assert_eq!(
        json_of(&open(
            &["--expect", "letter:another-letter", "--json"],
            &line(PASSPHRASE),
        ))["error"]["code"],
        "MISMATCH"
    );
    assert_eq!(
        json_of(&open(
            &["--expect", "letter:sample-letter", "--json"],
            &line("not the passphrase of this key"),
        ))["error"]["code"],
        "BAD_PASSPHRASE"
    );

    // Sealed copy (`46hz-copy-v4`).
    let copy = SealedCopy::sample(chrono::Utc::now());
    std::fs::write(
        dir.path().join("copy.asc"),
        keys.seal_copy(&copy, &server).unwrap(),
    )
    .unwrap();
    let output = unseal_with(
        dir.path(),
        &[
            "open",
            "copy.asc",
            "--secret",
            &secret,
            "--signer",
            "signer.asc",
            "--expect",
            "copy:sample-troubling-letter",
            "--out",
            "copy.json",
            "--passphrase-stdin",
            "--json",
        ],
        &line(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let value = json_of(&output);
    assert_eq!(value["result"]["kind"], "copy");
    assert_eq!(value["result"]["format"], "46hz-copy-v4");
    assert_eq!(
        SealedCopy::from_json(&std::fs::read(dir.path().join("copy.json")).unwrap()).unwrap(),
        copy
    );

    // Submission-time sealed original raw text (`46hz-raw-v1`).
    let raw = SealedRaw::sample(chrono::Utc::now());
    std::fs::write(
        dir.path().join("raw.asc"),
        keys.seal_raw(&raw, &server).unwrap(),
    )
    .unwrap();
    let output = unseal_with(
        dir.path(),
        &[
            "open",
            "raw.asc",
            "--secret",
            &secret,
            "--signer",
            "signer.asc",
            "--expect",
            "raw:letter:sample-raw-letter",
            "--out",
            "raw.json",
            "--passphrase-stdin",
            "--json",
        ],
        &line(PASSPHRASE),
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let value = json_of(&output);
    assert_eq!(value["result"]["kind"], "raw");
    assert_eq!(value["result"]["format"], "46hz-raw-v1");
    assert_eq!(
        SealedRaw::from_json(&std::fs::read(dir.path().join("raw.json")).unwrap()).unwrap(),
        raw
    );
}

#[test]
fn open_refuses_values_this_key_cannot_open_before_the_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let key = generate_cli(dir.path(), "key", PASSPHRASE);
    let secret = arg(&key.join("secret.asc"));
    let (server, generated) = signer();
    std::fs::write(dir.path().join("signer.asc"), &generated.public_armored).unwrap();
    let record = SealedOrigin::sample(chrono::Utc::now());
    let json = record.to_json().unwrap();

    let other = generate_key("another key");
    let other_keys = SealKeys::from_armored(&[&other.public_armored], SystemTime::now()).unwrap();
    std::fs::write(
        dir.path().join("other.asc"),
        other_keys.seal(&record, &server).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.path().join("classical.asc"), CLASSICAL_SEALED).unwrap();
    std::fs::write(dir.path().join("garbage.asc"), b"not a sealed value").unwrap();

    for (file, code) in [
        ("other.asc", "NOT_RECIPIENT"),
        ("classical.asc", "SEALED_CLASSICAL"),
        ("garbage.asc", "FORMAT"),
    ] {
        let value = json_of(&unseal_with(
            dir.path(),
            &[
                "open",
                file,
                "--secret",
                &secret,
                "--signer",
                "signer.asc",
                "--expect",
                "letter:sample-letter",
                "--json",
            ],
            &line(PASSPHRASE),
        ));
        assert_eq!(value["error"]["code"], code, "{file}: {value}");
    }

    // Stale v3 record sealed inside a v4 envelope is refused by format tag.
    let mut old: serde_json::Value = serde_json::from_slice(&json).unwrap();
    old["format"] = "46hz-origin-v3".into();
    let public = std::fs::read_to_string(key.join("public.asc")).unwrap();
    std::fs::write(
        dir.path().join("old.asc"),
        seal_raw_v4(
            old.to_string().as_bytes(),
            &generated.secret_armored,
            &public,
        ),
    )
    .unwrap();
    let value = json_of(&unseal_with(
        dir.path(),
        &[
            "open",
            "old.asc",
            "--secret",
            &secret,
            "--signer",
            "signer.asc",
            "--expect",
            "letter:sample-letter",
            "--passphrase-stdin",
            "--json",
        ],
        &line(PASSPHRASE),
    ));
    assert_eq!(value["error"]["code"], "FORMAT", "{value}");
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("is not 46hz-origin-v4")
    );
}
