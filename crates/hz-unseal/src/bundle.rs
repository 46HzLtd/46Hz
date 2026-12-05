//! Bundles the server exported on an authority's paper (`46hz-bundle-v1`):
//! `bundle-info` (no secret), `open --bundle` (opens every item in memory),
//! and the OpenSSL 3.5+ emergency fallback pair `bundle-unpack` /
//! `check --bundle --opened`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use chrono::Utc;
use hz_core::compliance::BundleManifest;
use hz_seal::format::{decode_b64, envelope_aad, wrap_cek_aad};
use hz_seal::{
    CheckedBundle, CheckedItem, SealedRecipient, SignerKey, check_bundle, check_bundle_item,
    check_bundle_item_raw, disclosure_documents, edit_opened_file_name, edit_sealed_file_name,
    opened_file_name, parse_sealed_envelope, raw_opened_file_name, raw_sealed_file_name,
    sealed_file_name, sealed_recipients,
};
use serde_json::{Value, json};

use crate::cli::{BundleCheckArgs, OpenBundleArgs};
use crate::files;
use crate::open;
use crate::passphrase;
use crate::report::{Failure, Report, code, rfc3339, signed_text};
use crate::secret::{self, UnlockedKey};

pub const PROVISION_FILE: &str = "provision.txt";
pub const REQUEST_FILE: &str = "request-art18-5.txt";
pub const RECEIPT_FILE: &str = "receipt.txt";
pub const SIGNER_SPKI_FILE: &str = "seal-signer.spki.pem";

/// The OpenSSL 3.5+ emergency fallback preparation text.
pub const OPENSSL_PREPARE: &str = "\
the OpenSSL 3.5+ emergency fallback (standard FIPS 203 ML-KEM-1024 PKCS#8 PEM + FIPS 204 ML-DSA-87 SPKI PEM),
on the key PC's own disk (never a USB drive or a synced folder):
  1. decapsulate each item's ML-KEM-1024 ciphertext with secret-openssl.pem:
       openssl pkeyutl -decap -inkey secret-openssl.pem -in <item>.r0.kem.ct.bin -out <item>.ss.bin
  2. derive the 32-byte KEK with HKDF-SHA-512 (salt = SHA-256(\"46hz-v4-kem-salt\\0\" || keyId || kem_ct),
     info = \"46hz-v4-wrap-cek\\0\" || keyId), unwrap the CEK with AES-256-GCM (aad = wrapAadHex in <item>.meta.json),
     and decrypt the outer ciphertext with AES-256-GCM (aad = aadHex in <item>.meta.json) to write <item>.inner.json
  3. optionally verify the inner ML-DSA-87 signature independently with OpenSSL 3.5+:
       openssl pkeyutl -verify -pubin -inkey seal-signer.spki.pem -rawin -in <msg.bin> -sigfile <sig.bin>";

/// Cleanup reminder after using the OpenSSL 3.5+ emergency fallback.
pub const OPENSSL_AFTER: &str = "\
afterwards: delete all temporary *.ss.bin and *.inner.json files on the key PC's own disk
(they hold the shared secret or opened values in clear; never copy them to a USB drive)";

/// Command line hint for opening one unpacked item with OpenSSL 3.5+.
pub fn openssl_open(opened: &str, ct_file: &str) -> String {
    format!(
        "openssl pkeyutl -decap -inkey secret-openssl.pem -in {ct_file} -out {opened}.ss.bin  # then unwrap CEK + AES-256-GCM -> {opened}"
    )
}

fn request_json(manifest: &BundleManifest) -> Value {
    json!({
        "documentNumber": manifest.document_number,
        "agency": manifest.agency,
        "ground": manifest.ground.as_str(),
        "createdAt": manifest.created_at,
    })
}

fn locale(lang: Option<&str>) -> Result<&str, Failure> {
    let locale = lang.unwrap_or(hz_core::i18n::DEFAULT_LOCALE);
    if hz_core::SUPPORTED_LOCALES.contains(&locale) {
        Ok(locale)
    } else {
        Err(Failure::new(
            code::LOCALE,
            format!(
                "--lang: unknown locale `{locale}` ({})",
                hz_core::SUPPORTED_LOCALES.join(", ")
            ),
        ))
    }
}

fn load_bundle(bundle: &Path, signer: &SignerKey, advice: &str) -> Result<CheckedBundle, Failure> {
    let bytes = files::read(bundle)?;
    check_bundle(&bytes, signer)
        .map_err(|e| Failure::of(&e, format!("{}: {e}; {advice}", bundle.display())).at(bundle))
}

fn sealed_of<'a>(checked: &'a CheckedBundle, item_id: &str) -> Result<&'a str, Failure> {
    checked
        .bundle
        .sealed(item_id)
        .ok_or_else(|| Failure::new(code::FORMAT, format!("item {item_id} has no sealed value")))
}

