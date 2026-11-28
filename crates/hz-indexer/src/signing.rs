//! Ed25519 response signing (ring) and the matching client-side verifier.
//!
//! Header format, over the exact response body bytes:
//!
//! ```text
//! X-Hz-Signature: keyid=<key id>; alg=ed25519; sig=<base64url, no padding>
//! ```
//!
//! Parsing rules (mirrored by the C# client): parameters are separated by `;`,
//! surrounding whitespace is ignored, each parameter is `name=value` split at the
//! first `=`, `keyid`, `alg` and `sig` must each appear exactly once, unknown
//! parameters are ignored, `alg` must be `ed25519`, `sig` must decode
//! (base64url without padding) to 64 bytes.

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

use hz_platform::private_fs::{Readers, create_private_file};

use crate::config::is_valid_key_id;

/// Response header carrying the signature (lower-case for `http`).
pub const SIGNATURE_HEADER: &str = "x-hz-signature";
pub const ALGORITHM: &str = "ed25519";
pub const PUBLIC_KEY_LEN: usize = 32;
pub const SIGNATURE_LEN: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum SigningError {
    #[error("cannot access key file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("key file {} already exists (refusing to overwrite a signing key)", path.display())]
    AlreadyExists { path: PathBuf },
    #[error("invalid Ed25519 PKCS#8 key: {0}")]
    InvalidKey(String),
    #[error("invalid key id `{0}` (expected 1-64 characters of [A-Za-z0-9._-])")]
    InvalidKeyId(String),
    #[error("system random number generator failed")]
    Random,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("malformed signature header: {0}")]
    Malformed(&'static str),
    #[error("unsupported signature algorithm `{0}`")]
    UnsupportedAlgorithm(String),
    #[error("public key must be {PUBLIC_KEY_LEN} raw Ed25519 bytes (base64url)")]
    InvalidPublicKey,
    #[error("signature does not match the body and public key")]
    Mismatch,
}

/// The indexer's signing key.
#[derive(Debug)]
pub struct SigningKey {
    key_pair: Ed25519KeyPair,
    key_id: String,
    public_key_b64: String,
}

impl SigningKey {
    /// From PKCS#8 DER (v1 or v2). `key_id` defaults to [`derive_key_id`].
    pub fn from_pkcs8(der: &[u8], key_id: Option<&str>) -> Result<Self, SigningError> {
        let key_pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(der)
            .map_err(|err| SigningError::InvalidKey(err.to_string()))?;
        let public_key = key_pair.public_key().as_ref();
        let key_id = match key_id {
            Some(id) if is_valid_key_id(id) => id.to_owned(),
            Some(id) => return Err(SigningError::InvalidKeyId(id.to_owned())),
            None => derive_key_id(public_key),
        };
        let public_key_b64 = URL_SAFE_NO_PAD.encode(public_key);
        Ok(Self {
            key_pair,
            key_id,
            public_key_b64,
        })
    }

    /// Loads a PKCS#8 key file: DER (`.pk8`) or PEM (`-----BEGIN PRIVATE KEY-----`,
    /// e.g. `openssl genpkey -algorithm ed25519`).
    pub fn load(path: &Path, key_id: Option<&str>) -> Result<Self, SigningError> {
        let bytes = std::fs::read(path).map_err(|source| SigningError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        warn_if_world_readable(path);
        let der = decode_key_file(&bytes)?;
        Self::from_pkcs8(&der, key_id)
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Raw 32-byte Ed25519 public key.
    pub fn public_key(&self) -> &[u8] {
        self.key_pair.public_key().as_ref()
    }

    /// Public key as base64url without padding (what clients pin).
    pub fn public_key_base64url(&self) -> &str {
        &self.public_key_b64
    }

    pub fn sign(&self, body: &[u8]) -> [u8; SIGNATURE_LEN] {
        let mut out = [0u8; SIGNATURE_LEN];
        out.copy_from_slice(self.key_pair.sign(body).as_ref());
        out
    }

    /// `keyid=<id>; alg=ed25519; sig=<base64url>` over `body`.
    pub fn signature_header(&self, body: &[u8]) -> String {
        format!(
            "keyid={}; alg={ALGORITHM}; sig={}",
            self.key_id,
            URL_SAFE_NO_PAD.encode(self.sign(body))
        )
    }
}

/// `ed25519-` + first 8 bytes of SHA-256(public key), hex.
pub fn derive_key_id(public_key: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, public_key);
    let mut id = String::from("ed25519-");
    for byte in &digest.as_ref()[..8] {
        id.push_str(&format!("{byte:02x}"));
    }
    id
}

/// A fresh PKCS#8 v2 Ed25519 key (DER).
pub fn generate_pkcs8() -> Result<Vec<u8>, SigningError> {
    let rng = SystemRandom::new();
    let document = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| SigningError::Random)?;
    Ok(document.as_ref().to_vec())
}

