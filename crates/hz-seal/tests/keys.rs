//! Which public keys the pure post-quantum v4 seal accepts: fixtures made by
//! `examples/regenerate-fixtures.rs` and keys generated in memory. Only pure
//! FIPS 205 `SLH-DSA-SHAKE-256s` + FIPS 203 `ML-KEM-1024` v4 keys are accepted.

mod common;

use std::time::SystemTime;

use hz_seal::format::{ARMOR_PUBLIC_KEY, encode_armor};
use hz_seal::{SealError, SealKeys, verify_revocation_doc};

use common::{
    fake_secret_block, fingerprints, fixture, fixture_path, generate_key, generate_key_at,
};

fn check(name: &str) -> Result<SealKeys, SealError> {
    SealKeys::from_armored(&[&fixture(name)], SystemTime::now())
}

#[test]
fn accepts_the_pure_pqc_v4_key_hz_unseal_makes() {
    let keys = check("good.asc").unwrap();
    let (primary, encryption) = fingerprints("good.fpr");
    assert_eq!(primary.len(), 64);
    assert_eq!(encryption.len(), 64);
    assert_ne!(primary, encryption);
    let recipients: Vec<_> = keys.recipients().collect();
    assert_eq!(recipients.len(), 1);
    assert_eq!(recipients[0].fingerprint, primary);
    assert_eq!(recipients[0].encryption_fingerprint, encryption);
    assert_eq!(
        recipients[0].user_ids,
        vec!["46Hz seal test key (good)".to_owned()]
    );
    assert_eq!(recipients[0].expires_at, None);
    assert_eq!(keys.earliest_expiry(), None);
    assert!(!recipients[0].expires_within(SystemTime::now()));
    let debug = format!("{keys:?}");
    assert!(debug.contains(&primary), "{debug}");
    assert_eq!(
        recipients[0].created_at.to_rfc3339(),
        "2026-01-01T00:00:00+00:00"
    );
}

#[test]
fn refuses_expired_revoked_tampered_and_classical_keys() {
    let err = check("expired-primary.asc").unwrap_err();
    match &err {
        SealError::Expired {
            fingerprint,
            expired_at,
        } => {
            assert_eq!(fingerprint.len(), 64);
            assert_eq!(expired_at.to_rfc3339(), "2020-01-02T00:00:00+00:00");
        }
        other => panic!("unexpected error {other:?}"),
    }
    assert!(err.to_string().contains("hz-unseal"), "{err}");

    let err = check("bad-binding.asc").unwrap_err();
    assert!(matches!(err, SealError::NoSelfSignature { .. }), "{err}");

    let err = check("revocation-block.asc").unwrap_err();
    assert!(matches!(err, SealError::Revoked { .. }), "{err}");

    let err = check("classical-pgp.asc").unwrap_err();
    assert!(matches!(err, SealError::ClassicalKey { .. }), "{err}");
    let text = err.to_string();
    assert!(text.contains("ML-KEM-1024"), "{text}");
    assert!(text.contains("SLH-DSA-SHAKE-256s"), "{text}");
    assert!(text.contains("OpenPGP"), "{text}");

    // Accepting expired keys forgives expiry ONLY, nothing else.
    for name in [
        "bad-binding.asc",
        "revocation-block.asc",
        "classical-pgp.asc",
    ] {
        assert!(
            SealKeys::from_armored_accepting_expired(&[&fixture(name)], SystemTime::now()).is_err(),
            "{name}"
        );
    }
}

#[test]
fn a_holder_that_already_seals_accepts_a_key_whose_only_fault_is_its_expiry() {
    let now = SystemTime::now();
    let keys =
        SealKeys::from_armored_accepting_expired(&[&fixture("expired-primary.asc")], now).unwrap();
    let recipient = keys.recipients().next().unwrap();
    assert!(recipient.is_expired(now));
    assert!(recipient.expires_within(now));
    assert_eq!(
        recipient.expires_at.map(|at| at.to_rfc3339()).as_deref(),
        Some("2020-01-02T00:00:00+00:00")
    );
    assert!(check("expired-primary.asc").is_err());

    let path = fixture_path("expired-primary.asc");
    assert!(SealKeys::load(&[&path], now).is_err());
    let loaded = SealKeys::load_accepting_expired(&[&path], now).unwrap();
    assert!(loaded.recipients().next().unwrap().is_expired(now));

    let good = SealKeys::from_armored_accepting_expired(&[&fixture("good.asc")], now).unwrap();
    assert!(!good.recipients().next().unwrap().is_expired(now));
}