fn record_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.opened.json")
}

fn raw_record_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.raw.opened.json")
}

fn edit_record_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.edit.opened.json")
}

fn kem_ct_name(position: usize, item_id: &str, recipient_idx: usize) -> String {
    format!("{position:03}-{item_id}.r{recipient_idx}.kem.ct.bin")
}

fn suffixed_kem_ct_name(
    position: usize,
    item_id: &str,
    suffix: &str,
    recipient_idx: usize,
) -> String {
    format!("{position:03}-{item_id}.{suffix}.r{recipient_idx}.kem.ct.bin")
}

fn meta_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.meta.json")
}

fn suffixed_meta_name(position: usize, item_id: &str, suffix: &str) -> String {
    format!("{position:03}-{item_id}.{suffix}.meta.json")
}

/// Inspects an item's main sealed envelope plus any attached `46hz-raw-v1`
/// envelopes (`raw_sealed`, `edit_sealed`) without decrypting. Returns the
/// recipients common to all envelopes (so the UI knows whether one key opens
/// every part of the item), whether every part was readable, and whether any
/// part used a legacy/classical format.
fn inspect_all_envelopes(
    checked: &CheckedBundle,
    item_id: &str,
) -> Result<(Vec<SealedRecipient>, bool, bool), Failure> {
    let main = sealed_of(checked, item_id)?;
    let mut envelopes = vec![main];
    if let Some(raw) = checked.bundle.raw_sealed(item_id) {
        envelopes.push(raw);
    }
    if let Some(edit) = checked.bundle.edit_sealed(item_id) {
        envelopes.push(edit);
    }
    let mut common: Option<Vec<SealedRecipient>> = None;
    let mut readable = true;
    let mut classical = false;
    for env in envelopes {
        match sealed_recipients(env) {
            Ok(recs) => {
                if recs.iter().any(open::is_classical) {
                    classical = true;
                }
                common = Some(match common {
                    None => recs,
                    Some(prev) => prev
                        .into_iter()
                        .filter(|p| {
                            p.key_id.as_deref().is_some_and(|pid| {
                                recs.iter().any(|r| {
                                    r.key_id
                                        .as_deref()
                                        .is_some_and(|rid| rid.eq_ignore_ascii_case(pid))
                                })
                            })
                        })
                        .collect(),
                });
            }
            Err(_) => {
                readable = false;
            }
        }
    }
    Ok((common.unwrap_or_default(), readable, classical))
}