/// Output of [`write_new_key_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedKey {
    pub public_key_base64url: String,
    pub key_id: String,
}

/// `hz-indexer keygen`: writes a new PKCS#8 DER key and returns its public key.
///
/// Never overwrites. The file is owner-only from the start: mode 0600 on Unix;
/// on Windows it is opened exclusively (no sharing) and gets a protected DACL
/// granting only the current user access before any key byte is written
/// ([`hz_platform::private_fs::create_private_file`]).
pub fn write_new_key_file(path: &Path) -> Result<GeneratedKey, SigningError> {
    let pkcs8 = generate_pkcs8()?;
    let key = SigningKey::from_pkcs8(&pkcs8, None)?;
    let io = |source| SigningError::Io {
        path: path.to_path_buf(),
        source,
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    let mut file = create_private_file(path, Readers::Owner).map_err(|source| {
        if source.kind() == std::io::ErrorKind::AlreadyExists {
            SigningError::AlreadyExists {
                path: path.to_path_buf(),
            }
        } else {
            io(source)
        }
    })?;
    let written = file.write_all(&pkcs8).and_then(|()| file.sync_all());
    if let Err(source) = written {
        drop(file);
        // Do not leave an empty or partially protected key file behind.
        let _ = std::fs::remove_file(path);
        return Err(io(source));
    }
    Ok(GeneratedKey {
        public_key_base64url: key.public_key_base64url().to_owned(),
        key_id: key.key_id().to_owned(),
    })
}

fn decode_key_file(bytes: &[u8]) -> Result<Vec<u8>, SigningError> {
    const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
    const END: &str = "-----END PRIVATE KEY-----";
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(bytes.to_vec());
    };
    if !text.trim_start().starts_with("-----BEGIN") {
        return Ok(bytes.to_vec());
    }
    let start = text.find(BEGIN).ok_or_else(|| {
        SigningError::InvalidKey("expected a PKCS#8 `PRIVATE KEY` PEM block".to_owned())
    })? + BEGIN.len();
    let end = text[start..]
        .find(END)
        .ok_or_else(|| SigningError::InvalidKey("unterminated PEM block".to_owned()))?
        + start;
    let body: String = text[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    STANDARD
        .decode(body)
        .map_err(|err| SigningError::InvalidKey(format!("invalid PEM base64: {err}")))
}

/// A warning when other accounts can read the key file: group/other mode bits
/// on Unix; an allow-read entry for Everyone, Authenticated Users, Users,
/// Guests or Anonymous (or no DACL) on Windows. `None` when it looks private.
pub fn key_file_exposure(path: &Path) -> Option<String> {
    key_file_exposure_impl(path)
}

#[cfg(unix)]
fn key_file_exposure_impl(path: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode();
    (mode & 0o077 != 0).then(|| {
        format!(
            "signing key file {} is readable by group/others (mode {:o}); run `chmod 600` on it",
            path.display(),
            mode & 0o777
        )
    })
}

#[cfg(windows)]
fn key_file_exposure_impl(path: &Path) -> Option<String> {
    match hz_platform::private_fs::broad_access(path) {
        Ok(access) if !access.read => None,
        Ok(_) => Some(format!(
            "signing key file {} is readable by Everyone/Users; restrict it to the account that runs the indexer, e.g. `icacls \"{}\" /inheritance:r /grant:r \"<account>:R\"`",
            path.display(),
            path.display()
        )),
        Err(err) => Some(format!(
            "cannot check who can read signing key file {}: {err}",
            path.display()
        )),
    }
}

#[cfg(not(any(unix, windows)))]
fn key_file_exposure_impl(_path: &Path) -> Option<String> {
    None
}

fn warn_if_world_readable(path: &Path) {
    if let Some(warning) = key_file_exposure(path) {
        tracing::warn!("{warning}");
    }
}

/// The git work tree (a directory holding `.git`) that contains `path`, if
/// any: keys written there are one `git add -A` away from being committed.
pub fn enclosing_git_work_tree(path: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    absolute
        .ancestors()
        .skip(1)
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Parsed `X-Hz-Signature` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHeader {
    pub key_id: String,
    pub signature: [u8; SIGNATURE_LEN],
}

/// Parses `keyid=..; alg=ed25519; sig=..` (see the module docs for the rules).
pub fn parse_signature_header(value: &str) -> Result<SignatureHeader, SignatureError> {
    let mut key_id = None;
    let mut alg = None;
    let mut sig = None;
    for part in value.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, val) = part
            .split_once('=')
            .ok_or(SignatureError::Malformed("parameter without `=`"))?;
        let slot = match name.trim() {
            "keyid" => &mut key_id,
            "alg" => &mut alg,
            "sig" => &mut sig,
            _ => continue,
        };
        if slot.replace(val.trim()).is_some() {
            return Err(SignatureError::Malformed("duplicate parameter"));
        }
    }
    let key_id = key_id.ok_or(SignatureError::Malformed("missing keyid"))?;
    if !is_valid_key_id(key_id) {
        return Err(SignatureError::Malformed("invalid keyid"));
    }
    let alg = alg.ok_or(SignatureError::Malformed("missing alg"))?;
    if alg != ALGORITHM {
        return Err(SignatureError::UnsupportedAlgorithm(alg.to_owned()));
    }
    let sig = sig.ok_or(SignatureError::Malformed("missing sig"))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(sig)
        .map_err(|_| SignatureError::Malformed("sig is not base64url without padding"))?;
    let signature: [u8; SIGNATURE_LEN] = bytes
        .try_into()
        .map_err(|_| SignatureError::Malformed("sig is not 64 bytes"))?;
    Ok(SignatureHeader {
        key_id: key_id.to_owned(),
        signature,
    })
}

