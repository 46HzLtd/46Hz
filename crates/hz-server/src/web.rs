//! Static web UI (spec-tests-infra §6.3). With feature `embed-web` the
//! Next.js export (`apps/web/out`, built with `trailingSlash: true`) is
//! compiled into the binary and served at `/`; without it non-API paths 404.
//!
//! Resolution for path P (percent-decoded; `..`, backslashes and NUL are
//! refused): exact file → `P/index.html` → `P.html` → dynamic-route
//! placeholder fallbacks (`/letters/*`, `/reply/*`, `/admin/letters/*`,
//! `/admin/replies/*` → the `_` page, including its `.txt` RSC payloads) →
//! `404.html` with status 404. `/api/*` never reaches the UI.
//!
//! **Page CSP**: every HTML file is served with its own
//! `Content-Security-Policy` ([`crate::security::page_csp`]) that allows its
//! inline scripts by SHA-256 hash. The hashes are computed here from the very
//! bytes being served ([`inline_script_hashes`]), not from a list made at
//! build time, so they can never drift from the export (a rebuilt or patched
//! `out/`, a page another build step touched); the scan costs well under a
//! millisecond per page.
//!
//! **Compression**: `apps/web/scripts/build-export.mjs` compresses the
//! export's text assets (brotli at its highest quality, and gzip) and its
//! uncompressed fonts (brotli only) once at build time, into the
//! content-addressed store
//! [`PRECOMPRESSED_DIR`]`/<sha256 of the file>.br|gz`. A request whose
//! `Accept-Encoding` allows one gets it with `Content-Encoding` (and every
//! response of a file that has variants carries `Vary: Accept-Encoding`); the
//! caching headers stay those of the file itself. Precompression costs no CPU
//! per request and gets better ratios than on-the-fly compression could
//! afford, and a variant is looked up by the hash of the bytes it stands for,
//! so a stale one is never served. Only the web export is compressed: no
//! `/api/*` response is (BREACH on secret-bearing JSON; SSE must not be
//! buffered).

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::security::page_csp;

/// Read-only file tree of the web export (embedded, or a test double).
pub trait AssetSource: Send + Sync + 'static {
    /// `path` is relative (`index.html`, `_next/static/x.js`).
    fn get(&self, path: &str) -> Option<Cow<'static, [u8]>>;

    /// SHA-256 of the file at `path` when the source knows it without hashing
    /// (the embedded export: computed when it was compiled in). `None` → the
    /// caller hashes the bytes.
    fn sha256(&self, _path: &str) -> Option<[u8; 32]> {
        None
    }
}

/// Dynamic segments exported as a `_` placeholder page.
pub const SPA_PREFIXES: &[&str] = &["admin/letters/", "admin/replies/", "letters/", "reply/"];

/// The store of build-time compressed variants (`<sha256 hex>.br` / `.gz`,
/// written by `apps/web/scripts/build-export.mjs`). Never served by path.
pub const PRECOMPRESSED_DIR: &str = "_precompressed";

/// In-memory asset tree (tests, tools).
#[derive(Debug, Clone, Default)]
pub struct MemoryAssets(pub std::collections::BTreeMap<String, Vec<u8>>);

impl MemoryAssets {
    pub fn with(mut self, path: &str, body: &str) -> Self {
        self.0.insert(path.to_owned(), body.as_bytes().to_vec());
        self
    }
}

impl AssetSource for MemoryAssets {
    fn get(&self, path: &str) -> Option<Cow<'static, [u8]>> {
        self.0.get(path).map(|b| Cow::Owned(b.clone()))
    }
}

#[cfg(feature = "embed-web")]
mod embedded {
    use std::borrow::Cow;

    #[derive(rust_embed::RustEmbed)]
    #[folder = "../../apps/web/out"]
    #[allow_missing = true]
    struct WebExport;

    /// The export compiled into the binary.
    #[derive(Debug, Clone, Copy, Default)]
    pub struct EmbeddedWeb;

    impl super::AssetSource for EmbeddedWeb {
        fn get(&self, path: &str) -> Option<Cow<'static, [u8]>> {
            WebExport::get(path).map(|f| f.data)
        }

        fn sha256(&self, path: &str) -> Option<[u8; 32]> {
            WebExport::get(path).map(|f| f.metadata.sha256_hash())
        }
    }

    impl EmbeddedWeb {
        /// Every embedded path (relative, `/`-separated).
        pub fn paths() -> impl Iterator<Item = Cow<'static, str>> {
            WebExport::iter()
        }
    }
}

#[cfg(feature = "embed-web")]
pub use embedded::EmbeddedWeb;

