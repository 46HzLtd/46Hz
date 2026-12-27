//! Response hardening (contract §9, spec-tests-infra §6.3) and request plumbing.
//!
//! - [`security_headers`]: on every response `X-Content-Type-Options`,
//!   `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`,
//!   `Permissions-Policy`, `X-Permitted-Cross-Domain-Policies`,
//!   `Cross-Origin-Resource-Policy: same-origin`, HSTS over https; HTML gets
//!   the page CSP (the web export sets its own per-page CSP with the hashes
//!   of its inline scripts, [`page_csp`]), `Cross-Origin-Opener-Policy:
//!   same-origin` and `Accept-CH`; `/api/*` gets
//!   `default-src 'none'` and `Cache-Control: no-store` (unless set, e.g. SSE).
//! - [`cors_layer`]: credentialed CORS for `HZ_CORS_ORIGINS` only.
//! - [`origin_guard`]: Fetch Metadata resource isolation for `/api/v1/*`
//!   ([`fetch_metadata_allowed`]) and CSRF defence for mutating requests
//!   carrying `Origin`.
//! - [`request_id`]: `X-Request-Id` (valid incoming id kept, else generated).

use axum::extract::{FromRef, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ring::rand::{SecureRandom, SystemRandom};
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::config::ServerConfig;
use crate::cookies::is_https;
use crate::device::ACCEPT_CH;
use crate::error::ApiError;
use crate::state::AppState;

/// CSP for an HTML page without inline scripts: [`page_csp`] with no hashes.
/// Scripts load from this origin only (the `/_next` chunks); no
/// `'unsafe-eval'`, no `<base>`. `connect-src` is this origin only: the web
/// client talks to `/api/v1/*` and its event stream over the same origin and
/// opens no WebSocket, so a bare `ws:`/`wss:` (which would allow any host)
/// would only give an injected script a way out.
pub const HTML_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'";
/// The directives of [`HTML_CSP`] around `script-src`.
const HTML_CSP_HEAD: &str = "default-src 'self'; script-src 'self'";
const HTML_CSP_TAIL: &str = "; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'";
/// CSP for JSON / SSE API responses.
pub const API_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const PERMISSIONS_POLICY: &str = "camera=(), microphone=(), geolocation=(), browsing-topics=()";
pub const HSTS: &str = "max-age=63072000; includeSubDomains; preload";
pub const REQUEST_ID_HEADER: &str = "x-request-id";
pub const CLEAR_SITE_DATA_HEADER: HeaderName = HeaderName::from_static("clear-site-data");
/// Logout cleanup directive so browsers clear cookies, web storage, and cached pages together.
pub const CLEAR_SITE_DATA_LOGOUT: &str = "\"cookies\", \"storage\", \"cache\"";
/// The same for a staff sign-out, without `"cookies"`: that clears every cookie of the site, and with
/// them the letterbox somebody has open in the same browser, which only its key opens again. The
/// staff cookie is cleared by name.
pub const CLEAR_SITE_DATA_STAFF_LOGOUT: &str = "\"storage\", \"cache\"";

fn cleared(what: &'static str) -> Response {
    (
        StatusCode::NO_CONTENT,
        [(CLEAR_SITE_DATA_HEADER, HeaderValue::from_static(what))],
    )
        .into_response()
}

/// `204 No Content` with `Clear-Site-Data` for the end of a user session.
pub fn logout_response() -> Response {
    cleared(CLEAR_SITE_DATA_LOGOUT)
}

/// `204 No Content` with `Clear-Site-Data` for a staff sign-out.
pub fn staff_logout_response() -> Response {
    cleared(CLEAR_SITE_DATA_STAFF_LOGOUT)
}

/// The CSP of one HTML page whose inline scripts hash to `script_hashes`
/// (`'sha256-…'` sources, see [`crate::web::inline_script_hashes`]).
///
/// The export's inline scripts (the locale/theme boot script, React's
/// streaming helpers, the Turbopack bootstrap, the RSC flight data) are
/// build-time constants, so each page allows exactly its own by hash; any
/// other inline script, event-handler attribute or `javascript:` URL is
/// refused. `'unsafe-inline'` is appended only as the fallback of CSP level 1
/// browsers: a browser that understands hashes ignores it once a hash is
/// present. A page without inline scripts gets no `'unsafe-inline'` at all.
/// `'self'` stays for the parser-inserted `/_next` chunks; no
/// `'strict-dynamic'`, and Trusted Types are not enforced (the Turbopack
/// runtime assigns `script.src` strings).
pub fn page_csp(script_hashes: &[String]) -> String {
    if script_hashes.is_empty() {
        return HTML_CSP.to_owned();
    }
    let mut csp = String::with_capacity(
        HTML_CSP.len() + script_hashes.iter().map(|h| h.len() + 1).sum::<usize>() + 16,
    );
    csp.push_str(HTML_CSP_HEAD);
    for hash in script_hashes {
        csp.push(' ');
        csp.push_str(hash);
    }
    csp.push_str(" 'unsafe-inline'");
    csp.push_str(HTML_CSP_TAIL);
    csp
}

const CROSS_ORIGIN_RESOURCE_POLICY: HeaderName =
    HeaderName::from_static("cross-origin-resource-policy");
const CROSS_ORIGIN_OPENER_POLICY: HeaderName =
    HeaderName::from_static("cross-origin-opener-policy");
const SEC_FETCH_SITE: &str = "sec-fetch-site";
const SEC_FETCH_MODE: &str = "sec-fetch-mode";
const SEC_FETCH_DEST: &str = "sec-fetch-dest";

/// Paths that keep their own CORS policy (MCP uses `*`, spec-api §8.3).
pub fn is_mcp_path(path: &str) -> bool {
    matches!(path, "/api/v1/mcp" | "/api/mcp")
}

fn set_default(headers: &mut HeaderMap, name: HeaderName, value: &'static str) {
    if !headers.contains_key(&name) {
        headers.insert(name, HeaderValue::from_static(value));
    }
}

pub async fn security_headers(req: Request, next: Next) -> Response {
    let https = is_https(req.headers(), req.uri());
    let api = req.uri().path().starts_with("/api/");
    let mut response = next.run(req).await;
    let html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    let h = response.headers_mut();
    set_default(h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set_default(h, header::X_FRAME_OPTIONS, "DENY");
    set_default(h, header::REFERRER_POLICY, "no-referrer");
    set_default(
        h,
        HeaderName::from_static("permissions-policy"),
        PERMISSIONS_POLICY,
    );
    set_default(
        h,
        HeaderName::from_static("x-permitted-cross-domain-policies"),
        "none",
    );
    // No other site may load any response of this server as a no-cors
    // subresource (Spectre-class and XS-leak reads). CORS requests from the
    // configured origins and the native clients are not affected.
    set_default(h, CROSS_ORIGIN_RESOURCE_POLICY, "same-origin");
    if https {
        set_default(h, header::STRICT_TRANSPORT_SECURITY, HSTS);
    }
    if html {
        set_default(h, header::CONTENT_SECURITY_POLICY, HTML_CSP);
        // No window of another origin keeps a reference to these pages (or
        // they to it); the app opens no cross-origin popup.
        set_default(h, CROSS_ORIGIN_OPENER_POLICY, "same-origin");
        // The device model and OS version for origin records (crate::device).
        set_default(h, HeaderName::from_static("accept-ch"), ACCEPT_CH);
    } else if api {
        set_default(h, header::CONTENT_SECURITY_POLICY, API_CSP);
    }
    if api {
        set_default(h, header::CACHE_CONTROL, "no-store");
    }
    response
}

/// Credentialed CORS for the configured origins (`None` when there are none).
pub fn cors_layer(config: &ServerConfig) -> Option<CorsLayer> {
    if config.cors_origins.is_empty() {
        return None;
    }
    let origins: Vec<HeaderValue> = config
        .cors_origins
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_credentials(true)
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::CONTENT_TYPE,
                header::AUTHORIZATION,
                HeaderName::from_static("x-hz-staff-token"),
                HeaderName::from_static("x-hz-locale"),
                HeaderName::from_static("x-hz-client"),
                HeaderName::from_static("last-event-id"),
            ])
            .expose_headers([
                header::RETRY_AFTER,
                HeaderName::from_static(REQUEST_ID_HEADER),
            ])
            .max_age(std::time::Duration::from_secs(600)),
    )
}

