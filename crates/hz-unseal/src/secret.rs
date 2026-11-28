//! The representative's pure post-quantum v4 secret key file (`secret.asc`):
//! loading it without a passphrase, verifying its integrity hash and pinned
//! Argon2id + AES-256-GCM protection, and unlocking it once in memory.
//!
//! Loading order (before any passphrase is asked for):
//! 1. armor label check (`46HZ SEAL SECRET KEY V4`; refuses public keys,
//!    OpenSSL transfer copy, revocation blocks, and legacy OpenPGP keys);
//! 2. outer `integritySha256` verification (distinguishes `KEY_DAMAGED` from
//!    `BAD_PASSPHRASE` before attempting decryption);
//! 3. public half verification through `SealKeys::from_armored` (proves the
//!    `SLH-DSA-SHAKE-256s` binding signature and `ML-KEM-1024` public key);
//! 4. pinned protection verification (`Argon2id` v19, 65,536 KiB, t=3, p=1,
//!    16-byte salt, `AES-256-GCM`, 12-byte nonce; unprotected → `KEY_UNPROTECTED`,
//!    any modified parameters → `KEY_DAMAGED`).
//!
//! Only then is the passphrase tried to derive the 32-byte KEK and open the
//! AES-256-GCM ciphertext in memory: a wrong passphrase is `BAD_PASSPHRASE`.

use std::path::Path;
use std::time::SystemTime;

use argon2::{Algorithm, Argon2, Params, Version};
use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KEM, ALG_ROOT, ARMOR_PUBLIC_KEY, ARMOR_REVOCATION,
    ARMOR_SEALED_RECORD, ARMOR_SECRET_KEY, ARMOR_SIGNER_PUBLIC, ARMOR_SIGNER_SECRET,
    SECRET_INNER_FORMAT, SECRET_KEY_FORMAT, count_armor_blocks, decode_b64, decode_b64_exact,
    decode_single_armor, encode_armor, first_armor_label, kem_fingerprint, root_fingerprint,
};
use hz_seal::{PublicKeyDoc, Recipient, SealKeys};
use ml_kem::{DecapsulationKey, MlKem1024};
use pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slh_dsa::signature::Keypair;
use slh_dsa::{Shake256s, SigningKey as SlhSigningKey};
use zeroize::{Zeroize, Zeroizing};

use crate::files;
use crate::passphrase::Passphrase;
use crate::report::{Failure, code, rfc3339};

/// The five files `generate` writes into its folder.
pub const SECRET_FILE: &str = "secret.asc";
pub const TRANSFER_COPY_FILE: &str = "secret-openssl.pem";
pub const PUBLIC_FILE: &str = "public.asc";
pub const REVOCATION_FILE: &str = "revocation.asc";
pub const CARD_FILE: &str = "fingerprint.txt";

/// Pinned Argon2id parameters for `secret.asc`. No flag lowers them.
pub const ARGON2_KDF_NAME: &str = "Argon2id";
pub const ARGON2_VERSION: u32 = 19;
pub const ARGON2_MEMORY_KIB: u32 = 65_536;
pub const ARGON2_ITERATIONS: u32 = 3;
pub const ARGON2_PARALLELISM: u32 = 1;
pub const ARGON2_SALT_BYTES: usize = 16;

pub const ROOT_ALG_DISPLAY: &str = "SLH-DSA-SHAKE-256s (FIPS 205)";
pub const KEM_ALG_DISPLAY: &str = "ML-KEM-1024 (FIPS 203)";

/// KDF parameters serialized inside `secret.asc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretKdf {
    pub name: String,
    pub version: u32,
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    pub salt: String,
}

/// Outer passphrase-protected secret key document (`46hz-seal-secret-v4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretKeyDoc {
    pub format: String,
    pub public: PublicKeyDoc,
    pub kdf: SecretKdf,
    pub cipher: String,
    pub nonce: String,
    pub ciphertext: String,
    pub integrity_sha256: String,
}

/// Inner secret material encrypted inside [`SecretKeyDoc::ciphertext`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretKeyInner {
    pub format: String,
    pub root_private_key_pem: String,
    pub encryption_private_key_pem: String,
}

