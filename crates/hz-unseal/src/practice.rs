//! `practice` (the restore drill on any copy of the key) and `backup` (the
//! second drive), with the drill they share with `generate`'s self-check.

use std::path::{Path, PathBuf};

use chrono::Utc;
use hz_seal::format::{ARMOR_PUBLIC_KEY, decode_single_armor, kem_fingerprint};
use hz_seal::{
    ORIGIN_FORMAT, PublicKeyDoc, SEALED_COPY_FORMAT, SEALED_RAW_FORMAT, SEALED_TEXT_FORMAT,
    SealKeys, SealSigner, SealedCopy, SealedOrigin, SealedRaw, SealedText, SignerKey,
    verify_unwrapped, verify_unwrapped_copy, verify_unwrapped_raw, verify_unwrapped_text,
};
use ml_kem::{Decapsulate, DecapsulationKey, Encapsulate, MlKem1024};
use pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::files;
use crate::generate;
use crate::open;
use crate::passphrase::{self, Passphrase};
use crate::report::{Failure, Report, code};
use crate::secret::{
    self, CARD_FILE, LoadedKey, PUBLIC_FILE, REVOCATION_FILE, SECRET_FILE, TRANSFER_COPY_FILE,
    UnlockedKey,
};

/// The formats the drill seals and opens.
pub const FORMATS: [&str; 4] = [
    ORIGIN_FORMAT,
    SEALED_COPY_FORMAT,
    SEALED_TEXT_FORMAT,
    SEALED_RAW_FORMAT,
];

fn drill_failed(what: &str, err: impl std::fmt::Display) -> Failure {
    Failure::new(code::SELFTEST, format!("the drill failed: {what}: {err}"))
}

/// Seals documentation samples of all three v4 formats to `keys` with a
/// throwaway `ML-DSA-87` server signer, inspects headers, opens each in memory
/// with the unlocked `ML-KEM-1024` key, verifies the server signature, and
/// compares the record.
pub fn drill(
    keys: &SealKeys,
    loaded: &LoadedKey,
    unlocked: &UnlockedKey,
) -> Result<Vec<&'static str>, Failure> {
    let generated = SealSigner::generate("hz-unseal drill, throwaway")
        .map_err(|e| drill_failed("throwaway signer", e))?;
    let signer = SealSigner::from_armored(&generated.secret_armored)
        .map_err(|e| drill_failed("throwaway signer", e))?;
    let signer_key = SignerKey::from_armored(&generated.public_armored)
        .map_err(|e| drill_failed("throwaway signer", e))?;
    let now = Utc::now();

    let record = SealedOrigin::sample(now);
    let sealed = keys
        .seal(&record, &signer)
        .map_err(|e| drill_failed(ORIGIN_FORMAT, e))?;
    open::inspect(&sealed, &loaded.key_ids)?;
    let inner = open::decrypt(&sealed, unlocked)?;
    let opened =
        verify_unwrapped(&inner, &signer_key).map_err(|e| drill_failed(ORIGIN_FORMAT, e))?;
    if opened.record != record {
        return Err(drill_failed(ORIGIN_FORMAT, "the opened record differs"));
    }

    let copy = SealedCopy::sample(now);
    let sealed = keys
        .seal_copy(&copy, &signer)
        .map_err(|e| drill_failed(SEALED_COPY_FORMAT, e))?;
    open::inspect(&sealed, &loaded.key_ids)?;
    let inner = open::decrypt(&sealed, unlocked)?;
    let opened = verify_unwrapped_copy(&inner, &signer_key)
        .map_err(|e| drill_failed(SEALED_COPY_FORMAT, e))?;
    if opened.copy != copy {
        return Err(drill_failed(SEALED_COPY_FORMAT, "the opened copy differs"));
    }

    let text = SealedText::sample(now);
    let sealed = keys
        .seal_text(&text, &signer)
        .map_err(|e| drill_failed(SEALED_TEXT_FORMAT, e))?;
    open::inspect(&sealed, &loaded.key_ids)?;
    let inner = open::decrypt(&sealed, unlocked)?;
    let opened = verify_unwrapped_text(&inner, &signer_key)
        .map_err(|e| drill_failed(SEALED_TEXT_FORMAT, e))?;
    if opened.text != text {
        return Err(drill_failed(SEALED_TEXT_FORMAT, "the opened text differs"));
    }

    let raw = SealedRaw::sample(now);
    let sealed = keys
        .seal_raw(&raw, &signer)
        .map_err(|e| drill_failed(SEALED_RAW_FORMAT, e))?;
    open::inspect(&sealed, &loaded.key_ids)?;
    let inner = open::decrypt(&sealed, unlocked)?;
    let opened = verify_unwrapped_raw(&inner, &signer_key)
        .map_err(|e| drill_failed(SEALED_RAW_FORMAT, e))?;
    if opened.raw != raw {
        return Err(drill_failed(SEALED_RAW_FORMAT, "the opened raw differs"));
    }
    Ok(FORMATS.to_vec())
}

