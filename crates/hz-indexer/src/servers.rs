//! `servers.toml`: the operator-curated directory of hz-server instances,
//! its validation rules and mtime-based hot reload.
//!
//! ```toml
//! [[server]]
//! id = "kr-seoul-1"                 # [a-z0-9-]{1,64}, unique
//! url = "https://seoul.46hz.kr"     # http(s) origin: no path, query, fragment or credentials
//! region = "KR"                     # "KR" | "CN" (crisis-resource boundary)
//! enabled = true                    # optional, default true
//! tags = ["official"]               # optional, [a-z0-9-]{1,32}, at most 16
//! [server.name]                     # ko_KR required
//! ko_KR = "서울"
//! en_US = "Seoul"
//! [server.description]              # optional; ko_KR required when present
//! ko_KR = "..."
//! ```

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use serde::{Deserialize, Serialize, Serializer};
use url::Url;

pub const MAX_SERVERS: usize = 1000;
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_DESCRIPTION_CHARS: usize = 280;
pub const MAX_TAGS: usize = 16;
/// Servers files larger than this are rejected.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The three client locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Locale {
    KoKr,
    EnUs,
    ZhCn,
}

impl Locale {
    pub const ALL: [Locale; 3] = [Locale::KoKr, Locale::EnUs, Locale::ZhCn];
    /// Fallback for unknown requests and for missing translations.
    pub const DEFAULT: Locale = Locale::KoKr;

    pub fn as_str(self) -> &'static str {
        match self {
            Locale::KoKr => "ko_KR",
            Locale::EnUs => "en_US",
            Locale::ZhCn => "zh_CN",
        }
    }

    /// Exact servers-file key (`ko_KR`, `en_US`, `zh_CN`).
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|locale| locale.as_str() == key)
    }

    /// Lenient request matching on the primary language subtag:
    /// `ko`, `ko-KR`, `KO_kr` → `ko_KR`; `en-GB` → `en_US`; `zh-Hans-CN` → `zh_CN`.
    pub fn negotiate(tag: &str) -> Option<Self> {
        let tag = tag.trim();
        if tag.is_empty() || tag.len() > 35 {
            return None;
        }
        let primary = tag
            .split(['-', '_'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match primary.as_str() {
            "ko" => Some(Locale::KoKr),
            "en" => Some(Locale::EnUs),
            "zh" => Some(Locale::ZhCn),
            _ => None,
        }
    }

    /// Requested locale when supported, else `ko_KR`.
    pub fn resolve(requested: Option<&str>) -> Self {
        requested.and_then(Self::negotiate).unwrap_or(Self::DEFAULT)
    }
}

/// Per-locale text. Validated instances always contain `ko_KR`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizedText(BTreeMap<Locale, String>);

impl LocalizedText {
    pub fn get(&self, locale: Locale) -> Option<&str> {
        self.0.get(&locale).map(String::as_str)
    }

    /// Requested locale, falling back to `ko_KR`.
    pub fn resolve(&self, locale: Locale) -> &str {
        self.get(locale)
            .or_else(|| self.get(Locale::DEFAULT))
            .unwrap_or_default()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Locale, &str)> {
        self.0.iter().map(|(locale, text)| (*locale, text.as_str()))
    }
}

/// Serializes as `{"ko_KR": .., "en_US": .., "zh_CN": ..}` (present locales only,
/// fixed order).
impl Serialize for LocalizedText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter().map(|(locale, text)| (locale.as_str(), text)))
    }
}

/// Crisis-resource region of a server (strict: only these two exist).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Region {
    #[serde(rename = "KR")]
    Kr,
    #[serde(rename = "CN")]
    Cn,
}

impl Region {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "KR" => Some(Region::Kr),
            "CN" => Some(Region::Cn),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Region::Kr => "KR",
            Region::Cn => "CN",
        }
    }
}

/// One validated `[[server]]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEntry {
    pub id: String,
    /// Normalized origin without trailing slash, e.g. `https://seoul.46hz.kr`.
    pub url: String,
    pub region: Region,
    pub name: LocalizedText,
    pub description: Option<LocalizedText>,
    pub enabled: bool,
    pub tags: Vec<String>,
}

impl ServerEntry {
    pub fn health_url(&self) -> String {
        format!("{}/api/v1/health", self.url)
    }
}

/// A validated servers file, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerCatalog {
    servers: Vec<Arc<ServerEntry>>,
}

