//! `generate`: makes the representative's pure post-quantum v4 seal key and
//! checks it end to end before reporting success.
//!
//! Cryptographic suite (zero classical asymmetric crypto):
//! - Root identity, key binding & revocation: FIPS 205 `SLH-DSA-SHAKE-256s`.
//! - Confidentiality (KEM): FIPS 203 `ML-KEM-1024`.
//! - Passphrase protection of `secret.asc`: pinned `Argon2id` (64 MiB, t=3,
//!   p=1, 16-byte salt) + `AES-256-GCM` with full header AAD + `integritySha256`.
//!
//! Five new private files go into an empty or new folder:
//! - `secret.asc`: passphrase-protected pure-PQC secret key (`46hz-seal-secret-v4`);
//! - `secret-openssl.pem`: standard encrypted PKCS#8 PEM of the `ML-KEM-1024`
//!   decapsulation key (same passphrase), for independent OpenSSL 3.5+ recovery;
//! - `public.asc`: what goes to the server (`HZ_SEAL_PUBLIC_KEYS`);
//! - `revocation.asc`: `SLH-DSA-SHAKE-256s` revocation certificate, disarmed
//!   with a leading `:`;
//! - `fingerprint.txt`: human-readable fingerprint card (64-hex SHA-256).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, SecondsFormat, Utc};
use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KEM, ALG_ROOT, ARMOR_PUBLIC_KEY, ARMOR_REVOCATION,
    ARMOR_SECRET_KEY, PUBLIC_KEY_FORMAT, REVOCATION_FORMAT, SECRET_INNER_FORMAT, SECRET_KEY_FORMAT,
    decode_single_armor, encode_armor, encode_b64, kem_fingerprint, key_binding_statement,
    key_revocation_statement, root_fingerprint,
};
use hz_seal::{PublicKeyDoc, RevocationDoc, SealKeys, verify_revocation_doc};
use ml_kem::{DecapsulationKey, Kem, MlKem1024};
use pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rand_core::UnwrapErr;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::json;
use slh_dsa::signature::{Keypair, Signer};
use slh_dsa::{Shake256s, SigningKey as SlhSigningKey};
use zeroize::Zeroizing;

use crate::files;
use crate::passphrase::{self, Passphrase};
use crate::practice;
use crate::report::{Failure, Report, code, rfc3339};
use crate::secret::{
    self, ARGON2_ITERATIONS, ARGON2_KDF_NAME, ARGON2_MEMORY_KIB, ARGON2_PARALLELISM,
    ARGON2_SALT_BYTES, ARGON2_VERSION, CARD_FILE, KEM_ALG_DISPLAY, PUBLIC_FILE, REVOCATION_FILE,
    ROOT_ALG_DISPLAY, SECRET_FILE, SecretKdf, SecretKeyDoc, SecretKeyInner, TRANSFER_COPY_FILE,
    UnlockedKey, compute_integrity_sha256, derive_secret_key, secret_aad,
};

/// A key just made, its five files as text.
pub struct NewKey {
    pub secret_armored: String,
    pub transfer_armored: String,
    pub public_armored: String,
    pub revocation: String,
    pub card: String,
    pub fingerprint: String,
    pub encryption_fingerprint: String,
    pub created_at: DateTime<Utc>,
}

fn failed(what: &str, err: impl std::fmt::Display) -> Failure {
    Failure::new(code::SELFTEST, format!("{what}: {err}"))
}