fn transfer_failure(path: &Path, why: &str) -> Failure {
    Failure::new(
        code::TRANSFER_COPY,
        format!(
            "{}: {why}; move a damaged or wrong {TRANSFER_COPY_FILE} away, then hz-unseal backup writes a new OpenSSL emergency copy from {SECRET_FILE}",
            path.display()
        ),
    )
    .at(path)
}

/// Decrypts `secret-openssl.pem` (standard encrypted PKCS#8 PEM of `ML-KEM-1024`)
/// with `passphrase` and checks that it holds the exact same decapsulation key
/// as `unlocked` (fingerprint, DER bytes, and trial encapsulate/decapsulate).
pub fn check_transfer_copy(
    path: &Path,
    passphrase: &Passphrase,
    unlocked: &UnlockedKey,
) -> Result<(), Failure> {
    let text = match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| {
            transfer_failure(path, "the OpenSSL emergency copy is not a text PEM file")
        })?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(transfer_failure(
                path,
                "the OpenSSL emergency copy (secret-openssl.pem) is missing beside secret.asc",
            ));
        }
        Err(err) => return Err(transfer_failure(path, &err.to_string())),
    };
    check_transfer_text(&text, passphrase, unlocked, path)
}

/// Checks the text of `secret-openssl.pem` (`path` names it in messages).
pub fn check_transfer_text(
    text: &str,
    passphrase: &Passphrase,
    unlocked: &UnlockedKey,
    path: &Path,
) -> Result<(), Failure> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.contains("-----BEGIN ENCRYPTED PRIVATE KEY-----") {
        return Err(transfer_failure(
            path,
            "not an encrypted PKCS#8 PEM private key (expected -----BEGIN ENCRYPTED PRIVATE KEY-----)",
        ));
    }
    let copied = DecapsulationKey::<MlKem1024>::from_pkcs8_encrypted_pem(
        text,
        passphrase.as_bytes(),
    )
    .map_err(|_| {
        transfer_failure(
            path,
            "the OpenSSL emergency copy does not open with this passphrase (another passphrase, or a damaged file)",
        )
    })?;
    let copied_pub_der = copied
        .encapsulation_key()
        .to_public_key_der()
        .map_err(|e| transfer_failure(path, &e.to_string()))?;
    let copied_fpr = kem_fingerprint(copied_pub_der.as_bytes());
    if copied_fpr != unlocked.kem_fpr {
        return Err(transfer_failure(
            path,
            "the OpenSSL emergency copy holds another key than secret.asc",
        ));
    }
    let copied_der = Zeroizing::new(
        copied
            .to_pkcs8_der()
            .map_err(|e| transfer_failure(path, &e.to_string()))?
            .as_bytes()
            .to_vec(),
    );
    if copied_der.as_slice() != unlocked.kem_pkcs8_der.as_slice() {
        return Err(transfer_failure(
            path,
            "the OpenSSL emergency copy holds other secret material than secret.asc",
        ));
    }
    // Live round-trip decapsulation check.
    let (ct, ss_enc) = unlocked.kem_dk.encapsulation_key().encapsulate();
    let ss_dec = copied.decapsulate(&ct);
    if ss_enc.as_slice() != ss_dec.as_slice() {
        return Err(transfer_failure(
            path,
            "trial ML-KEM-1024 decapsulation with secret-openssl.pem did not match",
        ));
    }
    Ok(())
}