fn authority(origin: &str) -> Option<&str> {
    origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
}

/// Mutating requests that carry `Origin` must come from this server's own
/// origin (matching `Host` / `X-Forwarded-Host`) or a configured CORS origin.
pub fn origin_allowed(headers: &HeaderMap, config: &ServerConfig) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let origin = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    if config.cors_origins.contains(&origin) {
        return true;
    }
    let Some(origin_host) = authority(&origin) else {
        return false; // `null` and other opaque origins
    };
    [header::HOST, HeaderName::from_static("x-forwarded-host")]
        .iter()
        .filter_map(|name| headers.get(name).and_then(|v| v.to_str().ok()))
        .filter_map(|v| v.split(',').next())
        .any(|host| host.trim().eq_ignore_ascii_case(origin_host))
}

/// Whether `Origin` is one of the configured CORS origins (`HZ_CORS_ORIGINS`).
fn cors_origin_listed(headers: &HeaderMap, config: &ServerConfig) -> bool {
    headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|o| o.trim().trim_end_matches('/').to_ascii_lowercase())
        .is_some_and(|origin| config.cors_origins.contains(&origin))
}

/// Fetch Metadata resource isolation for `/api/v1/*`: a browser request that
/// another site, or another origin of this site (a sibling subdomain), made
/// is refused unless its `Origin` is a configured CORS origin or it is a
/// top-level navigation. Requests without `Sec-Fetch-Site` pass (the native
/// clients, scripts, older browsers): CORS, the SameSite cookies and the
/// `Origin` check of [`origin_guard`] still apply to them. The web client's
/// own calls and event streams are `same-origin`; a typed or bookmarked URL
/// is `none`.
pub fn fetch_metadata_allowed(method: &Method, headers: &HeaderMap, config: &ServerConfig) -> bool {
    let value = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_ascii_lowercase())
    };
    let Some(site) = value(SEC_FETCH_SITE) else {
        return true;
    };
    if matches!(site.as_str(), "same-origin" | "none") || cors_origin_listed(headers, config) {
        return true;
    }
    // A link or a typed address that leads to an API URL.
    value(SEC_FETCH_MODE).as_deref() == Some("navigate")
        && matches!(*method, Method::GET | Method::HEAD)
        && !matches!(value(SEC_FETCH_DEST).as_deref(), Some("object" | "embed"))
}