/// Makes and protects a new pure post-quantum v4 key in memory.
pub fn make_key(user_id: &str, passphrase: &Passphrase) -> Result<NewKey, Failure> {
    let mut rng = UnwrapErr(getrandom::SysRng);
    let created_at = Utc::now();
    let created_str = created_at.to_rfc3339_opts(SecondsFormat::Secs, true);

    let root_sk = SlhSigningKey::<Shake256s>::new(&mut rng);
    let root_vk = root_sk.verifying_key();
    let root_pub_pem = root_vk
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| failed("SLH-DSA public PEM", e))?;
    let root_der = root_vk
        .to_public_key_der()
        .map_err(|e| failed("SLH-DSA SPKI DER", e))?;
    let root_fpr = root_fingerprint(root_der.as_bytes());

    let (kem_dk, kem_ek) = MlKem1024::generate_keypair_from_rng(&mut rng);
    let kem_pub_pem = kem_ek
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| failed("ML-KEM-1024 public PEM", e))?;
    let kem_der = kem_ek
        .to_public_key_der()
        .map_err(|e| failed("ML-KEM-1024 SPKI DER", e))?;
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    // 1. Canonical binding statement signed by SLH-DSA-SHAKE-256s root key.
    let binding_stmt = key_binding_statement(user_id, &created_str, None, &root_fpr, &kem_fpr);
    let binding_sig = root_sk.sign(binding_stmt.as_bytes());
    let public_doc = PublicKeyDoc {
        format: PUBLIC_KEY_FORMAT.to_owned(),
        user_id: user_id.to_owned(),
        created_at: created_str.clone(),
        expires_at: None,
        root_algorithm: ALG_ROOT.to_owned(),
        root_public_key_pem: root_pub_pem,
        encryption_algorithm: ALG_KEM.to_owned(),
        encryption_public_key_pem: kem_pub_pem,
        binding_signature: encode_b64(&binding_sig.to_bytes()),
    };
    let public_bytes = serde_json::to_vec(&public_doc).map_err(|e| failed("public key JSON", e))?;
    let public_armored = encode_armor(ARMOR_PUBLIC_KEY, &public_bytes);

    // 2. Revocation certificate signed by SLH-DSA-SHAKE-256s root key, disarmed with `:`.
    let revocation = make_revocation_file(&root_sk, &public_doc, &root_fpr, &kem_fpr)?;

    // 3. OpenSSL 3.5+ emergency transfer copy (`secret-openssl.pem`).
    let transfer_armored = transfer_copy(&kem_dk, passphrase)?;

    // 4. Passphrase-protected `secret.asc` (Argon2id + AES-256-GCM + AAD + integritySha256).
    let root_priv_pem = root_sk
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| failed("SLH-DSA PKCS#8 PEM", e))?;
    let kem_priv_pem = kem_dk
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| failed("ML-KEM-1024 PKCS#8 PEM", e))?;
    let inner = SecretKeyInner {
        format: SECRET_INNER_FORMAT.to_owned(),
        root_private_key_pem: (*root_priv_pem).clone(),
        encryption_private_key_pem: (*kem_priv_pem).clone(),
    };
    let inner_bytes =
        Zeroizing::new(serde_json::to_vec(&inner).map_err(|e| failed("secret inner JSON", e))?);

    let sys_rng = SystemRandom::new();
    let mut salt = [0u8; ARGON2_SALT_BYTES];
    sys_rng
        .fill(&mut salt)
        .map_err(|_| failed("OS RNG", "Argon2id salt"))?;
    let mut nonce = [0u8; AES_GCM_NONCE_BYTES];
    sys_rng
        .fill(&mut nonce)
        .map_err(|_| failed("OS RNG", "AES-GCM nonce"))?;

    let kdf = SecretKdf {
        name: ARGON2_KDF_NAME.to_owned(),
        version: ARGON2_VERSION,
        memory_kib: ARGON2_MEMORY_KIB,
        iterations: ARGON2_ITERATIONS,
        parallelism: ARGON2_PARALLELISM,
        salt: encode_b64(&salt),
    };
    let kek = derive_secret_key(passphrase, &salt)?;
    let aad = secret_aad(&root_fpr, &kem_fpr, &kdf, ALG_CIPHER, &nonce);
    let mut ciphertext = inner_bytes.to_vec();
    let enc_key = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &kek[..]).map_err(|_| failed("AES-256-GCM", "key init"))?,
    );
    enc_key
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(&aad),
            &mut ciphertext,
        )
        .map_err(|_| failed("AES-256-GCM", "encrypt secret key"))?;

    let mut secret_doc = SecretKeyDoc {
        format: SECRET_KEY_FORMAT.to_owned(),
        public: public_doc.clone(),
        kdf,
        cipher: ALG_CIPHER.to_owned(),
        nonce: encode_b64(&nonce),
        ciphertext: encode_b64(&ciphertext),
        integrity_sha256: String::new(),
    };
    secret_doc.integrity_sha256 = compute_integrity_sha256(&secret_doc);
    let secret_bytes = serde_json::to_vec(&secret_doc).map_err(|e| failed("secret key JSON", e))?;
    let secret_armored = encode_armor(ARMOR_SECRET_KEY, &secret_bytes);

    // 5. Fingerprint card.
    let card = fingerprint_card(&public_doc, &root_fpr, &kem_fpr);

    Ok(NewKey {
        secret_armored,
        transfer_armored,
        public_armored,
        revocation,
        card,
        fingerprint: root_fpr,
        encryption_fingerprint: kem_fpr,
        created_at,
    })
}

