//! Cookie names, parsing, `Set-Cookie` builders and the per-request
//! [`PendingCookies`] side channel that lets extractors (which cannot touch the
//! response) queue cookies such as "clear this stale session".
//!
//! **Credential cookie names** ([`Credential`], [`CookieNames`]): with `Secure`
//! cookies (`HZ_COOKIE_SECURE`, always on in production, or an https request)
//! the session and staff cookies are `__Host-46hz_session` and
//! `__Host-46hz_admin`: the browser takes them only with `Secure`, `Path=/` and
//! no `Domain`, so a sibling subdomain (or any other host of the site) cannot
//! plant one with its own token ("cookie tossing" into an attacker-held
//! account). Over plain http (development), where `Secure` cannot be set, the
//! plain names `46hz_session` / `46hz_admin` are used. The plain names issued
//! over https before the upgrade are still read there during a migration
//! window ([`legacy_names_readable`]): a valid one is re-issued under the
//! `__Host-` name and the old cookie is cleared, so nobody is signed out by the
//! upgrade. After the window they are ignored over https.

use std::sync::{Arc, Mutex};

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Uri, header};
use axum::middleware::Next;
use axum::response::Response;
use chrono::{DateTime, Duration, TimeZone, Utc};

/// Opaque user session token (HttpOnly, SameSite=Lax), plain-http name (and
/// the pre-upgrade https name read during the migration window).
pub const SESSION_COOKIE: &str = "46hz_session";
/// The session cookie whenever cookies are `Secure` (production).
pub const HOST_SESSION_COOKIE: &str = "__Host-46hz_session";
/// Signed staff token (HttpOnly, SameSite=Strict), plain-http name (and the
/// pre-upgrade https name read during the migration window).
pub const STAFF_COOKIE: &str = "46hz_admin";
/// The staff cookie whenever cookies are `Secure` (production).
pub const HOST_STAFF_COOKIE: &str = "__Host-46hz_admin";
/// Client preference (not HttpOnly).
pub const LOCALE_COOKIE: &str = "46hz_locale";
/// Client preference (not HttpOnly).
pub const THEME_COOKIE: &str = "46hz_theme";
/// v0.2.2 raw-user-id cookie: never honored, always cleared.
pub const LEGACY_USER_COOKIE: &str = "46hz_user_id";
/// v0.2.2 forgeable role cookie: never honored, always cleared.
pub const LEGACY_ROLE_COOKIE: &str = "46hz_admin_role";
/// Preference cookies live one year.
pub const PREFERENCE_MAX_AGE_SECONDS: i64 = 31_536_000;
/// Staff sessions last 12 hours.
pub const STAFF_MAX_AGE_SECONDS: i64 = 12 * 60 * 60;
/// The date (UTC) by which production runs the `__Host-` names. The plain
/// names stay readable over https until one session cookie lifetime
/// (`cookieMaxAgeDays`, 180 days by default) after it: every browser that
/// still holds a valid plain-named session from before the upgrade has had
/// that long to come back once and be moved, and a session idle for longer
/// has expired anyway. Upgrading production later than this date shortens
/// the window for idle sessions: move the date with such an upgrade, and
/// remove the migration code once the window has passed.
pub const HOST_PREFIX_UPGRADE_BY: (i32, u32, u32) = (2027, 3, 1);

/// Whether the plain credential cookie names are still read over https at
/// `now` (the migration window, see [`HOST_PREFIX_UPGRADE_BY`]).
pub fn legacy_names_readable(now: DateTime<Utc>, cookie_max_age_seconds: i64) -> bool {
    let (year, month, day) = HOST_PREFIX_UPGRADE_BY;
    let Some(upgrade_by) = Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).single() else {
        return false;
    };
    let lifetime = cookie_max_age_seconds.max(STAFF_MAX_AGE_SECONDS);
    match Duration::try_seconds(lifetime).and_then(|d| upgrade_by.checked_add_signed(d)) {
        Some(until) => now < until,
        // A lifetime beyond the calendar: the window never closes.
        None => true,
    }
}

/// A credential cookie: the user session or the staff session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential {
    Session,
    Staff,
}