/// The embedded export when built with `embed-web`.
pub fn embedded_assets() -> Option<Arc<dyn AssetSource>> {
    #[cfg(feature = "embed-web")]
    {
        Some(Arc::new(EmbeddedWeb))
    }
    #[cfg(not(feature = "embed-web"))]
    {
        None
    }
}

fn percent_decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Normalized relative path, or `None` for traversal attempts.
pub fn sanitize(path: &str) -> Option<String> {
    let decoded = percent_decode(path)?;
    if decoded.contains(['\\', '\0']) {
        return None;
    }
    let mut parts = Vec::new();
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => return None,
            other => parts.push(other),
        }
    }
    let mut joined = parts.join("/");
    if decoded.ends_with('/') && !joined.is_empty() {
        joined.push('/');
    }
    Some(joined)
}

/// The asset to serve for `path` and its status (200, or 404 for `404.html`).
pub fn resolve(source: &dyn AssetSource, path: &str) -> Option<(String, StatusCode)> {
    let rel = sanitize(path)?;
    let trimmed = rel.trim_end_matches('/');
    let mut candidates = Vec::new();
    if trimmed.split('/').next() == Some(PRECOMPRESSED_DIR) {
        // The variant store is reached through the files it stands for only.
    } else if trimmed.is_empty() {
        candidates.push("index.html".to_owned());
    } else {
        if !rel.ends_with('/') {
            candidates.push(trimmed.to_owned());
        }
        candidates.push(format!("{trimmed}/index.html"));
        candidates.push(format!("{trimmed}.html"));
    }
    for prefix in SPA_PREFIXES {
        let Some(rest) = rel.strip_prefix(prefix) else {
            continue;
        };
        let (segment, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if segment.is_empty() || segment == "_" {
            continue;
        }
        let tail = tail.trim_end_matches('/');
        candidates.push(if tail.is_empty() {
            format!("{prefix}_/index.html")
        } else {
            format!("{prefix}_/{tail}")
        });
        break;
    }
    if let Some(found) = candidates.into_iter().find(|c| source.get(c).is_some()) {
        return Some((found, StatusCode::OK));
    }
    source
        .get("404.html")
        .map(|_| ("404.html".to_owned(), StatusCode::NOT_FOUND))
}

fn content_type(path: &str) -> HeaderValue {
    let ext = path.rsplit('.').next().unwrap_or("");
    let mime = match ext {
        "html" => "text/html; charset=utf-8".to_owned(),
        "txt" => "text/plain; charset=utf-8".to_owned(),
        "otf" => "font/otf".to_owned(),
        "woff2" => "font/woff2".to_owned(),
        "js" | "mjs" => "text/javascript; charset=utf-8".to_owned(),
        "css" => "text/css; charset=utf-8".to_owned(),
        "json" | "webmanifest" => "application/json".to_owned(),
        _ => mime_guess::from_path(path)
            .first_or_octet_stream()
            .essence_str()
            .to_owned(),
    };
    HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream"))
}

fn cache_control(path: &str) -> &'static str {
    if path.starts_with("_next/static/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

// ───────────────────────── inline scripts (page CSP) ─────────────────────────

/// The `<script>` elements of an HTML document, as a browser's tokenizer
/// finds them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScriptScan<'a> {
    /// The text of every inline script (no `src`), as written in the file.
    pub inline: Vec<&'a [u8]>,
    /// How many scripts have a `src` (allowed by `'self'`, never hashed).
    pub external: usize,
}

/// Elements whose content is text up to their own end tag (a `<script>`
/// inside one is not an element; `noscript` because pages run with
/// scripting on).
const RAW_TEXT_ELEMENTS: &[&[u8]] = &[
    b"style",
    b"textarea",
    b"title",
    b"xmp",
    b"iframe",
    b"noembed",
    b"noframes",
    b"noscript",
];

fn is_space(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

fn eq_ci_at(html: &[u8], at: usize, needle: &[u8]) -> bool {
    html.get(at..at + needle.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(needle))
}

/// A tag name of `len` bytes at `at` ends here (whitespace, `/` or `>`).
fn tag_name_ends(html: &[u8], at: usize) -> bool {
    html.get(at)
        .is_some_and(|&b| is_space(b) || b == b'/' || b == b'>')
}

/// Index just past the next `>` at or after `from` (or the end).
fn past_gt(html: &[u8], from: usize) -> usize {
    html.get(from..)
        .and_then(|rest| rest.iter().position(|&b| b == b'>'))
        .map_or(html.len(), |p| from + p + 1)
}

/// Index just past a comment whose `<!--` ends right before `from`
/// (`-->`, `--!>`, or the abrupt `<!-->` / `<!--->`).
fn comment_end(html: &[u8], from: usize) -> usize {
    let rest = &html[from.min(html.len())..];
    if rest.starts_with(b">") {
        return from + 1;
    }
    if rest.starts_with(b"->") {
        return from + 2;
    }
    let mut i = from;
    while i < html.len() {
        if html[i..].starts_with(b"-->") {
            return i + 3;
        }
        if html[i..].starts_with(b"--!>") {
            return i + 4;
        }
        i += 1;
    }
    html.len()
}

/// The attributes of a start tag from `from` (just past its name): the index
/// just past its `>` and whether it has a `src` attribute. Quoted values may
/// hold `>`. `None` when the input ends inside the tag (no element then).
fn start_tag(html: &[u8], from: usize) -> Option<(usize, bool)> {
    let n = html.len();
    let mut i = from;
    let mut has_src = false;
    loop {
        while i < n && (is_space(html[i]) || html[i] == b'/') {
            i += 1;
        }
        if i >= n {
            return None;
        }
        if html[i] == b'>' {
            return Some((i + 1, has_src));
        }
        // Attribute name (a leading `=` belongs to it).
        let name_start = i;
        i += 1;
        while i < n && !is_space(html[i]) && !matches!(html[i], b'/' | b'>' | b'=') {
            i += 1;
        }
        if html[name_start..i].eq_ignore_ascii_case(b"src") {
            has_src = true;
        }
        while i < n && is_space(html[i]) {
            i += 1;
        }
        if i < n && html[i] == b'=' {
            i += 1;
            while i < n && is_space(html[i]) {
                i += 1;
            }
            match html.get(i) {
                None => return None,
                Some(&quote @ (b'"' | b'\'')) => {
                    i += 1;
                    while i < n && html[i] != quote {
                        i += 1;
                    }
                    if i >= n {
                        return None;
                    }
                    i += 1;
                }
                Some(b'>') => return Some((i + 1, has_src)),
                Some(_) => {
                    while i < n && !is_space(html[i]) && html[i] != b'>' {
                        i += 1;
                    }
                }
            }
        }
    }
}

/// `</name` followed by whitespace, `/` or `>` at `at`.
fn end_tag_at(html: &[u8], at: usize, name: &[u8]) -> bool {
    html.get(at..at + 2) == Some(b"</")
        && eq_ci_at(html, at + 2, name)
        && tag_name_ends(html, at + 2 + name.len())
}

/// The end of a script's text starting at `from` and the index past its end
/// tag, following the tokenizer's script data states (`<!--` escapes, and a
/// `<script>` inside an escaped section that the next `</script>` closes).
fn script_text_end(html: &[u8], from: usize) -> (usize, usize) {
    #[derive(PartialEq)]
    enum State {
        Data,
        Escaped,
        DoubleEscaped,
    }
    let n = html.len();
    let mut state = State::Data;
    let mut i = from;
    while i < n {
        let dashes_before = i >= from + 2 && &html[i - 2..i] == b"--";
        match state {
            State::Data => {
                if html[i..].starts_with(b"<!--") {
                    state = State::Escaped;
                    i += 4;
                    continue;
                }
                if end_tag_at(html, i, b"script") {
                    return (i, past_gt(html, i + 8));
                }
            }
            State::Escaped => {
                if html[i] == b'>' && dashes_before {
                    state = State::Data;
                } else if end_tag_at(html, i, b"script") {
                    return (i, past_gt(html, i + 8));
                } else if html[i] == b'<'
                    && eq_ci_at(html, i + 1, b"script")
                    && tag_name_ends(html, i + 7)
                {
                    state = State::DoubleEscaped;
                    i += 7;
                    continue;
                }
            }
            State::DoubleEscaped => {
                if html[i] == b'>' && dashes_before {
                    state = State::Data;
                } else if end_tag_at(html, i, b"script") {
                    state = State::Escaped;
                    i += 8;
                    continue;
                }
            }
        }
        i += 1;
    }
    (n, n)
}

/// Index just past the end tag of the raw text element `name` whose content
/// starts at `from`.
fn raw_text_end(html: &[u8], from: usize, name: &[u8]) -> usize {
    let mut i = from;
    while i < html.len() {
        if end_tag_at(html, i, name) {
            return past_gt(html, i + 2 + name.len());
        }
        i += 1;
    }
    html.len()
}

/// Finds the `<script>` elements of `html` the way the HTML tokenizer does:
/// comments, doctype, attribute values (quoted `>` included) and the text of
/// raw text elements are skipped; a script's text ends at its `</script>`
/// following the script data escape rules.
pub fn scan_scripts(html: &[u8]) -> ScriptScan<'_> {
    let mut scan = ScriptScan::default();
    let n = html.len();
    let mut i = 0;
    while let Some(offset) = html[i..].iter().position(|&b| b == b'<') {
        let at = i + offset;
        match html.get(at + 1).copied() {
            Some(b'!') if html[at..].starts_with(b"<!--") => i = comment_end(html, at + 4),
            Some(b'!' | b'?') => i = past_gt(html, at + 2),
            Some(b'/') if html.get(at + 2).is_some_and(u8::is_ascii_alphabetic) => {
                i = past_gt(html, at + 2);
            }
            Some(c) if c.is_ascii_alphabetic() => {
                let mut name_end = at + 1;
                while name_end < n
                    && !is_space(html[name_end])
                    && !matches!(html[name_end], b'/' | b'>')
                {
                    name_end += 1;
                }
                let name = &html[at + 1..name_end];
                let Some((content, has_src)) = start_tag(html, name_end) else {
                    break;
                };
                if name.eq_ignore_ascii_case(b"script") {
                    let (text_end, resume) = script_text_end(html, content);
                    if has_src {
                        scan.external += 1;
                    } else {
                        scan.inline.push(&html[content.min(text_end)..text_end]);
                    }
                    i = resume;
                } else if name.eq_ignore_ascii_case(b"plaintext") {
                    break;
                } else if RAW_TEXT_ELEMENTS
                    .iter()
                    .any(|raw| name.eq_ignore_ascii_case(raw))
                {
                    i = raw_text_end(html, content, name);
                } else {
                    i = content;
                }
            }
            _ => i = at + 1,
        }
        if i >= n {
            break;
        }
    }
    scan
}

/// `'sha256-…'` of one inline script's text as a browser hashes it: the
/// UTF-8 text after the input stream turned CR LF and lone CR into LF (and
/// the tokenizer a NUL into U+FFFD).
pub fn script_hash(text: &[u8]) -> String {
    let normalized: Cow<'_, [u8]> = if text.iter().any(|&b| b == b'\r' || b == 0) {
        let mut out = Vec::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            match text[i] {
                b'\r' => {
                    out.push(b'\n');
                    if text.get(i + 1) == Some(&b'\n') {
                        i += 1;
                    }
                }
                0 => out.extend_from_slice("\u{FFFD}".as_bytes()),
                b => out.push(b),
            }
            i += 1;
        }
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    };
    let digest = ring::digest::digest(&ring::digest::SHA256, &normalized);
    format!("'sha256-{}'", BASE64.encode(digest.as_ref()))
}

