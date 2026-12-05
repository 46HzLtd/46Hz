//! Server-side secrets: decoding, the migration-code pepper (with the
//! development pepper file) and AES-256-GCM encryption of the AI API key at
//! rest (`enc:v1:<base64(nonce || ciphertext || tag)>`, contract §9).

use std::fmt;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use hz_core::crypto::MigrationCodeHasher;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroize;

use crate::config::{MIN_SECRET_LEN, ServerConfig};

/// File name of the generated development pepper (next to the embedded DB).
pub const DEV_PEPPER_FILE: &str = ".migration-code-pepper";
/// Directory used for the development pepper when the engine is Postgres.
pub const DEFAULT_DATA_DIR: &str = "./data";

fn decode_any_base64(raw: &str) -> Option<Vec<u8>> {
    let raw = raw.trim();
    [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD]
        .iter()
        .find_map(|engine| engine.decode(raw).ok())
}

/// Secrets may be given raw or base64 (`base64:` prefix forces decoding).
/// A value that decodes to at least 32 bytes is used decoded, anything else
/// as its raw UTF-8 bytes.
pub fn decode_secret(raw: &str) -> Vec<u8> {
    if let Some(encoded) = raw.strip_prefix("base64:") {
        return decode_any_base64(encoded).unwrap_or_else(|| raw.as_bytes().to_vec());
    }
    match decode_any_base64(raw) {
        Some(bytes) if bytes.len() >= MIN_SECRET_LEN => bytes,
        _ => raw.as_bytes().to_vec(),
    }
}

/// A base64 (standard or URL-safe, padded or not) 32-byte key.
pub fn decode_key32(raw: &str) -> Option<Vec<u8>> {
    decode_any_base64(raw.strip_prefix("base64:").unwrap_or(raw)).filter(|k| k.len() == 32)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    SystemRandom::new()
        .fill(&mut buf)
        .expect("system RNG unavailable");
    buf
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("HZ_MIGRATION_CODE_PEPPER is required in production")]
    PepperRequired,
    #[error("the migration-code pepper is shorter than 32 bytes")]
    PepperTooShort,
    #[error("cannot use the development pepper file {path}: {source}")]
    PepperFile {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Where the migration-code pepper came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PepperSource {
    Env,
    /// Development only; `created` when this start generated the file.
    DevFile {
        path: PathBuf,
        created: bool,
    },
}

/// Directory that holds the development pepper: the embedded database's
/// directory, or [`DEFAULT_DATA_DIR`] for Postgres.
pub fn dev_pepper_path(config: &ServerConfig) -> PathBuf {
    let dir = match &config.storage {
        hz_storage::StorageConfig::Embedded { path } => path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
        hz_storage::StorageConfig::Postgres { .. } => PathBuf::from(DEFAULT_DATA_DIR),
    };
    dir.join(DEV_PEPPER_FILE)
}

/// The keyed migration-code hasher. Production uses `HZ_MIGRATION_CODE_PEPPER`;
/// development without it reads (or creates, owner-only) the pepper file.
pub fn resolve_code_hasher(
    config: &ServerConfig,
) -> Result<(MigrationCodeHasher, PepperSource), SecretError> {
    if let Some(pepper) = &config.migration_code_pepper {
        let hasher =
            MigrationCodeHasher::new(pepper.expose()).map_err(|_| SecretError::PepperTooShort)?;
        return Ok((hasher, PepperSource::Env));
    }
    if config.env.is_production() {
        return Err(SecretError::PepperRequired);
    }
    let path = dev_pepper_path(config);
    let (pepper, created) =
        load_or_create_pepper(&path).map_err(|source| SecretError::PepperFile {
            path: path.clone(),
            source,
        })?;
    let hasher = MigrationCodeHasher::new(&pepper).map_err(|_| SecretError::PepperTooShort)?;
    Ok((hasher, PepperSource::DevFile { path, created }))
}

fn load_or_create_pepper(path: &Path) -> std::io::Result<(Vec<u8>, bool)> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let bytes = decode_any_base64(&text).unwrap_or_else(|| text.trim().as_bytes().to_vec());
            if bytes.len() < MIN_SECRET_LEN {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "pepper file holds fewer than 32 bytes",
                ));
            }
            Ok((bytes, false))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            let pepper = random_bytes::<32>();
            write_owner_only(path, &(STANDARD.encode(pepper) + "\n"))?;
            Ok((pepper.to_vec(), true))
        }
        Err(e) => Err(e),
    }
}

