//! The configuration history: when, how and by whom the server's
//! configuration files changed, kept so that a wrong change can be undone.
//!
//! It is a standard, bare Git repository (`HEAD`, `objects/`, `refs/`) that
//! only this module writes: loose objects (zlib, SHA-1 ids), one branch
//! `main`, one commit per recording whose tree holds the recorded files side
//! by side. No `git` program and no network code are involved, it has no
//! remote, and ordinary Git tools can still read it
//! (`git -C <dir> log -p`). Its `config` turns automatic packing off,
//! because this module reads loose objects only.
//!
//! What goes in is decided by the callers, and never a secret value: the
//! service environment file is recorded as its redacted rendering
//! ([`crate::env_file::redacted_rendering`]), key files never. Git history is
//! hard to rewrite, so nothing that is a secret may ever reach it.
//!
//! The directory is created private ([`Readers::OwnerAndAdministrators`]:
//! the creating administrator, SYSTEM and the Administrators group; on Unix
//! mode `0700`). Every recording takes `refs/heads/main.lock` the way `git`
//! does, so two recordings never interleave.

mod diff;
mod objects;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;

pub use diff::{DiffHunk, DiffLine, DiffLineKind, FileChange, FileDiff, line_diff};
use objects::{Commit, ObjectStore};

use crate::private_fs::{
    BroadAccess, Readers, broad_access, create_private_dir_all, create_private_file,
    write_new_private_file,
};

/// The branch every recording goes to.
pub const BRANCH_REF: &str = "refs/heads/main";

/// A lock file older than this was left by a recording that died.
const STALE_LOCK: Duration = Duration::from_secs(10 * 60);

/// Lines of context around each change in a diff.
const DIFF_CONTEXT: usize = 3;

/// Characters of an id shown for a record.
const SHORT_ID: usize = 7;

/// The repository's own settings: bare, and never packed (this module reads
/// loose objects only).
const GIT_CONFIG: &str =
    "[core]\n\trepositoryformatversion = 0\n\tfilemode = false\n\tbare = true\n[gc]\n\tauto = 0\n";

const GIT_DESCRIPTION: &str =
    "46Hz configuration history (written by hz-server / hz-indexer; no secret values, no remote)\n";

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },
    #[error(
        "{0} exists but is not a configuration history (no HEAD file); move it away or point the history elsewhere"
    )]
    NotARepository(String),
    #[error(
        "object {0} is missing from the configuration history (if `git gc` packed it, run `git unpack-objects` on the pack files)"
    )]
    MissingObject(String),
    #[error("object {id} of the configuration history is damaged: {reason}")]
    Corrupt { id: String, reason: String },
    #[error("no record matches `{0}`")]
    UnknownRecord(String),
    #[error("`{0}` matches more than one record; give more characters of its id")]
    AmbiguousRecord(String),
    #[error("another recording is in progress (lock file {0}); try again in a moment")]
    Locked(String),
    #[error("`{0}` cannot be a file name in the configuration history")]
    InvalidName(String),
}

impl HistoryError {
    fn io(context: impl Into<String>) -> impl FnOnce(io::Error) -> HistoryError {
        let context = context.into();
        move |source| HistoryError::Io { context, source }
    }
}

/// What one recording writes.
#[derive(Debug, Clone)]
pub struct RecordRequest {
    /// What made the change (`config set`, `config restore 1a2b3c4`,
    /// `service start`): the first word of the summary line.
    pub source: String,
    /// File name → new contents, or `None` to drop the file from the record.
    /// Files not named keep their contents from the previous record.
    pub updates: Vec<(String, Option<Vec<u8>>)>,
    /// The names of the settings that changed (never values).
    pub changed_variables: Vec<String>,
    /// Who made the change; `None` is the account running this process.
    pub user: Option<String>,
    pub at: DateTime<Utc>,
}

/// A recording that was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recorded {
    pub id: String,
    pub short_id: String,
    pub changed_files: Vec<String>,
}

/// One record as `config history` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub short_id: String,
    /// The record before it; `null` for the first one.
    pub parent: Option<String>,
    /// RFC 3339 UTC.
    pub recorded_at: String,
    /// The account that made the change.
    pub user: String,
    pub source: String,
    /// The first line of the record.
    pub summary: String,
    pub changed_files: Vec<String>,
    pub changed_variables: Vec<String>,
}