/// Domain-separated integrity hash over all fields of [`SecretKeyDoc`] except
/// `integrity_sha256` itself.
pub fn compute_integrity_sha256(doc: &SecretKeyDoc) -> String {
    let mut ctx = Context::new(&SHA256);
    ctx.update(b"46hz-v4-secret-integrity\0");
    ctx.update(doc.format.as_bytes());
    ctx.update(b"\0");
    let pub_bytes = serde_json::to_vec(&doc.public).expect("PublicKeyDoc serializes");
    ctx.update(&pub_bytes);
    ctx.update(b"\0");
    ctx.update(doc.kdf.name.as_bytes());
    ctx.update(b"\0");
    ctx.update(&doc.kdf.version.to_be_bytes());
    ctx.update(&doc.kdf.memory_kib.to_be_bytes());
    ctx.update(&doc.kdf.iterations.to_be_bytes());
    ctx.update(&doc.kdf.parallelism.to_be_bytes());
    ctx.update(doc.kdf.salt.as_bytes());
    ctx.update(b"\0");
    ctx.update(doc.cipher.as_bytes());
    ctx.update(b"\0");
    ctx.update(doc.nonce.as_bytes());
    ctx.update(b"\0");
    ctx.update(doc.ciphertext.as_bytes());
    hex::encode(ctx.finish().as_ref())
}

/// Associated data authenticated by AES-256-GCM over [`SecretKeyInner`].
pub fn secret_aad(
    root_fpr: &str,
    kem_fpr: &str,
    kdf: &SecretKdf,
    cipher: &str,
    nonce: &[u8],
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(256);
    aad.extend_from_slice(SECRET_KEY_FORMAT.as_bytes());
    aad.push(0);
    aad.extend_from_slice(root_fpr.as_bytes());
    aad.push(0);
    aad.extend_from_slice(kem_fpr.as_bytes());
    aad.push(0);
    aad.extend_from_slice(kdf.name.as_bytes());
    aad.push(0);
    aad.extend_from_slice(&kdf.version.to_be_bytes());
    aad.extend_from_slice(&kdf.memory_kib.to_be_bytes());
    aad.extend_from_slice(&kdf.iterations.to_be_bytes());
    aad.extend_from_slice(&kdf.parallelism.to_be_bytes());
    aad.extend_from_slice(kdf.salt.as_bytes());
    aad.push(0);
    aad.extend_from_slice(cipher.as_bytes());
    aad.push(0);
    aad.extend_from_slice(nonce);
    aad
}