/// What `practice` reports.
fn practice_json(loaded: &LoadedKey, formats: &[&str]) -> Value {
    json!({
        "fingerprint": loaded.fingerprint(),
        "encryptionSubkey": loaded.recipient().encryption_fingerprint,
        "encryptionKeyId": loaded.encryption_key_id(),
        "formats": formats,
        "transferCopy": "CHECKED",
    })
}

/// `practice <secret.asc>`: the restore drill; writes nothing.
pub fn run_practice(secret_path: &Path, passphrase_stdin: bool) -> Result<Report, Failure> {
    let loaded = secret::load(secret_path)?;
    let transfer = files::beside(secret_path, TRANSFER_COPY_FILE);
    if !transfer.exists() {
        return Err(transfer_failure(
            &transfer,
            "the OpenSSL emergency copy (secret-openssl.pem) is missing beside secret.asc",
        ));
    }
    let input = passphrase::input(passphrase_stdin)?;
    let pass = passphrase::existing(input, &secret_path.display().to_string())?;
    let unlocked = secret::unlock(&loaded, &pass)?;
    let formats = drill(&loaded.keys, &loaded, &unlocked)?;
    check_transfer_copy(&transfer, &pass, &unlocked)?;
    drop(pass);
    Ok(Report::new(
        format!(
            "practice: ok\n  key {} opened sealed samples of {} in memory\n  the OpenSSL emergency copy {} holds the same ML-KEM-1024 key",
            loaded.fingerprint(),
            formats.join(", "),
            transfer.display(),
        ),
        practice_json(&loaded, &formats),
    ))
}

/// Whether `public.asc` holds the exact public half of `loaded`.
fn is_public_half(text: &str, loaded: &LoadedKey) -> bool {
    let Ok(bytes) = decode_single_armor(text, ARMOR_PUBLIC_KEY) else {
        return false;
    };
    let Ok(doc) = serde_json::from_slice::<PublicKeyDoc>(&bytes) else {
        return false;
    };
    doc == loaded.doc.public
}

