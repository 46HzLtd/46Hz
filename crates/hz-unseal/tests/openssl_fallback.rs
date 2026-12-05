//! Independent OpenSSL >= 3.5 emergency fallback test (end to end):
//!
//! 1. Generates a real pure post-quantum v4 key via `hz-unseal generate`
//!    (producing `secret.asc`, `secret-openssl.pem`, `public.asc`, `revocation.asc`).
//! 2. Verifies the `SLH-DSA-SHAKE-256s` binding signature in `public.asc` using
//!    `openssl pkeyutl -verify -pubin -rawin` (independent of RustCrypto!).
//! 3. Seals a bundle of all 3 v4 formats (`46hz-origin-v4`, `46hz-copy-v3`,
//!    `46hz-text-v3`) with an `ML-DSA-87` server signing key, runs
//!    `hz-unseal bundle-unpack`.
//! 4. Decapsulates every item's `ML-KEM-1024` ciphertext with
//!    `openssl pkeyutl -decap -inkey secret-openssl.pem -passin ...` (independent
//!    of RustCrypto!), unwraps the CEK with HKDF-SHA-512 + AES-256-GCM, decrypts
//!    the `46hz-signed-record-v4` JSON, and verifies the `ML-DSA-87` signature
//!    with `openssl pkeyutl -verify -pubin -inkey seal-signer.spki.pem -rawin`!
//! 5. Feeds the OpenSSL-decrypted `*.inner.json` files back to
//!    `hz-unseal check --bundle --opened` and confirms every item matches.
//!
//! Opt-in: skipped unless `HZ_TEST_OPENSSL` is set to an `openssl` executable
//! >= 3.5 (for example `HZ_TEST_OPENSSL=openssl` in WSL2 Ubuntu 26.04).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use chrono::Utc;
use hz_core::compliance::{
    BUNDLE_FORMAT, BundleItemEntry, BundleManifest, BundleSealedItem, DisclosureBundle, iso_secs,
};
use hz_core::crypto::sha256_hex;
use hz_core::{DisclosureGround, DisclosureItemKind, OriginTargetType};
use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ARMOR_PUBLIC_KEY, CEK_BYTES, PublicKeyDoc, SignedRecordPayload,
    decode_b64, decode_b64_exact, decode_single_armor, derive_wrap_key, kem_fingerprint,
    key_binding_statement, record_signature_input, root_fingerprint,
};
use hz_seal::{
    OriginKind, SealKeys, SealedCopy, SealedOrigin, SealedRaw, SealedText, opened_file_name,
    raw_opened_file_name,
};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};

use common::{arg, generate_cli, json_of, signer, stdout, unseal};

const PASSPHRASE: &str = "대표 순수양자내성 OpenSSL 3.5 비상 복구 암호문구";