#[test]
fn refuses_secret_keys_and_other_files() {
    let secret = fake_secret_block();
    let err = SealKeys::from_armored(&[&secret], SystemTime::now()).unwrap_err();
    assert!(matches!(err, SealError::SecretKey), "{err}");
    assert!(err.to_string().contains("SECRET key"), "{err}");
    assert!(
        err.to_string().contains("public.asc hz-unseal wrote"),
        "{err}"
    );

    // Standard PKCS#8 encrypted private key (OpenSSL fallback copy) is refused as SecretKey.
    let pem_secret =
        "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n";
    let err = SealKeys::from_armored(&[pem_secret], SystemTime::now()).unwrap_err();
    assert!(matches!(err, SealError::SecretKey), "{err}");

    // Legacy PGP private key block is refused as SecretKey.
    let pgp_secret =
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nAAAA\n-----END PGP PRIVATE KEY BLOCK-----\n";
    let err = SealKeys::from_armored(&[pgp_secret], SystemTime::now()).unwrap_err();
    assert!(matches!(err, SealError::SecretKey), "{err}");

    // A public key followed by a secret key in the same file is refused as SecretKey.
    let both = format!("{}\n{secret}", fixture("good.asc"));
    let err = SealKeys::from_armored(&[&both], SystemTime::now()).unwrap_err();
    assert!(matches!(err, SealError::SecretKey), "{err}");

    // Two public keys in one file: refused as MultipleKeys.
    let two = format!("{}\n{}", fixture("good.asc"), fixture("second-good.asc"));
    let err = SealKeys::from_armored(&[&two], SystemTime::now()).unwrap_err();
    assert!(matches!(err, SealError::MultipleKeys), "{err}");

    for text in [
        "",
        "hello",
        "-----BEGIN 46HZ SEALED RECORD V4-----\nAAAA\n-----END 46HZ SEALED RECORD V4-----\n",
        "-----BEGIN PGP MESSAGE-----\n\nwcBMA\n-----END PGP MESSAGE-----\n",
    ] {
        let err = SealKeys::from_armored(&[text], SystemTime::now()).unwrap_err();
        assert!(
            matches!(err, SealError::NotArmoredPublicKey),
            "{text:?}: {err}"
        );
    }

    // One character flipped in the middle of the key material is detected.
    let good = fixture("good.asc");
    let mut lines: Vec<String> = good.lines().map(str::to_owned).collect();
    let body = lines
        .iter()
        .position(|l| l.len() == 64)
        .expect("a full base64 line");
    let mut chars: Vec<char> = lines[body].chars().collect();
    chars[30] = if chars[30] == 'A' { 'B' } else { 'A' };
    lines[body] = chars.into_iter().collect();
    let broken = lines.join("\n");
    assert!(SealKeys::from_armored(&[&broken], SystemTime::now()).is_err());
}

#[test]
fn verifies_slh_dsa_revocation_certificates() {
    let key = generate_key("revocation check");
    verify_revocation_doc(&key.revocation_doc, &key.public_doc).unwrap();

    // Tampering with reason breaks verification.
    let mut tampered = key.revocation_doc.clone();
    tampered.reason = "different reason".to_owned();
    assert!(verify_revocation_doc(&tampered, &key.public_doc).is_err());

    // Another key's public doc does not match.
    let other = generate_key("other key");
    assert!(verify_revocation_doc(&key.revocation_doc, &other.public_doc).is_err());
}