/// A new file only the server's account can open (mode `0600` on unix, a
/// protected owner-only DACL on Windows).
fn write_owner_only(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = hz_platform::private_fs::create_private_file(
        path,
        hz_platform::private_fs::Readers::Owner,
    )?;
    file.write_all(text.as_bytes())
}

/// Additional authenticated data binding ciphertexts to their purpose.
const SETTINGS_AAD: &[u8] = b"46hz:settings:aiApiKey:v1";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CipherError {
    #[error("value is not an enc:v1 ciphertext")]
    NotEncrypted,
    #[error("ciphertext is malformed")]
    Malformed,
    #[error("ciphertext failed authentication (wrong key or tampered)")]
    Authentication,
}

/// AES-256-GCM for secrets stored in the settings JSON.
pub struct SettingsCipher {
    key: LessSafeKey,
}

impl SettingsCipher {
    pub const PREFIX: &'static str = "enc:v1:";

    /// `None` unless `key` is exactly 32 bytes.
    pub fn new(key: &[u8]) -> Option<Self> {
        let unbound = UnboundKey::new(&AES_256_GCM, key).ok()?;
        Some(Self {
            key: LessSafeKey::new(unbound),
        })
    }

    pub fn from_config(config: &ServerConfig) -> Option<Self> {
        config
            .settings_encryption_key
            .as_ref()
            .and_then(|k| Self::new(k.expose()))
    }

    pub fn is_encrypted(value: &str) -> bool {
        value.starts_with(Self::PREFIX)
    }

    /// Fresh random nonce per call.
    pub fn encrypt(&self, plaintext: &str) -> String {
        let nonce_bytes = random_bytes::<NONCE_LEN>();
        let mut in_out = plaintext.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(SETTINGS_AAD),
                &mut in_out,
            )
            .expect("AES-GCM sealing of an in-memory buffer cannot fail");
        let mut blob = Vec::with_capacity(NONCE_LEN + in_out.len());
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&in_out);
        format!("{}{}", Self::PREFIX, STANDARD.encode(blob))
    }

    pub fn decrypt(&self, value: &str) -> Result<String, CipherError> {
        let encoded = value
            .strip_prefix(Self::PREFIX)
            .ok_or(CipherError::NotEncrypted)?;
        let mut blob = STANDARD
            .decode(encoded)
            .map_err(|_| CipherError::Malformed)?;
        if blob.len() < NONCE_LEN + AES_256_GCM.tag_len() {
            return Err(CipherError::Malformed);
        }
        let mut sealed = blob.split_off(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&blob).map_err(|_| CipherError::Malformed)?;
        let plaintext = self
            .key
            .open_in_place(nonce, Aad::from(SETTINGS_AAD), &mut sealed)
            .map_err(|_| CipherError::Authentication)?;
        String::from_utf8(plaintext.to_vec()).map_err(|_| CipherError::Malformed)
    }
}

impl fmt::Debug for SettingsCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SettingsCipher(<redacted>)")
    }
}

/// AES-256-GCM cipher for `pending_text` columns (`enc:pending:v1:<base64>`)
/// while the Stage 1 local PII model is temporarily unavailable.
///
/// Each ciphertext binds its row kind and record id via AAD
/// (`46hz:pending_text:v1:<kind>:<id>`) so a blob cannot be swapped across rows.
pub struct PendingTextCipher {
    key: LessSafeKey,
}

impl PendingTextCipher {
    pub const PREFIX: &'static str = "enc:pending:v1:";