/// The distinct `'sha256-…'` sources of the inline scripts of `html`, in
/// document order.
pub fn inline_script_hashes(html: &[u8]) -> Vec<String> {
    let mut hashes: Vec<String> = Vec::new();
    for text in scan_scripts(html).inline {
        let hash = script_hash(text);
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    hashes
}

// ─────────────────────────── precompressed variants ───────────────────────────

/// A `Content-Encoding` the export is precompressed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentEncoding {
    Brotli,
    Gzip,
}

impl ContentEncoding {
    /// The `Content-Encoding` / `Accept-Encoding` token.
    pub const fn token(self) -> &'static str {
        match self {
            Self::Brotli => "br",
            Self::Gzip => "gzip",
        }
    }

    /// The file extension in [`PRECOMPRESSED_DIR`].
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Brotli => "br",
            Self::Gzip => "gz",
        }
    }
}

/// The encodings `Accept-Encoding` allows (q > 0), preferred first: higher
/// q-value, then brotli before gzip. `*` stands for both when they are not
/// named; no header allows neither.
pub fn accepted_encodings(headers: &HeaderMap) -> Vec<ContentEncoding> {
    let (mut br, mut gzip, mut any) = (None::<f32>, None::<f32>, None::<f32>);
    for value in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
    {
        for item in value.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
            let q = parts
                .filter_map(|p| p.split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("q"))
                .map_or(Some(1.0), |(_, v)| v.trim().parse::<f32>().ok())
                .filter(|q| q.is_finite())
                .map_or(0.0, |q| q.clamp(0.0, 1.0));
            let slot = match coding.as_str() {
                "br" => &mut br,
                "gzip" | "x-gzip" => &mut gzip,
                "*" => &mut any,
                _ => continue,
            };
            *slot = Some(slot.map_or(q, |seen| seen.max(q)));
        }
    }
    let br = br.or(any).unwrap_or(0.0);
    let gzip = gzip.or(any).unwrap_or(0.0);
    let mut accepted = Vec::with_capacity(2);
    if br > 0.0 {
        accepted.push(ContentEncoding::Brotli);
    }
    if gzip > 0.0 {
        if gzip > br {
            accepted.insert(0, ContentEncoding::Gzip);
        } else {
            accepted.push(ContentEncoding::Gzip);
        }
    }
    accepted
}