/// Standard encrypted PKCS#8 PEM (`-----BEGIN ENCRYPTED PRIVATE KEY-----`) of
/// the `ML-KEM-1024` decapsulation key for independent OpenSSL 3.5+ recovery.
pub fn transfer_copy(
    kem_dk: &DecapsulationKey<MlKem1024>,
    passphrase: &Passphrase,
) -> Result<String, Failure> {
    let pem = kem_dk
        .to_pkcs8_encrypted_pem(passphrase.as_bytes(), LineEnding::LF)
        .map_err(|e| {
            failed(
                "cannot write OpenSSL emergency copy (secret-openssl.pem)",
                e,
            )
        })?;
    Ok((*pem).clone())
}

/// Creates a disarmed `revocation.asc` signed by the SLH-DSA root key.
fn make_revocation_file(
    root_sk: &SlhSigningKey<Shake256s>,
    public: &PublicKeyDoc,
    root_fpr: &str,
    kem_fpr: &str,
) -> Result<String, Failure> {
    let reason = "key revoked by representative";
    let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let stmt = key_revocation_statement(root_fpr, kem_fpr, &public.user_id, &created_at, reason);
    let sig = root_sk.sign(stmt.as_bytes());
    let doc = RevocationDoc {
        format: REVOCATION_FORMAT.to_owned(),
        root_fingerprint: root_fpr.to_owned(),
        encryption_fingerprint: kem_fpr.to_owned(),
        user_id: public.user_id.clone(),
        created_at,
        reason: reason.to_owned(),
        signature: encode_b64(&sig.to_bytes()),
    };
    verify_revocation_doc(&doc, public)
        .map_err(|e| failed("the new revocation does not verify", e))?;
    let bytes = serde_json::to_vec(&doc).map_err(|e| failed("revocation JSON", e))?;
    let armored = encode_armor(ARMOR_REVOCATION, &bytes);
    Ok(format!(
        "This is a pure post-quantum v4 revocation certificate for the 46Hz origin seal key:\n\
         \n\
         root key      {}\n\
         encryption    {}\n\
         user id       {}\n\
         \n\
         It declares that the key must not be used any more. A published\n\
         revocation cannot be taken back.\n\
         \n\
         To avoid an accidental use of this file, a colon has been inserted\n\
         before the 5 dashes below. Remove this colon with a text editor\n\
         only when the key is compromised and the server already uses a new\n\
         public.asc. Never put an active revocation block in the server's\n\
         HZ_SEAL_PUBLIC_KEYS file while that key is still configured.\n\
         \n\
         :{armored}",
        group(root_fpr),
        group(kem_fpr),
        public.user_id,
    ))
}