pub async fn origin_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let mutating = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let allowed = fetch_metadata_allowed(req.method(), req.headers(), &state.config)
        && (!mutating
            || is_mcp_path(req.uri().path())
            || origin_allowed(req.headers(), &state.config));
    let mut response = if allowed {
        next.run(req).await
    } else {
        ApiError::forbidden().into_response()
    };
    // The answer depends on `Sec-Fetch-Site`: no shared cache may reuse it
    // across sites.
    response
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static(SEC_FETCH_SITE));
    response
}

/// The request id of this request (request extension).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(pub String);

fn valid_request_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn generate_request_id() -> String {
    let mut bytes = [0u8; 12];
    if SystemRandom::new().fill(&mut bytes).is_err() {
        return "unavailable".to_owned();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub async fn request_id(mut req: Request, next: Next) -> Response {
    let id = req
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| valid_request_id(v))
        .map(str::to_owned)
        .unwrap_or_else(generate_request_id);
    req.extensions_mut().insert(RequestId(id.clone()));
    let mut response = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    response
}

impl<S> axum::extract::FromRequestParts<S> for RequestId
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(parts
            .extensions
            .get::<RequestId>()
            .cloned()
            .unwrap_or_else(|| RequestId(generate_request_id())))
    }
}

#[cfg(test)]
mod tests {
    use hz_storage::StorageConfig;

    use super::*;

    fn config(origins: &[&str]) -> ServerConfig {
        let mut c = ServerConfig::for_tests(StorageConfig::embedded("x.db"));
        c.cors_origins = origins.iter().map(|o| (*o).to_owned()).collect();
        c
    }

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn cors_origins_match_like_the_origin_check() {
        let c = config(&["http://localhost:3000"]);
        assert!(cors_origin_listed(
            &headers(&[("origin", " http://localhost:3000/ ")]),
            &c
        ));
        assert!(!cors_origin_listed(
            &headers(&[("origin", "http://localhost:3001")]),
            &c
        ));
        assert!(!cors_origin_listed(&HeaderMap::new(), &c));
    }