fn openssl_version(exe: &Path) -> Option<(u32, u32)> {
    let out = Command::new(exe).arg("version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // e.g. "OpenSSL 3.5.5 27 Jan 2026 ..."
    let ver = text.split_whitespace().nth(1)?;
    let mut parts = ver.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    Some((major, minor))
}

fn run_openssl(exe: &Path, args: &[&str]) -> std::process::Output {
    Command::new(exe).args(args).output().expect("run openssl")
}

#[test]
fn openssl_3_5_decapsulates_and_verifies_all_three_pure_pqc_algorithms() {
    let Some(exe) = std::env::var_os("HZ_TEST_OPENSSL").map(PathBuf::from) else {
        eprintln!("skipped: set HZ_TEST_OPENSSL to an OpenSSL >= 3.5 binary to run this test");
        return;
    };
    match openssl_version(&exe) {
        Some(v) if v >= (3, 5) => {}
        other => {
            eprintln!(
                "SKIPPED LOUDLY: OpenSSL >= 3.5 is required for ML-KEM-1024/ML-DSA-87/SLH-DSA; {} has {other:?}",
                exe.display()
            );
            return;
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let key_dir = generate_cli(dir.path(), "key", PASSPHRASE);
    let pass_file = dir.path().join("pass.txt");
    std::fs::write(&pass_file, format!("{PASSPHRASE}\n")).unwrap();
    let pass_arg = format!("file:{}", pass_file.display());

    // 1. Independently verify the SLH-DSA-SHAKE-256s binding signature in public.asc with OpenSSL.
    let pub_text = std::fs::read_to_string(key_dir.join("public.asc")).unwrap();
    let pub_bytes = decode_single_armor(&pub_text, ARMOR_PUBLIC_KEY).unwrap();
    let pub_doc: PublicKeyDoc = serde_json::from_slice(&pub_bytes).unwrap();
    let root_pub_path = dir.path().join("root.spki.pem");
    let kem_pub_path = dir.path().join("kem.spki.pem");
    std::fs::write(&root_pub_path, &pub_doc.root_public_key_pem).unwrap();
    std::fs::write(&kem_pub_path, &pub_doc.encryption_public_key_pem).unwrap();

    // Compute DER via OpenSSL to verify SPKI compatibility too.
    let root_der = run_openssl(
        &exe,
        &[
            "pkey",
            "-pubin",
            "-in",
            &arg(&root_pub_path),
            "-outform",
            "DER",
        ],
    );
    assert!(
        root_der.status.success(),
        "{}",
        String::from_utf8_lossy(&root_der.stderr)
    );
    let kem_der = run_openssl(
        &exe,
        &[
            "pkey",
            "-pubin",
            "-in",
            &arg(&kem_pub_path),
            "-outform",
            "DER",
        ],
    );
    assert!(
        kem_der.status.success(),
        "{}",
        String::from_utf8_lossy(&kem_der.stderr)
    );

    let root_fpr = root_fingerprint(&root_der.stdout);
    let kem_fpr = kem_fingerprint(&kem_der.stdout);
    let bind_stmt = key_binding_statement(
        &pub_doc.user_id,
        &pub_doc.created_at,
        pub_doc.expires_at.as_deref(),
        &root_fpr,
        &kem_fpr,
    );
    let bind_msg_path = dir.path().join("bind.msg");
    let bind_sig_path = dir.path().join("bind.sig");
    std::fs::write(&bind_msg_path, bind_stmt.as_bytes()).unwrap();
    std::fs::write(
        &bind_sig_path,
        decode_b64(&pub_doc.binding_signature, "bindingSignature").unwrap(),
    )
    .unwrap();
    let slh_verify = run_openssl(
        &exe,
        &[
            "pkeyutl",
            "-verify",
            "-pubin",
            "-inkey",
            &arg(&root_pub_path),
            "-rawin",
            "-in",
            &arg(&bind_msg_path),
            "-sigfile",
            &arg(&bind_sig_path),
        ],
    );
    assert!(
        slh_verify.status.success(),
        "OpenSSL SLH-DSA-SHAKE-256s verify failed: {}{}",
        String::from_utf8_lossy(&slh_verify.stdout),
        String::from_utf8_lossy(&slh_verify.stderr),
    );

    // 2. Seal a bundle of all 3 v4 formats and run `hz-unseal bundle-unpack`.
    let keys = SealKeys::load(&[key_dir.join("public.asc")], SystemTime::now()).unwrap();
    let (server, generated) = signer();
    std::fs::write(dir.path().join("signer.asc"), &generated.public_armored).unwrap();

    let now = Utc::now();
    let origin = SealedOrigin::sample(now);
    let sealed_origin = keys.seal(&origin, &server).unwrap();
    let copy = SealedCopy::sample(now);
    let sealed_copy = keys.seal_copy(&copy, &server).unwrap();
    let body = "46Hz OpenSSL 3.5+ fallback letter";
    let text = SealedText::new(
        "item-text",
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        now,
        body,
        None,
        None,
    )
    .unwrap();
    let sealed_text = keys.seal_text(&text, &server).unwrap();
    let raw = SealedRaw::new(
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        now,
        "46Hz OpenSSL 3.5+ fallback unmasked original letter",
        None,
        None,
    )
    .unwrap();
    let sealed_raw = keys.seal_raw(&raw, &server).unwrap();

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
        case_id: "openssl-fallback".into(),
        ground: DisclosureGround::Warrant,
        agency: "test agency".into(),
        document_number: "OSSL-1".into(),
        request_sha256: None,
        period_from: None,
        period_to: None,
        created_at: iso_secs(now),
        staff_login: "test".into(),
        signer: Some(server.fingerprint().to_owned()),
        recipients: keys.recipients().map(|r| r.fingerprint.clone()).collect(),
        items,
    };
    let bundle_bytes = DisclosureBundle::build(
        &manifest,
        vec![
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
        ],
        |bytes| {
            server
                .sign_detached(bytes)
                .map(Some)
                .map_err(|e| e.to_string())
        },
    )
    .unwrap()
    .to_bytes()
    .unwrap();
    std::fs::write(dir.path().join("bundle.json"), &bundle_bytes).unwrap();

    let unpack = unseal(
        dir.path(),
        &[
            "bundle-unpack",
            "bundle.json",
            "--signer",
            "signer.asc",
            "--out",
            "items",
            "--json",
        ],
    );
    assert!(unpack.status.success(), "{}", stdout(&unpack));
    let items_dir = dir.path().join("items");
    let signer_spki = items_dir.join("seal-signer.spki.pem");
    assert!(signer_spki.is_file());

    // 3. Wrong passphrase fails OpenSSL decapsulation.
    let wrong_pass = dir.path().join("wrong.txt");
    std::fs::write(&wrong_pass, "wrong passphrase\n").unwrap();
    let bad = run_openssl(
        &exe,
        &[
            "pkeyutl",
            "-decap",
            "-inkey",
            &arg(&key_dir.join("secret-openssl.pem")),
            "-passin",
            &format!("file:{}", wrong_pass.display()),
            "-in",
            &arg(&items_dir.join("001-item-origin.r0.kem.ct.bin")),
            "-out",
            &arg(&dir.path().join("bad.ss")),
        ],
    );
    assert!(!bad.status.success(), "wrong passphrase must fail OpenSSL");

    // 4. OpenSSL decapsulates each item (and attached 46hz-raw-v1), unwraps CEK + decrypts, and verifies ML-DSA-87!
    let targets = [
        (
            "001-item-origin.meta.json".to_owned(),
            "001-item-origin".to_owned(),
            opened_file_name(1, "item-origin"),
        ),
        (
            "002-item-text.meta.json".to_owned(),
            "002-item-text".to_owned(),
            opened_file_name(2, "item-text"),
        ),
        (
            "002-item-text.raw.meta.json".to_owned(),
            "002-item-text.raw".to_owned(),
            raw_opened_file_name(2, "item-text"),
        ),
        (
            "003-item-copy.meta.json".to_owned(),
            "003-item-copy".to_owned(),
            opened_file_name(3, "item-copy"),
        ),
    ];
    for (meta_file, stem, out_inner) in targets {
        let meta_path = items_dir.join(&meta_file);
        let meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
        let rec = &meta["recipients"][0];
        let ct_path = items_dir.join(rec["kemCtFile"].as_str().unwrap());
        let ss_path = items_dir.join(format!("{stem}.ss.bin"));

        let decap = run_openssl(
            &exe,
            &[
                "pkeyutl",
                "-decap",
                "-inkey",
                &arg(&key_dir.join("secret-openssl.pem")),
                "-passin",
                &pass_arg,
                "-in",
                &arg(&ct_path),
                "-out",
                &arg(&ss_path),
            ],
        );
        assert!(
            decap.status.success(),
            "OpenSSL ML-KEM-1024 decap failed for {stem}: {}",
            String::from_utf8_lossy(&decap.stderr)
        );
        let ss = std::fs::read(&ss_path).unwrap();
        assert_eq!(ss.len(), CEK_BYTES);

        let ct_bytes = std::fs::read(&ct_path).unwrap();
        let key_id = rec["keyId"].as_str().unwrap();
        let kek = derive_wrap_key(&ss, key_id, &ct_bytes);
        let wrap_nonce =
            decode_b64_exact::<AES_GCM_NONCE_BYTES>(rec["wrapNonce"].as_str().unwrap(), "w")
                .unwrap();
        let mut wrapped = decode_b64(rec["wrappedCek"].as_str().unwrap(), "wc").unwrap();
        let wrap_aad = hex::decode(rec["wrapAadHex"].as_str().unwrap()).unwrap();
        let wrap_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &kek[..]).unwrap());
        let cek = wrap_key
            .open_in_place(
                Nonce::assume_unique_for_key(wrap_nonce),
                Aad::from(&wrap_aad),
                &mut wrapped,
            )
            .unwrap();

        let nonce =
            decode_b64_exact::<AES_GCM_NONCE_BYTES>(meta["nonce"].as_str().unwrap(), "n").unwrap();
        let mut ct = decode_b64(meta["ciphertext"].as_str().unwrap(), "ct").unwrap();
        let aad = hex::decode(meta["aadHex"].as_str().unwrap()).unwrap();
        let data_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, cek).unwrap());
        let inner = data_key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(&aad),
                &mut ct,
            )
            .unwrap();

        // Independently verify the inner ML-DSA-87 server signature with OpenSSL!
        let signed_doc: SignedRecordPayload = serde_json::from_slice(inner).unwrap();
        let payload_bytes = decode_b64(&signed_doc.payload_base64, "p").unwrap();
        let sig_bytes = decode_b64(&signed_doc.signature_base64, "s").unwrap();
        let msg_bytes = record_signature_input(&signed_doc.signed_at, &payload_bytes);
        let msg_path = dir.path().join(format!("{stem}.msg"));
        let sig_path = dir.path().join(format!("{stem}.sig"));
        std::fs::write(&msg_path, &msg_bytes).unwrap();
        std::fs::write(&sig_path, &sig_bytes).unwrap();
        let dsa_verify = run_openssl(
            &exe,
            &[
                "pkeyutl",
                "-verify",
                "-pubin",
                "-inkey",
                &arg(&signer_spki),
                "-rawin",
                "-in",
                &arg(&msg_path),
                "-sigfile",
                &arg(&sig_path),
            ],
        );
        assert!(
            dsa_verify.status.success(),
            "OpenSSL ML-DSA-87 verify failed for {stem}: {}{}",
            String::from_utf8_lossy(&dsa_verify.stdout),
            String::from_utf8_lossy(&dsa_verify.stderr),
        );

        std::fs::write(items_dir.join(out_inner), inner).unwrap();
    }

    // 5. `hz-unseal check --bundle --opened` verifies all OpenSSL-decrypted items!
    let check = unseal(
        dir.path(),
        &[
            "check",
            "--bundle",
            "bundle.json",
            "--signer",
            "signer.asc",
            "--opened",
            "items",
            "--out",
            "documents",
            "--json",
        ],
    );
    assert!(check.status.success(), "{}", stdout(&check));
    let val = json_of(&check);
    assert!(
        val["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["status"] == "MATCH")
    );
}