/// A fresh `revocation.asc` for an unlocked key (`backup`, when missing).
pub fn revocation_for(unlocked: &UnlockedKey, public: &PublicKeyDoc) -> Result<String, Failure> {
    make_revocation_file(
        &unlocked.root_sk,
        public,
        &unlocked.root_fpr,
        &unlocked.kem_fpr,
    )
}

/// Checks `revocation.asc`: still disarmed with its `:`, valid `RevocationDoc`
/// whose `SLH-DSA-SHAKE-256s` signature verifies against `public`.
pub fn check_revocation(text: &str, public: &PublicKeyDoc) -> Result<(), String> {
    let disarmed = format!(":-----BEGIN {ARMOR_REVOCATION}-----");
    let start = text
        .find(&disarmed)
        .ok_or("the revocation is not disarmed with a colon (or it is not a v4 revocation)")?;
    let bytes =
        decode_single_armor(&text[start + 1..], ARMOR_REVOCATION).map_err(|e| e.to_string())?;
    let doc: RevocationDoc = serde_json::from_slice(&bytes)
        .map_err(|e| format!("the revocation JSON cannot be read: {e}"))?;
    verify_revocation_doc(&doc, public).map_err(|e| e.to_string())
}

/// Groups a hex fingerprint in blocks of four with a double space in the middle
/// (8+8 blocks for 64-hex SHA-256 fingerprints, 5+5 for 40-hex).
pub fn group(fingerprint: &str) -> String {
    let groups: Vec<&str> = fingerprint
        .as_bytes()
        .chunks(4)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
        .collect();
    let half = groups.len() / 2;
    if groups.len() == 16 || groups.len() == 10 {
        format!("{}  {}", groups[..half].join(" "), groups[half..].join(" "))
    } else {
        groups.join(" ")
    }
}

/// Human-readable fingerprint card (`fingerprint.txt`).
pub fn fingerprint_card(public: &PublicKeyDoc, root_fpr: &str, kem_fpr: &str) -> String {
    format!(
        "46Hz origin seal key (v4 pure post-quantum): fingerprint card\n\
         Copy it by hand and keep it apart from the key files. Compare it with\n\
         what hz-unseal key-check and hz-server seal status print.\n\
         \n\
         user id       {}\n\
         created       {}\n\
         expires       never\n\
         root key      {ROOT_ALG_DISPLAY}\n\
         \x20 fingerprint {}\n\
         encryption    {KEM_ALG_DISPLAY}\n\
         \x20 fingerprint {}\n\
         protection    {ARGON2_KDF_NAME} ({ARGON2_MEMORY_KIB} KiB, t={ARGON2_ITERATIONS}, p={ARGON2_PARALLELISM}) + {ALG_CIPHER}\n",
        public.user_id,
        public.created_at,
        group(root_fpr),
        group(kem_fpr),
    )
}

/// End-to-end check of a generated key folder before `generate` reports ok.
fn self_check(dir: &Path, passphrase: &Passphrase) -> Result<(), Failure> {
    let public_path = dir.join(PUBLIC_FILE);
    let public_text = files::read_text(&public_path, code::FORMAT)?;
    let keys = SealKeys::from_armored(&[&public_text], SystemTime::now())
        .map_err(|err| Failure::of(&err, format!("public.asc: {err}")))?;
    let loaded = secret::load(&dir.join(SECRET_FILE))?;
    let public_fingerprint = keys
        .recipients()
        .next()
        .map(|r| r.fingerprint.clone())
        .unwrap_or_default();
    if public_fingerprint != loaded.fingerprint() {
        return Err(Failure::new(
            code::MISMATCH,
            "public.asc is not the public half of secret.asc",
        ));
    }
    let unlocked = secret::unlock(&loaded, passphrase)?;
    practice::drill(&keys, &loaded, &unlocked)?;
    practice::check_transfer_copy(&dir.join(TRANSFER_COPY_FILE), passphrase, &unlocked)?;
    let revocation = files::read_text(&dir.join(REVOCATION_FILE), code::FORMAT)?;
    check_revocation(&revocation, &loaded.doc.public)
        .map_err(|why| Failure::new(code::FORMAT, format!("revocation.asc: {why}")))?;
    Ok(())
}