/// A local configuration history in `dir` (see the module docs).
#[derive(Debug, Clone)]
pub struct ConfigHistory {
    dir: PathBuf,
}

impl ConfigHistory {
    /// The history in `dir`; nothing is read or created yet.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether the repository exists.
    pub fn exists(&self) -> bool {
        self.dir.join("HEAD").is_file()
    }

    /// Who besides Administrators and SYSTEM can open it (an existing folder
    /// keeps the permissions it had).
    pub fn broad_access(&self) -> BroadAccess {
        broad_access(&self.dir).unwrap_or_default()
    }

    /// Creates the private repository when it does not exist yet.
    pub fn init(&self) -> Result<(), HistoryError> {
        if self.exists() {
            return Ok(());
        }
        if self.dir.exists() {
            let empty = self.dir.is_dir()
                && std::fs::read_dir(&self.dir)
                    .map_err(HistoryError::io(format!(
                        "cannot read {}",
                        self.dir.display()
                    )))?
                    .next()
                    .is_none();
            if !empty {
                return Err(HistoryError::NotARepository(self.dir.display().to_string()));
            }
        }
        create_private_dir_all(&self.dir, Readers::OwnerAndAdministrators).map_err(
            HistoryError::io(format!("cannot create {}", self.dir.display())),
        )?;
        for sub in ["objects/info", "objects/pack", "refs/heads", "refs/tags"] {
            let path = self.dir.join(sub);
            std::fs::create_dir_all(&path).map_err(HistoryError::io(format!(
                "cannot create {}",
                path.display()
            )))?;
        }
        for (name, text) in [("config", GIT_CONFIG), ("description", GIT_DESCRIPTION)] {
            let path = self.dir.join(name);
            match write_new_private_file(&path, text.as_bytes(), Readers::OwnerAndAdministrators) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(source) => {
                    return Err(HistoryError::Io {
                        context: format!("cannot write {}", path.display()),
                        source,
                    });
                }
            }
        }
        // HEAD last: its presence marks a complete repository.
        let head = self.dir.join("HEAD");
        match write_new_private_file(
            &head,
            format!("ref: {BRANCH_REF}\n").as_bytes(),
            Readers::OwnerAndAdministrators,
        ) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(source) => Err(HistoryError::Io {
                context: format!("cannot write {}", head.display()),
                source,
            }),
        }
    }

    fn store(&self) -> ObjectStore {
        ObjectStore::new(&self.dir)
    }

    /// The newest record, `None` while the history is empty.
    pub fn head(&self) -> Result<Option<String>, HistoryError> {
        let path = self.dir.join(BRANCH_REF);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let id = text.trim().to_owned();
                if objects::is_object_id(&id) {
                    return Ok(Some(id));
                }
                return Err(HistoryError::Corrupt {
                    id: BRANCH_REF.to_owned(),
                    reason: "not an object id".to_owned(),
                });
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(HistoryError::Io {
                    context: format!("cannot read {}", path.display()),
                    source,
                });
            }
        }
        // `git pack-refs` moves branches into packed-refs.
        let packed = self.dir.join("packed-refs");
        match std::fs::read_to_string(&packed) {
            Ok(text) => Ok(text.lines().find_map(|line| {
                let (id, name) = line.split_once(' ')?;
                (name.trim() == BRANCH_REF && objects::is_object_id(id)).then(|| id.to_owned())
            })),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(HistoryError::Io {
                context: format!("cannot read {}", packed.display()),
                source,
            }),
        }
    }

    fn commit(&self, id: &str) -> Result<Commit, HistoryError> {
        let bytes = self.store().read_kind(id, "commit")?;
        Commit::decode(&bytes).ok_or_else(|| HistoryError::Corrupt {
            id: id.to_owned(),
            reason: "not a commit this history wrote".to_owned(),
        })
    }

    fn tree(&self, id: &str) -> Result<BTreeMap<String, String>, HistoryError> {
        let bytes = self.store().read_kind(id, "tree")?;
        objects::decode_tree(&bytes).ok_or_else(|| HistoryError::Corrupt {
            id: id.to_owned(),
            reason: "not a tree".to_owned(),
        })
    }

    /// Records the files of `request` on top of the newest record. Returns
    /// `None` (and writes nothing) when no file changed.
    pub fn record(&self, request: &RecordRequest) -> Result<Option<Recorded>, HistoryError> {
        for (name, _) in &request.updates {
            if !is_valid_file_name(name) {
                return Err(HistoryError::InvalidName(name.clone()));
            }
        }
        self.init()?;
        let lock = self.lock()?;
        let result = self.record_locked(request, &lock);
        // A written record turned the lock into the branch; anything else
        // leaves the lock to remove.
        if !matches!(result, Ok(Some(_))) {
            let _ = std::fs::remove_file(&lock);
        }
        result
    }

    /// Takes `refs/heads/main.lock`; a lock left by a recording that died
    /// long ago is taken over.
    fn lock(&self) -> Result<PathBuf, HistoryError> {
        let lock = self.dir.join(format!("{BRANCH_REF}.lock"));
        if let Some(parent) = lock.parent() {
            std::fs::create_dir_all(parent).map_err(HistoryError::io(format!(
                "cannot create {}",
                parent.display()
            )))?;
        }
        for attempt in 0..2 {
            match create_private_file(&lock, Readers::OwnerAndAdministrators) {
                Ok(_) => return Ok(lock),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt == 0 => {
                    let stale = std::fs::metadata(&lock)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age > STALE_LOCK);
                    if !stale {
                        break;
                    }
                    let _ = std::fs::remove_file(&lock);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => break,
                Err(source) => {
                    return Err(HistoryError::Io {
                        context: format!("cannot create {}", lock.display()),
                        source,
                    });
                }
            }
        }
        Err(HistoryError::Locked(lock.display().to_string()))
    }

    fn record_locked(
        &self,
        request: &RecordRequest,
        lock: &Path,
    ) -> Result<Option<Recorded>, HistoryError> {
        let store = self.store();
        let head = self.head()?;
        let old_entries = match &head {
            Some(id) => {
                let commit = self.commit(id)?;
                self.tree(&commit.tree)?
            }
            None => BTreeMap::new(),
        };
        let mut entries = old_entries.clone();
        for (name, contents) in &request.updates {
            match contents {
                Some(bytes) => {
                    let id = store.write("blob", bytes)?;
                    entries.insert(name.clone(), id);
                }
                None => {
                    entries.remove(name);
                }
            }
        }
        let names: BTreeSet<&String> = old_entries.keys().chain(entries.keys()).collect();
        let changed_files: Vec<String> = names
            .into_iter()
            .filter(|name| old_entries.get(*name) != entries.get(*name))
            .cloned()
            .collect();
        if changed_files.is_empty() {
            return Ok(None);
        }
        let tree = store.write("tree", &objects::encode_tree(&entries))?;
        let user = request.user.clone().unwrap_or_else(current_user_name);
        let commit = Commit {
            tree,
            parents: head.into_iter().collect(),
            author: sanitize_name(&user),
            time: request.at.timestamp(),
            message: message(request, &sanitize_name(&user), &changed_files),
        };
        let id = store.write("commit", &commit.encode())?;
        // The lock file becomes the branch (git's own update protocol).
        let written = std::fs::write(lock, format!("{id}\n"))
            .and_then(|()| std::fs::rename(lock, self.dir.join(BRANCH_REF)));
        if let Err(source) = written {
            let _ = std::fs::remove_file(lock);
            return Err(HistoryError::Io {
                context: format!("cannot update {}", self.dir.join(BRANCH_REF).display()),
                source,
            });
        }
        Ok(Some(Recorded {
            short_id: id[..SHORT_ID].to_owned(),
            id,
            changed_files,
        }))
    }

    /// The newest `limit` records, newest first (an empty history lists
    /// nothing).
    pub fn list(&self, limit: usize) -> Result<Vec<HistoryEntry>, HistoryError> {
        let mut out = Vec::new();
        if !self.exists() {
            return Ok(out);
        }
        let mut next = self.head()?;
        while let Some(id) = next {
            if out.len() >= limit {
                break;
            }
            let commit = self.commit(&id)?;
            next = commit.parents.first().cloned();
            out.push(entry_of(&id, &commit));
        }
        Ok(out)
    }

    /// The full id of the record whose id starts with `prefix` (at least 4
    /// hexadecimal characters).
    pub fn resolve(&self, prefix: &str) -> Result<String, HistoryError> {
        let wanted = prefix.trim().to_ascii_lowercase();
        if wanted.len() < 4
            || wanted.len() > 40
            || !wanted.bytes().all(|b| b.is_ascii_hexdigit())
            || !self.exists()
        {
            return Err(HistoryError::UnknownRecord(prefix.to_owned()));
        }
        let mut found: Option<String> = None;
        let mut next = self.head()?;
        while let Some(id) = next {
            let commit = self.commit(&id)?;
            next = commit.parents.first().cloned();
            if id.starts_with(&wanted) {
                if found.is_some() {
                    return Err(HistoryError::AmbiguousRecord(prefix.to_owned()));
                }
                found = Some(id);
            }
        }
        found.ok_or_else(|| HistoryError::UnknownRecord(prefix.to_owned()))
    }

    /// One record.
    pub fn entry(&self, id: &str) -> Result<HistoryEntry, HistoryError> {
        Ok(entry_of(id, &self.commit(id)?))
    }

    /// The files of record `id`: name → contents.
    pub fn files_at(&self, id: &str) -> Result<BTreeMap<String, Vec<u8>>, HistoryError> {
        let commit = self.commit(id)?;
        let store = self.store();
        self.tree(&commit.tree)?
            .into_iter()
            .map(|(name, blob)| Ok((name, store.read_kind(&blob, "blob")?)))
            .collect()
    }

    /// How record `id` changed each file compared with the record before it.
    pub fn diff(&self, id: &str) -> Result<Vec<FileDiff>, HistoryError> {
        let commit = self.commit(id)?;
        let new = self.tree(&commit.tree)?;
        let old = match commit.parents.first() {
            Some(parent) => {
                let parent = self.commit(parent)?;
                self.tree(&parent.tree)?
            }
            None => BTreeMap::new(),
        };
        let store = self.store();
        let text = |blob: Option<&String>| -> Result<String, HistoryError> {
            match blob {
                Some(blob) => {
                    Ok(String::from_utf8_lossy(&store.read_kind(blob, "blob")?).into_owned())
                }
                None => Ok(String::new()),
            }
        };
        let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
        let mut out = Vec::new();
        for name in names {
            let (before, after) = (old.get(name), new.get(name));
            if before == after {
                continue;
            }
            let change = match (before, after) {
                (None, _) => FileChange::Added,
                (_, None) => FileChange::Removed,
                _ => FileChange::Modified,
            };
            out.push(FileDiff {
                file: name.clone(),
                change,
                hunks: line_diff(&text(before)?, &text(after)?, DIFF_CONTEXT),
            });
        }
        Ok(out)
    }
}