/// `bundle-info`: the signed manifest and, per item, who it is sealed to.
pub fn run_bundle_info(bundle: &Path, signer: &Path) -> Result<Report, Failure> {
    let signer_key = SignerKey::load(signer)?;
    let checked = load_bundle(bundle, &signer_key, "do not open or hand over this bundle")?;
    let mut lines = vec![
        format!(
            "bundle ok: request {} of {} ({}), {} items",
            checked.manifest.document_number,
            checked.manifest.agency,
            checked.manifest.ground,
            checked.manifest.items.len(),
        ),
        format!("bundle SHA-256 {}", checked.bundle_sha256),
        format!(
            "manifest signed by the server key {} at {}",
            checked.signer_fingerprint,
            signed_text(checked.signed_at)
        ),
    ];
    let mut items = Vec::with_capacity(checked.manifest.items.len());
    for (index, entry) in checked.manifest.items.iter().enumerate() {
        let (recipients, readable, classical) = inspect_all_envelopes(&checked, &entry.item_id)?;
        let ids: Vec<&str> = recipients
            .iter()
            .filter_map(|r| r.key_id.as_deref())
            .collect();
        lines.push(format!(
            "  {:03} {} {} {} {}: {}",
            index + 1,
            entry.item_id,
            entry.kind.as_str(),
            entry.target_type.as_str(),
            entry.target_id,
            if !readable {
                "not a readable sealed value".to_owned()
            } else if classical {
                "sealed with legacy classical/hybrid OpenPGP (hz-unseal v4 cannot open it)"
                    .to_owned()
            } else {
                format!("sealed to ML-KEM-1024 {}", ids.join(", "))
            }
        ));
        items.push(json!({
            "position": index + 1,
            "itemId": entry.item_id,
            "kind": entry.kind.as_str(),
            "targetType": entry.target_type.as_str(),
            "targetId": entry.target_id,
            "boundAt": entry.bound_at,
            "encryptedTo": open::encrypted_to_json(&recipients),
            "readable": readable,
            "sealedClassical": classical,
            "hasRawSealed": entry.raw_sealed_sha256.is_some(),
            "hasEditSealed": entry.edit_sealed_sha256.is_some(),
        }));
    }
    Ok(Report::new(
        lines.join("\n"),
        json!({
            "request": request_json(&checked.manifest),
            "bundleSha256": checked.bundle_sha256,
            "signerFingerprint": checked.signer_fingerprint,
            "signedAt": checked.signed_at.map(rfc3339),
            "recipients": checked.manifest.recipients,
            "items": items,
        }),
    ))
}

/// How every item of a bundle stands after opening.
pub struct ItemOutcomes {
    pub statuses: Vec<Value>,
    pub items: Vec<CheckedItem>,
    pub first_failure: Option<Failure>,
}

/// Step 1 for every item: who it is sealed to, before any passphrase.
pub fn inspect_items(
    checked: &CheckedBundle,
    key_ids: &[String],
) -> Vec<(Vec<SealedRecipient>, Result<(), Failure>)> {
    checked
        .manifest
        .items
        .iter()
        .map(|entry| {
            let Some(sealed) = checked.bundle.sealed(&entry.item_id) else {
                return (
                    Vec::new(),
                    Err(Failure::new(
                        code::FORMAT,
                        format!("item {} has no sealed value", entry.item_id),
                    )),
                );
            };
            let recipients = sealed_recipients(sealed).unwrap_or_default();
            let mut status = open::inspect(sealed, key_ids).map(|_| ());
            if status.is_ok()
                && let Some(raw) = checked.bundle.raw_sealed(&entry.item_id)
            {
                status = open::inspect(raw, key_ids).map(|_| ());
            }
            if status.is_ok()
                && let Some(edit) = checked.bundle.edit_sealed(&entry.item_id)
            {
                status = open::inspect(edit, key_ids).map(|_| ());
            }
            (recipients, status)
        })
        .collect()
}