/// Derives the 32-byte AES-256-GCM key using the pinned Argon2id parameters.
pub fn derive_secret_key(
    passphrase: &Passphrase,
    salt: &[u8; ARGON2_SALT_BYTES],
) -> Result<Zeroizing<[u8; 32]>, Failure> {
    let params = Params::new(
        ARGON2_MEMORY_KIB,
        ARGON2_ITERATIONS,
        ARGON2_PARALLELISM,
        Some(32),
    )
    .map_err(|e| Failure::new(code::SELFTEST, format!("Argon2id params: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *key)
        .map_err(|e| Failure::new(code::SELFTEST, format!("Argon2id failed: {e}")))?;
    Ok(key)
}

/// A loaded, still locked `secret.asc`.
pub struct LoadedKey {
    pub doc: SecretKeyDoc,
    /// The public half, armored the way `public.asc` is.
    pub public_armored: String,
    /// The public half as the server loads it.
    pub keys: SealKeys,
    /// The 64-hex ML-KEM-1024 fingerprint(s) this key can open.
    pub key_ids: Vec<String>,
}

/// An unlocked pure PQC v4 key in memory (wiped on drop).
pub struct UnlockedKey {
    pub root_sk: SlhSigningKey<Shake256s>,
    pub kem_dk: DecapsulationKey<MlKem1024>,
    pub root_fpr: String,
    pub kem_fpr: String,
    pub kem_pkcs8_der: Zeroizing<Vec<u8>>,
}

impl LoadedKey {
    pub fn recipient(&self) -> &Recipient {
        self.keys
            .recipients()
            .next()
            .expect("SealKeys holds one key")
    }

    pub fn fingerprint(&self) -> &str {
        &self.recipient().fingerprint
    }

    /// The 64-hex SHA-256 fingerprint of the ML-KEM-1024 encryption key.
    pub fn encryption_key_id(&self) -> &str {
        &self.recipient().encryption_fingerprint
    }

    /// What `key-info` (and the other commands) report of the key.
    pub fn info_json(&self) -> Value {
        let recipient = self.recipient();
        json!({
            "fingerprint": recipient.fingerprint,
            "encryptionSubkey": recipient.encryption_fingerprint,
            "encryptionKeyId": recipient.encryption_fingerprint,
            "userIds": recipient.user_ids,
            "createdAt": rfc3339(recipient.created_at),
            "expiresAt": recipient.expires_at.map(rfc3339),
            "algorithms": {
                "primary": ROOT_ALG_DISPLAY,
                "encryption": KEM_ALG_DISPLAY,
            },
            "subkeys": [{
                "fingerprint": recipient.encryption_fingerprint,
                "keyId": recipient.encryption_fingerprint,
                "algorithm": KEM_ALG_DISPLAY,
            }],
            "protection": {
                "kdf": ARGON2_KDF_NAME,
                "version": ARGON2_VERSION,
                "memoryKib": ARGON2_MEMORY_KIB,
                "iterations": ARGON2_ITERATIONS,
                "parallelism": ARGON2_PARALLELISM,
                "cipher": ALG_CIPHER,
            },
        })
    }
}

/// Loads `secret.asc` from `path` (steps 1-4 of module docs).
pub fn load(path: &Path) -> Result<LoadedKey, Failure> {
    let bytes = files::read(path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| {
        Failure::new(
            code::KEY_DAMAGED,
            format!("{}: not a key file (not text)", path.display()),
        )
        .at(path)
    })?;
    load_text(text, path)
}

/// Loads a secret key from its armored text; `path` names it in messages.
pub fn load_text(text: &str, path: &Path) -> Result<LoadedKey, Failure> {
    let damaged = |why: String| {
        Failure::new(
            code::KEY_DAMAGED,
            format!(
                "{}: {why}; use another copy of secret.asc (the drive copy made by backup)",
                path.display()
            ),
        )
        .at(path)
    };
    let not_secret = |what: &str| {
        Failure::new(
            code::KEY_NOT_SECRET,
            format!(
                "{}: {what}, not a secret key: give the secret.asc hz-unseal generate wrote",
                path.display()
            ),
        )
        .at(path)
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if count_armor_blocks(text) > 1 {
        return Err(damaged(
            "the file holds more than one armored block".to_owned(),
        ));
    }
    match first_armor_label(text).as_deref() {
        Some(ARMOR_SECRET_KEY) => {}
        Some(ARMOR_PUBLIC_KEY | ARMOR_SIGNER_PUBLIC | "PGP PUBLIC KEY BLOCK") => {
            return Err(not_secret("a public key"));
        }
        Some("ENCRYPTED PRIVATE KEY" | "PRIVATE KEY") => {
            return Err(not_secret(
                "an OpenSSL PEM key (secret-openssl.pem, the emergency fallback copy, perhaps)",
            ));
        }
        Some(ARMOR_REVOCATION | ARMOR_DETACHED_SIG_LABEL | "PGP SIGNATURE") => {
            return Err(not_secret("a revocation or signature"));
        }
        Some(ARMOR_SEALED_RECORD | "PGP MESSAGE") => {
            return Err(not_secret("a sealed record"));
        }
        Some(ARMOR_SIGNER_SECRET) => {
            return Err(not_secret("a server signing key"));
        }
        Some("PGP PRIVATE KEY BLOCK") => {
            return Err(Failure::new(
                "KEY_CLASSICAL",
                format!(
                    "{}: an old classical or hybrid OpenPGP secret key; v4 requires a pure post-quantum ML-KEM-1024 + SLH-DSA-SHAKE-256s key made with hz-unseal generate",
                    path.display()
                ),
            )
            .at(path));
        }
        _ => {
            return Err(damaged(
                "not an armored 46Hz v4 secret key (expected -----BEGIN 46HZ SEAL SECRET KEY V4-----)"
                    .to_owned(),
            ));
        }
    }

    let bytes = decode_single_armor(text, ARMOR_SECRET_KEY).map_err(|e| damaged(e.to_string()))?;
    let doc: SecretKeyDoc = serde_json::from_slice(&bytes)
        .map_err(|e| damaged(format!("the key JSON cannot be read: {e}")))?;

    if doc.format != SECRET_KEY_FORMAT {
        return Err(damaged(format!(
            "format {:?} is not {SECRET_KEY_FORMAT}",
            doc.format
        )));
    }

    // Check integrity hash BEFORE checking KDF or passphrase so any file
    // corruption is reported as KEY_DAMAGED.
    let expected_integrity = compute_integrity_sha256(&doc);
    if !doc
        .integrity_sha256
        .eq_ignore_ascii_case(&expected_integrity)
    {
        return Err(damaged(
            "the integrity checksum does not match (the file was damaged or altered)".to_owned(),
        ));
    }

    // Check public half through the server's exact rule.
    let public_bytes = serde_json::to_vec(&doc.public)
        .map_err(|e| damaged(format!("public half serialization failed: {e}")))?;
    let public_armored = encode_armor(ARMOR_PUBLIC_KEY, &public_bytes);
    let keys = SealKeys::from_armored(&[&public_armored], SystemTime::now()).map_err(|err| {
        Failure::of(
            &err,
            format!(
                "{}: the server would refuse this key's public half: {err}",
                path.display()
            ),
        )
        .at(path)
    })?;

    // Verify pinned Argon2id + AES-256-GCM protection.
    if doc.kdf.name.eq_ignore_ascii_case("none")
        || doc.kdf.name.is_empty()
        || doc.cipher.eq_ignore_ascii_case("none")
    {
        return Err(Failure::new(
            code::KEY_UNPROTECTED,
            format!(
                "{}: the secret key is not protected by a passphrase; hz-unseal never uses an unprotected key: make the key with hz-unseal generate",
                path.display()
            ),
        )
        .at(path));
    }
    let salt_ok = decode_b64_exact::<ARGON2_SALT_BYTES>(&doc.kdf.salt, "salt").is_ok();
    let nonce_ok = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&doc.nonce, "nonce").is_ok();
    let ct_ok = decode_b64(&doc.ciphertext, "ciphertext")
        .map(|v| v.len() > 16)
        .unwrap_or(false);
    if doc.kdf.name != ARGON2_KDF_NAME
        || doc.kdf.version != ARGON2_VERSION
        || doc.kdf.memory_kib != ARGON2_MEMORY_KIB
        || doc.kdf.iterations != ARGON2_ITERATIONS
        || doc.kdf.parallelism != ARGON2_PARALLELISM
        || !salt_ok
        || doc.cipher != ALG_CIPHER
        || !nonce_ok
        || !ct_ok
    {
        return Err(damaged(format!(
            "the key is not protected the way hz-unseal v4 protects keys ({ARGON2_KDF_NAME} v{ARGON2_VERSION}, {ARGON2_MEMORY_KIB} KiB, t={ARGON2_ITERATIONS}, p={ARGON2_PARALLELISM}, {ALG_CIPHER})"
        )));
    }

    let encryption_fpr = keys
        .recipients()
        .next()
        .expect("one recipient")
        .encryption_fingerprint
        .clone();
    Ok(LoadedKey {
        doc,
        public_armored,
        keys,
        key_ids: vec![encryption_fpr],
    })
}

const ARMOR_DETACHED_SIG_LABEL: &str = hz_seal::ARMOR_DETACHED_SIG;

/// Unlocks `loaded` in memory with `passphrase`. A wrong passphrase fails
/// AES-256-GCM authentication and is reported as `BAD_PASSPHRASE`.
pub fn unlock(loaded: &LoadedKey, passphrase: &Passphrase) -> Result<UnlockedKey, Failure> {
    let salt = decode_b64_exact::<ARGON2_SALT_BYTES>(&loaded.doc.kdf.salt, "salt")
        .map_err(|e| Failure::new(code::KEY_DAMAGED, e.to_string()))?;
    let nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&loaded.doc.nonce, "nonce")
        .map_err(|e| Failure::new(code::KEY_DAMAGED, e.to_string()))?;
    let mut ct = decode_b64(&loaded.doc.ciphertext, "ciphertext")
        .map_err(|e| Failure::new(code::KEY_DAMAGED, e.to_string()))?;

    let kek = derive_secret_key(passphrase, &salt)?;
    let recipient = loaded.recipient();
    let aad = secret_aad(
        &recipient.fingerprint,
        &recipient.encryption_fingerprint,
        &loaded.doc.kdf,
        &loaded.doc.cipher,
        &nonce,
    );
    let key = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &kek[..])
            .map_err(|_| Failure::new(code::SELFTEST, "AES-256-GCM key init"))?,
    );
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(&aad),
            &mut ct,
        )
        .map_err(|_| {
            Failure::new(
                code::BAD_PASSPHRASE,
                "the passphrase does not unlock this key (wrong passphrase)",
            )
        })?;
    let plain_zero = Zeroizing::new(plain.to_vec());
    ct.zeroize();

    let inner: SecretKeyInner = serde_json::from_slice(&plain_zero).map_err(|e| {
        Failure::new(
            code::KEY_DAMAGED,
            format!("decrypted secret key JSON is invalid: {e}"),
        )
    })?;
    if inner.format != SECRET_INNER_FORMAT {
        return Err(Failure::new(
            code::KEY_DAMAGED,
            format!(
                "inner format {:?} is not {SECRET_INNER_FORMAT}",
                inner.format
            ),
        ));
    }

    let root_sk =
        SlhSigningKey::<Shake256s>::from_pkcs8_pem(&inner.root_private_key_pem).map_err(|e| {
            Failure::new(
                code::KEY_DAMAGED,
                format!("invalid SLH-DSA-SHAKE-256s private key inside secret.asc: {e}"),
            )
        })?;
    let kem_dk = DecapsulationKey::<MlKem1024>::from_pkcs8_pem(&inner.encryption_private_key_pem)
        .map_err(|e| {
        Failure::new(
            code::KEY_DAMAGED,
            format!("invalid ML-KEM-1024 private key inside secret.asc: {e}"),
        )
    })?;

    // Verify unlocked private keys match the public half in secret.asc.
    let root_der = root_sk
        .verifying_key()
        .to_public_key_der()
        .map_err(|e| Failure::new(code::KEY_DAMAGED, e.to_string()))?;
    let root_fpr = root_fingerprint(root_der.as_bytes());
    let kem_der = kem_dk
        .encapsulation_key()
        .to_public_key_der()
        .map_err(|e| Failure::new(code::KEY_DAMAGED, e.to_string()))?;
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    if root_fpr != recipient.fingerprint || kem_fpr != recipient.encryption_fingerprint {
        return Err(Failure::new(
            code::KEY_DAMAGED,
            "the decrypted private keys do not match the public keys in secret.asc",
        ));
    }
    let kem_pkcs8_der = Zeroizing::new(
        kem_dk
            .to_pkcs8_der()
            .map_err(|e| Failure::new(code::KEY_DAMAGED, e.to_string()))?
            .as_bytes()
            .to_vec(),
    );

    Ok(UnlockedKey {
        root_sk,
        kem_dk,
        root_fpr,
        kem_fpr,
        kem_pkcs8_der,
    })
}

