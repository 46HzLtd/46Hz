//! Directories and files only their owner can open.
//!
//! Unix: new directories get mode `0700`, new files `0600`.
//!
//! Windows: new directories and files get a *protected* DACL (nothing is
//! inherited from the parent) that grants full control to the creating
//! account and, with [`Readers::OwnerAndAdministrators`], to SYSTEM and the
//! Administrators group — the closest match to Unix, where root can read a
//! `0600` file. Directory entries are inheritable, so files that other
//! programs create inside (SQLite's `-wal` / `-shm`) are private too.
//! Without this a new file inherits the parent's ACL, and a folder created
//! under `C:\` lets every authenticated user read and modify its contents.
//!
//! Existing paths keep their permissions; [`broad_access`] reports the ones
//! that Everyone, Authenticated Users, Users, Guests or Anonymous (Unix:
//! group or others) can read or write, so callers can warn about them.

use std::fs::File;
use std::io;
use std::path::Path;

#[cfg(windows)]
pub mod windows;

/// Who may open a private path besides nobody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readers {
    /// Only the creating account (signing keys, peppers).
    Owner,
    /// The creating account and, on Windows, SYSTEM and Administrators, so
    /// an administrator can still back up and restore the data. On Unix this
    /// is the same as [`Readers::Owner`] (root is not limited by modes).
    OwnerAndAdministrators,
}

/// Which broad groups can access a path (see the module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BroadAccess {
    pub read: bool,
    pub write: bool,
}