/// Step 3 for every item inspection let through: decrypt with the unlocked
/// `ML-KEM-1024` key and check the `ML-DSA-87` signature + manifest binding.
pub fn open_items(
    checked: &CheckedBundle,
    inspected: Vec<(Vec<SealedRecipient>, Result<(), Failure>)>,
    unlocked: Option<&UnlockedKey>,
    signer: &SignerKey,
) -> ItemOutcomes {
    let mut statuses = Vec::with_capacity(inspected.len());
    let mut items = Vec::with_capacity(inspected.len());
    let mut first_failure: Option<Failure> = None;
    for (index, (entry, (recipients, inspection))) in
        checked.manifest.items.iter().zip(inspected).enumerate()
    {
        let position = index + 1;
        let outcome = inspection.and_then(|()| {
            let unlocked = unlocked.ok_or_else(|| {
                Failure::new(code::NOT_RECIPIENT, "no key to open this item with")
            })?;
            let sealed = sealed_of(checked, &entry.item_id)?;
            let inner = open::decrypt(sealed, unlocked)?;
            let mut item = check_bundle_item(entry, &inner, signer)
                .map_err(|e| Failure::of(&e, e.to_string()))?;
            if let Some(raw_sealed) = checked.bundle.raw_sealed(&entry.item_id) {
                let raw_inner = open::decrypt(raw_sealed, unlocked)?;
                let raw = check_bundle_item_raw(entry, &raw_inner, signer)
                    .map_err(|e| Failure::of(&e, e.to_string()))?;
                item.raw = Some(raw);
            }
            if let Some(edit_sealed) = checked.bundle.edit_sealed(&entry.item_id) {
                let edit_inner = open::decrypt(edit_sealed, unlocked)?;
                let edit = check_bundle_item_raw(entry, &edit_inner, signer)
                    .map_err(|e| Failure::of(&e, e.to_string()))?;
                item.edit = Some(edit);
            }
            Ok(item)
        });
        let encrypted_to = open::encrypted_to_json(&recipients);
        match outcome {
            Ok(item) => {
                let mut status = json!({
                    "position": position,
                    "itemId": entry.item_id,
                    "kind": entry.kind.as_str(),
                    "status": "MATCH",
                    "openedSha256": item.opened_sha256,
                    "signedAt": item.signed_at.map(rfc3339),
                    "encryptedTo": encrypted_to,
                });
                if let Some(raw) = &item.raw {
                    status["rawOpenedSha256"] = json!(raw.opened_sha256);
                }
                if let Some(edit) = &item.edit {
                    status["editOpenedSha256"] = json!(edit.opened_sha256);
                }
                statuses.push(status);
                items.push(item);
            }
            Err(failure) => {
                let message = format!(
                    "item {position} ({}): {}; nothing was written, do not hand this bundle over",
                    entry.item_id, failure.message
                );
                statuses.push(json!({
                    "position": position,
                    "itemId": entry.item_id,
                    "kind": entry.kind.as_str(),
                    "status": "FAILED",
                    "code": failure.code,
                    "message": message,
                    "encryptedTo": encrypted_to,
                }));
                first_failure.get_or_insert(Failure::new(failure.code, message));
            }
        }
    }
    ItemOutcomes {
        statuses,
        items,
        first_failure,
    }
}

