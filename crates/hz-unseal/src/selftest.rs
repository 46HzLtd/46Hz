//! `selftest`: the whole pure post-quantum v4 chain with a throwaway key in
//! memory, the way the key-PC app checks `hz-unseal` before offering anything.
//! Nothing is written to disk.

use std::path::Path;
use std::time::SystemTime;

use chrono::Utc;
use hz_core::compliance::{
    BUNDLE_FORMAT, BundleItemEntry, BundleManifest, BundleSealedItem, DisclosureBundle, iso_secs,
};
use hz_core::crypto::sha256_hex;
use hz_core::{DisclosureGround, DisclosureItemKind, OriginTargetType};
use hz_seal::{
    ORIGIN_FORMAT, OriginKind, SEALED_COPY_FORMAT, SEALED_RAW_FORMAT, SEALED_TEXT_FORMAT,
    SealError, SealKeys, SealSigner, SealedCopy, SealedOrigin, SealedRaw, SealedText, SignerKey,
    check_bundle, disclosure_documents,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::json;

use crate::bundle;
use crate::generate;
use crate::passphrase::Passphrase;
use crate::practice;
use crate::report::{Failure, Report, code};
use crate::secret;

/// Random hex for the throwaway selftest passphrase.
fn random_hex() -> String {
    let mut random = [0u8; 24];
    SystemRandom::new()
        .fill(&mut random)
        .expect("OS RNG for selftest passphrase");
    hex::encode(random)
}

pub fn run_self_test_report() -> Result<Report, Failure> {
    run_self_test()
        .map_err(|err| Failure::new(code::SELFTEST, format!("selftest failed: {err}")))?;
    let formats = practice::FORMATS;
    Ok(Report::new(
        format!(
            "selftest: ok (made a throwaway passphrase-protected pure post-quantum v4 key [SLH-DSA-SHAKE-256s + ML-KEM-1024]; sealed with ML-DSA-87, opened in memory and verified {} and a bundle of them; made and reopened its OpenSSL 3.5+ emergency copy; refused a wrong passphrase, legacy OpenPGP keys and earlier formats)",
            formats.join(", "),
        ),
        json!({ "formats": formats, "bundle": true, "transferCopy": true }),
    ))
}

fn run_self_test() -> Result<(), String> {
    let text = |f: Failure| f.message;
    let pass_str = random_hex();
    let passphrase = Passphrase::from_bytes(pass_str.as_bytes());
    let wrong_pass = Passphrase::from_bytes(b"not the passphrase of this key");

    let made = generate::make_key("hz-unseal selftest (throwaway)", &passphrase).map_err(text)?;
    let label = Path::new("selftest secret.asc");
    let loaded = secret::load_text(&made.secret_armored, label).map_err(text)?;
    if loaded.fingerprint() != made.fingerprint {
        return Err("the key read back differs from the key made".to_owned());
    }
    match secret::unlock(&loaded, &wrong_pass) {
        Err(failure) if failure.code == code::BAD_PASSPHRASE => {}
        Err(failure) => {
            return Err(format!(
                "a wrong passphrase was refused for the wrong reason: {}",
                failure.message
            ));
        }
        Ok(_) => return Err("a wrong passphrase unlocked the key".to_owned()),
    }
    let unlocked = secret::unlock(&loaded, &passphrase).map_err(text)?;

    let keys = SealKeys::from_armored(&[&made.public_armored], SystemTime::now())
        .map_err(|e| e.to_string())?;
    practice::drill(&keys, &loaded, &unlocked).map_err(text)?;
    practice::check_transfer_text(
        &made.transfer_armored,
        &passphrase,
        &unlocked,
        Path::new("selftest secret-openssl.pem"),
    )
    .map_err(text)?;
    generate::check_revocation(&made.revocation, &loaded.doc.public)?;

    let generated =
        SealSigner::generate("hz-unseal selftest signer, throwaway").map_err(|e| e.to_string())?;
    let signer = SealSigner::from_armored(&generated.secret_armored).map_err(|e| e.to_string())?;
    let signer_key =
        SignerKey::from_armored(&generated.public_armored).map_err(|e| e.to_string())?;
    let bytes = sample_bundle(&keys, &signer)?;
    let checked = check_bundle(&bytes, &signer_key).map_err(|e| e.to_string())?;
    let inspected = bundle::inspect_items(&checked, &loaded.key_ids);
    let opened = bundle::open_items(&checked, inspected, Some(&unlocked), &signer_key);
    if let Some(failure) = opened.first_failure {
        return Err(format!("bundle: {}", failure.message));
    }
    let documents = disclosure_documents(&checked, &opened.items, "en_US", Utc::now());
    if documents.provision.is_empty() || documents.receipt.is_empty() {
        return Err("bundle: the documents are empty".to_owned());
    }

    // Legacy OpenPGP keys are refused as ClassicalKey.
    const LEGACY_PGP: &str =
        "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nAAAA\n-----END PGP PUBLIC KEY BLOCK-----\n";
    match SealKeys::from_armored(&[LEGACY_PGP], SystemTime::now()) {
        Err(SealError::ClassicalKey { .. }) => {}
        Err(other) => {
            return Err(format!(
                "a legacy OpenPGP key: refused for the wrong reason: {other}"
            ));
        }
        Ok(_) => return Err("a legacy OpenPGP key was accepted".to_owned()),
    }
    let record = SealedOrigin::sample(Utc::now());
    for old in ["46hz-origin-v1", "46hz-origin-v2", "46hz-origin-v3"] {
        let mut stale = record.clone();
        stale.format = old.to_owned();
        if stale.to_json().is_ok() {
            return Err(format!("a {old} record was accepted"));
        }
    }
    for (format, written) in [
        (ORIGIN_FORMAT, record.format.clone()),
        (SEALED_COPY_FORMAT, SealedCopy::sample(Utc::now()).format),
        (SEALED_TEXT_FORMAT, SealedText::sample(Utc::now()).format),
        (SEALED_RAW_FORMAT, SealedRaw::sample(Utc::now()).format),
    ] {
        if format != written {
            return Err(format!("the sample of {format} is written as {written}"));
        }
    }
    Ok(())
}

fn sample_bundle(keys: &SealKeys, signer: &SealSigner) -> Result<Vec<u8>, String> {
    let now = Utc::now();
    let origin = SealedOrigin::sample(now);
    let sealed_origin = keys.seal(&origin, signer).map_err(|e| e.to_string())?;
    let copy = SealedCopy::sample(now);
    let sealed_copy = keys.seal_copy(&copy, signer).map_err(|e| e.to_string())?;
    let body = "46Hz selftest letter text";
    let text = SealedText::new(
        "item-text",
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        now,
        body,
        None,
        None,
    )
    .map_err(|e| e.to_string())?;
    let sealed_text = keys.seal_text(&text, signer).map_err(|e| e.to_string())?;
    let raw = SealedRaw::new(
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        now,
        "46Hz selftest original raw letter text",
        None,
        None,
    )
    .map_err(|e| e.to_string())?;
    let sealed_raw = keys.seal_raw(&raw, signer).map_err(|e| e.to_string())?;
    let items = vec![
        BundleItemEntry {
            item_id: "item-origin".into(),
            kind: DisclosureItemKind::Origin,
            target_type: OriginTargetType::Letter,
            target_id: origin.binding.target_id.clone(),
            record_id: origin.binding.record_id.clone(),
            bound_at: origin.binding.collected_at.clone(),
            content_sha256: origin.binding.body_sha256.clone(),
            reason: None,
            sealed_sha256: sha256_hex(sealed_origin.as_bytes()),
            raw_sealed_sha256: None,
            edit_sealed_sha256: None,
        },
        BundleItemEntry {
            item_id: "item-text".into(),
            kind: DisclosureItemKind::Text,
            target_type: OriginTargetType::Letter,
            target_id: origin.binding.target_id.clone(),
            record_id: "item-text".into(),
            bound_at: iso_secs(now),
            content_sha256: sha256_hex(body),
            reason: None,
            sealed_sha256: sha256_hex(sealed_text.as_bytes()),
            raw_sealed_sha256: Some(sha256_hex(sealed_raw.as_bytes())),
            edit_sealed_sha256: None,
        },
        BundleItemEntry {
            item_id: "item-copy".into(),
            kind: DisclosureItemKind::SealedCopy,
            target_type: OriginTargetType::Letter,
            target_id: copy.binding.letter_id.clone(),
            record_id: copy.binding.item_id.clone(),
            bound_at: copy.binding.troubling_since.clone(),
            content_sha256: copy.binding.content_sha256.clone(),
            reason: Some(copy.binding.troubling_reason.clone()),
            sealed_sha256: sha256_hex(sealed_copy.as_bytes()),
            raw_sealed_sha256: None,
            edit_sealed_sha256: None,
        },
    ];
    let manifest = BundleManifest {
        format: BUNDLE_FORMAT.into(),
        case_id: "selftest".into(),
        ground: DisclosureGround::Warrant,
        agency: "selftest".into(),
        document_number: "SELFTEST-1".into(),
        request_sha256: None,
        period_from: None,
        period_to: None,
        created_at: iso_secs(now),
        staff_login: "selftest".into(),
        signer: Some(signer.fingerprint().to_owned()),
        recipients: keys.recipients().map(|r| r.fingerprint.clone()).collect(),
        items,
    };
    let sealed = vec![
        BundleSealedItem {
            item_id: "item-origin".into(),
            sealed: sealed_origin,
            raw_sealed: None,
            edit_sealed: None,
        },
        BundleSealedItem {
            item_id: "item-text".into(),
            sealed: sealed_text,
            raw_sealed: Some(sealed_raw),
            edit_sealed: None,
        },
        BundleSealedItem {
            item_id: "item-copy".into(),
            sealed: sealed_copy,
            raw_sealed: None,
            edit_sealed: None,
        },
    ];
    let bundle = DisclosureBundle::build(&manifest, sealed, |bytes| {
        signer
            .sign_detached(bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    })
    .map_err(|e| e.0)?;
    bundle.to_bytes().map_err(|e| e.0)
}
