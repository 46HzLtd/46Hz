//! Git loose objects: blobs, flat trees and commits, zlib-compressed under
//! `objects/<2 hex>/<38 hex>` and named by the SHA-1 of `"<kind> <len>\0" +
//! content`, exactly as `git` writes them.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::private_fs::{Readers, create_private_file};

use super::HistoryError;

/// Largest object read back (configuration files are small; this stops a
/// damaged or hostile object from exhausting memory).
const MAX_OBJECT_BYTES: u64 = 64 * 1024 * 1024;

/// The mode of a regular file in a tree.
const FILE_MODE: &str = "100644";

/// Lowercase hexadecimal.
pub(super) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

/// Whether `id` is a full object id (40 lowercase hex characters).
pub(super) fn is_object_id(id: &str) -> bool {
    id.len() == 40
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The object id of `content` stored as `kind`.
pub(super) fn object_id(kind: &str, content: &[u8]) -> String {
    let mut data = format!("{kind} {}\0", content.len()).into_bytes();
    data.extend_from_slice(content);
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &data);
    to_hex(digest.as_ref())
}

/// The loose objects of one repository.
pub(super) struct ObjectStore {
    objects: PathBuf,
}

impl ObjectStore {
    pub(super) fn new(repository: &Path) -> Self {
        Self {
            objects: repository.join("objects"),
        }
    }

    fn path_of(&self, id: &str) -> PathBuf {
        self.objects.join(&id[..2]).join(&id[2..])
    }

    /// Stores `content` as `kind` (nothing is written when it exists) and
    /// returns its id.
    pub(super) fn write(&self, kind: &str, content: &[u8]) -> Result<String, HistoryError> {
        let id = object_id(kind, content);
        let path = self.path_of(&id);
        if path.is_file() {
            return Ok(id);
        }
        let dir = self.objects.join(&id[..2]);
        std::fs::create_dir_all(&dir)
            .map_err(HistoryError::io(format!("cannot create {}", dir.display())))?;
        let mut data = format!("{kind} {}\0", content.len()).into_bytes();
        data.extend_from_slice(content);
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        let compressed = encoder
            .write_all(&data)
            .and_then(|()| encoder.finish())
            .map_err(HistoryError::io("cannot compress an object"))?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let temp = dir.join(format!("tmp_obj_{}_{stamp}", std::process::id()));
        let written = (|| {
            let mut file = create_private_file(&temp, Readers::OwnerAndAdministrators)?;
            file.write_all(&compressed)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp, &path)
        })();
        if let Err(source) = written {
            let _ = std::fs::remove_file(&temp);
            // Written meanwhile by another recording: the same bytes.
            if path.is_file() {
                return Ok(id);
            }
            return Err(HistoryError::Io {
                context: format!("cannot write {}", path.display()),
                source,
            });
        }
        Ok(id)
    }

    /// The kind and content of object `id`, checked against its id.
    pub(super) fn read(&self, id: &str) -> Result<(String, Vec<u8>), HistoryError> {
        if !is_object_id(id) {
            return Err(HistoryError::Corrupt {
                id: id.to_owned(),
                reason: "not an object id".to_owned(),
            });
        }
        let path = self.path_of(id);
        let compressed = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(HistoryError::MissingObject(id.to_owned()));
            }
            Err(source) => {
                return Err(HistoryError::Io {
                    context: format!("cannot read {}", path.display()),
                    source,
                });
            }
        };
        let corrupt = |reason: &str| HistoryError::Corrupt {
            id: id.to_owned(),
            reason: reason.to_owned(),
        };
        let mut data = Vec::new();
        flate2::read::ZlibDecoder::new(&compressed[..])
            .take(MAX_OBJECT_BYTES)
            .read_to_end(&mut data)
            .map_err(|_| corrupt("not zlib data"))?;
        let nul = data
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| corrupt("no header"))?;
        let header = std::str::from_utf8(&data[..nul]).map_err(|_| corrupt("bad header"))?;
        let (kind, length) = header
            .split_once(' ')
            .ok_or_else(|| corrupt("bad header"))?;
        let length: usize = length.parse().map_err(|_| corrupt("bad length"))?;
        let content = data[nul + 1..].to_vec();
        if content.len() != length {
            return Err(corrupt("length does not match"));
        }
        if object_id(kind, &content) != id {
            return Err(corrupt("content does not match its id"));
        }
        Ok((kind.to_owned(), content))
    }

    /// Reads object `id` and checks that it is a `kind`.
    pub(super) fn read_kind(&self, id: &str, kind: &str) -> Result<Vec<u8>, HistoryError> {
        let (found, content) = self.read(id)?;
        if found != kind {
            return Err(HistoryError::Corrupt {
                id: id.to_owned(),
                reason: format!("expected a {kind}, found a {found}"),
            });
        }
        Ok(content)
    }
}