impl ServerCatalog {
    pub fn servers(&self) -> &[Arc<ServerEntry>] {
        &self.servers
    }

    pub fn enabled(&self) -> impl Iterator<Item = &Arc<ServerEntry>> {
        self.servers.iter().filter(|server| server.enabled)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<ServerEntry>> {
        self.servers.iter().find(|server| server.id == id)
    }

    pub fn len(&self) -> usize {
        self.servers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ServersError {
    #[error("cannot read servers file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("servers file {} is larger than {MAX_FILE_BYTES} bytes", path.display())]
    TooLarge { path: PathBuf },
    #[error("servers file {} is not a regular file", path.display())]
    NotAFile { path: PathBuf },
    #[error("invalid TOML in servers file: {0}")]
    Parse(String),
    /// Hot reload only: a file without servers replacing a non-empty list is
    /// almost always a truncated or half-written save.
    #[error(
        "servers file has no servers but {previous} are in service (an empty or truncated save?); \
         to take servers out of the directory set `enabled = false`"
    )]
    Emptied { previous: usize },
    #[error("too many servers ({count}, at most {MAX_SERVERS})")]
    TooMany { count: usize },
    #[error("server {server}: invalid `{field}`: {message}")]
    Invalid {
        /// The entry's id, or `#<n>` (1-based) when the id itself is invalid.
        server: String,
        field: &'static str,
        message: String,
    },
}

impl ServersError {
    /// `(server, field)` of a validation error.
    pub fn location(&self) -> Option<(&str, &'static str)> {
        match self {
            ServersError::Invalid { server, field, .. } => Some((server.as_str(), field)),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    server: Vec<RawServer>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawServer {
    #[serde(default)]
    id: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    name: BTreeMap<String, String>,
    #[serde(default)]
    description: Option<BTreeMap<String, String>>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    tags: Vec<String>,
}

/// Parses and validates servers-file text.
pub fn parse_servers(text: &str) -> Result<ServerCatalog, ServersError> {
    let raw: RawFile = toml::from_str(text).map_err(|err| ServersError::Parse(err.to_string()))?;
    if raw.server.len() > MAX_SERVERS {
        return Err(ServersError::TooMany {
            count: raw.server.len(),
        });
    }
    let mut servers = Vec::with_capacity(raw.server.len());
    let mut ids: HashSet<String> = HashSet::new();
    let mut urls: HashMap<String, String> = HashMap::new();
    for (index, raw) in raw.server.into_iter().enumerate() {
        let entry = validate_server(index, raw)?;
        if !ids.insert(entry.id.clone()) {
            return Err(invalid(&entry.id, "id", "duplicate id"));
        }
        if let Some(other) = urls.insert(entry.url.clone(), entry.id.clone()) {
            return Err(invalid(
                &entry.id,
                "url",
                format!("duplicate url (also used by `{other}`)"),
            ));
        }
        servers.push(Arc::new(entry));
    }
    Ok(ServerCatalog { servers })
}

/// Reads and validates a servers file.
pub fn load_servers_file(path: &Path) -> Result<ServerCatalog, ServersError> {
    parse_servers(&FileRead::read(path)?.text)
}

/// One bounded read of the servers file.
#[derive(Debug)]
struct FileRead {
    text: String,
    /// Metadata of the handle the text was read from.
    stamp: FileStamp,
    bytes_read: u64,
}

impl FileRead {
    /// Opens the file once, refuses anything that is not a regular file and
    /// never reads more than [`MAX_FILE_BYTES`] (+1 to detect growth).
    fn read(path: &Path) -> Result<Self, ServersError> {
        let io = |source| ServersError::Io {
            path: path.to_path_buf(),
            source,
        };
        let not_a_file = || ServersError::NotAFile {
            path: path.to_path_buf(),
        };
        let too_large = || ServersError::TooLarge {
            path: path.to_path_buf(),
        };
        // Checked before opening: opening a FIFO would block until a writer shows up.
        if !std::fs::metadata(path).map_err(io)?.is_file() {
            return Err(not_a_file());
        }
        let file = std::fs::File::open(path).map_err(io)?;
        let metadata = file.metadata().map_err(io)?;
        if !metadata.is_file() {
            return Err(not_a_file());
        }
        if metadata.len() > MAX_FILE_BYTES {
            return Err(too_large());
        }
        let stamp = FileStamp::of(&metadata);
        let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(io)?;
        let bytes_read = bytes.len() as u64;
        if bytes_read > MAX_FILE_BYTES {
            return Err(too_large());
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| ServersError::Parse("the file is not valid UTF-8".to_owned()))?;
        Ok(Self {
            text,
            stamp,
            bytes_read,
        })
    }

    /// `false` while a write is in progress: the path no longer matches the
    /// handle's metadata (replaced or modified during the read) or the read
    /// returned a different number of bytes than the file's size.
    fn is_settled(&self, path: &Path) -> bool {
        self.bytes_read == self.stamp.len
            && FileStamp::read(path).is_ok_and(|now| now == self.stamp)
    }
}

/// `[a-z0-9-]{1,64}`.
pub fn is_valid_server_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_valid_tag(tag: &str) -> bool {
    (1..=32).contains(&tag.len())
        && tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Validates an http(s) base URL and returns its normalized origin.
pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("is required".to_owned());
    }
    let url = Url::parse(raw).map_err(|err| format!("`{raw}` is not an absolute URL ({err})"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("scheme `{}` is not http or https", url.scheme()));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("has no host".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("must not contain credentials".to_owned());
    }
    if !matches!(url.path(), "" | "/") {
        return Err(format!("must not contain a path (`{}`)", url.path()));
    }
    if url.query().is_some() {
        return Err("must not contain a query".to_owned());
    }
    if url.fragment().is_some() {
        return Err("must not contain a fragment".to_owned());
    }
    Ok(url.origin().ascii_serialization())
}

fn invalid(server: &str, field: &'static str, message: impl Into<String>) -> ServersError {
    ServersError::Invalid {
        server: server.to_owned(),
        field,
        message: message.into(),
    }
}

fn validate_server(index: usize, raw: RawServer) -> Result<ServerEntry, ServersError> {
    let id = raw.id.trim().to_owned();
    if !is_valid_server_id(&id) {
        return Err(invalid(
            &format!("#{}", index + 1),
            "id",
            format!("`{id}` must be 1-64 characters of [a-z0-9-]"),
        ));
    }
    let url = normalize_base_url(&raw.url).map_err(|message| invalid(&id, "url", message))?;
    let region = Region::parse(raw.region.trim()).ok_or_else(|| {
        invalid(
            &id,
            "region",
            format!("`{}` is not \"KR\" or \"CN\"", raw.region),
        )
    })?;
    let name = localized(&id, "name", raw.name, MAX_NAME_CHARS)?;
    let description = raw
        .description
        .map(|text| localized(&id, "description", text, MAX_DESCRIPTION_CHARS))
        .transpose()?;
    if raw.tags.len() > MAX_TAGS {
        return Err(invalid(
            &id,
            "tags",
            format!("at most {MAX_TAGS} tags are allowed"),
        ));
    }
    let mut tags: Vec<String> = Vec::with_capacity(raw.tags.len());
    for tag in raw.tags {
        if !is_valid_tag(&tag) {
            return Err(invalid(
                &id,
                "tags",
                format!("`{tag}` must be 1-32 characters of [a-z0-9-]"),
            ));
        }
        if tags.contains(&tag) {
            return Err(invalid(&id, "tags", format!("duplicate tag `{tag}`")));
        }
        tags.push(tag);
    }
    Ok(ServerEntry {
        id,
        url,
        region,
        name,
        description,
        enabled: raw.enabled.unwrap_or(true),
        tags,
    })
}

fn localized(
    id: &str,
    field: &'static str,
    raw: BTreeMap<String, String>,
    max_chars: usize,
) -> Result<LocalizedText, ServersError> {
    let mut values = BTreeMap::new();
    for (key, text) in raw {
        let locale = Locale::from_key(&key).ok_or_else(|| {
            invalid(
                id,
                field,
                format!("unsupported locale `{key}` (expected ko_KR, en_US or zh_CN)"),
            )
        })?;
        let text = text.trim();
        if text.is_empty() {
            return Err(invalid(id, field, format!("`{key}` must not be empty")));
        }
        if text.chars().count() > max_chars {
            return Err(invalid(
                id,
                field,
                format!("`{key}` is longer than {max_chars} characters"),
            ));
        }
        if text.chars().any(char::is_control) {
            return Err(invalid(
                id,
                field,
                format!("`{key}` must not contain control characters"),
            ));
        }
        values.insert(locale, text.to_owned());
    }
    if !values.contains_key(&Locale::DEFAULT) {
        return Err(invalid(id, field, "ko_KR is required"));
    }
    Ok(LocalizedText(values))
}

/// What the servers file looked like when it was last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl FileStamp {
    pub fn read(path: &Path) -> std::io::Result<Self> {
        Ok(Self::of(&std::fs::metadata(path)?))
    }

    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            modified: metadata.modified().ok(),
            len: metadata.len(),
        }
    }
}

/// Result of [`ServersWatcher::poll`].
#[derive(Debug)]
pub enum Reload {
    /// Same file as last time, a failure that was already reported, or a write
    /// still in progress (retried next cycle).
    Unchanged,
    /// The file changed and is valid: replace the list.
    Reloaded(ServerCatalog),
    /// The file changed (or vanished) and is invalid, or it lost every server
    /// while the list in service is non-empty: keep the previous list.
    /// Reported once per file state.
    Failed(ServersError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Missing,
    Invalid(FileStamp),
}

/// Detects servers-file changes by modification time and size.
#[derive(Debug)]
pub struct ServersWatcher {
    path: PathBuf,
    loaded: Option<FileStamp>,
    failure: Option<Failure>,
    /// Size of the list currently in service.
    in_service: usize,
}

impl ServersWatcher {
    /// Initial load: the file must exist and be valid (it may list no servers).
    pub fn load(path: &Path) -> Result<(Self, ServerCatalog), ServersError> {
        let read = FileRead::read(path)?;
        let catalog = parse_servers(&read.text)?;
        Ok((
            Self {
                path: path.to_path_buf(),
                // The handle's stamp: a write racing the read no longer matches
                // the path's stamp and is picked up by the next poll.
                loaded: Some(read.stamp),
                failure: None,
                in_service: catalog.len(),
            },
            catalog,
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Checks the file once (call at the start of every probe cycle).
    pub fn poll(&mut self) -> Reload {
        let stamp = match FileStamp::read(&self.path) {
            Ok(stamp) => stamp,
            Err(source) => {
                if self.failure == Some(Failure::Missing) {
                    return Reload::Unchanged;
                }
                self.failure = Some(Failure::Missing);
                return Reload::Failed(ServersError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        if self.loaded == Some(stamp) && self.failure.is_none() {
            return Reload::Unchanged;
        }
        if self.failure == Some(Failure::Invalid(stamp)) {
            return Reload::Unchanged;
        }
        let read = match FileRead::read(&self.path) {
            Ok(read) => read,
            Err(err) => {
                self.failure = Some(Failure::Invalid(stamp));
                return Reload::Failed(err);
            }
        };
        if !read.is_settled(&self.path) {
            // Caught mid-write (non-atomic save, copy in progress): what was read
            // may be a prefix of the new file. Look again next cycle.
            return Reload::Unchanged;
        }
        let stamp = read.stamp;
        match parse_servers(&read.text) {
            Ok(catalog) if catalog.is_empty() && self.in_service > 0 => {
                self.failure = Some(Failure::Invalid(stamp));
                Reload::Failed(ServersError::Emptied {
                    previous: self.in_service,
                })
            }
            Ok(catalog) => {
                self.loaded = Some(stamp);
                self.failure = None;
                self.in_service = catalog.len();
                Reload::Reloaded(catalog)
            }
            Err(err) => {
                self.failure = Some(Failure::Invalid(stamp));
                Reload::Failed(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const VALID: &str = r#"
        [[server]]
        id = "kr-seoul-1"
        url = "https://seoul.46hz.kr"
        region = "KR"
        tags = ["official", "beta-1"]
        [server.name]
        ko_KR = "서울 1"
        en_US = "Seoul 1"
        [server.description]
        ko_KR = "기본 서버예요."

        [[server]]
        id = "cn-shanghai-1"
        url = "https://shanghai.example.com/"
        region = "CN"
        enabled = false
        [server.name]
        ko_KR = "상하이 1"
        zh_CN = "上海 1"
    "#;

    fn one(fields: &str) -> String {
        format!("[[server]]\n{fields}\n")
    }

    fn base(overrides: &[(&str, &str)]) -> String {
        let mut fields: Vec<(String, String)> = vec![
            ("id".into(), "\"kr-1\"".into()),
            ("url".into(), "\"https://kr.example.com\"".into()),
            ("region".into(), "\"KR\"".into()),
        ];
        for (key, value) in overrides {
            if let Some(slot) = fields.iter_mut().find(|(k, _)| k == key) {
                slot.1 = (*value).to_owned();
            } else {
                fields.push(((*key).to_owned(), (*value).to_owned()));
            }
        }
        let mut text = String::from("[[server]]\n");
        for (key, value) in fields.iter().filter(|(_, v)| !v.is_empty()) {
            text.push_str(&format!("{key} = {value}\n"));
        }
        text.push_str("[server.name]\nko_KR = \"한국 1\"\n");
        text
    }

    fn rejected(text: &str) -> (String, &'static str) {
        match parse_servers(text) {
            Err(ServersError::Invalid { server, field, .. }) => (server, field),
            Err(other) => panic!("expected a validation error, got {other}"),
            Ok(catalog) => panic!("expected a validation error, got {catalog:?}"),
        }
    }

    #[test]
    fn valid_file_parses_and_normalizes() {
        let catalog = parse_servers(VALID).unwrap();
        assert_eq!(catalog.len(), 2);
        let seoul = catalog.get("kr-seoul-1").unwrap();
        assert_eq!(seoul.url, "https://seoul.46hz.kr");
        assert_eq!(seoul.region, Region::Kr);
        assert!(seoul.enabled, "enabled defaults to true");
        assert_eq!(seoul.tags, ["official", "beta-1"]);
        assert_eq!(seoul.name.get(Locale::EnUs), Some("Seoul 1"));
        assert_eq!(seoul.name.get(Locale::ZhCn), None);
        assert_eq!(
            seoul.description.as_ref().unwrap().resolve(Locale::EnUs),
            "기본 서버예요."
        );
        assert_eq!(seoul.health_url(), "https://seoul.46hz.kr/api/v1/health");
        let shanghai = catalog.get("cn-shanghai-1").unwrap();
        assert_eq!(
            shanghai.url, "https://shanghai.example.com",
            "trailing slash dropped"
        );
        assert_eq!(shanghai.region, Region::Cn);
        assert!(!shanghai.enabled);
        assert_eq!(catalog.enabled().count(), 1);
    }

    #[test]
    fn shipped_example_file_is_valid() {
        let catalog = parse_servers(include_str!("../../../servers.example.toml")).unwrap();
        assert!(!catalog.is_empty());
        assert!(catalog.enabled().count() >= 1);
    }

    #[test]
    fn empty_file_is_an_empty_catalog() {
        assert!(parse_servers("").unwrap().is_empty());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(matches!(
            parse_servers(&base(&[("weight", "3")])),
            Err(ServersError::Parse(_))
        ));
        assert!(matches!(
            parse_servers("[[servers]]\nid = \"a\""),
            Err(ServersError::Parse(_))
        ));
    }

    #[test]
    fn id_rules() {
        assert!(parse_servers(&base(&[])).is_ok());
        for bad in ["\"\"", "\"KR-1\"", "\"kr_1\"", "\"kr 1\"", "\"kr.1\""] {
            let (server, field) = rejected(&base(&[("id", bad)]));
            assert_eq!((server.as_str(), field), ("#1", "id"), "{bad}");
        }
        let long = format!("\"{}\"", "a".repeat(65));
        assert_eq!(rejected(&base(&[("id", &long)])).1, "id");
        let max = format!("\"{}\"", "a".repeat(64));
        assert!(parse_servers(&base(&[("id", &max)])).is_ok());
        assert_eq!(rejected(&one("url = \"https://a.example\"")).1, "id");
    }

    #[test]
    fn ids_must_be_unique() {
        let text = format!(
            "{}{}",
            base(&[]),
            base(&[("url", "\"https://other.example.com\"")])
        );
        assert_eq!(rejected(&text), ("kr-1".to_owned(), "id"));
    }

    #[test]
    fn urls_must_be_unique_after_normalization() {
        let text = format!(
            "{}{}",
            base(&[]),
            base(&[
                ("id", "\"kr-2\""),
                ("url", "\"HTTPS://KR.example.com:443/\"")
            ])
        );
        assert_eq!(rejected(&text), ("kr-2".to_owned(), "url"));
    }

    #[test]
    fn url_rules() {
        for bad in [
            "\"\"",
            "\"seoul.46hz.kr\"",
            "\"ftp://seoul.46hz.kr\"",
            "\"https://seoul.46hz.kr/api\"",
            "\"https://seoul.46hz.kr/?a=1\"",
            "\"https://seoul.46hz.kr/#top\"",
            "\"https://user:pw@seoul.46hz.kr\"",
            "\"https://user@seoul.46hz.kr\"",
            "\"file:///etc/passwd\"",
        ] {
            assert_eq!(rejected(&base(&[("url", bad)])).1, "url", "{bad}");
        }
        assert_eq!(
            normalize_base_url("https://Seoul.46HZ.kr:443/").unwrap(),
            "https://seoul.46hz.kr"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:4646").unwrap(),
            "http://127.0.0.1:4646"
        );
        assert_eq!(
            normalize_base_url("http://[::1]:4646/").unwrap(),
            "http://[::1]:4646"
        );
    }

    #[test]
    fn region_is_strictly_kr_or_cn() {
        for bad in ["\"kr\"", "\"JP\"", "\"US\"", "\"\"", "\"KOR\""] {
            assert_eq!(rejected(&base(&[("region", bad)])).1, "region", "{bad}");
        }
        let cn = parse_servers(&base(&[("region", "\"CN\"")])).unwrap();
        assert_eq!(cn.servers()[0].region, Region::Cn);
    }

    #[test]
    fn name_rules() {
        let without_name =
            "[[server]]\nid = \"kr-1\"\nurl = \"https://kr.example.com\"\nregion = \"KR\"\n";
        assert_eq!(rejected(without_name).1, "name");
        let only_english = format!("{without_name}[server.name]\nen_US = \"Seoul\"\n");
        assert_eq!(rejected(&only_english).1, "name");
        let french = format!("{without_name}[server.name]\nko_KR = \"서울\"\nfr_FR = \"Séoul\"\n");
        assert_eq!(rejected(&french).1, "name");
        let blank = format!("{without_name}[server.name]\nko_KR = \"  \"\n");
        assert_eq!(rejected(&blank).1, "name");
        let long = format!(
            "{without_name}[server.name]\nko_KR = \"{}\"\n",
            "가".repeat(MAX_NAME_CHARS + 1)
        );
        assert_eq!(rejected(&long).1, "name");
        let control = format!("{without_name}[server.name]\nko_KR = \"a\\u0007b\"\n");
        assert_eq!(rejected(&control).1, "name");
        let exact = format!(
            "{without_name}[server.name]\nko_KR = \"{}\"\n",
            "가".repeat(MAX_NAME_CHARS)
        );
        assert!(parse_servers(&exact).is_ok());
    }

    #[test]
    fn description_rules() {
        let english_only = format!("{}[server.description]\nen_US = \"Main\"\n", base(&[]));
        assert_eq!(rejected(&english_only).1, "description");
        let long = format!(
            "{}[server.description]\nko_KR = \"{}\"\n",
            base(&[]),
            "가".repeat(MAX_DESCRIPTION_CHARS + 1)
        );
        assert_eq!(rejected(&long).1, "description");
    }

    #[test]
    fn tag_rules() {
        assert_eq!(rejected(&base(&[("tags", "[\"Official\"]")])).1, "tags");
        assert_eq!(rejected(&base(&[("tags", "[\"\"]")])).1, "tags");
        assert_eq!(rejected(&base(&[("tags", "[\"a\", \"a\"]")])).1, "tags");
        let many = format!(
            "[{}]",
            (0..=MAX_TAGS)
                .map(|i| format!("\"t{i}\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert_eq!(rejected(&base(&[("tags", &many)])).1, "tags");
    }

    #[test]
    fn too_many_servers() {
        let mut text = String::new();
        for i in 0..=MAX_SERVERS {
            text.push_str(&base(&[
                ("id", &format!("\"s-{i}\"")),
                ("url", &format!("\"https://s{i}.example.com\"")),
            ]));
        }
        assert!(matches!(
            parse_servers(&text),
            Err(ServersError::TooMany { .. })
        ));
    }

    #[test]
    fn locale_negotiation_and_fallback() {
        assert_eq!(Locale::resolve(Some("ko_KR")), Locale::KoKr);
        assert_eq!(Locale::resolve(Some("en_US")), Locale::EnUs);
        assert_eq!(Locale::resolve(Some("zh_CN")), Locale::ZhCn);
        assert_eq!(Locale::resolve(Some("en-GB")), Locale::EnUs);
        assert_eq!(Locale::resolve(Some("ZH-hans-cn")), Locale::ZhCn);
        assert_eq!(Locale::resolve(Some("ko")), Locale::KoKr);
        assert_eq!(Locale::resolve(Some("fr_FR")), Locale::KoKr);
        assert_eq!(Locale::resolve(Some("")), Locale::KoKr);
        assert_eq!(Locale::resolve(None), Locale::KoKr);
        assert_eq!(Locale::resolve(Some(&"e".repeat(40))), Locale::KoKr);

        let catalog = parse_servers(VALID).unwrap();
        let seoul = catalog.get("kr-seoul-1").unwrap();
        assert_eq!(seoul.name.resolve(Locale::EnUs), "Seoul 1");
        assert_eq!(
            seoul.name.resolve(Locale::ZhCn),
            "서울 1",
            "falls back to ko_KR"
        );
        assert_eq!(
            serde_json::to_string(&seoul.name).unwrap(),
            r#"{"ko_KR":"서울 1","en_US":"Seoul 1"}"#
        );
    }

    fn set_mtime(path: &Path, seconds_after_epoch: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds_after_epoch))
            .unwrap();
    }

    #[test]
    fn watcher_reloads_on_mtime_change_and_keeps_the_list_on_invalid_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("servers.toml");
        std::fs::write(&path, base(&[])).unwrap();
        set_mtime(&path, 1_000_000);

        let (mut watcher, catalog) = ServersWatcher::load(&path).unwrap();
        assert_eq!(watcher.path(), path.as_path());
        assert_eq!(catalog.len(), 1);
        assert!(matches!(watcher.poll(), Reload::Unchanged));

        // Same size, new mtime → reload.
        std::fs::write(&path, base(&[("id", "\"kr-9\"")])).unwrap();
        set_mtime(&path, 1_000_010);
        match watcher.poll() {
            Reload::Reloaded(catalog) => assert!(catalog.get("kr-9").is_some()),
            other => panic!("expected a reload, got {other:?}"),
        }
        assert!(matches!(watcher.poll(), Reload::Unchanged));

        // Invalid edit → one failure report, then quiet until the next change.
        std::fs::write(&path, base(&[("region", "\"JP\"")])).unwrap();
        set_mtime(&path, 1_000_020);
        match watcher.poll() {
            Reload::Failed(err) => assert_eq!(err.location(), Some(("kr-1", "region"))),
            other => panic!("expected a failure, got {other:?}"),
        }
        assert!(matches!(watcher.poll(), Reload::Unchanged));

        // Fixed → reload again.
        std::fs::write(&path, base(&[("id", "\"kr-10\"")])).unwrap();
        set_mtime(&path, 1_000_030);
        match watcher.poll() {
            Reload::Reloaded(catalog) => assert!(catalog.get("kr-10").is_some()),
            other => panic!("expected a reload, got {other:?}"),
        }

        // Reverting to a file state that was valid before also reloads after a failure.
        std::fs::write(&path, "not toml [").unwrap();
        set_mtime(&path, 1_000_040);
        assert!(matches!(
            watcher.poll(),
            Reload::Failed(ServersError::Parse(_))
        ));
        std::fs::write(&path, base(&[("id", "\"kr-10\"")])).unwrap();
        set_mtime(&path, 1_000_030);
        assert!(matches!(watcher.poll(), Reload::Reloaded(_)));

        // Deleted → reported once.
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(
            watcher.poll(),
            Reload::Failed(ServersError::Io { .. })
        ));
        assert!(matches!(watcher.poll(), Reload::Unchanged));
    }

    #[test]
    fn initial_load_requires_a_valid_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("servers.toml");
        assert!(matches!(
            ServersWatcher::load(&path),
            Err(ServersError::Io { .. })
        ));
        std::fs::write(&path, base(&[("region", "\"kr\"")])).unwrap();
        assert!(matches!(
            ServersWatcher::load(&path),
            Err(ServersError::Invalid { .. })
        ));
    }

    #[test]
    fn hot_reload_never_replaces_a_list_with_an_emptied_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("servers.toml");
        let two = format!(
            "{}{}",
            base(&[]),
            base(&[("id", "\"kr-2\""), ("url", "\"https://kr2.example.com\"")])
        );
        std::fs::write(&path, &two).unwrap();
        set_mtime(&path, 2_000_000);
        let (mut watcher, catalog) = ServersWatcher::load(&path).unwrap();
        assert_eq!(catalog.len(), 2);

        // Truncated to zero bytes (shell `>`, Set-Content, an editor's first step).
        std::fs::write(&path, "").unwrap();
        set_mtime(&path, 2_000_010);
        match watcher.poll() {
            Reload::Failed(ServersError::Emptied { previous }) => assert_eq!(previous, 2),
            other => panic!("an emptied file must keep the list, got {other:?}"),
        }
        assert!(matches!(watcher.poll(), Reload::Unchanged), "reported once");

        // Whitespace/comments only is just as empty.
        std::fs::write(&path, "# being edited\n\n").unwrap();
        set_mtime(&path, 2_000_020);
        assert!(matches!(
            watcher.poll(),
            Reload::Failed(ServersError::Emptied { previous: 2 })
        ));

        // The finished save is picked up.
        std::fs::write(&path, base(&[("id", "\"kr-9\"")])).unwrap();
        set_mtime(&path, 2_000_030);
        match watcher.poll() {
            Reload::Reloaded(catalog) => assert_eq!(catalog.len(), 1),
            other => panic!("expected a reload, got {other:?}"),
        }
        // Shrinking the list was fine; emptying it is refused again.
        std::fs::write(&path, "").unwrap();
        set_mtime(&path, 2_000_040);
        assert!(matches!(
            watcher.poll(),
            Reload::Failed(ServersError::Emptied { previous: 1 })
        ));
    }

    #[test]
    fn an_empty_initial_file_may_stay_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("servers.toml");
        std::fs::write(&path, "").unwrap();
        set_mtime(&path, 3_000_000);
        let (mut watcher, catalog) = ServersWatcher::load(&path).unwrap();
        assert!(catalog.is_empty());
        std::fs::write(&path, "# nothing yet\n").unwrap();
        set_mtime(&path, 3_000_010);
        assert!(matches!(watcher.poll(), Reload::Reloaded(c) if c.is_empty()));
        std::fs::write(&path, base(&[])).unwrap();
        set_mtime(&path, 3_000_020);
        assert!(matches!(watcher.poll(), Reload::Reloaded(c) if c.len() == 1));
    }

    #[test]
    fn a_read_racing_a_write_is_not_settled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("servers.toml");
        std::fs::write(&path, base(&[])).unwrap();
        set_mtime(&path, 4_000_000);
        let read = FileRead::read(&path).unwrap();
        assert_eq!(read.bytes_read, read.stamp.len);
        assert!(read.is_settled(&path));

        // The file changes after it was read: the read is stale.
        std::fs::write(&path, format!("{}# more\n", base(&[]))).unwrap();
        set_mtime(&path, 4_000_010);
        assert!(!read.is_settled(&path));
        // Fewer bytes than the handle's size (file shrank mid-read).
        let short = FileRead {
            bytes_read: read.stamp.len - 1,
            ..FileRead::read(&path).unwrap()
        };
        assert!(!short.is_settled(&path));
        assert!(FileRead::read(&path).unwrap().is_settled(&path));
    }

    #[test]
    fn reads_are_bounded_and_need_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        // A directory (or FIFO/device) is refused before it is read.
        assert!(matches!(
            load_servers_file(dir.path()),
            Err(ServersError::NotAFile { .. })
        ));
        assert!(matches!(
            ServersWatcher::load(dir.path()),
            Err(ServersError::NotAFile { .. })
        ));
        #[cfg(unix)]
        assert!(matches!(
            load_servers_file(Path::new("/dev/zero")),
            Err(ServersError::NotAFile { .. })
        ));

        let path = dir.path().join("servers.toml");
        let mut big = base(&[]);
        big.push_str(&"#".repeat(usize::try_from(MAX_FILE_BYTES).unwrap()));
        std::fs::write(&path, &big).unwrap();
        assert!(matches!(
            load_servers_file(&path),
            Err(ServersError::TooLarge { .. })
        ));
        // Exactly at the cap is fine.
        big.truncate(usize::try_from(MAX_FILE_BYTES).unwrap());
        std::fs::write(&path, &big).unwrap();
        assert_eq!(load_servers_file(&path).unwrap().len(), 1);

        std::fs::write(&path, b"\xff\xfe[[server]]").unwrap();
        assert!(matches!(
            load_servers_file(&path),
            Err(ServersError::Parse(_))
        ));
    }
}