impl Credential {
    /// The plain-http name (`46hz_session`, `46hz_admin`).
    pub const fn plain_name(self) -> &'static str {
        match self {
            Self::Session => SESSION_COOKIE,
            Self::Staff => STAFF_COOKIE,
        }
    }

    /// The `Secure` name (`__Host-46hz_session`, `__Host-46hz_admin`).
    pub const fn host_name(self) -> &'static str {
        match self {
            Self::Session => HOST_SESSION_COOKIE,
            Self::Staff => HOST_STAFF_COOKIE,
        }
    }

    /// The name this cookie is issued under.
    pub const fn name(self, secure: bool) -> &'static str {
        if secure {
            self.host_name()
        } else {
            self.plain_name()
        }
    }
}

/// How the credential cookies of one request are named and read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CookieNames {
    /// `Secure` cookies (`HZ_COOKIE_SECURE` or an https request): the
    /// `__Host-` names are issued.
    pub secure: bool,
    /// The plain names are still read over https (the migration window).
    pub legacy_window: bool,
}

impl CookieNames {
    pub fn new(secure: bool, now: DateTime<Utc>, cookie_max_age_seconds: i64) -> Self {
        Self {
            secure,
            legacy_window: secure && legacy_names_readable(now, cookie_max_age_seconds),
        }
    }

    /// The name `credential` is issued under for this request.
    pub fn name(self, credential: Credential) -> &'static str {
        credential.name(self.secure)
    }

    /// Whether the plain name counts for this request: always over http,
    /// over https only during the migration window.
    fn plain_readable(self) -> bool {
        !self.secure || self.legacy_window
    }

    /// The token of `credential` and the name it came under: the `__Host-`
    /// name first, then the plain one when it counts ([`Self::plain_readable`]).
    /// Empty values count as absent.
    pub fn read(
        self,
        headers: &HeaderMap,
        credential: Credential,
    ) -> Option<(String, &'static str)> {
        let host = credential.host_name();
        if let Some(token) = get_cookie(headers, host).filter(|t| !t.is_empty()) {
            return Some((token, host));
        }
        let plain = credential.plain_name();
        self.plain_readable()
            .then(|| get_cookie(headers, plain))
            .flatten()
            .filter(|t| !t.is_empty())
            .map(|token| (token, plain))
    }

    /// Whether the request carries a plain-named `credential` cookie that is
    /// to be moved to the `__Host-` name (https, migration window open).
    pub fn legacy_present(self, headers: &HeaderMap, credential: Credential) -> bool {
        self.secure && self.legacy_window && has_cookie(headers, credential.plain_name())
    }
}

/// Expires `credential` under every name this request may hold it: the
/// issued name, and over https also the plain name (a pre-upgrade cookie).
pub fn clear_credential(credential: Credential, secure: bool) -> Vec<HeaderValue> {
    let mut cleared = vec![clear_cookie(credential.name(secure), true, secure)];
    if secure {
        cleared.push(clear_cookie(credential.plain_name(), true, true));
    }
    cleared
}

/// Value of the first cookie named `name` across all `Cookie` headers.
pub fn get_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().trim_matches('"').to_owned())
}

pub fn has_cookie(headers: &HeaderMap, name: &str) -> bool {
    get_cookie(headers, name).is_some()
}