/// File names a record may hold: one path component, no control characters,
/// not `.git`.
fn is_valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.eq_ignore_ascii_case(".git")
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

/// A name safe inside a Git signature.
fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | '\n' | '\r' | '\0'))
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "unknown".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// `<source>: <what changed>`, then trailers the history reads back.
fn message(request: &RecordRequest, user: &str, changed_files: &[String]) -> String {
    let what = if request.changed_variables.is_empty() {
        changed_files.join(", ")
    } else {
        request.changed_variables.join(", ")
    };
    let mut summary = format!("{}: {what}", request.source.trim());
    if summary.chars().count() > 72 {
        summary = summary.chars().take(69).collect::<String>() + "...";
    }
    let mut out = format!(
        "{summary}\n\nSource: {}\nUser: {user}\nFiles: {}\n",
        request.source.trim(),
        changed_files.join(", ")
    );
    if !request.changed_variables.is_empty() {
        out.push_str(&format!(
            "Variables: {}\n",
            request.changed_variables.join(", ")
        ));
    }
    out
}

fn trailer<'a>(message: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}: ");
    message
        .lines()
        .skip(1)
        .find_map(|line| line.strip_prefix(prefix.as_str()))
}

fn list_trailer(message: &str, key: &str) -> Vec<String> {
    trailer(message, key)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn entry_of(id: &str, commit: &Commit) -> HistoryEntry {
    let summary = commit.message.lines().next().unwrap_or_default().to_owned();
    let recorded_at = DateTime::<Utc>::from_timestamp(commit.time, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    HistoryEntry {
        id: id.to_owned(),
        short_id: id.get(..SHORT_ID).unwrap_or(id).to_owned(),
        parent: commit.parents.first().cloned(),
        recorded_at,
        user: trailer(&commit.message, "User")
            .map(str::to_owned)
            .unwrap_or_else(|| commit.author.clone()),
        source: trailer(&commit.message, "Source")
            .map(str::to_owned)
            .unwrap_or_default(),
        summary,
        changed_files: list_trailer(&commit.message, "Files"),
        changed_variables: list_trailer(&commit.message, "Variables"),
    }
}

/// The account this process runs as (Windows: the user name of the token;
/// elsewhere `$USER`).
pub fn current_user_name() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;
        let mut buffer = vec![0u16; 257];
        let mut len = buffer.len() as u32;
        // SAFETY: `buffer` holds `len` UTF-16 units; `len` receives the
        // length written, including the terminating NUL.
        if unsafe { GetUserNameW(buffer.as_mut_ptr(), &mut len) } != 0 && len > 0 {
            let name = String::from_utf16_lossy(&buffer[..(len as usize - 1)]);
            let domain = std::env::var("USERDOMAIN").unwrap_or_default();
            return if domain.is_empty() {
                name
            } else {
                format!(r"{domain}\{name}")
            };
        }
        std::env::var("USERNAME").unwrap_or_else(|_| "unknown".to_owned())
    }
    #[cfg(not(windows))]
    {
        std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| "unknown".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(source: &str, updates: &[(&str, Option<&str>)], vars: &[&str]) -> RecordRequest {
        RecordRequest {
            source: source.to_owned(),
            updates: updates
                .iter()
                .map(|(name, text)| ((*name).to_owned(), text.map(|t| t.as_bytes().to_vec())))
                .collect(),
            changed_variables: vars.iter().map(|v| (*v).to_owned()).collect(),
            user: Some("SERVER-1\\admin".to_owned()),
            at: DateTime::from_timestamp(1_763_280_000, 0).unwrap(),
        }
    }

    #[test]
    fn records_list_diff_and_restore_points() {
        let root = tempfile::tempdir().unwrap();
        let history = ConfigHistory::new(root.path().join("data").join("config-history"));
        assert!(!history.exists());
        assert!(history.list(10).unwrap().is_empty());

        let first = history
            .record(&request(
                "config set",
                &[
                    (
                        "hz-server.env",
                        Some("HZ_ENV=development\nHZ_BIND=127.0.0.1:4646\n"),
                    ),
                    ("settings.toml", Some("[limits]\n")),
                ],
                &["HZ_ENV", "HZ_BIND"],
            ))
            .unwrap()
            .expect("first record");
        assert_eq!(first.changed_files, ["hz-server.env", "settings.toml"]);
        assert!(history.exists());
        assert_eq!(
            history.broad_access(),
            BroadAccess::default(),
            "created private"
        );

        // Nothing changed: nothing written.
        assert!(
            history
                .record(&request(
                    "config snapshot",
                    &[("settings.toml", Some("[limits]\n"))],
                    &[]
                ))
                .unwrap()
                .is_none()
        );

        let second = history
            .record(&request(
                "config set",
                &[(
                    "hz-server.env",
                    Some("HZ_ENV=production\nHZ_BIND=127.0.0.1:4646\n"),
                )],
                &["HZ_ENV"],
            ))
            .unwrap()
            .unwrap();
        assert_eq!(second.changed_files, ["hz-server.env"]);

        let entries = history.list(10).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, second.id);
        assert_eq!(entries[0].parent.as_deref(), Some(first.id.as_str()));
        assert_eq!(entries[0].summary, "config set: HZ_ENV");
        assert_eq!(entries[0].user, "SERVER-1\\admin");
        assert_eq!(entries[0].source, "config set");
        assert_eq!(entries[0].changed_variables, ["HZ_ENV"]);
        assert_eq!(entries[0].changed_files, ["hz-server.env"]);
        assert_eq!(entries[0].recorded_at, "2025-11-16T08:00:00.000Z");
        assert_eq!(history.list(1).unwrap().len(), 1);

        // The second record still holds settings.toml from the first.
        let files = history.files_at(&second.id).unwrap();
        assert_eq!(files["settings.toml"], b"[limits]\n");
        assert_eq!(
            files["hz-server.env"],
            b"HZ_ENV=production\nHZ_BIND=127.0.0.1:4646\n"
        );

        let diff = history.diff(&second.id).unwrap();
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].change, FileChange::Modified);
        let unified = diff[0].to_unified();
        assert!(
            unified.contains("-HZ_ENV=development\n+HZ_ENV=production\n"),
            "{unified}"
        );
        let first_diff = history.diff(&first.id).unwrap();
        assert!(first_diff.iter().all(|d| d.change == FileChange::Added));

        // Ids by prefix.
        assert_eq!(history.resolve(&second.short_id).unwrap(), second.id);
        assert_eq!(
            history.resolve(&second.id.to_uppercase()).unwrap(),
            second.id
        );
        assert!(matches!(
            history.resolve("abc"),
            Err(HistoryError::UnknownRecord(_))
        ));
        assert!(matches!(
            history.resolve("zzzz"),
            Err(HistoryError::UnknownRecord(_))
        ));

        // Dropping a file is a change too.
        let third = history
            .record(&request("config set", &[("settings.toml", None)], &[]))
            .unwrap()
            .unwrap();
        assert_eq!(third.changed_files, ["settings.toml"]);
        assert_eq!(
            history.diff(&third.id).unwrap()[0].change,
            FileChange::Removed
        );

        // A standard repository: HEAD names the branch, the branch the record.
        let dir = history.dir();
        assert_eq!(
            std::fs::read_to_string(dir.join("HEAD")).unwrap(),
            "ref: refs/heads/main\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("refs/heads/main")).unwrap(),
            format!("{}\n", third.id)
        );
        assert!(!dir.join("refs/heads/main.lock").exists());
        assert!(
            std::fs::read_to_string(dir.join("config"))
                .unwrap()
                .contains("auto = 0")
        );
    }

    #[test]
    fn names_locks_and_foreign_folders_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let history = ConfigHistory::new(root.path().join("h"));
        for bad in ["", "..", "a/b", "a\\b", ".git", "C:x", "line\nbreak"] {
            assert!(
                matches!(
                    history.record(&request("t", &[(bad, Some("x"))], &[])),
                    Err(HistoryError::InvalidName(_))
                ),
                "{bad:?}"
            );
        }
        history.init().unwrap();
        // A fresh lock means another recording is running.
        std::fs::write(root.path().join("h/refs/heads/main.lock"), "").unwrap();
        assert!(matches!(
            history.record(&request("t", &[("a", Some("x"))], &[])),
            Err(HistoryError::Locked(_))
        ));
        std::fs::remove_file(root.path().join("h/refs/heads/main.lock")).unwrap();
        assert!(
            history
                .record(&request("t", &[("a", Some("x"))], &[]))
                .unwrap()
                .is_some()
        );

        // A folder with other contents is never taken over.
        let other = root.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("notes.txt"), "x").unwrap();
        assert!(matches!(
            ConfigHistory::new(&other).init(),
            Err(HistoryError::NotARepository(_))
        ));
    }

    #[test]
    fn signatures_and_summaries_are_safe() {
        assert_eq!(sanitize_name("a <b>\n"), "a b");
        assert_eq!(sanitize_name("<>"), "unknown");
        let long = request(
            "config set",
            &[],
            &[
                "HZ_A_VERY_LONG_VARIABLE_NAME_ONE",
                "HZ_A_VERY_LONG_VARIABLE_NAME_TWO",
                "HZ_THREE",
            ],
        );
        let text = message(&long, "u", &["hz-server.env".to_owned()]);
        let summary = text.lines().next().unwrap();
        assert!(summary.chars().count() <= 72, "{summary}");
        assert!(text.contains("\nVariables: HZ_A_VERY_LONG_VARIABLE_NAME_ONE, "));
        assert!(!current_user_name().is_empty());
    }
}