/// Decodes a pinned base64url (no padding) Ed25519 public key.
pub fn decode_public_key(base64url: &str) -> Result<[u8; PUBLIC_KEY_LEN], SignatureError> {
    URL_SAFE_NO_PAD
        .decode(base64url.trim())
        .ok()
        .and_then(|bytes| <[u8; PUBLIC_KEY_LEN]>::try_from(bytes).ok())
        .ok_or(SignatureError::InvalidPublicKey)
}

/// Verifies `header` over the exact `body` bytes with a raw 32-byte Ed25519
/// public key. Returns the header's key id (callers that pin several keys pick
/// the key by id first).
pub fn verify_signature(
    public_key: &[u8],
    body: &[u8],
    header: &str,
) -> Result<String, SignatureError> {
    if public_key.len() != PUBLIC_KEY_LEN {
        return Err(SignatureError::InvalidPublicKey);
    }
    let parsed = parse_signature_header(header)?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(body, &parsed.signature)
        .map_err(|_| SignatureError::Mismatch)?;
    Ok(parsed.key_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: Option<&str>) -> SigningKey {
        SigningKey::from_pkcs8(&generate_pkcs8().unwrap(), id).unwrap()
    }

    #[test]
    fn sign_and_verify_round_trip() {
        let key = key(Some("kr-2026"));
        let body = br#"{"servers":[]}"#;
        let header = key.signature_header(body);
        assert!(header.starts_with("keyid=kr-2026; alg=ed25519; sig="));
        assert_eq!(
            verify_signature(key.public_key(), body, &header).unwrap(),
            "kr-2026"
        );
        let pinned = decode_public_key(key.public_key_base64url()).unwrap();
        assert_eq!(pinned.as_slice(), key.public_key());
        assert_eq!(key.public_key_base64url().len(), 43);
        assert!(verify_signature(&pinned, body, &header).is_ok());
    }

    #[test]
    fn tampered_body_is_rejected() {
        let key = key(None);
        let body = br#"{"servers":[{"id":"kr-1","url":"https://kr.example.com"}]}"#;
        let header = key.signature_header(body);
        let tampered = br#"{"servers":[{"id":"kr-1","url":"https://evil.example.com"}]}"#;
        assert_eq!(
            verify_signature(key.public_key(), tampered, &header),
            Err(SignatureError::Mismatch)
        );
        let mut flipped = body.to_vec();
        flipped[3] ^= 0x01;
        assert_eq!(
            verify_signature(key.public_key(), &flipped, &header),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify_signature(key.public_key(), b"", &header),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn wrong_key_is_rejected() {
        let signer = key(None);
        let other = key(None);
        let body = b"{}";
        let header = signer.signature_header(body);
        assert_eq!(
            verify_signature(other.public_key(), body, &header),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify_signature(&[0u8; 31], body, &header),
            Err(SignatureError::InvalidPublicKey)
        );
        assert_eq!(
            decode_public_key("not-a-key"),
            Err(SignatureError::InvalidPublicKey)
        );
    }

    #[test]
    fn tampered_signature_is_rejected() {
        let key = key(Some("k1"));
        let body = b"{}";
        let sig = URL_SAFE_NO_PAD.encode({
            let mut s = key.sign(body);
            s[0] ^= 0x80;
            s
        });
        assert_eq!(
            verify_signature(
                key.public_key(),
                body,
                &format!("keyid=k1; alg=ed25519; sig={sig}")
            ),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn header_parsing_rules() {
        let key = key(Some("k1"));
        let body = b"{}";
        let sig = URL_SAFE_NO_PAD.encode(key.sign(body));
        // Order, whitespace and unknown parameters do not matter.
        for header in [
            format!("sig={sig};alg=ed25519;keyid=k1"),
            format!("  keyid=k1 ;  alg=ed25519 ; sig={sig} ; v=2 ;"),
        ] {
            assert_eq!(
                verify_signature(key.public_key(), body, &header).unwrap(),
                "k1"
            );
        }
        let cases = [
            (format!("alg=ed25519; sig={sig}"), "missing keyid"),
            (format!("keyid=k1; sig={sig}"), "missing alg"),
            ("keyid=k1; alg=ed25519".to_owned(), "missing sig"),
            (format!("keyid=k1; keyid=k2; alg=ed25519; sig={sig}"), "dup"),
            (
                format!("keyid=k1; alg=ed25519; sig={sig}; sig={sig}"),
                "dup",
            ),
            (format!("keyid=k 1; alg=ed25519; sig={sig}"), "bad keyid"),
            (format!("keyid=k1; alg=ed25519; sig={sig}="), "padding"),
            (
                format!("keyid=k1; alg=ed25519; sig={}", &sig[..40]),
                "short",
            ),
            ("keyid=k1; alg=ed25519; sig=@@@".to_owned(), "not base64"),
            (format!("keyid=k1; alg=ed25519; {sig}"), "no ="),
            (String::new(), "empty"),
        ];
        for (header, label) in cases {
            assert!(
                matches!(
                    parse_signature_header(&header),
                    Err(SignatureError::Malformed(_))
                ),
                "{label}: {header}"
            );
        }
        assert_eq!(
            parse_signature_header(&format!("keyid=k1; alg=ED25519; sig={sig}")),
            Err(SignatureError::UnsupportedAlgorithm("ED25519".to_owned()))
        );
        assert_eq!(
            parse_signature_header(&format!("keyid=k1; alg=rsa; sig={sig}")),
            Err(SignatureError::UnsupportedAlgorithm("rsa".to_owned()))
        );
    }

    #[test]
    fn key_ids() {
        let derived = key(None);
        assert!(derived.key_id().starts_with("ed25519-"));
        assert_eq!(derived.key_id().len(), "ed25519-".len() + 16);
        assert_eq!(derived.key_id(), derive_key_id(derived.public_key()));
        assert!(is_valid_key_id(derived.key_id()));
        assert!(matches!(
            SigningKey::from_pkcs8(&generate_pkcs8().unwrap(), Some("bad id")),
            Err(SigningError::InvalidKeyId(_))
        ));
        assert!(matches!(
            SigningKey::from_pkcs8(b"not a key", None),
            Err(SigningError::InvalidKey(_))
        ));
    }

    #[test]
    fn keygen_writes_a_loadable_key_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys").join("indexer.pk8");
        let generated = write_new_key_file(&path).unwrap();
        assert_eq!(generated.public_key_base64url.len(), 43);
        let loaded = SigningKey::load(&path, None).unwrap();
        assert_eq!(
            loaded.public_key_base64url(),
            generated.public_key_base64url
        );
        assert_eq!(loaded.key_id(), generated.key_id);
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            write_new_key_file(&path),
            Err(SigningError::AlreadyExists { .. })
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(key_file_exposure(&path), None, "owner-only on every OS");
    }

    /// Regression: on Windows the key used to inherit the directory's ACL and
    /// a broadly readable key was never reported.
    #[cfg(windows)]
    #[test]
    fn windows_keys_are_owner_only_and_exposed_keys_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("indexer.pk8");
        write_new_key_file(&path).unwrap();
        let readable = |p: &Path| hz_platform::private_fs::broad_access(p).unwrap().read;
        assert!(!readable(&path));

        // A key copied into a world-readable place (here: Everyone granted read).
        let granted = std::process::Command::new("icacls")
            .arg(&path)
            .args(["/grant", "*S-1-1-0:R"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        assert!(readable(&path));
        let warning = key_file_exposure(&path).unwrap();
        assert!(warning.contains("Everyone/Users"), "{warning}");
        assert!(warning.contains("icacls"), "{warning}");
        // Still loadable: it is a warning, not an error.
        assert!(SigningKey::load(&path, None).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn unix_group_readable_keys_are_reported() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("indexer.pk8");
        write_new_key_file(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let warning = key_file_exposure(&path).unwrap();
        assert!(warning.contains("chmod 600"), "{warning}");
        assert!(SigningKey::load(&path, None).is_ok());
    }

    #[test]
    fn keys_inside_a_git_work_tree_are_detected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("checkout");
        std::fs::create_dir_all(root.join("keys")).unwrap();
        let key = root.join("keys").join("indexer.pk8");
        assert_ne!(
            enclosing_git_work_tree(&key).as_deref(),
            Some(root.as_path())
        );
        std::fs::create_dir(root.join(".git")).unwrap();
        assert_eq!(
            enclosing_git_work_tree(&key),
            Some(std::path::absolute(&root).unwrap())
        );
        // A `.git` file (worktrees, submodules) counts too.
        let worktree = dir.path().join("worktree");
        std::fs::create_dir(&worktree).unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: elsewhere\n").unwrap();
        assert_eq!(
            enclosing_git_work_tree(&worktree.join("indexer.pk8")),
            Some(std::path::absolute(&worktree).unwrap())
        );
    }

    #[test]
    fn pem_keys_are_accepted() {
        let der = generate_pkcs8().unwrap();
        let wrapped: Vec<String> = STANDARD
            .encode(&der)
            .as_bytes()
            .chunks(64)
            .map(|line| String::from_utf8(line.to_vec()).unwrap())
            .collect();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            wrapped.join("\n")
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("indexer.pem");
        std::fs::write(&path, pem).unwrap();
        let from_pem = SigningKey::load(&path, Some("pem")).unwrap();
        let from_der = SigningKey::from_pkcs8(&der, Some("pem")).unwrap();
        assert_eq!(from_pem.public_key(), from_der.public_key());

        std::fs::write(
            &path,
            "-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----\n",
        )
        .unwrap();
        assert!(matches!(
            SigningKey::load(&path, None),
            Err(SigningError::InvalidKey(_))
        ));
        assert!(matches!(
            SigningKey::load(&dir.path().join("missing.pk8"), None),
            Err(SigningError::Io { .. })
        ));
    }
}