    /// `None` unless `key` is exactly 32 bytes.
    pub fn new(key: &[u8]) -> Option<Self> {
        let unbound = UnboundKey::new(&AES_256_GCM, key).ok()?;
        Some(Self {
            key: LessSafeKey::new(unbound),
        })
    }

    /// Random in-memory key (development fallback or tests without
    /// `HZ_PENDING_TEXT_KEY`).
    pub fn ephemeral() -> Self {
        let mut key = random_bytes::<32>();
        let cipher = Self::new(&key).expect("32-byte key is valid");
        key.zeroize();
        cipher
    }

    pub fn from_config(config: &ServerConfig) -> Option<Self> {
        config
            .pending_text_key
            .as_ref()
            .and_then(|k| Self::new(k.expose()))
    }

    pub fn is_encrypted(value: &str) -> bool {
        value.starts_with(Self::PREFIX)
    }

    fn aad(kind: &str, id: &str) -> Vec<u8> {
        format!("46hz:pending_text:v1:{kind}:{id}").into_bytes()
    }

    /// Encrypts `plaintext` with a fresh 96-bit nonce and AAD bound to
    /// `(kind, id)`.
    pub fn encrypt(&self, kind: &str, id: &str, plaintext: &str) -> String {
        let nonce_bytes = random_bytes::<NONCE_LEN>();
        let aad = Self::aad(kind, id);
        let mut in_out = plaintext.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(aad.as_slice()),
                &mut in_out,
            )
            .expect("AES-GCM sealing of an in-memory buffer cannot fail");
        let mut blob = Vec::with_capacity(NONCE_LEN + in_out.len());
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&in_out);
        format!("{}{}", Self::PREFIX, STANDARD.encode(blob))
    }

    /// Decrypts a ciphertext bound to `(kind, id)` and wipes the scratch buffer.
    pub fn decrypt(&self, kind: &str, id: &str, value: &str) -> Result<String, CipherError> {
        let encoded = value
            .strip_prefix(Self::PREFIX)
            .ok_or(CipherError::NotEncrypted)?;
        let mut blob = STANDARD
            .decode(encoded)
            .map_err(|_| CipherError::Malformed)?;
        if blob.len() < NONCE_LEN + AES_256_GCM.tag_len() {
            blob.zeroize();
            return Err(CipherError::Malformed);
        }
        let mut sealed = blob.split_off(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&blob).map_err(|_| CipherError::Malformed)?;
        let aad = Self::aad(kind, id);
        let result = match self
            .key
            .open_in_place(nonce, Aad::from(aad.as_slice()), &mut sealed)
        {
            Ok(plaintext) => {
                String::from_utf8(plaintext.to_vec()).map_err(|_| CipherError::Malformed)
            }
            Err(_) => Err(CipherError::Authentication),
        };
        sealed.zeroize();
        blob.zeroize();
        result
    }
}