#[test]
fn refuses_wrong_formats_algorithms_and_future_dates() {
    let key = generate_key_at("algo-check", "2026-01-01T00:00:00Z", None);
    let armor = |doc: &hz_seal::PublicKeyDoc| {
        encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(doc).unwrap())
    };

    let mut wrong_format = key.public_doc.clone();
    wrong_format.format = "46hz-seal-public-v3".to_owned();
    assert!(matches!(
        SealKeys::from_armored(&[&armor(&wrong_format)], SystemTime::now()),
        Err(SealError::UnsupportedVersion { .. })
    ));

    let mut wrong_root = key.public_doc.clone();
    wrong_root.root_algorithm = "Ed25519".to_owned();
    assert!(matches!(
        SealKeys::from_armored(&[&armor(&wrong_root)], SystemTime::now()),
        Err(SealError::PrimaryAlgorithm { .. })
    ));

    let mut wrong_kem = key.public_doc.clone();
    wrong_kem.encryption_algorithm = "ML-KEM-768+X25519".to_owned();
    assert!(matches!(
        SealKeys::from_armored(&[&armor(&wrong_kem)], SystemTime::now()),
        Err(SealError::ClassicalKey { .. })
    ));

    let mut bad_kem_pem = key.public_doc.clone();
    bad_kem_pem.encryption_public_key_pem = "not a pem".to_owned();
    assert!(matches!(
        SealKeys::from_armored(&[&armor(&bad_kem_pem)], SystemTime::now()),
        Err(SealError::NoEncryptionSubkey { .. })
    ));

    let future = generate_key_at("future-key", "2099-01-01T00:00:00Z", None);
    assert!(matches!(
        SealKeys::from_armored(&[&future.public_armored], SystemTime::now()),
        Err(SealError::Parse(_))
    ));
}

#[test]
fn reads_files_saved_with_a_byte_order_mark() {
    let dir = tempfile::tempdir().unwrap();
    let text = fixture("good.asc");
    let mut utf16le = vec![0xFF, 0xFE];
    utf16le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let mut utf16be = vec![0xFE, 0xFF];
    utf16be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    let mut utf8_bom = b"\xEF\xBB\xBF".to_vec();
    utf8_bom.extend_from_slice(text.as_bytes());
    let (primary, _) = fingerprints("good.fpr");
    for (name, bytes) in [
        ("le.asc", utf16le),
        ("be.asc", utf16be),
        ("bom.asc", utf8_bom),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let keys =
            SealKeys::load(&[&path], SystemTime::now()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(keys.recipients().next().unwrap().fingerprint, primary);
    }
    let odd = dir.path().join("odd.asc");
    std::fs::write(&odd, [0xFF, 0xFE, 0x2D]).unwrap();
    assert!(SealKeys::load(&[&odd], SystemTime::now()).is_err());
}

#[test]
fn takes_one_or_two_distinct_keys() {
    let now = SystemTime::now();
    let a = fixture("good.asc");
    let b = fixture("second-good.asc");
    let c = generate_key("c").public_armored;
    assert!(matches!(
        SealKeys::from_armored(&[], now),
        Err(SealError::NoKeys)
    ));
    assert_eq!(
        SealKeys::from_armored(&[&a, &b], now)
            .unwrap()
            .recipients()
            .count(),
        2
    );
    assert!(matches!(
        SealKeys::from_armored(&[&a, &b, &c], now),
        Err(SealError::TooManyKeys(3))
    ));
    assert!(matches!(
        SealKeys::from_armored(&[&a, &a], now),
        Err(SealError::DuplicateKey { .. })
    ));
    // A pure PQC key beside a legacy OpenPGP key: refused (no mixed sealing).
    let classical = fixture("classical-pgp.asc");
    assert!(matches!(
        SealKeys::from_armored(&[&a, &classical], now),
        Err(SealError::ClassicalKey { .. })
    ));
}

#[test]
fn load_names_the_file() {
    let missing = fixture_path("missing.asc");
    let err = SealKeys::load(&[&missing], SystemTime::now()).unwrap_err();
    assert!(err.to_string().contains("missing.asc"), "{err}");
    assert!(matches!(err, SealError::KeyFile { .. }));

    let err = SealKeys::load(&[fixture_path("classical-pgp.asc")], SystemTime::now()).unwrap_err();
    assert!(err.to_string().contains("classical-pgp.asc"), "{err}");

    let keys = SealKeys::load(
        &[fixture_path("good.asc"), fixture_path("second-good.asc")],
        SystemTime::now(),
    )
    .unwrap();
    assert_eq!(keys.recipients().count(), 2);
}

#[test]
fn warns_ahead_of_expiry() {
    let keys = check("good.asc").unwrap();
    let recipient = keys.recipients().next().unwrap();
    let mut due = recipient.clone();
    let in_89_days = SystemTime::now() + std::time::Duration::from_secs(89 * 86_400);
    due.expires_at = Some(chrono::DateTime::<chrono::Utc>::from(in_89_days));
    assert!(due.expires_within(SystemTime::now()));
    let in_91_days = SystemTime::now() + std::time::Duration::from_secs(91 * 86_400);
    due.expires_at = Some(chrono::DateTime::<chrono::Utc>::from(in_91_days));
    assert!(!due.expires_within(SystemTime::now()));
}