/// The store path of the `encoding` variant of the file whose SHA-256 is
/// `digest`.
pub fn variant_path(digest: &[u8; 32], encoding: ContentEncoding) -> String {
    let mut path = String::with_capacity(PRECOMPRESSED_DIR.len() + 68);
    path.push_str(PRECOMPRESSED_DIR);
    path.push('/');
    for byte in digest {
        let _ = write!(path, "{byte:02x}");
    }
    path.push('.');
    path.push_str(encoding.extension());
    path
}

/// SHA-256 of `bytes` (the key of a file's variants in [`PRECOMPRESSED_DIR`]).
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

/// GET/HEAD response for `path` from `source` (`None` → caller 404s), in the
/// encoding `request`'s `Accept-Encoding` prefers among the precompressed
/// variants, with the per-page CSP on HTML.
pub fn serve(
    source: &dyn AssetSource,
    method: &Method,
    path: &str,
    request: &HeaderMap,
) -> Option<Response> {
    if method != Method::GET && method != Method::HEAD {
        return None;
    }
    let (asset, status) = resolve(source, path)?;
    let identity = source.get(&asset)?;
    let csp = asset
        .ends_with(".html")
        .then(|| page_csp(&inline_script_hashes(&identity)));
    let digest = source.sha256(&asset).unwrap_or_else(|| sha256(&identity));
    let chosen = accepted_encodings(request)
        .into_iter()
        .find_map(|encoding| {
            source
                .get(&variant_path(&digest, encoding))
                .map(|bytes| (encoding, bytes))
        });
    let has_variants = chosen.is_some()
        || [ContentEncoding::Brotli, ContentEncoding::Gzip]
            .into_iter()
            .any(|encoding| source.get(&variant_path(&digest, encoding)).is_some());
    let (encoding, bytes) = match chosen {
        Some((encoding, bytes)) => (Some(encoding), bytes),
        None => (None, identity),
    };
    let mut response = if method == Method::HEAD {
        Response::new(Body::empty())
    } else {
        Body::from(bytes).into_response()
    };
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, content_type(&asset));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control(&asset)),
    );
    if let Some(encoding) = encoding {
        headers.insert(
            header::CONTENT_ENCODING,
            HeaderValue::from_static(encoding.token()),
        );
    }
    if has_variants {
        headers.append(header::VARY, HeaderValue::from_static("accept-encoding"));
    }
    if let Some(csp) = csp.and_then(|csp| HeaderValue::from_str(&csp).ok()) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> MemoryAssets {
        MemoryAssets::default()
            .with("index.html", "home")
            .with("404.html", "missing")
            .with("write/index.html", "write")
            .with("letters/_/index.html", "letter-shell")
            .with("letters/_/index.txt", "letter-rsc")
            .with("reply/_/index.html", "reply-shell")
            .with("admin/letters/_/index.html", "admin-letter-shell")
            .with("admin/replies/_/index.html", "admin-reply-shell")
            .with("admin/index.html", "admin")
            .with("_next/static/chunks/app.js", "js")
            .with("fonts/a.otf", "font")
    }

    fn hit(path: &str) -> Option<(String, StatusCode)> {
        resolve(&site(), path)
    }

    #[test]
    fn resolution_order_and_fallbacks() {
        assert_eq!(hit("/"), Some(("index.html".into(), StatusCode::OK)));
        assert_eq!(
            hit("/write"),
            Some(("write/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/write/"),
            Some(("write/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/letters/abc123/"),
            Some(("letters/_/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/letters/abc123/index.txt"),
            Some(("letters/_/index.txt".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/reply/xyz"),
            Some(("reply/_/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/admin/letters/l1"),
            Some(("admin/letters/_/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/admin/replies/r1/"),
            Some(("admin/replies/_/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/admin"),
            Some(("admin/index.html".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/_next/static/chunks/app.js"),
            Some(("_next/static/chunks/app.js".into(), StatusCode::OK))
        );
        assert_eq!(
            hit("/nope"),
            Some(("404.html".into(), StatusCode::NOT_FOUND))
        );
        assert_eq!(
            hit("/letters/_/missing.txt"),
            Some(("404.html".into(), StatusCode::NOT_FOUND))
        );
    }

    #[test]
    fn traversal_is_refused() {
        assert_eq!(hit("/../secret"), None);
        assert_eq!(hit("/a/%2e%2e/b"), None);
        assert_eq!(hit("/a\\b"), None);
        assert_eq!(hit("/a%5cb"), None);
        assert_eq!(hit("/%zz"), None);
        assert_eq!(sanitize("/a//b/./c").as_deref(), Some("a/b/c"));
    }

    fn get(source: &dyn AssetSource, path: &str) -> Response {
        serve(source, &Method::GET, path, &HeaderMap::new()).unwrap()
    }

    #[test]
    fn headers_and_methods() {
        let ok = get(&site(), "/_next/static/chunks/app.js");
        assert_eq!(
            ok.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert_eq!(
            ok.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        assert!(ok.headers().get(header::CONTENT_SECURITY_POLICY).is_none());
        let html = serve(&site(), &Method::HEAD, "/", &HeaderMap::new()).unwrap();
        assert_eq!(html.headers()[header::CACHE_CONTROL], "no-cache");
        assert_eq!(
            html.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(
            html.headers()[header::CONTENT_SECURITY_POLICY],
            crate::security::HTML_CSP,
            "a page without inline scripts allows none"
        );
        let font = get(&site(), "/fonts/a.otf");
        assert_eq!(font.headers()[header::CONTENT_TYPE], "font/otf");
        assert!(serve(&site(), &Method::POST, "/", &HeaderMap::new()).is_none());
        assert_eq!(get(&site(), "/missing").status(), StatusCode::NOT_FOUND);
    }

    // ── inline scripts ──

    #[test]
    fn script_hashes_match_what_browsers_compute() {
        // Reference values: Node's crypto (`sha256`, base64) of the same text.
        assert_eq!(
            script_hash(b"alert(1)"),
            "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='"
        );
        assert_eq!(
            script_hash(b""),
            "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='"
        );
        // The input stream turns CR LF and lone CR into LF before hashing.
        let lf = "'sha256-fhj3NzEbLcOy8mndeDlrA1HxT7Zu+oefdoyyMYGIPHg='";
        assert_eq!(script_hash(b"a\nb"), lf);
        assert_eq!(script_hash(b"a\r\nb"), lf);
        assert_eq!(script_hash(b"a\rb"), lf);
    }

    fn inline(html: &str) -> Vec<String> {
        scan_scripts(html.as_bytes())
            .inline
            .iter()
            .map(|t| String::from_utf8_lossy(t).into_owned())
            .collect()
    }

    #[test]
    fn scripts_are_found_as_the_tokenizer_finds_them() {
        let html = concat!(
            "<!DOCTYPE html><html><head>",
            "<script id=\"hz-boot\">(function(){var a=1>0})()</script>",
            "<SCRIPT type='module' data-x=\"a>b\">mod()</SCRIPT >",
            "<script src=\"/_next/static/chunks/a.js\" async=\"\"></script>",
            "<script\tsrc=/b.js>ignored()</script>",
            "<script/>selfClosingIsNot()</script>",
            "<!-- <script>commented()</script> -->",
            "<style>.a::after{content:\"<script>\"}</style>",
            "<title>&lt;script&gt; <script>notInTitle()</script></title>",
            "<noscript><script>neverRuns()</script></noscript>",
            "<textarea><script>text()</script></textarea>",
            "<div title=\"<script>attr()</script>\" data-y='>'></div>",
            "<scripts>notAScript</scripts>",
            "</head><body>",
            "<script><!--<script>doubleEscaped()</script>--></script>",
            "<script>$RV=function(){};</script>",
            "<script>last()",
        );
        let scan = scan_scripts(html.as_bytes());
        assert_eq!(scan.external, 2);
        assert_eq!(
            inline(html),
            [
                "(function(){var a=1>0})()",
                "mod()",
                "selfClosingIsNot()",
                "<!--<script>doubleEscaped()</script>-->",
                "$RV=function(){};",
                "last()",
            ]
        );
        // `<!-->` closes an escape at once; a `-->` outside one is text.
        assert_eq!(
            inline("<script><!-->a</script><script>b-->c</script>"),
            ["<!-->a", "b-->c"]
        );
        assert_eq!(inline("<p>no scripts</p><!-- x"), Vec::<String>::new());
        assert_eq!(
            inline("<script"),
            Vec::<String>::new(),
            "no tag without a name end"
        );
    }

    #[test]
    fn pages_allow_exactly_their_own_inline_scripts() {
        let page = "<html><script>alert(1)</script><script src=\"/a.js\"></script>\
                    <script>alert(1)</script><script>boot()</script></html>";
        let source = MemoryAssets::default().with("index.html", page);
        let response = get(&source, "/");
        let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            csp,
            page_csp(&[script_hash(b"alert(1)"), script_hash(b"boot()")]),
            "one hash per distinct script, in document order"
        );
        assert!(csp.contains(
            "script-src 'self' 'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI=' 'sha256-"
        ));
        assert!(csp.contains("'unsafe-inline'; style-src"), "{csp}");
        assert!(csp.contains("base-uri 'none'"), "{csp}");
    }

    // ── precompressed variants ──

    fn compressed_site() -> MemoryAssets {
        let js = "console.log('a fairly long chunk of script')";
        let html = "<html><script>alert(1)</script></html>";
        let mut site = MemoryAssets::default()
            .with("index.html", html)
            .with("404.html", "missing")
            .with("_next/static/chunks/a.js", js)
            .with("only-gzip.css", "body{}")
            .with("plain.txt", "no variants");
        for (body, encodings) in [
            (js, &["br", "gz"][..]),
            (html, &["br", "gz"][..]),
            ("body{}", &["gz"][..]),
        ] {
            for ext in encodings {
                let encoding = if *ext == "br" {
                    ContentEncoding::Brotli
                } else {
                    ContentEncoding::Gzip
                };
                site = site.with(
                    &variant_path(&sha256(body.as_bytes()), encoding),
                    &format!("{ext}:{body}"),
                );
            }
        }
        site
    }

    fn with_accept(value: &'static str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
        h
    }

    async fn body_of(response: Response) -> String {
        let bytes = http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap()
            .to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[test]
    fn accept_encoding_negotiation() {
        use ContentEncoding::{Brotli, Gzip};
        let accepted = |v: &'static str| accepted_encodings(&with_accept(v));
        assert!(accepted_encodings(&HeaderMap::new()).is_empty());
        assert_eq!(accepted("gzip, deflate, br, zstd"), [Brotli, Gzip]);
        assert_eq!(accepted("gzip, deflate"), [Gzip]);
        assert_eq!(accepted("br;q=0.5, gzip;q=0.8"), [Gzip, Brotli]);
        assert_eq!(accepted("br;q=0, gzip"), [Gzip]);
        assert_eq!(accepted("BR ; Q=1"), [Brotli]);
        assert_eq!(accepted("*"), [Brotli, Gzip]);
        assert_eq!(accepted("*;q=0.1, gzip;q=0"), [Brotli]);
        assert!(accepted("identity").is_empty());
        assert_eq!(accepted("br;q=nonsense, x-gzip"), [Gzip]);
    }

    #[tokio::test]
    async fn precompressed_variants_by_accept_encoding() {
        let site = compressed_site();
        let serve_with = |path: &str, accept: &'static str| {
            serve(&site, &Method::GET, path, &with_accept(accept)).unwrap()
        };

        let br = serve_with("/_next/static/chunks/a.js", "gzip, deflate, br");
        assert_eq!(br.headers()[header::CONTENT_ENCODING], "br");
        assert_eq!(br.headers()[header::VARY], "accept-encoding");
        assert_eq!(
            br.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable",
            "the caching of the file itself"
        );
        assert_eq!(
            br.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        assert!(body_of(br).await.starts_with("br:console.log"));

        let gz = serve_with("/_next/static/chunks/a.js", "gzip, deflate");
        assert_eq!(gz.headers()[header::CONTENT_ENCODING], "gzip");
        assert!(body_of(gz).await.starts_with("gz:console.log"));

        // No encoding accepted: the file itself, still `Vary`.
        let identity = get(&site, "/_next/static/chunks/a.js");
        assert!(identity.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(identity.headers()[header::VARY], "accept-encoding");
        assert!(body_of(identity).await.starts_with("console.log"));

        // Only a gzip variant: a brotli-only client gets the file itself.
        let css = serve_with("/only-gzip.css", "br");
        assert!(css.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(css.headers()[header::VARY], "accept-encoding");
        let css = serve_with("/only-gzip.css", "br, gzip");
        assert_eq!(css.headers()[header::CONTENT_ENCODING], "gzip");

        // No variants at all: no `Vary`.
        let plain = serve_with("/plain.txt", "br, gzip");
        assert!(plain.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(plain.headers().get(header::VARY).is_none());

        // A compressed page keeps the CSP of its own (identity) bytes; HEAD
        // answers with the same headers and no body.
        let page = serve_with("/", "br");
        assert_eq!(page.headers()[header::CONTENT_ENCODING], "br");
        assert_eq!(
            page.headers()[header::CONTENT_SECURITY_POLICY],
            page_csp(&[script_hash(b"alert(1)")]).as_str()
        );
        let head = serve(&site, &Method::HEAD, "/", &with_accept("br")).unwrap();
        assert_eq!(head.headers()[header::CONTENT_ENCODING], "br");
        assert!(body_of(head).await.is_empty());

        // The store itself is not served by path.
        let digest = sha256(b"console.log('a fairly long chunk of script')");
        let direct = get(
            &site,
            &format!("/{}", variant_path(&digest, ContentEncoding::Brotli)),
        );
        assert_eq!(direct.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            get(&site, "/_precompressed/").status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn variant_paths_are_content_addressed() {
        let path = variant_path(&sha256(b""), ContentEncoding::Brotli);
        assert_eq!(
            path,
            "_precompressed/e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855.br"
        );
        assert!(variant_path(&sha256(b""), ContentEncoding::Gzip).ends_with("b855.gz"));
    }

    // ── the real export ──

    /// The export on disk (what `embed-web` compiles in).
    struct DirAssets(std::path::PathBuf);

    impl AssetSource for DirAssets {
        fn get(&self, path: &str) -> Option<Cow<'static, [u8]>> {
            std::fs::read(self.0.join(path)).ok().map(Cow::Owned)
        }
    }

    fn html_files(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                html_files(&path, base, out);
            } else if path.extension().is_some_and(|e| e == "html") {
                let rel = path.strip_prefix(base).unwrap().to_string_lossy();
                out.push(rel.replace('\\', "/"));
            }
        }
    }

    /// Counts `<script` start tags the plain way (any case, followed by a
    /// tag name end): the scanner must account for every one of them.
    fn script_tags(html: &[u8]) -> usize {
        (0..html.len())
            .filter(|&i| eq_ci_at(html, i, b"<script") && tag_name_ends(html, i + 7))
            .count()
    }

    /// Fails when an inline script of an exported page has no hash in the
    /// CSP that page is served with.
    fn check_export(source: &dyn AssetSource, pages: &[String]) {
        assert!(pages.iter().any(|p| p == "index.html"), "{pages:?}");
        let mut inline_total = 0;
        for page in pages {
            let response = get(source, &format!("/{page}"));
            let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .to_owned();
            let script_src: Vec<&str> = csp
                .split(';')
                .map(str::trim)
                .find(|d| d.starts_with("script-src "))
                .unwrap()
                .split_whitespace()
                .collect();
            let html = source.get(page).unwrap();
            let scan = scan_scripts(&html);
            assert_eq!(
                script_tags(&html),
                scan.inline.len() + scan.external,
                "{page}: a <script> tag the scanner did not account for"
            );
            for text in &scan.inline {
                // Hashed independently of `script_hash`.
                let normalized = String::from_utf8_lossy(text)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                let digest = ring::digest::digest(&ring::digest::SHA256, normalized.as_bytes());
                let source_expr = format!("'sha256-{}'", BASE64.encode(digest.as_ref()));
                assert!(
                    script_src.contains(&source_expr.as_str()),
                    "{page}: inline script {source_expr} is not in its CSP"
                );
            }
            assert_eq!(
                script_src.contains(&"'unsafe-inline'"),
                !scan.inline.is_empty(),
                "{page}: 'unsafe-inline' only as the fallback next to hashes"
            );
            assert!(script_src.contains(&"'self'"), "{page}");
            assert!(csp.contains("base-uri 'none'"), "{page}");
            inline_total += scan.inline.len();
        }
        assert!(inline_total > 0, "the export has inline scripts to check");
    }

    #[test]
    fn every_inline_script_of_the_export_is_in_its_page_csp() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/out");
        if !out.join("index.html").is_file() {
            eprintln!(
                "skipped: no web export at {} (npm run build:web:export)",
                out.display()
            );
            return;
        }
        let mut pages = Vec::new();
        html_files(&out, &out, &mut pages);
        check_export(&DirAssets(out), &pages);
    }

    #[cfg(feature = "embed-web")]
    #[test]
    fn every_inline_script_of_the_embedded_export_is_in_its_page_csp() {
        let pages: Vec<String> = EmbeddedWeb::paths()
            .filter(|p| p.ends_with(".html"))
            .map(|p| p.into_owned())
            .collect();
        if pages.is_empty() {
            eprintln!("skipped: the binary embeds no web export");
            return;
        }
        check_export(&EmbeddedWeb, &pages);
    }
}
