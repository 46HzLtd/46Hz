//! Writes a test bundle for the key-PC app's checks (the C# integration test in apps/native/tests and the UI check):
//! one item of each kind (`46hz-origin-v4`, `46hz-text-v3`, `46hz-copy-v3`), sealed to the given pure post-quantum v4
//! public key (the `public.asc` hz-unseal made) the way the server seals them, the manifest signed by a throwaway
//! `ML-DSA-87` server stamp. Documentation values only (sample records, the 192.0.2.0/24 documentation addresses).
//!
//! ```text
//! cargo run -p hz-unseal --example unseal-test-bundle -- <public.asc> <out dir>
//! ```
//!
//! Writes `bundle.json` and `seal-signer.public.asc` into `<out dir>`, never over a file. It is an example, not part of
//! the shipped hz-unseal: the real stamp lives only on the server.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use chrono::{SecondsFormat, Utc};
use hz_core::compliance::{
    BUNDLE_FORMAT, BundleItemEntry, BundleManifest, BundleSealedItem, DisclosureBundle, iso_secs,
};
use hz_core::crypto::sha256_hex;
use hz_core::{DisclosureGround, DisclosureItemKind, OriginTargetType};
use hz_seal::{OriginKind, SealKeys, SealSigner, SealedCopy, SealedOrigin, SealedRaw, SealedText};

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn run(public: &Path, out: &Path) -> Result<(), String> {
    let keys = SealKeys::load(&[public], SystemTime::now()).map_err(|e| e.to_string())?;
    let generated =
        SealSigner::generate("46Hz test stamp (unseal-test-bundle)").map_err(|e| e.to_string())?;
    let signer = SealSigner::from_armored(&generated.secret_armored).map_err(|e| e.to_string())?;
    let now = Utc::now();

    let origin = SealedOrigin::sample(now);
    let sealed_origin = keys.seal(&origin, &signer).map_err(|e| e.to_string())?;
    let copy = SealedCopy::sample(now);
    let sealed_copy = keys.seal_copy(&copy, &signer).map_err(|e| e.to_string())?;
    let text_body = "46Hz test letter text (documentation only)";
    let text = SealedText::new(
        "item-text",
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        now,
        text_body,
        None,
        None,
    )
    .map_err(|e| e.to_string())?;
    let sealed_text = keys.seal_text(&text, &signer).map_err(|e| e.to_string())?;
    let raw = SealedRaw::new(
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        now,
        "46Hz test unmasked raw letter text (documentation only)",
        None,
        None,
    )
    .map_err(|e| e.to_string())?;
    let sealed_raw = keys.seal_raw(&raw, &signer).map_err(|e| e.to_string())?;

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
            content_sha256: sha256_hex(text_body),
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
        case_id: "test-case".into(),
        ground: DisclosureGround::Warrant,
        agency: "시험 기관 (Test agency)".into(),
        document_number: "TEST-2026-001".into(),
        request_sha256: Some(sha256_hex("test request scan")),
        period_from: Some(now.to_rfc3339_opts(SecondsFormat::Secs, true)),
        period_to: Some(now.to_rfc3339_opts(SecondsFormat::Secs, true)),
        created_at: iso_secs(now),
        staff_login: "test".into(),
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
    let bytes = bundle.to_bytes().map_err(|e| e.0)?;

    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    write_new(&out.join("bundle.json"), &bytes)?;
    write_new(
        &out.join("seal-signer.public.asc"),
        generated.public_armored.as_bytes(),
    )?;
    println!(
        "wrote bundle.json (3 items) and seal-signer.public.asc ({}) into {}",
        generated.fingerprint,
        out.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [public, out] = args.as_slice() else {
        eprintln!("usage: unseal-test-bundle <public.asc> <out dir>");
        return ExitCode::from(2);
    };
    match run(public, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("unseal-test-bundle: {message}");
            ExitCode::FAILURE
        }
    }
}