impl fmt::Debug for PendingTextCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PendingTextCipher(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HzEnv;
    use hz_storage::StorageConfig;

    #[test]
    fn secrets_decode_raw_or_base64() {
        let b64 = STANDARD.encode([7u8; 32]);
        assert_eq!(decode_secret(&b64), vec![7u8; 32]);
        assert_eq!(decode_secret(&format!("base64:{b64}")), vec![7u8; 32]);
        let raw = "a-raw-passphrase-that-is-long-enough!";
        assert_eq!(decode_secret(raw), raw.as_bytes());
        // Short base64-looking values stay raw.
        assert_eq!(decode_secret("abcd"), b"abcd");
        assert_eq!(
            decode_key32(&URL_SAFE_NO_PAD.encode([1u8; 32])),
            Some(vec![1u8; 32])
        );
        assert_eq!(decode_key32(&STANDARD.encode([1u8; 31])), None);
        assert_eq!(decode_key32("not base64!"), None);
    }

    #[test]
    fn cipher_round_trips_and_detects_tampering() {
        let cipher = SettingsCipher::new(&[9u8; 32]).unwrap();
        let sealed = cipher.encrypt("AQ.secret-provider-key");
        assert!(SettingsCipher::is_encrypted(&sealed));
        assert!(!sealed.contains("secret-provider-key"));
        assert_ne!(
            sealed,
            cipher.encrypt("AQ.secret-provider-key"),
            "fresh nonce"
        );
        assert_eq!(cipher.decrypt(&sealed).unwrap(), "AQ.secret-provider-key");
        assert_eq!(cipher.decrypt(&cipher.encrypt("")).unwrap(), "");

        let other = SettingsCipher::new(&[8u8; 32]).unwrap();
        assert_eq!(other.decrypt(&sealed), Err(CipherError::Authentication));
        let mut tampered = sealed.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == 'A' { 'B' } else { 'A' });
        assert!(cipher.decrypt(&tampered).is_err());
        assert_eq!(cipher.decrypt("plaintext"), Err(CipherError::NotEncrypted));
        assert_eq!(cipher.decrypt("enc:v1:AAAA"), Err(CipherError::Malformed));
        assert!(SettingsCipher::new(&[0u8; 16]).is_none());
        assert_eq!(format!("{cipher:?}"), "SettingsCipher(<redacted>)");
    }

    #[test]
    fn pending_text_cipher_binds_kind_and_id_and_rejects_wrong_key() {
        let cipher = PendingTextCipher::new(&[5u8; 32]).unwrap();
        let sealed = cipher.encrypt("letter", "let_123", r#"{"rawText":"민수"}"#);
        assert!(PendingTextCipher::is_encrypted(&sealed));
        assert!(!sealed.contains("민수"));
        assert!(!sealed.contains("rawText"));
        assert_eq!(
            cipher.decrypt("letter", "let_123", &sealed).unwrap(),
            r#"{"rawText":"민수"}"#
        );
        assert_eq!(
            cipher.decrypt("reply", "let_123", &sealed),
            Err(CipherError::Authentication)
        );
        assert_eq!(
            cipher.decrypt("letter", "let_999", &sealed),
            Err(CipherError::Authentication)
        );
        let other = PendingTextCipher::new(&[6u8; 32]).unwrap();
        assert_eq!(
            other.decrypt("letter", "let_123", &sealed),
            Err(CipherError::Authentication)
        );
        assert_eq!(
            cipher.decrypt("letter", "let_123", "plaintext"),
            Err(CipherError::NotEncrypted)
        );
        assert_eq!(
            cipher.decrypt("letter", "let_123", "enc:pending:v1:AAAA"),
            Err(CipherError::Malformed)
        );
        assert_eq!(format!("{cipher:?}"), "PendingTextCipher(<redacted>)");
    }

    #[test]
    fn development_pepper_file_is_created_once_and_reused() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut config = ServerConfig::for_tests(StorageConfig::embedded(
            dir.path().join("data").join("46hz.db"),
        ));
        config.migration_code_pepper = None;
        let (first, source) = resolve_code_hasher(&config).unwrap();
        let path = dir.path().join("data").join(DEV_PEPPER_FILE);
        assert_eq!(
            source,
            PepperSource::DevFile {
                path: path.clone(),
                created: true
            }
        );
        assert!(path.exists());
        let (second, source) = resolve_code_hasher(&config).unwrap();
        assert!(matches!(
            source,
            PepperSource::DevFile { created: false, .. }
        ));
        assert_eq!(first.hash("46HZ-AAAA-BBBB"), second.hash("46HZ-AAAA-BBBB"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "pepper file is owner-only");
        }
        assert!(
            !hz_platform::private_fs::broad_access(&path).unwrap().read,
            "pepper file is private on every OS"
        );

        config.env = HzEnv::Production;
        assert!(matches!(
            resolve_code_hasher(&config),
            Err(SecretError::PepperRequired)
        ));
        config.migration_code_pepper = Some(crate::config::Secret::new(vec![3u8; 32]));
        assert!(matches!(
            resolve_code_hasher(&config).unwrap().1,
            PepperSource::Env
        ));
    }
}