/// `generate --out <dir> --user-id <text>`.
pub fn run_generate(out: &Path, user_id: &str, passphrase_stdin: bool) -> Result<Report, Failure> {
    files::ensure_empty_or_missing(out)?;
    let input = passphrase::input(passphrase_stdin)?;
    let pass = passphrase::new_passphrase(input)?;
    let key = make_key(user_id, &pass)?;

    let mut warnings = files::create_dir(out)?;
    let names = [
        SECRET_FILE,
        TRANSFER_COPY_FILE,
        PUBLIC_FILE,
        REVOCATION_FILE,
        CARD_FILE,
    ];
    let paths: Vec<PathBuf> = names.iter().map(|name| out.join(name)).collect();
    files::ensure_absent(paths.iter().map(PathBuf::as_path))?;
    let contents: [&[u8]; 5] = [
        key.secret_armored.as_bytes(),
        key.transfer_armored.as_bytes(),
        key.public_armored.as_bytes(),
        key.revocation.as_bytes(),
        key.card.as_bytes(),
    ];
    let to_write: Vec<(PathBuf, &[u8])> = paths.iter().cloned().zip(contents).collect();
    warnings.extend(files::write_all_or_none(&to_write)?);

    if let Err(failure) = self_check(out, &pass) {
        files::remove(paths.iter().map(PathBuf::as_path));
        return Err(Failure::new(
            code::SELFTEST,
            format!(
                "the new key failed its self-check, so its files were removed again: {}",
                failure.message
            ),
        ));
    }
    drop(pass);

    let text = format!(
        "made the pure post-quantum v4 seal key and checked it end to end\n  \
         fingerprint:        {} ({ALG_ROOT})\n  \
         encryption key:     {} ({ALG_KEM})\n  \
         user id:            {user_id}\n  \
         created:            {}\n\
         wrote {SECRET_FILE}, {TRANSFER_COPY_FILE}, {PUBLIC_FILE}, {REVOCATION_FILE} and {CARD_FILE} into {}\n\
         copy the fingerprint card by hand, then back the key up to the second drive:\n  \
         hz-unseal backup {} --out <folder on the second drive>\n\
         only {PUBLIC_FILE} and {CARD_FILE} leave the key PC",
        key.fingerprint,
        key.encryption_fingerprint,
        key.created_at.format("%Y-%m-%d %H:%M:%S UTC"),
        out.display(),
        out.join(SECRET_FILE).display(),
    );
    Ok(Report::new(
        text,
        json!({
            "outDir": out.display().to_string(),
            "files": {
                "secret": SECRET_FILE,
                "transferCopy": TRANSFER_COPY_FILE,
                "public": PUBLIC_FILE,
                "revocation": REVOCATION_FILE,
                "fingerprintCard": CARD_FILE,
            },
            "fingerprint": key.fingerprint,
            "encryptionSubkey": key.encryption_fingerprint,
            "encryptionKeyId": key.encryption_fingerprint,
            "userId": user_id,
            "createdAt": rfc3339(key.created_at),
            "algorithms": {
                "primary": ROOT_ALG_DISPLAY,
                "encryption": KEM_ALG_DISPLAY,
            },
            "selfCheck": true,
        }),
    )
    .with_warnings(warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_are_grouped_in_blocks_of_four() {
        let fpr64 = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
        assert_eq!(
            group(fpr64),
            "0123 4567 89AB CDEF 0123 4567 89AB CDEF  0123 4567 89AB CDEF 0123 4567 89AB CDEF"
        );
        assert_eq!(group("0123456789ABCDEF"), "0123 4567 89AB CDEF");
    }
}