    #[test]
    fn origin_rules() {
        let c = config(&["http://localhost:3000"]);
        assert!(
            origin_allowed(&HeaderMap::new(), &c),
            "no Origin (MAUI, curl)"
        );
        assert!(origin_allowed(
            &headers(&[("origin", "http://localhost:3000")]),
            &c
        ));
        assert!(origin_allowed(
            &headers(&[
                ("origin", "https://api.46hz.test"),
                ("host", "api.46hz.test")
            ]),
            &c
        ));
        assert!(origin_allowed(
            &headers(&[
                ("origin", "https://web.test"),
                ("host", "internal:4646"),
                ("x-forwarded-host", "web.test")
            ]),
            &c
        ));
        assert!(!origin_allowed(
            &headers(&[("origin", "https://evil.test"), ("host", "api.46hz.test")]),
            &c
        ));
        assert!(!origin_allowed(
            &headers(&[("origin", "null"), ("host", "null")]),
            &c
        ));
    }

    #[test]
    fn page_csp_pins_inline_scripts_by_hash() {
        assert_eq!(format!("{HTML_CSP_HEAD}{HTML_CSP_TAIL}"), HTML_CSP);
        assert_eq!(page_csp(&[]), HTML_CSP);
        assert!(
            HTML_CSP.contains("script-src 'self';"),
            "no inline scripts without hashes: {HTML_CSP}"
        );
        let csp = page_csp(&["'sha256-AAA='".into(), "'sha256-BBB='".into()]);
        assert!(
            csp.starts_with(
                "default-src 'self'; script-src 'self' 'sha256-AAA=' 'sha256-BBB=' 'unsafe-inline'; style-src"
            ),
            "{csp}"
        );
        for directive in [
            "base-uri 'none'",
            "object-src 'none'",
            "frame-ancestors 'none'",
            "form-action 'self'",
            "connect-src 'self';",
        ] {
            assert!(csp.contains(directive), "{directive}: {csp}");
        }
        for banned in ["strict-dynamic", "unsafe-eval", "require-trusted-types-for"] {
            assert!(!csp.contains(banned), "{banned}: {csp}");
        }
    }

    #[test]
    fn fetch_metadata_isolation() {
        let c = config(&["http://localhost:3000"]);
        let get = Method::GET;
        let check = |method: &Method, pairs: &[(&'static str, &'static str)]| {
            fetch_metadata_allowed(method, &headers(pairs), &c)
        };
        assert!(check(&get, &[]), "native clients and scripts send none");
        assert!(
            check(&get, &[("sec-fetch-mode", "cors")]),
            "Node fetch: mode only"
        );
        assert!(check(&get, &[("sec-fetch-site", "same-origin")]));
        assert!(check(&Method::POST, &[("sec-fetch-site", "Same-Origin")]));
        assert!(check(&get, &[("sec-fetch-site", "none")]));
        // Another site, or a sibling subdomain, reading the API: refused.
        assert!(!check(
            &get,
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "no-cors")
            ]
        ));
        assert!(!check(
            &get,
            &[
                ("sec-fetch-site", "same-site"),
                ("sec-fetch-mode", "cors"),
                ("origin", "https://brief.46hz.test")
            ]
        ));
        assert!(!check(
            &Method::POST,
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate")
            ]
        ));
        assert!(!check(
            &get,
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-dest", "embed")
            ]
        ));
        // Unless a configured CORS origin made it, or it is a navigation.
        assert!(check(
            &get,
            &[
                ("sec-fetch-site", "same-site"),
                ("sec-fetch-mode", "cors"),
                ("origin", "http://localhost:3000/")
            ]
        ));
        assert!(check(
            &Method::OPTIONS,
            &[
                ("sec-fetch-site", "cross-site"),
                ("origin", "http://LOCALHOST:3000")
            ]
        ));
        assert!(check(
            &get,
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-dest", "document")
            ]
        ));
    }

    #[test]
    fn request_ids() {
        assert!(valid_request_id("abc-123_x.y"));
        assert!(!valid_request_id(""));
        assert!(!valid_request_id("has space"));
        assert!(!valid_request_id(&"a".repeat(65)));
        let id = generate_request_id();
        assert_eq!(id.len(), 24);
        assert_ne!(id, generate_request_id());
        assert!(is_mcp_path("/api/v1/mcp"));
        assert!(!is_mcp_path("/api/v1/session/me"));
        assert!(cors_layer(&config(&[])).is_none());
        assert!(cors_layer(&config(&["http://a.test"])).is_some());
    }
}