/// Creates `dir` and its missing parents. Every directory created here is
/// private to `readers`; existing directories are left untouched.
pub fn create_private_dir_all(dir: &Path, readers: Readers) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut current = Some(dir);
    while let Some(path) = current {
        if path.as_os_str().is_empty() || path.is_dir() {
            break;
        }
        missing.push(path);
        current = path.parent();
    }
    for path in missing.into_iter().rev() {
        match create_private_dir(path, readers) {
            Ok(()) => {}
            // Created concurrently: an existing directory is left as it is.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Creates a new file (failing with [`io::ErrorKind::AlreadyExists`] when
/// the path exists) that only `readers` can open, and returns it open for
/// writing. On Windows nobody else can open it before its DACL is set.
pub fn create_private_file(path: &Path, readers: Readers) -> io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _ = readers;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    }
    #[cfg(windows)]
    {
        windows::create_private_file(path, readers)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = readers;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

/// Writes `bytes` to a new private file (see [`create_private_file`]) and
/// flushes it to disk. An existing path is never overwritten
/// ([`io::ErrorKind::AlreadyExists`]); a file this call created is removed
/// again when writing fails, so no partial file is left behind.
pub fn write_new_private_file(path: &Path, bytes: &[u8], readers: Readers) -> io::Result<()> {
    use std::io::Write;
    let mut file = create_private_file(path, readers)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Replaces the contents of `path` atomically, keeping who may open it.
///
/// The new contents are written to a private temporary file next to `path`
/// (so they are never readable by anyone else, not even for a moment), then
/// swapped in: on Windows with `ReplaceFileW`, which gives the new file the
/// old one's DACL, owner and attributes (a service environment file keeps
/// its Administrators / SYSTEM / service grants); on Unix the temporary file
/// takes the old file's mode and is renamed over it. A missing `path` is
/// created as a new private file instead ([`write_new_private_file`]). A
/// failure leaves the old contents in place and no temporary file behind.
pub fn replace_file_contents(path: &Path, bytes: &[u8], readers: Readers) -> io::Result<()> {
    use std::io::Write;
    if !path.exists() {
        return write_new_private_file(path, bytes, readers);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let temp = parent.join(format!(".{name}.{}.{stamp}.tmp", std::process::id()));
    let mut file = create_private_file(&temp, readers)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let swapped = written.and_then(|()| swap_in(path, &temp));
    if swapped.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    swapped
}

/// Moves `temp` over `path`, keeping `path`'s permissions.
fn swap_in(path: &Path, temp: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        windows::replace_file(path, temp)
    }
    #[cfg(unix)]
    {
        let permissions = std::fs::metadata(path)?.permissions();
        std::fs::set_permissions(temp, permissions)?;
        std::fs::rename(temp, path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::rename(temp, path)
    }
}

/// Whether broad groups can read or write `path` (see the module docs).
pub fn broad_access(path: &Path) -> io::Result<BroadAccess> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode();
        Ok(BroadAccess {
            read: mode & 0o044 != 0,
            write: mode & 0o022 != 0,
        })
    }
    #[cfg(windows)]
    {
        windows::broad_access(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = std::fs::metadata(path)?;
        Ok(BroadAccess::default())
    }
}

fn create_private_dir(path: &Path, readers: Readers) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = readers;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(windows)]
    {
        windows::create_private_dir(path, readers)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = readers;
        std::fs::create_dir(path)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn new_directories_and_files_are_private() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("nested").join("data");
        create_private_dir_all(&data, Readers::OwnerAndAdministrators).unwrap();
        for dir in [root.path().join("nested"), data.clone()] {
            assert!(dir.is_dir());
            assert_eq!(
                broad_access(&dir).unwrap(),
                BroadAccess::default(),
                "{dir:?}"
            );
        }
        // Existing directories are accepted as they are.
        create_private_dir_all(&data, Readers::OwnerAndAdministrators).unwrap();

        let path = data.join("secret");
        let mut file = create_private_file(&path, Readers::Owner).unwrap();
        file.write_all(b"pepper").unwrap();
        drop(file);
        assert_eq!(std::fs::read(&path).unwrap(), b"pepper");
        assert_eq!(broad_access(&path).unwrap(), BroadAccess::default());
        let again = create_private_file(&path, Readers::Owner).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"pepper", "never truncated");

        // A file created by another program inside a private directory. On Windows it inherits the directory's
        // protected DACL. On Unix its own mode follows that program's umask, and the directory (0700, checked above)
        // is what keeps everyone else out.
        let inherited = data.join("db-wal");
        std::fs::write(&inherited, b"x").unwrap();
        #[cfg(windows)]
        assert_eq!(broad_access(&inherited).unwrap(), BroadAccess::default());
    }

    #[test]
    fn new_private_files_are_written_once() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("backup.db.sha256");
        write_new_private_file(&path, b"ab  backup.db\n", Readers::OwnerAndAdministrators).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"ab  backup.db\n");
        assert_eq!(broad_access(&path).unwrap(), BroadAccess::default());
        let again =
            write_new_private_file(&path, b"other", Readers::OwnerAndAdministrators).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"ab  backup.db\n",
            "never overwritten, and not removed by the refused call"
        );
        // A missing parent fails without leaving anything behind.
        let orphan = root.path().join("missing").join("f");
        assert!(write_new_private_file(&orphan, b"x", Readers::Owner).is_err());
        assert!(!orphan.exists());
    }

    #[test]
    fn replaced_contents_keep_the_file_private() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("hz-server.env");
        // Missing: created private.
        replace_file_contents(&path, b"A=1\n", Readers::OwnerAndAdministrators).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"A=1\n");
        assert_eq!(broad_access(&path).unwrap(), BroadAccess::default());
        // Existing: swapped in, still private, no temporary file left.
        replace_file_contents(&path, b"A=2\n", Readers::OwnerAndAdministrators).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"A=2\n");
        assert_eq!(broad_access(&path).unwrap(), BroadAccess::default());
        let names: Vec<String> = std::fs::read_dir(root.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["hz-server.env"]);
    }

    /// A file other users may read keeps exactly that after a replace (the
    /// grants of a service environment file must survive an edit).
    #[cfg(windows)]
    #[test]
    fn windows_replace_keeps_the_existing_dacl() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("f");
        create_private_file(&path, Readers::Owner).unwrap();
        let out = std::process::Command::new("icacls")
            .arg(&path)
            .args(["/grant", "*S-1-1-0:R"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        replace_file_contents(&path, b"new", Readers::Owner).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(
            broad_access(&path).unwrap().read,
            "the Everyone entry stayed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_replace_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("f");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        replace_file_contents(&path, b"new", Readers::Owner).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_modes() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("a").join("b");
        create_private_dir_all(&dir, Readers::Owner).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root.path().join("a")), 0o700);
        assert_eq!(mode(&dir), 0o700);
        let file = dir.join("f");
        create_private_file(&file, Readers::Owner).unwrap();
        assert_eq!(mode(&file), 0o600);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(
            broad_access(&file).unwrap(),
            BroadAccess {
                read: true,
                write: false
            }
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_broad_grants_are_reported() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("f");
        create_private_file(&path, Readers::Owner).unwrap();
        let icacls = |grant: &str| {
            let out = std::process::Command::new("icacls")
                .arg(&path)
                .args(["/grant", grant])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        // Everyone: read.
        icacls("*S-1-1-0:R");
        assert_eq!(
            broad_access(&path).unwrap(),
            BroadAccess {
                read: true,
                write: false
            }
        );
        // Users: write.
        icacls("*S-1-5-32-545:W");
        assert!(broad_access(&path).unwrap().write);
    }
}