/// A flat tree (file name → blob id) in Git's binary form; names are sorted
/// bytewise, which is Git's order for entries that are all files.
pub(super) fn encode_tree(entries: &BTreeMap<String, String>) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, id) in entries {
        out.extend_from_slice(FILE_MODE.as_bytes());
        out.push(b' ');
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(&from_hex(id).unwrap_or_default());
    }
    out
}

/// The entries of a tree; subdirectories (which this history never writes)
/// are skipped.
pub(super) fn decode_tree(bytes: &[u8]) -> Option<BTreeMap<String, String>> {
    let mut entries = BTreeMap::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let space = rest.iter().position(|b| *b == b' ')?;
        let mode = std::str::from_utf8(&rest[..space]).ok()?;
        rest = &rest[space + 1..];
        let nul = rest.iter().position(|b| *b == 0)?;
        let name = std::str::from_utf8(&rest[..nul]).ok()?.to_owned();
        rest = &rest[nul + 1..];
        let id = rest.get(..20)?;
        rest = &rest[20..];
        if mode != "40000" {
            entries.insert(name, to_hex(id));
        }
    }
    Some(entries)
}

/// A commit as this history writes and reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Commit {
    pub tree: String,
    pub parents: Vec<String>,
    /// The author's name (the e-mail part is empty).
    pub author: String,
    /// Seconds since the Unix epoch, UTC.
    pub time: i64,
    pub message: String,
}

impl Commit {
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = format!("tree {}\n", self.tree);
        for parent in &self.parents {
            out.push_str(&format!("parent {parent}\n"));
        }
        let signature = format!("{} <> {} +0000", self.author, self.time);
        out.push_str(&format!("author {signature}\ncommitter {signature}\n\n"));
        out.push_str(&self.message);
        if !self.message.ends_with('\n') {
            out.push('\n');
        }
        out.into_bytes()
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let (headers, message) = text.split_once("\n\n").unwrap_or((text.as_str(), ""));
        let mut tree = None;
        let mut parents = Vec::new();
        let mut author = String::new();
        let mut time = 0;
        for line in headers.lines() {
            if let Some(id) = line.strip_prefix("tree ") {
                tree = Some(id.trim().to_owned());
            } else if let Some(id) = line.strip_prefix("parent ") {
                parents.push(id.trim().to_owned());
            } else if let Some(signature) = line.strip_prefix("author ") {
                // `<name> <<email>> <seconds> <zone>`
                let (name, after) = signature.split_once(" <").unwrap_or((signature, ""));
                author = name.trim().to_owned();
                time = after
                    .split_once("> ")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .and_then(|seconds| seconds.parse().ok())
                    .unwrap_or(0);
            }
        }
        Some(Self {
            tree: tree.filter(|id| is_object_id(id))?,
            parents,
            author,
            time,
            message: message.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ids that `git hash-object` gives for the same content.
    #[test]
    fn ids_match_git() {
        assert_eq!(
            object_id("blob", b""),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
        assert_eq!(
            object_id("blob", b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        // The empty tree.
        assert_eq!(
            object_id("tree", &encode_tree(&BTreeMap::new())),
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
        );
    }

    #[test]
    fn objects_round_trip_and_are_checked() {
        let root = tempfile::tempdir().unwrap();
        let store = ObjectStore::new(root.path());
        let id = store.write("blob", b"HZ_ENV=production\n").unwrap();
        assert!(is_object_id(&id));
        assert_eq!(store.write("blob", b"HZ_ENV=production\n").unwrap(), id);
        assert_eq!(
            store.read_kind(&id, "blob").unwrap(),
            b"HZ_ENV=production\n"
        );
        assert!(matches!(
            store.read_kind(&id, "tree"),
            Err(HistoryError::Corrupt { .. })
        ));
        assert!(matches!(
            store.read(&"0".repeat(40)),
            Err(HistoryError::MissingObject(_))
        ));

        let mut entries = BTreeMap::new();
        entries.insert("settings.toml".to_owned(), id.clone());
        entries.insert(".settings.override.json".to_owned(), id.clone());
        let tree = encode_tree(&entries);
        assert_eq!(decode_tree(&tree).unwrap(), entries);

        let commit = Commit {
            tree: object_id("tree", &tree),
            parents: vec![id.clone()],
            author: "SERVER-1 admin".to_owned(),
            time: 1_763_280_000,
            message: "config set: HZ_BIND\n\nSource: config set\n".to_owned(),
        };
        assert_eq!(Commit::decode(&commit.encode()).unwrap(), commit);
    }
}