fn provision_files<'a>(
    items: &'a [CheckedItem],
    documents: &'a hz_seal::DisclosureDocuments,
    out: &Path,
) -> (Vec<String>, Vec<(PathBuf, &'a [u8])>) {
    let mut record_names = Vec::with_capacity(items.len());
    let mut files: Vec<(PathBuf, &[u8])> = Vec::with_capacity(items.len() * 2 + 3);
    for (index, item) in items.iter().enumerate() {
        let position = index + 1;
        let name = record_name(position, &item.item_id);
        files.push((out.join(&name), item.json.as_slice()));
        record_names.push(name);
        if let Some(raw) = &item.raw {
            let raw_name = raw_record_name(position, &item.item_id);
            files.push((out.join(&raw_name), raw.json.as_slice()));
            record_names.push(raw_name);
        }
        if let Some(edit) = &item.edit {
            let edit_name = edit_record_name(position, &item.item_id);
            files.push((out.join(&edit_name), edit.json.as_slice()));
            record_names.push(edit_name);
        }
    }
    files.push((out.join(PROVISION_FILE), documents.provision.as_bytes()));
    files.push((out.join(REQUEST_FILE), documents.request.as_bytes()));
    files.push((out.join(RECEIPT_FILE), documents.receipt.as_bytes()));
    (record_names, files)
}

/// `open --bundle`: opens every item in memory with one unlock and writes the
/// verified records and documents only when all match.
pub fn run_open_bundle(args: &OpenBundleArgs) -> Result<Report, Failure> {
    let locale = locale(args.lang.as_deref())?;
    let signer = SignerKey::load(&args.signer)?;
    let checked = load_bundle(
        &args.bundle,
        &signer,
        "do not open or hand over this bundle",
    )?;
    let loaded = secret::load(&args.secret)?;

    let mut planned: Vec<PathBuf> = Vec::new();
    for (index, entry) in checked.manifest.items.iter().enumerate() {
        let position = index + 1;
        planned.push(args.out.join(record_name(position, &entry.item_id)));
        if entry.raw_sealed_sha256.is_some() {
            planned.push(args.out.join(raw_record_name(position, &entry.item_id)));
        }
        if entry.edit_sealed_sha256.is_some() {
            planned.push(args.out.join(edit_record_name(position, &entry.item_id)));
        }
    }
    for name in [PROVISION_FILE, REQUEST_FILE, RECEIPT_FILE] {
        planned.push(args.out.join(name));
    }
    files::ensure_absent(planned.iter().map(PathBuf::as_path))?;

    let inspected = inspect_items(&checked, &loaded.key_ids);
    let unlocked = if inspected.iter().any(|(_, result)| result.is_ok()) {
        let input = passphrase::input(args.passphrase_stdin)?;
        let pass = passphrase::existing(input, &args.secret.display().to_string())?;
        let unlocked = secret::unlock(&loaded, &pass)?;
        drop(pass);
        Some(unlocked)
    } else {
        None
    };
    let opened = open_items(&checked, inspected, unlocked.as_ref(), &signer);
    let summary = |statuses: Vec<Value>, files: Value| {
        json!({
            "request": request_json(&checked.manifest),
            "bundleSha256": checked.bundle_sha256,
            "signerFingerprint": checked.signer_fingerprint,
            "keyFingerprint": loaded.fingerprint(),
            "outDir": args.out.display().to_string(),
            "items": statuses,
            "files": files,
        })
    };
    if let Some(failure) = opened.first_failure {
        return Err(failure
            .at(&args.bundle)
            .with_result(summary(opened.statuses, Value::Null)));
    }

    let documents = disclosure_documents(&checked, &opened.items, locale, Utc::now());
    let (record_names, to_write) = provision_files(&opened.items, &documents, &args.out);
    let mut warnings = files::create_dir(&args.out)?;
    warnings.extend(files::write_all_or_none(&to_write)?);
    let text = format!(
        "match: all {} items are the records the signed manifest names, opened in memory with the key {}\nrequest {} of {} ({})\nbundle SHA-256 {}\nmanifest signed by the server key {}\nwrote the verified records, {PROVISION_FILE}, {REQUEST_FILE} and {RECEIPT_FILE} into {}\nfile the signed receipt's scan and enter its SHA-256 on the requests screen",
        opened.items.len(),
        loaded.fingerprint(),
        checked.manifest.document_number,
        checked.manifest.agency,
        checked.manifest.ground,
        checked.bundle_sha256,
        checked.signer_fingerprint,
        args.out.display(),
    );
    let written = json!({
        "records": record_names,
        "provision": PROVISION_FILE,
        "request": REQUEST_FILE,
        "receipt": RECEIPT_FILE,
    });
    Ok(Report::new(text, summary(opened.statuses, written)).with_warnings(warnings))
}

/// `bundle-unpack` (OpenSSL 3.5+ emergency fallback): checks the bundle and
/// writes each item's `.sealed.asc`, raw `.r<k>.kem.ct.bin`, `.meta.json`, and
/// `seal-signer.spki.pem` into `--out`.
pub fn run_bundle_unpack(bundle: &Path, signer: &Path, out: &Path) -> Result<Report, Failure> {
    let signer_key = SignerKey::load(signer)?;
    let checked = load_bundle(bundle, &signer_key, "do not open or hand over this bundle")?;
    let mut owned_files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut names: Vec<(String, String, Option<String>)> = Vec::new();

    owned_files.push((
        out.join(SIGNER_SPKI_FILE),
        signer_key.public_key_pem().as_bytes().to_vec(),
    ));

    let unpack_one = |owned_files: &mut Vec<(PathBuf, Vec<u8>)>,
                      sealed_name: &str,
                      opened_name: &str,
                      meta_file: &str,
                      ct_file_fn: &dyn Fn(usize) -> String,
                      sealed: &str|
     -> Result<Option<String>, Failure> {
        owned_files.push((out.join(sealed_name), sealed.as_bytes().to_vec()));
        let mut first_ct_name = None;
        if let Ok(env) = parse_sealed_envelope(sealed)
            && let Ok(nonce_bytes) = decode_b64(&env.nonce, "nonce")
        {
            let aad = envelope_aad(
                &env.kem,
                &env.kdf,
                &env.cipher,
                &nonce_bytes,
                &env.recipients,
            );
            let mut rec_meta = Vec::with_capacity(env.recipients.len());
            for (r_idx, r) in env.recipients.iter().enumerate() {
                let ct_file = ct_file_fn(r_idx);
                if let Ok(ct_bytes) = decode_b64(&r.kem_ciphertext, "kemCiphertext") {
                    let wrap_aad = wrap_cek_aad(&r.key_id, &ct_bytes);
                    owned_files.push((out.join(&ct_file), ct_bytes));
                    if first_ct_name.is_none() {
                        first_ct_name = Some(ct_file.clone());
                    }
                    rec_meta.push(json!({
                        "index": r_idx,
                        "keyId": r.key_id,
                        "kemCtFile": ct_file,
                        "wrapNonce": r.wrap_nonce,
                        "wrappedCek": r.wrapped_cek,
                        "wrapAadHex": hex::encode(&wrap_aad),
                    }));
                }
            }
            let meta = json!({
                "format": env.format,
                "kem": env.kem,
                "kdf": env.kdf,
                "cipher": env.cipher,
                "nonce": env.nonce,
                "ciphertext": env.ciphertext,
                "aadHex": hex::encode(&aad),
                "recipients": rec_meta,
                "openedFile": opened_name,
            });
            let meta_bytes = serde_json::to_vec_pretty(&meta)
                .map_err(|e| Failure::new(code::FORMAT, e.to_string()))?;
            owned_files.push((out.join(meta_file), meta_bytes));
        }
        Ok(first_ct_name)
    };

    let mut extra_commands: Vec<(String, String, Option<String>)> = Vec::new();
    for (index, entry) in checked.manifest.items.iter().enumerate() {
        let position = index + 1;
        let sealed_name = sealed_file_name(position, &entry.item_id);
        let opened_name = opened_file_name(position, &entry.item_id);
        let sealed = sealed_of(&checked, &entry.item_id).map_err(|f| f.at(bundle))?;
        let first_ct_name = unpack_one(
            &mut owned_files,
            &sealed_name,
            &opened_name,
            &meta_name(position, &entry.item_id),
            &|r_idx| kem_ct_name(position, &entry.item_id, r_idx),
            sealed,
        )?;
        names.push((sealed_name, opened_name, first_ct_name));
        if let Some(raw_sealed) = checked.bundle.raw_sealed(&entry.item_id) {
            let rs_name = raw_sealed_file_name(position, &entry.item_id);
            let ro_name = raw_opened_file_name(position, &entry.item_id);
            let ct = unpack_one(
                &mut owned_files,
                &rs_name,
                &ro_name,
                &suffixed_meta_name(position, &entry.item_id, "raw"),
                &|r_idx| suffixed_kem_ct_name(position, &entry.item_id, "raw", r_idx),
                raw_sealed,
            )?;
            extra_commands.push((rs_name, ro_name, ct));
        }
        if let Some(edit_sealed) = checked.bundle.edit_sealed(&entry.item_id) {
            let es_name = edit_sealed_file_name(position, &entry.item_id);
            let eo_name = edit_opened_file_name(position, &entry.item_id);
            let ct = unpack_one(
                &mut owned_files,
                &es_name,
                &eo_name,
                &suffixed_meta_name(position, &entry.item_id, "edit"),
                &|r_idx| suffixed_kem_ct_name(position, &entry.item_id, "edit", r_idx),
                edit_sealed,
            )?;
            extra_commands.push((es_name, eo_name, ct));
        }
    }

    let refs: Vec<(PathBuf, &[u8])> = owned_files
        .iter()
        .map(|(p, b)| (p.clone(), b.as_slice()))
        .collect();
    files::ensure_absent(refs.iter().map(|(path, _)| path.as_path()))?;
    let mut warnings = files::create_dir(out)?;
    warnings.extend(files::write_all_or_none(&refs)?);

    let mut message = format!(
        "bundle ok: request {} of {} ({}), {} items\nbundle SHA-256 {}\nmanifest signed by the server key {} at {}\nwrote {} sealed items (plus raw ML-KEM-1024 ciphertexts, metadata and {SIGNER_SPKI_FILE}) into {}\n\n{OPENSSL_PREPARE}\nthen, in {}, decapsulate each item:",
        checked.manifest.document_number,
        checked.manifest.agency,
        checked.manifest.ground,
        checked.manifest.items.len(),
        checked.bundle_sha256,
        checked.signer_fingerprint,
        signed_text(checked.signed_at),
        names.len(),
        out.display(),
        out.display(),
    );
    for (sealed_name, opened_name, ct_file) in names.iter().chain(extra_commands.iter()) {
        let ct_label = ct_file.as_deref().unwrap_or(sealed_name.as_str());
        message.push_str(&format!("\n  {}", openssl_open(opened_name, ct_label)));
    }
    message.push_str(&format!(
        "\nthen check them and write the documents:\n  hz-unseal check --bundle {} --signer {} --opened {} --out <documents dir>\n{OPENSSL_AFTER}",
        bundle.display(),
        signer.display(),
        out.display()
    ));
    let items: Vec<Value> = checked
        .manifest
        .items
        .iter()
        .zip(&names)
        .enumerate()
        .map(|(index, (entry, (sealed_name, opened_name, ct_file)))| {
            json!({
                "position": index + 1,
                "itemId": entry.item_id,
                "kind": entry.kind.as_str(),
                "targetType": entry.target_type.as_str(),
                "targetId": entry.target_id,
                "boundAt": entry.bound_at,
                "sealedFile": sealed_name,
                "openedFile": opened_name,
                "kemCtFile": ct_file,
                "metaFile": meta_name(index + 1, &entry.item_id),
            })
        })
        .collect();
    Ok(Report::new(
        message,
        json!({
            "request": request_json(&checked.manifest),
            "bundleSha256": checked.bundle_sha256,
            "signerFingerprint": checked.signer_fingerprint,
            "signedAt": checked.signed_at.map(rfc3339),
            "recipients": checked.manifest.recipients,
            "outDir": out.display().to_string(),
            "signerSpkiFile": SIGNER_SPKI_FILE,
            "items": items,
        }),
    )
    .with_warnings(warnings))
}

/// `check --bundle --opened` (OpenSSL 3.5+ emergency fallback): verifies every
/// decrypted `NNN-<id>.inner.json` against the signed manifest and, only when
/// all of them match, writes the records and documents.
pub fn run_check_bundle(args: &BundleCheckArgs) -> Result<Report, Failure> {
    let locale = locale(args.lang.as_deref())?;
    let signer = SignerKey::load(&args.signer)?;
    let checked = load_bundle(&args.bundle, &signer, "do not hand this bundle over")?;
    let mut items = Vec::with_capacity(checked.manifest.items.len());
    let mut statuses = Vec::with_capacity(checked.manifest.items.len());
    let mut first_failure: Option<Failure> = None;
    for (index, entry) in checked.manifest.items.iter().enumerate() {
        let position = index + 1;
        let opened_name = opened_file_name(position, &entry.item_id);
        let path = args.opened.join(&opened_name);
        let outcome = match std::fs::read(&path) {
            Err(err) => Err(Failure::new(
                if err.kind() == ErrorKind::NotFound {
                    code::NOT_OPENED
                } else {
                    code::IO
                },
                format!(
                    "{}: {err}\nopen the item first: {}",
                    path.display(),
                    openssl_open(&opened_name, &kem_ct_name(position, &entry.item_id, 0))
                ),
            )
            .at(&path)),
            Ok(inner) => check_bundle_item(entry, &inner, &signer)
                .map_err(|e| {
                    Failure::of(
                        &e,
                        format!(
                            "{}: {e}; nothing was written, do not hand this bundle over",
                            path.display()
                        ),
                    )
                    .at(&path)
                })
                .and_then(|mut item| {
                    let read_attachment = |opened_file: String, suffix: &str| {
                        let att_path = args.opened.join(&opened_file);
                        let bytes = std::fs::read(&att_path).map_err(|err| {
                            Failure::new(
                                if err.kind() == ErrorKind::NotFound {
                                    code::NOT_OPENED
                                } else {
                                    code::IO
                                },
                                format!(
                                    "{}: {err}\nopen the item first: {}",
                                    att_path.display(),
                                    openssl_open(
                                        &opened_file,
                                        &suffixed_kem_ct_name(position, &entry.item_id, suffix, 0)
                                    )
                                ),
                            )
                            .at(&att_path)
                        })?;
                        check_bundle_item_raw(entry, &bytes, &signer).map_err(|e| {
                            Failure::of(
                                &e,
                                format!(
                                    "{}: {e}; nothing was written, do not hand this bundle over",
                                    att_path.display()
                                ),
                            )
                            .at(&att_path)
                        })
                    };
                    if entry.raw_sealed_sha256.is_some() {
                        item.raw = Some(read_attachment(
                            raw_opened_file_name(position, &entry.item_id),
                            "raw",
                        )?);
                    }
                    if entry.edit_sealed_sha256.is_some() {
                        item.edit = Some(read_attachment(
                            edit_opened_file_name(position, &entry.item_id),
                            "edit",
                        )?);
                    }
                    Ok(item)
                }),
        };
        match outcome {
            Ok(item) => {
                statuses.push(json!({
                    "position": position,
                    "itemId": entry.item_id,
                    "status": "MATCH",
                    "openedSha256": item.opened_sha256,
                    "signedAt": item.signed_at.map(rfc3339),
                }));
                items.push(item);
            }
            Err(failure) => {
                statuses.push(json!({
                    "position": position,
                    "itemId": entry.item_id,
                    "status": if failure.code == code::NOT_OPENED { "NOT_OPENED" } else { "FAILED" },
                    "code": failure.code,
                    "message": failure.message,
                }));
                first_failure.get_or_insert(failure);
            }
        }
    }
    let summary = |statuses: Vec<Value>, files: Value| {
        json!({
            "request": request_json(&checked.manifest),
            "bundleSha256": checked.bundle_sha256,
            "signerFingerprint": checked.signer_fingerprint,
            "outDir": args.out.display().to_string(),
            "items": statuses,
            "files": files,
        })
    };
    if let Some(failure) = first_failure {
        return Err(failure.with_result(summary(statuses, Value::Null)));
    }
    let documents = disclosure_documents(&checked, &items, locale, Utc::now());
    let (record_names, to_write) = provision_files(&items, &documents, &args.out);
    files::ensure_absent(to_write.iter().map(|(path, _)| path.as_path()))?;
    let mut warnings = files::create_dir(&args.out)?;
    warnings.extend(files::write_all_or_none(&to_write)?);
    let text = format!(
        "match: all {} items are the records the signed manifest names\nrequest {} of {} ({})\nbundle SHA-256 {}\nmanifest signed by the server key {}\nwrote the verified records, {PROVISION_FILE}, {REQUEST_FILE} and {RECEIPT_FILE} into {}\nfile the signed receipt's scan and enter its SHA-256 on the requests screen",
        items.len(),
        checked.manifest.document_number,
        checked.manifest.agency,
        checked.manifest.ground,
        checked.bundle_sha256,
        checked.signer_fingerprint,
        args.out.display(),
    );
    let written = json!({
        "records": record_names,
        "provision": PROVISION_FILE,
        "request": REQUEST_FILE,
        "receipt": RECEIPT_FILE,
    });
    Ok(Report::new(text, summary(statuses, written)).with_warnings(warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_commands_refuse_an_unknown_locale_before_reading_anything() {
        let check = BundleCheckArgs {
            bundle: PathBuf::from("missing-bundle.json"),
            signer: PathBuf::from("missing-signer.asc"),
            opened: PathBuf::from("missing-opened"),
            out: PathBuf::from("missing-out"),
            lang: Some("ja_JP".to_owned()),
        };
        let error = run_check_bundle(&check).unwrap_err();
        assert!(error.message.contains("--lang"), "{error:?}");
        assert_eq!(error.code, "LOCALE");
        let open = OpenBundleArgs {
            bundle: PathBuf::from("missing-bundle.json"),
            signer: PathBuf::from("missing-signer.asc"),
            secret: PathBuf::from("missing-secret.asc"),
            out: PathBuf::from("missing-out"),
            lang: Some("ja_JP".to_owned()),
            passphrase_stdin: true,
        };
        assert_eq!(run_open_bundle(&open).unwrap_err().code, "LOCALE");
        assert!(!PathBuf::from("missing-out").exists());
    }
}
