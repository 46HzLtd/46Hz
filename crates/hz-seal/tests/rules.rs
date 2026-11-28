//! Cryptographic & validation rules for pure post-quantum v4 public keys:
//! binding statement tampering, expiry boundary precision, control characters
//! in user IDs, timestamp formatting, and key-substitution resistance.

mod common;

use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};

use hz_seal::format::{ARMOR_PUBLIC_KEY, encode_armor};
use hz_seal::{SealError, SealKeys};

use common::generate_key_at;

fn at_secs(secs: u64) -> SystemTime {
    UNIX_EPOCH + StdDuration::from_secs(secs)
}

#[test]
fn expiry_boundary_is_exact_second() {
    // 2026-01-01T00:00:00Z = 1767225600, 2026-01-02T00:00:00Z = 1767312000
    let k = generate_key_at(
        "expiry",
        "2026-01-01T00:00:00Z",
        Some("2026-01-02T00:00:00Z"),
    );
    let exp_secs = 1_767_312_000u64;
    assert!(SealKeys::from_armored(&[&k.public_armored], at_secs(exp_secs - 1)).is_ok());
    assert!(matches!(
        SealKeys::from_armored(&[&k.public_armored], at_secs(exp_secs)),
        Err(SealError::Expired { .. })
    ));
}

#[test]
fn substituting_kem_or_root_or_timestamps_invalidates_slh_dsa_binding() {
    let a = generate_key_at("key-a", "2026-01-01T00:00:00Z", None);
    let b = generate_key_at("key-b", "2026-01-01T00:00:00Z", None);
    let now = at_secs(1_767_312_000);

    // Control: untouched key passes.
    SealKeys::from_armored(&[&a.public_armored], now).unwrap();

    // Swap encryption key with another valid ML-KEM-1024 key.
    let mut swapped_kem = a.public_doc.clone();
    swapped_kem.encryption_public_key_pem = b.public_doc.encryption_public_key_pem.clone();
    let armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&swapped_kem).unwrap());
    assert!(matches!(
        SealKeys::from_armored(&[&armored], now),
        Err(SealError::NoSelfSignature { .. })
    ));

    // Swap root key with another valid SLH-DSA key.
    let mut swapped_root = a.public_doc.clone();
    swapped_root.root_public_key_pem = b.public_doc.root_public_key_pem.clone();
    let armored = encode_armor(
        ARMOR_PUBLIC_KEY,
        &serde_json::to_vec(&swapped_root).unwrap(),
    );
    assert!(matches!(
        SealKeys::from_armored(&[&armored], now),
        Err(SealError::NoSelfSignature { .. })
    ));

    // Change expiresAt without re-signing.
    let mut changed_exp = a.public_doc.clone();
    changed_exp.expires_at = Some("2099-01-01T00:00:00Z".to_owned());
    let armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&changed_exp).unwrap());
    assert!(matches!(
        SealKeys::from_armored(&[&armored], now),
        Err(SealError::NoSelfSignature { .. })
    ));

    // Change userId without re-signing.
    let mut changed_uid = a.public_doc.clone();
    changed_uid.user_id = "forged".to_owned();
    let armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&changed_uid).unwrap());
    assert!(matches!(
        SealKeys::from_armored(&[&armored], now),
        Err(SealError::NoSelfSignature { .. })
    ));
}

#[test]
fn control_characters_in_user_id_are_refused() {
    let k = generate_key_at("evil\u{1b}[2K", "2026-01-01T00:00:00Z", None);
    let err = SealKeys::from_armored(&[&k.public_armored], at_secs(1_767_312_000)).unwrap_err();
    assert!(matches!(err, SealError::Parse(_)), "{err}");
}

#[test]
fn writer_boundary_has_no_decryption_or_secret_key_imports() {
    // Structural check: nothing in crates/hz-seal/src imports decapsulation,
    // SLH-DSA signing, Argon2, or AES-GCM decryption.
    let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(&src_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let code: String = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for forbidden in [
            "DecapsulationKey",
            "Decapsulate",
            "slh_dsa::SigningKey",
            "argon2",
            "OpeningKey",
            "open_in_place",
        ] {
            assert!(
                !code.contains(forbidden),
                "{} must never reference {forbidden}",
                path.display()
            );
        }
    }
}