/// `key-info <secret.asc>`: what the file holds, without its passphrase.
pub fn run_key_info(path: &Path) -> Result<crate::report::Report, Failure> {
    let loaded = load(path)?;
    let recipient = loaded.recipient();
    let transfer = files::beside(path, TRANSFER_COPY_FILE);
    let transfer_present = transfer.is_file();
    let mut lines = vec![
        format!("secret key: ok ({})", path.display()),
        format!(
            "  fingerprint:        {} ({ALG_ROOT})",
            recipient.fingerprint
        ),
        format!(
            "  encryption key:     {} ({ALG_KEM})",
            recipient.encryption_fingerprint
        ),
    ];
    for user_id in &recipient.user_ids {
        lines.push(format!("  user id:            {user_id}"));
    }
    lines.push(format!(
        "  created:            {}",
        recipient.created_at.format("%Y-%m-%d %H:%M:%S UTC")
    ));
    lines.push(match recipient.expires_at {
        Some(at) => format!("  expires:            {}", at.format("%Y-%m-%d")),
        None => "  expires:            never".to_owned(),
    });
    lines.push(format!(
        "  protection:         passphrase, {ARGON2_KDF_NAME} ({ARGON2_MEMORY_KIB} KiB, t={ARGON2_ITERATIONS}, p={ARGON2_PARALLELISM}), {ALG_CIPHER}"
    ));
    lines.push(format!(
        "  emergency copy:     {}",
        if transfer_present {
            "secret-openssl.pem is beside it"
        } else {
            "secret-openssl.pem is missing beside it (hz-unseal backup writes it anew)"
        }
    ));
    let mut json = loaded.info_json();
    json["file"] = json!(path.display().to_string());
    json["transferCopy"] = json!(if transfer_present {
        "PRESENT"
    } else {
        "MISSING"
    });
    Ok(crate::report::Report::new(lines.join("\n"), json))
}

/// `export-public <secret.asc> --out <file>`: writes the public half again.
pub fn run_export_public(path: &Path, out: &Path) -> Result<crate::report::Report, Failure> {
    let loaded = load(path)?;
    files::ensure_absent([out])?;
    let warning = files::write_private(out, loaded.public_armored.as_bytes())
        .map_err(|err| files::write_failure(out, &err))?;
    Ok(crate::report::Report::new(
        format!(
            "wrote the public half of {} to {}\n  fingerprint:        {}",
            path.display(),
            out.display(),
            loaded.fingerprint()
        ),
        json!({
            "out": out.display().to_string(),
            "fingerprint": loaded.fingerprint(),
            "encryptionSubkey": loaded.recipient().encryption_fingerprint,
        }),
    )
    .with_warnings(warning.into_iter().collect()))
}
