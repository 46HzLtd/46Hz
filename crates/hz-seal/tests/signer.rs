//! The server's FIPS 204 `ML-DSA-87` signing key: generated, loaded, verified,
//! and refused when wrong or tampered.

mod common;

use hz_seal::format::{ARMOR_SIGNER_PUBLIC, ARMOR_SIGNER_SECRET, encode_armor};
use hz_seal::{SealError, SealSigner, SignerKey};

use common::{fake_secret_block, fixture};

#[test]
fn a_generated_ml_dsa_87_signer_loads_back() {
    let generated = SealSigner::generate("kr-1").unwrap();
    assert!(
        generated
            .secret_armored
            .contains("46HZ SERVER SIGNER SECRET V4")
    );
    assert!(
        generated
            .public_armored
            .contains("46HZ SERVER SIGNER PUBLIC V4")
    );
    assert_eq!(generated.fingerprint.len(), 64);

    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    assert_eq!(signer.fingerprint(), generated.fingerprint);
    assert_eq!(signer.label(), "46Hz server origin signer (kr-1)");

    let public = SignerKey::from_armored(&generated.public_armored).unwrap();
    assert_eq!(public.fingerprint(), generated.fingerprint);
    assert_eq!(public.label(), "46Hz server origin signer (kr-1)");
    assert!(public.public_key_pem().contains("BEGIN PUBLIC KEY"));
    assert_eq!(
        SignerKey::from_armored(&signer.public_armored().unwrap())
            .unwrap()
            .fingerprint(),
        generated.fingerprint
    );

    // Debug never shows key material and each type prints its fingerprint.
    for debug in [
        format!("{signer:?}"),
        format!("{generated:?}"),
        format!("{public:?}"),
    ] {
        assert!(debug.contains(&generated.fingerprint), "{debug}");
        assert!(!debug.contains("PRIVATE"), "{debug}");
    }
}

#[test]
fn the_label_strips_control_characters() {
    let generated = SealSigner::generate("kr-1\u{1b}[2K").unwrap();
    let public = SignerKey::from_armored(&generated.public_armored).unwrap();
    assert_eq!(public.label(), "46Hz server origin signer (kr-1[2K)");
}

#[test]
fn loads_from_a_file_and_names_it_on_error() {
    let dir = tempfile::tempdir().unwrap();
    let generated = SealSigner::generate("file").unwrap();
    let path = dir.path().join("signer.asc");
    std::fs::write(&path, &generated.secret_armored).unwrap();
    assert_eq!(
        SealSigner::load(&path).unwrap().fingerprint(),
        generated.fingerprint
    );

    let public = dir.path().join("public.asc");
    std::fs::write(&public, &generated.public_armored).unwrap();
    assert_eq!(
        SignerKey::load(&public).unwrap().fingerprint(),
        generated.fingerprint
    );
    let err = SealSigner::load(&public).unwrap_err();
    assert!(err.to_string().contains("public.asc"), "{err}");
    assert!(
        err.to_string().contains("46HZ SERVER SIGNER SECRET V4"),
        "{err}"
    );
}

#[test]
fn refuses_representative_keys_and_legacy_openpgp_signers() {
    // Representative's secret key block cannot be loaded as server signer.
    let err = SealSigner::from_armored(&fake_secret_block()).unwrap_err();
    assert!(matches!(err, SealError::Signer(_)), "{err}");
    assert!(err.to_string().contains("representative"), "{err}");

    // Legacy OpenPGP private key block is refused with an actionable message.
    let pgp_priv =
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nAAAA\n-----END PGP PRIVATE KEY BLOCK-----\n";
    let err = SealSigner::from_armored(pgp_priv).unwrap_err();
    assert!(matches!(err, SealError::Signer(_)), "{err}");
    assert!(err.to_string().contains("ML-DSA-87"), "{err}");

    // Representative's public key is refused as SignerKey.
    let err = SignerKey::from_armored(&fixture("good.asc")).unwrap_err();
    assert!(matches!(err, SealError::Signer(_)), "{err}");
    assert!(err.to_string().contains("representative"), "{err}");

    // Legacy OpenPGP public key is refused as SignerKey.
    let err = SignerKey::from_armored(&fixture("classical-pgp.asc")).unwrap_err();
    assert!(matches!(err, SealError::Signer(_)), "{err}");
    assert!(err.to_string().contains("OpenPGP"), "{err}");
}

#[test]
fn signer_key_takes_the_public_half_only() {
    let generated = SealSigner::generate("halves").unwrap();
    let err = SignerKey::from_armored(&generated.secret_armored).unwrap_err();
    assert!(err.to_string().contains("SECRET key"), "{err}");
    assert!(matches!(
        SignerKey::from_armored("hello"),
        Err(SealError::NotArmoredPublicKey)
    ));
    let other = SealSigner::generate("other").unwrap();
    let two = format!("{}\n{}", generated.public_armored, other.public_armored);
    assert!(matches!(
        SignerKey::from_armored(&two),
        Err(SealError::MultipleKeys)
    ));
}

#[test]
fn refuses_mismatched_public_and_private_keys_or_bad_metadata() {
    let a = SealSigner::generate("a").unwrap();
    let b = SealSigner::generate("b").unwrap();

    let mut a_json: serde_json::Value = serde_json::from_slice(
        &hz_seal::format::decode_single_armor(&a.secret_armored, ARMOR_SIGNER_SECRET).unwrap(),
    )
    .unwrap();
    let b_json: serde_json::Value = serde_json::from_slice(
        &hz_seal::format::decode_single_armor(&b.public_armored, ARMOR_SIGNER_PUBLIC).unwrap(),
    )
    .unwrap();
    a_json["publicKeyPem"] = b_json["publicKeyPem"].clone();
    let mismatched = encode_armor(ARMOR_SIGNER_SECRET, &serde_json::to_vec(&a_json).unwrap());
    let err = SealSigner::from_armored(&mismatched).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");

    let mut bad_alg = b_json.clone();
    bad_alg["algorithm"] = serde_json::json!("Ed25519");
    let bad_alg_armored = encode_armor(ARMOR_SIGNER_PUBLIC, &serde_json::to_vec(&bad_alg).unwrap());
    assert!(matches!(
        SignerKey::from_armored(&bad_alg_armored),
        Err(SealError::Signer(_))
    ));
}