/// True when the request reached us (or the TLS-terminating proxy) over https.
pub fn is_https(headers: &HeaderMap, uri: &Uri) -> bool {
    uri.scheme_str() == Some("https")
        || headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("https"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Lax,
    Strict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CookieOptions {
    pub http_only: bool,
    pub same_site: SameSite,
    pub max_age: i64,
    pub secure: bool,
}

/// `name=value; Path=/; Max-Age=…; SameSite=…[; HttpOnly][; Secure]`. A
/// `__Host-` / `__Secure-` name always gets `Secure` (browsers drop such a
/// cookie without it, so a clear would silently fail), and never a `Domain`.
pub fn build_cookie(name: &str, value: &str, opts: CookieOptions) -> HeaderValue {
    let prefixed = name.starts_with("__Host-") || name.starts_with("__Secure-");
    let mut text = format!(
        "{name}={value}; Path=/; Max-Age={}; SameSite={}",
        opts.max_age.max(0),
        match opts.same_site {
            SameSite::Lax => "Lax",
            SameSite::Strict => "Strict",
        }
    );
    if opts.http_only {
        text.push_str("; HttpOnly");
    }
    if opts.secure || prefixed {
        text.push_str("; Secure");
    }
    HeaderValue::from_str(&text).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// Expires a cookie immediately.
pub fn clear_cookie(name: &str, http_only: bool, secure: bool) -> HeaderValue {
    build_cookie(
        name,
        "",
        CookieOptions {
            http_only,
            same_site: SameSite::Lax,
            max_age: 0,
            secure,
        },
    )
}

/// A credential cookie: `Debug` prints `Sensitive` instead of the token.
fn sensitive(mut cookie: HeaderValue) -> HeaderValue {
    cookie.set_sensitive(true);
    cookie
}

/// The session cookie: `__Host-46hz_session` when `secure`, else `46hz_session`.
pub fn session_cookie(token: &str, max_age: i64, secure: bool) -> HeaderValue {
    sensitive(build_cookie(
        Credential::Session.name(secure),
        token,
        CookieOptions {
            http_only: true,
            same_site: SameSite::Lax,
            max_age,
            secure,
        },
    ))
}

/// The staff cookie (`__Host-46hz_admin` when `secure`, else `46hz_admin`),
/// kept for `max_age` seconds: the token's remaining lifetime (12 hours at a
/// sign-in, less when a token is re-issued).
pub fn staff_cookie(token: &str, max_age: i64, secure: bool) -> HeaderValue {
    sensitive(build_cookie(
        Credential::Staff.name(secure),
        token,
        CookieOptions {
            http_only: true,
            same_site: SameSite::Strict,
            max_age,
            secure,
        },
    ))
}

/// `46hz_locale` / `46hz_theme` (readable by the web client's boot script).
pub fn preference_cookie(name: &str, value: &str, secure: bool) -> HeaderValue {
    build_cookie(
        name,
        value,
        CookieOptions {
            http_only: false,
            same_site: SameSite::Lax,
            max_age: PREFERENCE_MAX_AGE_SECONDS,
            secure,
        },
    )
}

/// `Set-Cookie` values queued during request handling; appended to the
/// response by [`cookie_layer`]. Extract it in handlers to queue cookies too.
/// `Debug` shows how many cookies are queued, never their values (session and
/// staff tokens).
#[derive(Clone, Default)]
pub struct PendingCookies(Arc<Mutex<Vec<HeaderValue>>>);

impl std::fmt::Debug for PendingCookies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let queued = match self.0.lock() {
            Ok(list) => list.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        };
        f.debug_struct("PendingCookies")
            .field("queued", &queued)
            .finish()
    }
}

impl PendingCookies {
    pub fn push(&self, cookie: HeaderValue) {
        match self.0.lock() {
            Ok(mut list) => list.push(cookie),
            Err(poisoned) => poisoned.into_inner().push(cookie),
        }
    }

    fn take(&self) -> Vec<HeaderValue> {
        match self.0.lock() {
            Ok(mut list) => std::mem::take(&mut *list),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    /// Drops every cookie queued so far: a response that is replaced by an
    /// error after the handler ran (the staff access log could not be written)
    /// must not carry the credentials the handler queued.
    pub fn discard(&self) {
        drop(self.take());
    }

    /// The queue of this request (a detached queue outside [`cookie_layer`]).
    pub fn of(parts: &mut Parts) -> PendingCookies {
        parts
            .extensions
            .get::<PendingCookies>()
            .cloned()
            .unwrap_or_default()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PendingCookies {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of(parts))
    }
}

/// Installs [`PendingCookies`], clears legacy v0.2.2 cookies and appends the
/// queued `Set-Cookie` headers to the response.
pub async fn cookie_layer(mut req: Request, next: Next) -> Response {
    let pending = PendingCookies::default();
    let secure = is_https(req.headers(), req.uri());
    for legacy in [LEGACY_USER_COOKIE, LEGACY_ROLE_COOKIE] {
        if has_cookie(req.headers(), legacy) {
            pending.push(clear_cookie(legacy, true, secure));
        }
    }
    req.extensions_mut().insert(pending.clone());
    let mut response = next.run(req).await;
    for cookie in pending.take() {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cookie_headers() {
        let mut headers = HeaderMap::new();
        headers.append(
            header::COOKIE,
            HeaderValue::from_static("a=1; 46hz_session=tok"),
        );
        headers.append(
            header::COOKIE,
            HeaderValue::from_static("46hz_theme=\"dark\""),
        );
        assert_eq!(get_cookie(&headers, SESSION_COOKIE).as_deref(), Some("tok"));
        assert_eq!(get_cookie(&headers, THEME_COOKIE).as_deref(), Some("dark"));
        assert_eq!(get_cookie(&headers, "missing"), None);
        assert!(!has_cookie(&headers, "46hz"));
    }

    #[test]
    fn builds_cookie_attributes() {
        let session = session_cookie("tok", 180 * 86_400, false);
        assert_eq!(
            session.to_str().unwrap(),
            "46hz_session=tok; Path=/; Max-Age=15552000; SameSite=Lax; HttpOnly"
        );
        assert_eq!(
            staff_cookie("t.s", STAFF_MAX_AGE_SECONDS, true)
                .to_str()
                .unwrap(),
            "__Host-46hz_admin=t.s; Path=/; Max-Age=43200; SameSite=Strict; HttpOnly; Secure"
        );
        assert_eq!(
            staff_cookie("t.s", STAFF_MAX_AGE_SECONDS, false)
                .to_str()
                .unwrap(),
            "46hz_admin=t.s; Path=/; Max-Age=43200; SameSite=Strict; HttpOnly"
        );
        assert_eq!(
            session_cookie("tok", 60, true).to_str().unwrap(),
            "__Host-46hz_session=tok; Path=/; Max-Age=60; SameSite=Lax; HttpOnly; Secure"
        );
        // A `__Host-` cookie is never written without `Secure` (the browser would
        // drop it), not even a clear from a plain-http request.
        assert_eq!(
            clear_cookie(HOST_SESSION_COOKIE, true, false)
                .to_str()
                .unwrap(),
            "__Host-46hz_session=; Path=/; Max-Age=0; SameSite=Lax; HttpOnly; Secure"
        );
        assert_eq!(
            preference_cookie(LOCALE_COOKIE, "en_US", false)
                .to_str()
                .unwrap(),
            "46hz_locale=en_US; Path=/; Max-Age=31536000; SameSite=Lax"
        );
        assert!(
            clear_cookie(SESSION_COOKIE, true, false)
                .to_str()
                .unwrap()
                .starts_with("46hz_session=; Path=/; Max-Age=0")
        );
    }

    #[test]
    fn credential_cookies_never_debug_print_their_token() {
        let pending = PendingCookies::default();
        pending.push(session_cookie("session-secret-token", 60, false));
        pending.push(staff_cookie("ADMIN.staff-secret-token", 60, true));
        pending.push(preference_cookie(LOCALE_COOKIE, "en_US", false));
        let session = session_cookie("session-secret-token", 60, false);
        let printed = format!(
            "{pending:?} {session:?} {:?}",
            staff_cookie("ADMIN.staff-secret-token", 60, false)
        );
        assert!(!printed.contains("secret-token"), "{printed}");
        assert!(printed.contains("queued: 3") && printed.contains("Sensitive"));
        // The header on the wire is untouched.
        assert!(session.is_sensitive());
        assert!(
            session
                .to_str()
                .unwrap()
                .starts_with("46hz_session=session-secret-token; Path=/")
        );
        let queued = pending.take();
        assert_eq!(queued.len(), 3);
        assert!(
            !queued[2].is_sensitive(),
            "preference cookies are not secrets"
        );
    }

    fn at(year: i32, month: u32, day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).unwrap()
    }

    const HALF_YEAR: i64 = 180 * 86_400;

    #[test]
    fn the_migration_window_lasts_one_cookie_lifetime_after_the_upgrade_date() {
        let (y, m, d) = HOST_PREFIX_UPGRADE_BY;
        let upgrade_by = at(y, m, d);
        assert!(legacy_names_readable(at(2026, 11, 26), HALF_YEAR));
        assert!(legacy_names_readable(
            upgrade_by + Duration::seconds(HALF_YEAR - 1),
            HALF_YEAR
        ));
        assert!(!legacy_names_readable(
            upgrade_by + Duration::seconds(HALF_YEAR),
            HALF_YEAR
        ));
        // A longer configured lifetime keeps it open longer; a tiny one still
        // covers a staff token's 12 hours.
        assert!(legacy_names_readable(
            upgrade_by + Duration::days(200),
            365 * 86_400
        ));
        assert!(legacy_names_readable(upgrade_by + Duration::hours(11), 60));
        assert!(!legacy_names_readable(upgrade_by + Duration::hours(12), 60));
        assert!(legacy_names_readable(upgrade_by, i64::MAX), "no overflow");
    }

    fn cookies(line: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static(line));
        headers
    }

    #[test]
    fn credential_cookie_names_by_transport_and_window() {
        let open = at(2026, 12, 1);
        let closed = at(2030, 1, 1);
        let http = CookieNames::new(false, open, HALF_YEAR);
        let https = CookieNames::new(true, open, HALF_YEAR);
        let https_late = CookieNames::new(true, closed, HALF_YEAR);
        assert!(!http.legacy_window && https.legacy_window && !https_late.legacy_window);
        assert_eq!(http.name(Credential::Session), "46hz_session");
        assert_eq!(https.name(Credential::Session), "__Host-46hz_session");
        assert_eq!(https.name(Credential::Staff), "__Host-46hz_admin");
        assert_eq!(http.name(Credential::Staff), "46hz_admin");

        let both = cookies("46hz_session=old; __Host-46hz_session=new");
        let plain = cookies("46hz_session=old; 46hz_admin=a.b");
        let host = cookies("__Host-46hz_admin=c.d");
        // The `__Host-` name wins wherever both are present.
        for names in [http, https, https_late] {
            assert_eq!(
                names.read(&both, Credential::Session),
                Some(("new".into(), HOST_SESSION_COOKIE))
            );
            assert_eq!(
                names.read(&host, Credential::Staff),
                Some(("c.d".into(), HOST_STAFF_COOKIE))
            );
        }
        // The plain names: always over http, over https only in the window.
        assert_eq!(
            http.read(&plain, Credential::Session),
            Some(("old".into(), SESSION_COOKIE))
        );
        assert_eq!(
            https.read(&plain, Credential::Staff),
            Some(("a.b".into(), STAFF_COOKIE))
        );
        assert_eq!(https_late.read(&plain, Credential::Session), None);
        assert_eq!(https_late.read(&plain, Credential::Staff), None);
        // Empty values count as absent.
        assert_eq!(
            https.read(
                &cookies("__Host-46hz_session=; 46hz_session=old"),
                Credential::Session
            ),
            Some(("old".into(), SESSION_COOKIE))
        );
        // Only an https request in the window moves (and clears) a plain cookie.
        assert!(https.legacy_present(&plain, Credential::Session));
        assert!(https.legacy_present(&both, Credential::Session));
        assert!(!https.legacy_present(&host, Credential::Staff));
        assert!(!http.legacy_present(&plain, Credential::Session));
        assert!(!https_late.legacy_present(&plain, Credential::Session));
    }

    #[test]
    fn clearing_a_credential_covers_every_name_it_may_have() {
        let names = |cleared: Vec<HeaderValue>| -> Vec<String> {
            cleared
                .iter()
                .map(|c| c.to_str().unwrap().split('=').next().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            names(clear_credential(Credential::Session, true)),
            ["__Host-46hz_session", "46hz_session"]
        );
        assert_eq!(
            names(clear_credential(Credential::Staff, false)),
            ["46hz_admin"]
        );
        for cookie in clear_credential(Credential::Staff, true) {
            let text = cookie.to_str().unwrap().to_owned();
            assert!(
                text.contains("Max-Age=0") && text.ends_with("; Secure"),
                "{text}"
            );
        }
    }

    #[test]
    fn https_detection() {
        let mut headers = HeaderMap::new();
        assert!(!is_https(&headers, &Uri::from_static("/x")));
        assert!(is_https(&headers, &Uri::from_static("https://a/x")));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("HTTPS, http"));
        assert!(is_https(&headers, &Uri::from_static("/x")));
    }
}