/// `backup <secret.asc> --out <dir>`: copies the key folder byte for byte to
/// the second drive, compares SHA-256, writes missing companions anew, then
/// runs the drill on the copy. On any failure the files it wrote are removed.
pub fn run_backup(
    secret_path: &Path,
    out: &Path,
    passphrase_stdin: bool,
) -> Result<Report, Failure> {
    let loaded = secret::load(secret_path)?;
    files::ensure_empty_or_missing(out)?;
    let source = |name: &str| files::beside(secret_path, name);

    let public_text = match std::fs::read_to_string(source(PUBLIC_FILE)) {
        Ok(text) if is_public_half(&text, &loaded) => Some(text),
        Ok(_) => {
            return Err(Failure::new(
                code::MISMATCH,
                format!(
                    "{} is not the public half of {}: keep each key's files together",
                    source(PUBLIC_FILE).display(),
                    secret_path.display()
                ),
            )
            .at(&source(PUBLIC_FILE)));
        }
        Err(_) => None,
    };
    let revocation_text = match std::fs::read_to_string(source(REVOCATION_FILE)) {
        Ok(text) => {
            generate::check_revocation(&text, &loaded.doc.public).map_err(|why| {
                Failure::new(
                    code::MISMATCH,
                    format!("{}: {why}", source(REVOCATION_FILE).display()),
                )
                .at(&source(REVOCATION_FILE))
            })?;
            Some(text)
        }
        Err(_) => None,
    };
    let card = std::fs::read(source(CARD_FILE)).ok();

    let input = passphrase::input(passphrase_stdin)?;
    let pass = passphrase::existing(input, &secret_path.display().to_string())?;
    let unlocked = secret::unlock(&loaded, &pass)?;

    let secret_bytes = files::read(secret_path)?;
    let transfer_source = source(TRANSFER_COPY_FILE);
    let (transfer_bytes, transfer_status) = match std::fs::read(&transfer_source) {
        Ok(bytes) => {
            check_transfer_copy(&transfer_source, &pass, &unlocked)?;
            (bytes, "COPIED")
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
            generate::transfer_copy(&unlocked.kem_dk, &pass)?.into_bytes(),
            "WRITTEN",
        ),
        Err(err) => return Err(transfer_failure(&transfer_source, &err.to_string())),
    };
    let (public_bytes, public_status) = match public_text {
        Some(text) => (text.into_bytes(), "COPIED"),
        None => (loaded.public_armored.clone().into_bytes(), "WRITTEN"),
    };
    let (revocation_bytes, revocation_status) = match revocation_text {
        Some(text) => (text.into_bytes(), "COPIED"),
        None => (
            generate::revocation_for(&unlocked, &loaded.doc.public)?.into_bytes(),
            "WRITTEN",
        ),
    };
    let (card_bytes, card_status) = match card {
        Some(bytes) => (bytes, "COPIED"),
        None => (
            generate::fingerprint_card(&loaded.doc.public, &unlocked.root_fpr, &unlocked.kem_fpr)
                .into_bytes(),
            "WRITTEN",
        ),
    };

    let plan: Vec<(&str, Vec<u8>, &str)> = vec![
        (SECRET_FILE, secret_bytes, "COPIED"),
        (TRANSFER_COPY_FILE, transfer_bytes, transfer_status),
        (PUBLIC_FILE, public_bytes, public_status),
        (REVOCATION_FILE, revocation_bytes, revocation_status),
        (CARD_FILE, card_bytes, card_status),
    ];
    let mut warnings = files::create_dir(out)?;
    let to_write: Vec<(PathBuf, &[u8])> = plan
        .iter()
        .map(|(name, bytes, _)| (out.join(name), bytes.as_slice()))
        .collect();
    files::ensure_absent(to_write.iter().map(|(path, _)| path.as_path()))?;
    warnings.extend(files::write_all_or_none(&to_write)?);
    let written: Vec<PathBuf> = to_write.iter().map(|(path, _)| path.clone()).collect();
    let undo = |failure: Failure| {
        files::remove(written.iter().map(PathBuf::as_path));
        failure
    };

    let mut listed = Vec::new();
    for (name, bytes, status) in &plan {
        let path = out.join(name);
        let back = std::fs::read(&path).map_err(|err| {
            undo(Failure::new(
                code::IO,
                format!("cannot read the copy {} back: {err}", path.display()),
            ))
        })?;
        let sha256 = files::sha256_hex(&back);
        if sha256 != files::sha256_hex(bytes) {
            return Err(undo(Failure::new(
                code::IO,
                format!(
                    "the copy {} differs from its source (SHA-256): the drive may be failing",
                    path.display()
                ),
            )));
        }
        listed.push(json!({ "name": name, "status": status, "sha256": sha256 }));
    }

    let copy_path = out.join(SECRET_FILE);
    let copied = secret::load(&copy_path).map_err(undo)?;
    let copy_unlocked = secret::unlock(&copied, &pass).map_err(undo)?;
    let formats = drill(&copied.keys, &copied, &copy_unlocked).map_err(undo)?;
    check_transfer_copy(&out.join(TRANSFER_COPY_FILE), &pass, &copy_unlocked).map_err(undo)?;
    drop(pass);

    let mut text = format!(
        "backup: ok, key {}\n  wrote into {}:",
        loaded.fingerprint(),
        out.display()
    );
    for (name, _, status) in &plan {
        text.push_str(&format!(
            "\n    {name} ({})",
            if *status == "COPIED" {
                "copied"
            } else {
                "missing beside the source: written anew from the key"
            }
        ));
    }
    text.push_str(&format!(
        "\n  the copy passed the drill: opened {} in memory; its OpenSSL emergency copy holds the same ML-KEM-1024 key",
        formats.join(", ")
    ));
    Ok(Report::new(
        text,
        json!({
            "outDir": out.display().to_string(),
            "fingerprint": loaded.fingerprint(),
            "files": listed,
            "transferCopy": transfer_status,
            "practice": practice_json(&copied, &formats),
        }),
    )
    .with_warnings(warnings))
}
