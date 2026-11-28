//! Reading inputs and writing outputs. Every file hz-unseal writes (key
//! files, opened records, documents) is new and private to the account that
//! runs it (`hz_platform::private_fs`, owner-only); nothing is ever
//! overwritten.
//!
//! On a FAT or exFAT drive (a USB stick) Windows keeps no permissions at all.
//! The key files are passphrase-protected, so the write goes ahead there
//! without them and the command warns once per folder; the warning says that
//! opened records and documents written there are in clear.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use hz_platform::private_fs::{self, Readers};

use crate::report::{Failure, code};

pub fn read(path: &Path) -> Result<Vec<u8>, Failure> {
    std::fs::read(path)
        .map_err(|err| Failure::new(code::IO, format!("{}: {err}", path.display())).at(path))
}

/// A text file (UTF-8, an optional byte order mark dropped).
pub fn read_text(path: &Path, not_text: &'static str) -> Result<String, Failure> {
    let bytes = read(path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    String::from_utf8(bytes.to_vec()).map_err(|_| {
        Failure::new(not_text, format!("{}: not a text file", path.display())).at(path)
    })
}

pub fn exists(path: &Path) -> Failure {
    Failure::new(
        code::EXISTS,
        format!(
            "{} already exists: hz-unseal never overwrites a file; remove it or choose another --out",
            path.display()
        ),
    )
    .at(path)
}

pub fn write_failure(path: &Path, err: &io::Error) -> Failure {
    let code = if err.kind() == ErrorKind::AlreadyExists {
        code::EXISTS
    } else {
        code::IO
    };
    Failure::new(
        code,
        format!(
            "cannot write {} (a file is never overwritten): {err}",
            path.display()
        ),
    )
    .at(path)
}

/// Fails with `EXISTS` for the first path that exists.
pub fn ensure_absent<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Result<(), Failure> {
    match paths.into_iter().find(|path| path.exists()) {
        Some(path) => Err(exists(path)),
        None => Ok(()),
    }
}

/// `dir` must be missing or an empty folder (where new key files go).
pub fn ensure_empty_or_missing(dir: &Path) -> Result<(), Failure> {
    if !dir.exists() {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(dir).map_err(|err| {
        Failure::new(
            code::IO,
            format!("{} is not a folder hz-unseal can use: {err}", dir.display()),
        )
        .at(dir)
    })?;
    if entries.next().is_some() {
        return Err(Failure::new(
            code::EXISTS,
            format!(
                "{} is not empty: new key files go into an empty or new folder",
                dir.display()
            ),
        )
        .at(dir));
    }
    Ok(())
}

/// Whether a failure to set an owner-only ACL means the volume keeps no
/// permissions at all (FAT, exFAT).
fn acl_not_supported(err: &io::Error) -> bool {
    if err.kind() == ErrorKind::Unsupported {
        return true;
    }
    // ERROR_INVALID_FUNCTION and ERROR_NOT_SUPPORTED.
    cfg!(windows) && matches!(err.raw_os_error(), Some(1 | 50))
}

fn no_permissions_warning(path: &Path) -> String {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    format!(
        "{} keeps no file permissions (FAT or exFAT): the files written there are not limited to this account; key files stay passphrase-protected, but opened records and documents are in clear: keep those on the key PC's own disk",
        dir.display()
    )
}

/// Creates `dir` and its missing parents, private to this account.
pub fn create_dir(dir: &Path) -> Result<Vec<String>, Failure> {
    let failed = |err: io::Error| {
        Failure::new(code::IO, format!("cannot create {}: {err}", dir.display())).at(dir)
    };
    match private_fs::create_private_dir_all(dir, Readers::Owner) {
        Ok(()) => Ok(Vec::new()),
        Err(err) if acl_not_supported(&err) => {
            std::fs::create_dir_all(dir).map_err(failed)?;
            Ok(vec![no_permissions_warning(&dir.join("."))])
        }
        Err(err) => Err(failed(err)),
    }
}

/// Writes a new private file (never over an existing one). Returns a warning
/// when the volume keeps no permissions.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<Option<String>> {
    match private_fs::write_new_private_file(path, bytes, Readers::Owner) {
        Ok(()) => Ok(None),
        Err(err) if acl_not_supported(&err) && !path.exists() => {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            let written = file.write_all(bytes).and_then(|()| file.sync_all());
            drop(file);
            if let Err(err) = written {
                let _ = std::fs::remove_file(path);
                return Err(err);
            }
            Ok(Some(no_permissions_warning(path)))
        }
        Err(err) => Err(err),
    }
}

/// Writes every file or none: when one cannot be written, the ones this call
/// already wrote are removed again, so a failed run never leaves part of its
/// output behind. Files that existed before are never touched.
pub fn write_all_or_none(files: &[(PathBuf, &[u8])]) -> Result<Vec<String>, Failure> {
    let mut written: Vec<&Path> = Vec::new();
    let mut warnings = Vec::new();
    for (path, bytes) in files {
        match write_private(path, bytes) {
            Ok(warning) => {
                written.push(path);
                if let Some(warning) = warning
                    && !warnings.contains(&warning)
                {
                    warnings.push(warning);
                }
            }
            Err(err) => {
                remove(written);
                return Err(write_failure(path, &err));
            }
        }
    }
    Ok(warnings)
}

/// Removes files this run wrote (never anything else).
pub fn remove<'a>(paths: impl IntoIterator<Item = &'a Path>) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

/// The file `name` in the folder that holds `file`.
pub fn beside(file: &Path, name: &str) -> PathBuf {
    match file.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(name),
        _ => PathBuf::from(name),
    }
}

/// SHA-256 of `bytes`, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_removes_what_the_run_wrote_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("001-a.opened.json");
        let second = dir.path().join("002-b.opened.json");
        let existing = dir.path().join("provision.txt");
        std::fs::write(&existing, b"from an earlier run").unwrap();
        let error = write_all_or_none(&[
            (first.clone(), &b"record a"[..]),
            (second.clone(), &b"record b"[..]),
            (existing.clone(), &b"provision"[..]),
        ])
        .unwrap_err();
        assert_eq!(error.code, "EXISTS");
        assert!(
            !first.exists() && !second.exists(),
            "the run's own files are gone"
        );
        assert_eq!(std::fs::read(&existing).unwrap(), b"from an earlier run");

        write_all_or_none(&[(first.clone(), &b"record a"[..])]).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"record a");
    }

    #[test]
    fn empty_or_missing_folders_only() {
        let dir = tempfile::tempdir().unwrap();
        ensure_empty_or_missing(&dir.path().join("new")).unwrap();
        ensure_empty_or_missing(dir.path()).unwrap();
        std::fs::write(dir.path().join("x"), b"x").unwrap();
        assert_eq!(
            ensure_empty_or_missing(dir.path()).unwrap_err().code,
            "EXISTS"
        );
        assert_eq!(
            beside(Path::new("secret.asc"), "public.asc"),
            PathBuf::from("public.asc")
        );
        assert_eq!(
            beside(Path::new("a/secret.asc"), "public.asc"),
            Path::new("a").join("public.asc")
        );
    }
}
