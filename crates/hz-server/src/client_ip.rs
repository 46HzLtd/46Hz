//! Client IP, source port and user agent (contract §9 `HZ_CLIENT_IP_HEADER`,
//! `HZ_CLIENT_PORT_HEADER`, `HZ_TRUSTED_PROXIES`).
//!
//! Forwarding headers are believed only when the TCP peer is a trusted proxy
//! ([`ClientIpPolicy::trusted_proxies`], by default this machine only, where
//! the reverse proxy runs). From any other peer they are ignored and the
//! socket peer is the client, so a client that reaches the server directly
//! cannot choose its own address. Only the configured header is read. For
//! `X-Forwarded-For` that is the right-most entry of the last header line,
//! the address the nearest proxy appended; everything to its left was sent by
//! the client (and may hold any bytes, which never invalidate the proxy's
//! entry). Anything unparsable falls back to the socket peer. The client's
//! source port comes from the peer for a direct connection, and from the
//! configured port header (Caddy: `header_up X-Hz-Client-Port {remote_port}`)
//! behind a trusted proxy. IPs and ports are used for rate-limit keys, the
//! sealed origin of a letter, reply or comment ([`crate::origin`]), a keyed
//! digest of the address behind a wrong code at the staff sign-in
//! ([`crate::staff::code_alone`]), the log of staff access
//! ([`crate::access_log`]), and the single narrow self-echo endpoint `GET /api/v1/diagnosis`
//! ([`crate::routes::diagnosis`], `Cache-Control: no-store`, echoed to the
//! requester alone and never stored, logged, traced, or shown to staff).
//!
//! The sealed origin also holds where the request ARRIVED: the public
//! listener's address and port ([`ClientIp::server`]). For a direct
//! connection that is the accepted socket's local address ([`Connection`]).
//! Behind a trusted proxy the socket is the loopback one, so the proxy passes
//! the address and port it accepted the client on in `HZ_SERVER_IP_HEADER`
//! and `HZ_SERVER_PORT_HEADER` (Caddy: `header_up X-Hz-Server-IP
//! {http.request.local.host}` and `header_up X-Hz-Server-Port
//! {http.request.local.port}`); they are believed under the same rule as the
//! client headers, and without them the arrival address stays unknown
//! (nothing is invented).
//!
//! Five further opt-in proxy headers (`HZ_HTTP_PROTO_HEADER`,
//! `HZ_TLS_VERSION_HEADER`, `HZ_TLS_CIPHER_HEADER`, `HZ_TLS_ECH_HEADER`,
//! `HZ_TLS_GROUP_HEADER`) carry display-only HTTP/TLS/ECH connection metadata
//! for `/diagnosis`
//! ([`crate::connection`]); they follow the same trusted-proxy rule and are
//! never stored, logged, traced, or used in decisions.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, FromRef, FromRequestParts};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::serve::IncomingStream;
use tokio::net::TcpListener;

use crate::config::ClientIpMode;
use crate::state::AppState;

/// The port header the shipped Caddyfile sets. Opt-in (`HZ_CLIENT_PORT_HEADER`):
/// only a proxy that overwrites it makes it trustworthy.
pub const DEFAULT_PORT_HEADER: &str = "x-hz-client-port";

/// The header the shipped Caddyfile sets to the address it accepted the
/// client on. Opt-in (`HZ_SERVER_IP_HEADER`), like the port header.
pub const DEFAULT_SERVER_IP_HEADER: &str = "x-hz-server-ip";

/// The header the shipped Caddyfile sets to the port it accepted the client
/// on. Opt-in (`HZ_SERVER_PORT_HEADER`).
pub const DEFAULT_SERVER_PORT_HEADER: &str = "x-hz-server-port";

/// The header the shipped Caddyfile sets to the client-facing HTTP protocol.
/// Opt-in (`HZ_HTTP_PROTO_HEADER`), display-only on `/diagnosis`.
pub const DEFAULT_HTTP_PROTO_HEADER: &str = "x-hz-http-proto";

/// The header the shipped Caddyfile sets to the client-facing TLS version.
/// Opt-in (`HZ_TLS_VERSION_HEADER`), display-only on `/diagnosis`.
pub const DEFAULT_TLS_VERSION_HEADER: &str = "x-hz-tls-version";

/// The header the shipped Caddyfile sets to the client-facing TLS cipher suite.
/// Opt-in (`HZ_TLS_CIPHER_HEADER`), display-only on `/diagnosis`.
pub const DEFAULT_TLS_CIPHER_HEADER: &str = "x-hz-tls-cipher";

/// The header the shipped Caddyfile sets to whether ECH was accepted.
/// Opt-in (`HZ_TLS_ECH_HEADER`), display-only on `/diagnosis`.
pub const DEFAULT_TLS_ECH_HEADER: &str = "x-hz-tls-ech";

/// The header the shipped Caddyfile sets to the client-facing TLS key exchange
/// group (`{hz.tls.group}` of the 46Hz Caddy module). Opt-in
/// (`HZ_TLS_GROUP_HEADER`), display-only on `/diagnosis`.
pub const DEFAULT_TLS_GROUP_HEADER: &str = "x-hz-tls-group";

/// Both ends of an accepted connection: what the server is run with
/// (`into_make_service_with_connect_info::<Connection>()`), so a request
/// knows which local address it arrived at as well as its peer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    /// The TCP peer.
    pub peer: SocketAddr,
    /// The local address of the accepted socket (the address the peer
    /// connected to), when the socket can tell.
    pub local: Option<SocketAddr>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Addresses never reach a log line.
        f.write_str("Connection(<addresses>)")
    }
}

impl Connected<IncomingStream<'_, TcpListener>> for Connection {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Self {
            peer: *stream.remote_addr(),
            local: stream.io().local_addr().ok(),
        }
    }
}

/// Where a request arrived: the public listener's address and, when known,
/// its port. Sealed with the origin, never logged or stored in clear.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ServerAddr {
    pub ip: IpAddr,
    pub port: Option<u16>,
}

impl fmt::Debug for ServerAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServerAddr(<sealed>)")
    }
}

/// Set once the first address header from an untrusted peer was ignored.
static UNTRUSTED_HEADER_NOTED: AtomicBool = AtomicBool::new(false);

/// An address range such as `127.0.0.0/8` or `::1` (a single address is a
/// full-length prefix).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

impl IpNet {
    /// The loopback ranges: the default trusted proxies.
    pub fn loopback() -> Vec<IpNet> {
        vec![
            IpNet {
                addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 0)),
                prefix: 8,
            },
            IpNet {
                addr: IpAddr::V6(Ipv6Addr::LOCALHOST),
                prefix: 128,
            },
        ]
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    /// Whether `ip` (IPv4-mapped IPv6 counts as IPv4) is inside the range.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

impl FromStr for IpNet {
    type Err = &'static str;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let raw = raw.trim();
        let (addr, prefix) = match raw.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (raw, None),
        };
        let addr = addr
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .map_err(|_| "expected an IP address or address/prefix")?
            .to_canonical();
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => max,
            Some(p) => p
                .parse::<u8>()
                .ok()
                .filter(|p| *p <= max)
                .ok_or("the prefix length is out of range")?,
        };
        Ok(IpNet { addr, prefix })
    }
}

impl fmt::Display for IpNet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

/// How a request's client address and source port are found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientIpPolicy {
    /// The header carrying the client address (`HZ_CLIENT_IP_HEADER`).
    pub mode: ClientIpMode,
    /// The lowercase header carrying the client's source port
    /// (`HZ_CLIENT_PORT_HEADER`); read only when the address came from the
    /// trusted address header.
    pub port_header: Option<String>,
    /// The lowercase header carrying the address the proxy accepted the
    /// client on (`HZ_SERVER_IP_HEADER`); read only when the client address
    /// came from the trusted address header.
    pub server_ip_header: Option<String>,
    /// The lowercase header carrying the port the proxy accepted the client
    /// on (`HZ_SERVER_PORT_HEADER`); read under the same rule.
    pub server_port_header: Option<String>,
    /// The lowercase header carrying the client-facing HTTP protocol
    /// (`HZ_HTTP_PROTO_HEADER`); display-only on `/diagnosis`, read under the
    /// same rule.
    pub http_proto_header: Option<String>,
    /// The lowercase header carrying the client-facing TLS version
    /// (`HZ_TLS_VERSION_HEADER`); display-only on `/diagnosis`, read under the
    /// same rule.
    pub tls_version_header: Option<String>,
    /// The lowercase header carrying the client-facing TLS cipher suite
    /// (`HZ_TLS_CIPHER_HEADER`); display-only on `/diagnosis`, read under the
    /// same rule.
    pub tls_cipher_header: Option<String>,
    /// The lowercase header carrying whether ECH was accepted
    /// (`HZ_TLS_ECH_HEADER`); display-only on `/diagnosis`, read under the same
    /// rule.
    pub tls_ech_header: Option<String>,
    /// The lowercase header carrying the client-facing TLS key exchange group
    /// (`HZ_TLS_GROUP_HEADER`); display-only on `/diagnosis`, read under the
    /// same rule.
    pub tls_group_header: Option<String>,
    /// Peers whose forwarding headers are believed (`HZ_TRUSTED_PROXIES`).
    pub trusted_proxies: Vec<IpNet>,
}

impl ClientIpPolicy {
    /// `mode` behind a proxy on this machine that sets the client port, the
    /// server address and port headers, and the connection metadata headers
    /// (the shipped Caddyfile).
    pub fn behind_local_proxy(mode: ClientIpMode) -> Self {
        Self {
            mode,
            port_header: Some(DEFAULT_PORT_HEADER.to_owned()),
            server_ip_header: Some(DEFAULT_SERVER_IP_HEADER.to_owned()),
            server_port_header: Some(DEFAULT_SERVER_PORT_HEADER.to_owned()),
            http_proto_header: Some(DEFAULT_HTTP_PROTO_HEADER.to_owned()),
            tls_version_header: Some(DEFAULT_TLS_VERSION_HEADER.to_owned()),
            tls_cipher_header: Some(DEFAULT_TLS_CIPHER_HEADER.to_owned()),
            tls_ech_header: Some(DEFAULT_TLS_ECH_HEADER.to_owned()),
            tls_group_header: Some(DEFAULT_TLS_GROUP_HEADER.to_owned()),
            trusted_proxies: IpNet::loopback(),
        }
    }

    /// The proxy-set headers besides the client address header.
    pub fn extra_headers(&self) -> impl Iterator<Item = &str> {
        [
            &self.port_header,
            &self.server_ip_header,
            &self.server_port_header,
            &self.http_proto_header,
            &self.tls_version_header,
            &self.tls_cipher_header,
            &self.tls_ech_header,
            &self.tls_group_header,
        ]
        .into_iter()
        .filter_map(|name| name.as_deref())
    }

    fn trusts(&self, peer: IpAddr) -> bool {
        self.trusted_proxies.iter().any(|net| net.contains(peer))
    }
}

/// A port header value: one decimal number 1..=65535 (the last line wins).
fn parse_port(headers: &HeaderMap, name: &str) -> Option<u16> {
    let raw = headers
        .get_all(name)
        .iter()
        .next_back()?
        .to_str()
        .ok()?
        .trim();
    if raw.is_empty() || raw.len() > 5 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().filter(|port| *port != 0)
}

/// An address header value: one non-unspecified IP address, optionally in
/// brackets (the last line wins). A value with a port, a wildcard address
/// (`::`, `0.0.0.0`), a list or anything else is not one.
fn parse_address(headers: &HeaderMap, name: &str) -> Option<IpAddr> {
    let raw = headers
        .get_all(name)
        .iter()
        .next_back()?
        .to_str()
        .ok()?
        .trim();
    let raw = raw
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(raw);
    raw.parse::<IpAddr>()
        .ok()
        .map(|ip| ip.to_canonical())
        .filter(|ip| !ip.is_unspecified())
}

/// Headers that only a relaying proxy adds (client address, RFC 7239
/// `Forwarded`, `Via`, vendor client-IP headers); any `X-Forwarded-*` header
/// counts as well ([`FORWARDING_HEADER_PREFIX`]).
pub const FORWARDING_HEADERS: &[&str] = &[
    "x-real-ip",
    "cf-connecting-ip",
    "forwarded",
    "via",
    "true-client-ip",
    "x-client-ip",
    "x-cluster-client-ip",
    "fastly-client-ip",
    "x-original-forwarded-for",
];
/// `x-forwarded-for`, `-host`, `-proto`, `-port`, `-server`, `-prefix`, ...
pub const FORWARDING_HEADER_PREFIX: &str = "x-forwarded-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientIp {
    /// Resolved client address (`None` when neither header nor peer is known).
    pub ip: Option<IpAddr>,
    /// The client's source port: the TCP peer's port when [`ip`](Self::ip)
    /// is the peer itself; behind a trusted proxy the value of the configured
    /// port header, else `None` (the peer port is then the proxy's, and a port
    /// inside an address header entry is not trusted).
    pub port: Option<u16>,
    /// The TCP peer.
    pub peer: Option<SocketAddr>,
    /// Any forwarding header was present.
    pub forwarded: bool,
    /// Whether [`ip`](Self::ip) came from a trusted proxy's forwarding header
    /// (`false` when the socket peer was used or no address is known).
    pub proxied: bool,
    /// Where the request arrived (the public listener): the accepted
    /// socket's local address when [`ip`](Self::ip) is the peer itself;
    /// behind a trusted proxy what the configured server headers say, else
    /// `None` (the local socket is then the proxy's loopback connection).
    pub server: Option<ServerAddr>,
}

/// The IPv4 address an IPv6 address wraps, for the schemes that embed one:
/// IPv4-compatible `::/96`, SIIT `::ffff:0:0:0/96`, the NAT64 prefixes
/// `64:ff9b::/96` (RFC 6052) and `64:ff9b:1::/48` (RFC 8215), 6to4 `2002::/16`
/// and Teredo `2001::/32` (the client address, stored inverted). IPv4-mapped
/// `::ffff:0:0/96` addresses are handled by `to_canonical` before this.
fn embedded_ipv4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = v6.segments();
    let pair = |hi: u16, lo: u16| (u32::from(hi) << 16) | u32::from(lo);
    let low32 = || Ipv4Addr::from(pair(s[6], s[7]));
    match s {
        // ::/96 (also `::` and `::1`, which have no real client behind them).
        [0, 0, 0, 0, 0, 0, ..] => Some(low32()),
        // ::ffff:0:a.b.c.d (RFC 2765 SIIT).
        [0, 0, 0, 0, 0xffff, 0, ..] => Some(low32()),
        // 64:ff9b::a.b.c.d (RFC 6052 well-known prefix).
        [0x64, 0xff9b, 0, 0, 0, 0, ..] => Some(low32()),
        // 64:ff9b:1::/48 (RFC 8215): the address skips bits 64-71 (RFC 6052 §2.2).
        [0x64, 0xff9b, 1, a, b, c, ..] => Some(Ipv4Addr::new(
            (a >> 8) as u8,
            a as u8,
            b as u8,
            (c >> 8) as u8,
        )),
        // 2002:a.b.c.d::/48 (6to4).
        [0x2002, hi, lo, ..] => Some(Ipv4Addr::from(pair(hi, lo))),
        // 2001:0:server:flags:port:client (Teredo): client = !low 32 bits.
        [0x2001, 0, ..] => Some(Ipv4Addr::from(!pair(s[6], s[7]))),
        _ => None,
    }
}

fn parse_ip(raw: &str) -> Option<IpAddr> {
    let raw = raw.trim();
    raw.parse::<IpAddr>()
        .ok()
        .or_else(|| raw.parse::<SocketAddr>().ok().map(|s| s.ip()))
        .or_else(|| {
            raw.strip_prefix('[')
                .and_then(|r| r.strip_suffix(']'))
                .and_then(|r| r.parse().ok())
        })
        .map(|ip: IpAddr| ip.to_canonical())
}

/// Whether a request carries any header only a relaying proxy adds.
fn has_forwarding_marker(headers: &HeaderMap) -> bool {
    headers.keys().any(|name| {
        let name = name.as_str();
        FORWARDING_HEADERS.contains(&name) || name.starts_with(FORWARDING_HEADER_PREFIX)
    })
}

impl ClientIp {
    /// [`resolve_at`](Self::resolve_at) for a request whose local socket
    /// address is not known.
    pub fn resolve(headers: &HeaderMap, peer: Option<SocketAddr>, policy: &ClientIpPolicy) -> Self {
        Self::resolve_at(headers, peer, None, policy)
    }

    /// Resolves the client of a request from `peer`, accepted on the local
    /// socket address `local`.
    pub fn resolve_at(
        headers: &HeaderMap,
        peer: Option<SocketAddr>,
        local: Option<SocketAddr>,
        policy: &ClientIpPolicy,
    ) -> Self {
        let mode = policy.mode;
        // Without a known peer nothing is trusted (the server always records
        // it; only a broken setup would not).
        let trusted_peer = peer.is_some_and(|p| policy.trusts(p.ip()));
        if let Some(name) = mode.header()
            && !trusted_peer
            && headers.contains_key(name)
            && !UNTRUSTED_HEADER_NOTED.swap(true, Ordering::Relaxed)
        {
            // No address: only that a proxy may be missing from the list.
            tracing::warn!(
                header = name,
                "a client address header came from a peer outside HZ_TRUSTED_PROXIES and was ignored (logged once); if a proxy on another host or in another container is in front, list it in HZ_TRUSTED_PROXIES"
            );
        }
        let from_header = mode.header().filter(|_| trusted_peer).and_then(|name| {
            // Raw bytes: a non-ASCII byte in a client-controlled entry must
            // not hide the entry the proxy appended.
            let value = headers.get_all(name).iter().next_back()?.as_bytes();
            let entry = match mode {
                ClientIpMode::XForwardedFor => value.rsplit(|b| *b == b',').next()?,
                _ => value,
            };
            parse_ip(std::str::from_utf8(entry).ok()?)
        });
        let proxied = from_header.is_some();
        let (ip, port, server) = match from_header {
            // Through a trusted proxy: the client's port and the address it
            // reached come from the proxy's headers, or stay unknown (the
            // socket's own ends are the proxy's loopback connection).
            Some(ip) => (
                Some(ip),
                policy
                    .port_header
                    .as_deref()
                    .and_then(|name| parse_port(headers, name)),
                policy
                    .server_ip_header
                    .as_deref()
                    .and_then(|name| parse_address(headers, name))
                    .map(|ip| ServerAddr {
                        ip,
                        port: policy
                            .server_port_header
                            .as_deref()
                            .and_then(|name| parse_port(headers, name)),
                    }),
            ),
            None => (
                peer.map(|p| p.ip().to_canonical()),
                peer.map(|p| p.port()),
                // Only together with a known peer: a local address alone
                // says nothing about who arrived there.
                local.filter(|_| peer.is_some()).map(|l| ServerAddr {
                    ip: l.ip().to_canonical(),
                    port: Some(l.port()).filter(|port| *port != 0),
                }),
            ),
        };
        let extra_header_present = policy
            .extra_headers()
            .any(|name| headers.contains_key(name));
        Self {
            ip,
            port,
            peer,
            forwarded: has_forwarding_marker(headers) || extra_header_present,
            proxied,
            server,
        }
    }

    /// Canonical text, or `""` when unknown (an empty IP is never recorded).
    pub fn ip_string(&self) -> String {
        self.ip.map(|ip| ip.to_string()).unwrap_or_default()
    }

    /// The address rate limits are keyed on: the address itself, or, for an
    /// IPv6 address that only wraps an IPv4 address ([`embedded_ipv4`]), that
    /// IPv4 address — the wrapped client is the same host however it is
    /// reached, so it must not gain a fresh budget per /64 (6to4) nor share
    /// one with every other client of a translator (NAT64, Teredo).
    fn effective_ip(&self) -> Option<IpAddr> {
        self.ip.map(|ip| match ip.to_canonical() {
            IpAddr::V6(v6) => embedded_ipv4(v6).map_or(IpAddr::V6(v6), IpAddr::V4),
            v4 => v4,
        })
    }

    /// Rate-limit key part: IPv4 addresses (also those mapped into or
    /// embedded in IPv6, see [`embedded_ipv4`]) as is, other IPv6 addresses by
    /// their /64 prefix (`2001:db8:1:2::/64`) — a single host is routinely
    /// handed a whole /64, so per-address keys would give it 2^64 budgets.
    pub fn key(&self) -> String {
        match self.effective_ip() {
            None => "unknown".to_owned(),
            Some(IpAddr::V4(v4)) => v4.to_string(),
            Some(IpAddr::V6(v6)) => {
                let s = v6.segments();
                let prefix = Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0);
                format!("{prefix}/64")
            }
        }
    }

    /// The coarser IPv6 key (`2001:db8:1::/48`) of an address whose
    /// [`key`](Self::key) is a /64; `None` for IPv4, IPv4-mapped, IPv4-embedding
    /// and unknown addresses. A routinely allocated /48 holds 65,536 /64s, each
    /// with its own per-key budget, so the credential limits also count this
    /// prefix.
    pub fn aggregate_key(&self) -> Option<String> {
        match self.effective_ip() {
            Some(IpAddr::V6(v6)) => {
                let s = v6.segments();
                let prefix = Ipv6Addr::new(s[0], s[1], s[2], 0, 0, 0, 0, 0);
                Some(format!("{prefix}/48"))
            }
            _ => None,
        }
    }

    /// A loopback TCP peer without any forwarding header (MCP local access).
    pub fn is_loopback_peer(&self) -> bool {
        !self.forwarded
            && self
                .peer
                .is_some_and(|p| p.ip().to_canonical().is_loopback())
    }
}

impl<S> FromRequestParts<S> for ClientIp
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        // The server runs with `Connection`; a service made with a plain
        // `SocketAddr` (some tests) knows the peer only.
        let (peer, local) = match parts.extensions.get::<ConnectInfo<Connection>>() {
            Some(ConnectInfo(connection)) => (Some(connection.peer), connection.local),
            None => (
                parts
                    .extensions
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|c| c.0),
                None,
            ),
        };
        Ok(Self::resolve_at(
            &parts.headers,
            peer,
            local,
            &state.config.client_ip,
        ))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_static(v));
        }
        h
    }

    /// A trusted proxy peer (the tests trust 10.0.0.0/8 and loopback).
    fn peer() -> Option<SocketAddr> {
        Some("10.1.2.3:5555".parse().unwrap())
    }

    fn policy(mode: ClientIpMode) -> ClientIpPolicy {
        let mut trusted = IpNet::loopback();
        trusted.push("10.0.0.0/8".parse().unwrap());
        ClientIpPolicy {
            mode,
            port_header: Some(DEFAULT_PORT_HEADER.to_owned()),
            server_ip_header: Some(DEFAULT_SERVER_IP_HEADER.to_owned()),
            server_port_header: Some(DEFAULT_SERVER_PORT_HEADER.to_owned()),
            http_proto_header: Some(DEFAULT_HTTP_PROTO_HEADER.to_owned()),
            tls_version_header: Some(DEFAULT_TLS_VERSION_HEADER.to_owned()),
            tls_cipher_header: Some(DEFAULT_TLS_CIPHER_HEADER.to_owned()),
            tls_ech_header: Some(DEFAULT_TLS_ECH_HEADER.to_owned()),
            tls_group_header: Some(DEFAULT_TLS_GROUP_HEADER.to_owned()),
            trusted_proxies: trusted,
        }
    }

    fn via(headers: &HeaderMap, peer: Option<SocketAddr>, mode: ClientIpMode) -> ClientIp {
        ClientIp::resolve(headers, peer, &policy(mode))
    }

    #[test]
    fn header_modes() {
        let h = headers(&[
            ("x-forwarded-for", " 203.0.113.7 , 10.0.0.1"),
            ("x-real-ip", "198.51.100.2"),
            ("cf-connecting-ip", "2001:db8::1"),
        ]);
        let ip = |mode| via(&h, peer(), mode).ip_string();
        assert_eq!(
            ip(ClientIpMode::XForwardedFor),
            "10.0.0.1",
            "the entry the nearest proxy appended"
        );
        assert_eq!(ip(ClientIpMode::XRealIp), "198.51.100.2");
        assert_eq!(ip(ClientIpMode::CfConnectingIp), "2001:db8::1");
        assert_eq!(ip(ClientIpMode::None), "10.1.2.3", "socket peer only");
    }

    #[test]
    fn client_supplied_forwarded_entries_are_ignored() {
        // The client sent `6.6.6.6`; the proxy appended the peer it saw.
        let spoofed = headers(&[("x-forwarded-for", "6.6.6.6, 203.0.113.9")]);
        assert_eq!(
            via(&spoofed, peer(), ClientIpMode::XForwardedFor).ip_string(),
            "203.0.113.9"
        );
        // A client-sent header line followed by the proxy's own line.
        let mut lines = HeaderMap::new();
        lines.append("x-forwarded-for", HeaderValue::from_static("6.6.6.6"));
        lines.append("x-forwarded-for", HeaderValue::from_static("203.0.113.10"));
        assert_eq!(
            via(&lines, peer(), ClientIpMode::XForwardedFor).ip_string(),
            "203.0.113.10"
        );
    }

    #[test]
    fn untrusted_or_invalid_headers_fall_back_to_the_peer() {
        let h = headers(&[("x-forwarded-for", "not-an-ip"), ("x-real-ip", "1.1.1.1")]);
        assert_eq!(
            via(&h, peer(), ClientIpMode::XForwardedFor).ip_string(),
            "10.1.2.3"
        );
        assert_eq!(
            via(&HeaderMap::new(), None, ClientIpMode::XForwardedFor).key(),
            "unknown"
        );
        let mapped = headers(&[
            ("x-forwarded-for", "::ffff:192.0.2.9"),
            ("x-real-ip", "[2001:db8::5]"),
        ]);
        assert_eq!(
            via(&mapped, peer(), ClientIpMode::XForwardedFor).ip_string(),
            "192.0.2.9"
        );
        assert_eq!(
            via(&mapped, peer(), ClientIpMode::XRealIp).ip_string(),
            "2001:db8::5"
        );
        let with_port = headers(&[("x-forwarded-for", "198.51.100.9:443")]);
        assert_eq!(
            via(&with_port, peer(), ClientIpMode::XForwardedFor).ip_string(),
            "198.51.100.9"
        );
    }

    #[test]
    fn non_ascii_bytes_never_hide_the_proxy_appended_entry() {
        let resolve = |raw: &[u8]| {
            let mut h = HeaderMap::new();
            h.insert("x-forwarded-for", HeaderValue::from_bytes(raw).unwrap());
            via(&h, peer(), ClientIpMode::XForwardedFor).ip_string()
        };
        // The client sent `\xe9`; the proxy appended the peer it saw.
        assert_eq!(resolve(b"\xe9, 203.0.113.5"), "203.0.113.5");
        assert_eq!(resolve("é, 198.51.100.201".as_bytes()), "198.51.100.201");
        assert_eq!(resolve(b"6.6.6.6,\xff\xfe,2001:db8::9"), "2001:db8::9");
        // Without a usable proxy entry the socket peer decides (never no key).
        assert_eq!(resolve(b"\xe9"), "10.1.2.3");
        assert_eq!(resolve(b"203.0.113.5, \xe9"), "10.1.2.3");
        assert_eq!(resolve(b"203.0.113.5,"), "10.1.2.3");
        let mut raw = HeaderMap::new();
        raw.insert("x-real-ip", HeaderValue::from_bytes(b"\xe9").unwrap());
        let resolved = via(&raw, peer(), ClientIpMode::XRealIp);
        assert_eq!(resolved.ip_string(), "10.1.2.3");
        assert_eq!(resolved.key(), "10.1.2.3");
    }

    #[test]
    fn ipv6_clients_also_have_a_48_aggregate_key() {
        let aggregate = |raw: &'static str| {
            via(
                &headers(&[("x-forwarded-for", raw)]),
                peer(),
                ClientIpMode::XForwardedFor,
            )
            .aggregate_key()
        };
        assert_eq!(
            aggregate("2001:db8:4848:1::1").as_deref(),
            Some("2001:db8:4848::/48")
        );
        assert_eq!(
            aggregate("[2001:db8:4848:ffff:1:2:3:4]:443"),
            aggregate("2001:db8:4848:7::9"),
            "every /64 of a /48 shares it"
        );
        assert_ne!(aggregate("2001:db8:4849::1"), aggregate("2001:db8:4848::1"));
        assert_eq!(aggregate("198.51.100.7"), None);
        assert_eq!(aggregate("::ffff:198.51.100.7"), None);
        assert_eq!(
            via(&HeaderMap::new(), None, ClientIpMode::None).aggregate_key(),
            None
        );
    }

    #[test]
    fn rate_limit_keys_group_ipv6_by_64() {
        let key = |raw: &'static str| {
            via(
                &headers(&[("x-forwarded-for", raw)]),
                peer(),
                ClientIpMode::XForwardedFor,
            )
            .key()
        };
        // Every address of one /64 shares a key; the full address is still
        // what the compliance trace records.
        assert_eq!(key("2001:db8:1:2::1"), "2001:db8:1:2::/64");
        assert_eq!(key("2001:db8:1:2:ffff:eeee:dddd:cccc"), "2001:db8:1:2::/64");
        assert_eq!(key("[2001:db8:1:2:aaaa::9]:443"), "2001:db8:1:2::/64");
        assert_ne!(key("2001:db8:1:3::1"), key("2001:db8:1:2::1"));
        assert_eq!(key("2001:db8::"), "2001:db8::/64");
        assert_eq!(
            via(
                &headers(&[("x-forwarded-for", "2001:db8:1:2::1")]),
                peer(),
                ClientIpMode::XForwardedFor,
            )
            .ip_string(),
            "2001:db8:1:2::1"
        );
        // IPv4 and IPv4-mapped IPv6 are unchanged.
        assert_eq!(key("198.51.100.7"), "198.51.100.7");
        assert_eq!(key("::ffff:198.51.100.7"), "198.51.100.7");
        let mapped_peer = ClientIp {
            ip: Some("::ffff:192.0.2.1".parse().unwrap()),
            port: None,
            peer: None,
            forwarded: false,
            proxied: false,
            server: None,
        };
        assert_eq!(mapped_peer.key(), "192.0.2.1");
    }

    #[test]
    fn ipv6_addresses_embedding_ipv4_are_keyed_by_the_embedded_address() {
        let resolve = |raw: &'static str| {
            via(
                &headers(&[("x-forwarded-for", raw)]),
                peer(),
                ClientIpMode::XForwardedFor,
            )
        };
        let key = |raw: &'static str| resolve(raw).key();
        // 6to4: every /64 of one IPv4 host is one client.
        assert_eq!(key("2002:c633:6401:1::1"), "198.51.100.1");
        assert_eq!(key("2002:c633:6401:2::1"), "198.51.100.1");
        assert_eq!(key("198.51.100.1"), "198.51.100.1", "same bucket as native");
        // NAT64 well-known prefix and the local-use prefix (RFC 8215, /48).
        assert_eq!(key("64:ff9b::c000:201"), "192.0.2.1");
        assert_eq!(key("64:ff9b::192.0.2.1"), "192.0.2.1");
        assert_eq!(key("64:ff9b::c633:6407"), "198.51.100.7");
        assert_ne!(key("64:ff9b::c000:201"), key("64:ff9b::c633:6407"));
        // RFC 6052 §2.2 /48 layout: 192.0.2.33 is c000:0221, bits 64-71 skipped.
        assert_eq!(key("64:ff9b:1:c000:2:2100::"), "192.0.2.33");
        assert_eq!(key("64:ff9b:1:c000:0:0:0:0"), "192.0.0.0");
        // Teredo stores the client address inverted (RFC 4380).
        assert_eq!(
            key("2001:0:4136:e378:8000:63bf:3fff:fdd2"),
            "192.0.2.45",
            "3fff:fdd2 inverted"
        );
        assert_ne!(
            key("2001:0:4136:e378:8000:63bf:3fff:fdd2"),
            key("2001:0:4136:e378:8000:1111:2222:3333")
        );
        // IPv4-compatible and SIIT.
        assert_eq!(key("::192.0.2.77"), "192.0.2.77");
        assert_eq!(key("::ffff:0:192.0.2.1"), "192.0.2.1");
        assert_eq!(key("::ffff:192.0.2.1"), "192.0.2.1");
        // No aggregate /48 for any of them (the key is an IPv4 address).
        for raw in [
            "2002:c633:6401:1::1",
            "64:ff9b::c000:201",
            "64:ff9b:1:c000:2:2100::",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "::192.0.2.77",
            "::ffff:0:192.0.2.1",
        ] {
            assert_eq!(resolve(raw).aggregate_key(), None, "{raw}");
        }
        // The recorded address stays the full one.
        assert_eq!(
            resolve("2002:c633:6401:1::1").ip_string(),
            "2002:c633:6401:1::1"
        );
        // Documentation (2001:db8::/32), ULA and global unicast stay /64 keys.
        assert_eq!(key("2001:db8:1:2::1"), "2001:db8:1:2::/64");
        assert_eq!(key("2001:1::1"), "2001:1::/64", "2001::/32 is not 2001:1::");
        assert_eq!(key("2600:1f18:1:2::1"), "2600:1f18:1:2::/64");
        assert_eq!(key("64:ff9a::1"), "64:ff9a::/64");
        assert_eq!(
            resolve("2001:db8:1:2::1").aggregate_key().as_deref(),
            Some("2001:db8:1::/48")
        );
    }

    #[test]
    fn loopback_detection_requires_no_forwarding() {
        let local = Some("127.0.0.1:9".parse().unwrap());
        assert!(via(&HeaderMap::new(), local, ClientIpMode::None).is_loopback_peer());
        let proxied = headers(&[("x-real-ip", "203.0.113.1")]);
        assert!(!via(&proxied, local, ClientIpMode::None).is_loopback_peer());
        // Every other proxy marker counts too (RFC 7239, `Via`, `X-Forwarded-*`,
        // vendor client-IP headers), whichever header the client IP is read from.
        for (name, value) in [
            ("x-forwarded-for", "203.0.113.1"),
            ("cf-connecting-ip", "203.0.113.1"),
            ("forwarded", "for=203.0.113.9;proto=https;host=evil.example"),
            ("via", "1.1 edge-proxy"),
            ("x-forwarded-host", "evil.example"),
            ("x-forwarded-proto", "https"),
            ("x-forwarded-port", "443"),
            ("x-forwarded-server", "edge"),
            ("x-forwarded-prefix", "/api"),
            ("true-client-ip", "203.0.113.1"),
            ("x-client-ip", "203.0.113.1"),
            ("x-cluster-client-ip", "203.0.113.1"),
            ("fastly-client-ip", "203.0.113.1"),
            ("x-original-forwarded-for", "203.0.113.1"),
        ] {
            for mode in [ClientIpMode::None, ClientIpMode::XForwardedFor] {
                assert!(
                    !via(&headers(&[(name, value)]), local, mode).is_loopback_peer(),
                    "{name}"
                );
            }
        }
        assert!(
            via(
                &headers(&[("host", "localhost"), ("accept", "text/event-stream")]),
                local,
                ClientIpMode::None
            )
            .is_loopback_peer(),
            "ordinary headers are not proxy markers"
        );
        assert!(!via(&HeaderMap::new(), peer(), ClientIpMode::None).is_loopback_peer());
        let v6 = Some("[::1]:9".parse().unwrap());
        assert!(via(&HeaderMap::new(), v6, ClientIpMode::None).is_loopback_peer());
    }

    #[test]
    fn forwarding_headers_from_an_untrusted_peer_are_ignored() {
        // A client that reaches the server directly cannot choose its address
        // or port, whatever it sends.
        let spoofed = headers(&[
            ("x-forwarded-for", "6.6.6.6"),
            ("x-real-ip", "6.6.6.7"),
            ("x-hz-client-port", "1"),
        ]);
        let direct = Some("203.0.113.50:40123".parse().unwrap());
        for mode in [
            ClientIpMode::XForwardedFor,
            ClientIpMode::XRealIp,
            ClientIpMode::CfConnectingIp,
        ] {
            let resolved = via(&spoofed, direct, mode);
            assert_eq!(
                (resolved.ip_string(), resolved.port),
                ("203.0.113.50".into(), Some(40123)),
                "{mode:?}"
            );
            assert!(resolved.forwarded, "still marked as forwarded");
        }
        // No peer at all: nothing is trusted.
        assert_eq!(via(&spoofed, None, ClientIpMode::XForwardedFor).ip, None);
        // The default policy trusts this machine only.
        let local = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor);
        assert_eq!(
            ClientIp::resolve(&spoofed, peer(), &local).ip_string(),
            "10.1.2.3",
            "10.0.0.0/8 is not trusted by default"
        );
        assert_eq!(
            ClientIp::resolve(&spoofed, Some("127.0.0.1:9".parse().unwrap()), &local).ip_string(),
            "6.6.6.6"
        );
        assert_eq!(
            ClientIp::resolve(
                &spoofed,
                Some("[::ffff:127.0.0.1]:9".parse().unwrap()),
                &local
            )
            .ip_string(),
            "6.6.6.6",
            "an IPv4-mapped loopback peer is loopback"
        );
    }

    #[test]
    fn the_port_header_counts_only_with_a_trusted_address_header() {
        let proxied = |port: &'static str| {
            via(
                &headers(&[
                    ("x-forwarded-for", "203.0.113.7"),
                    ("x-hz-client-port", port),
                ]),
                peer(),
                ClientIpMode::XForwardedFor,
            )
        };
        let resolved = proxied("61000");
        assert_eq!(
            (resolved.ip_string(), resolved.port),
            ("203.0.113.7".into(), Some(61000))
        );
        assert_eq!(proxied(" 443 ").port, Some(443), "surrounding spaces");
        assert_eq!(proxied("65535").port, Some(65535));
        for bad in [
            "0", "65536", "99999", "-1", "+443", "abc", "443,444", "1 2", "",
        ] {
            assert_eq!(proxied(bad).port, None, "{bad:?}");
        }
        // Without the address header the peer (the proxy itself) is the
        // client, with its own port: the port header is not mixed in.
        let only_port = headers(&[("x-hz-client-port", "61000")]);
        assert_eq!(
            via(&only_port, peer(), ClientIpMode::XForwardedFor).port,
            Some(5555)
        );
        // With no port header configured the port stays unknown.
        let mut no_port = policy(ClientIpMode::XForwardedFor);
        no_port.port_header = None;
        let resolved = ClientIp::resolve(
            &headers(&[
                ("x-forwarded-for", "203.0.113.7"),
                ("x-hz-client-port", "61000"),
            ]),
            peer(),
            &no_port,
        );
        assert_eq!(resolved.port, None);
        // The last header line wins (the proxy's own).
        let mut lines = headers(&[("x-forwarded-for", "203.0.113.7")]);
        lines.append("x-hz-client-port", HeaderValue::from_static("1111"));
        lines.append("x-hz-client-port", HeaderValue::from_static("2222"));
        assert_eq!(
            via(&lines, peer(), ClientIpMode::XForwardedFor).port,
            Some(2222)
        );
        // A port header alone marks the request as forwarded (no MCP loopback).
        let local = Some("127.0.0.1:9".parse().unwrap());
        assert!(!via(&only_port, local, ClientIpMode::None).is_loopback_peer());
    }

    #[test]
    fn a_direct_request_arrived_at_the_sockets_local_address() {
        let local = Some("198.51.100.1:443".parse().unwrap());
        let direct_peer: SocketAddr = "203.0.113.50:40123".parse().unwrap();
        let direct = Some(direct_peer);
        let resolved = ClientIp::resolve_at(
            &HeaderMap::new(),
            direct,
            local,
            &policy(ClientIpMode::XForwardedFor),
        );
        assert_eq!(
            resolved.server,
            Some(ServerAddr {
                ip: "198.51.100.1".parse().unwrap(),
                port: Some(443)
            })
        );
        assert!(!resolved.forwarded);
        // IPv4-mapped local addresses are stored as IPv4; port 0 is no port.
        let mapped = ClientIp::resolve_at(
            &HeaderMap::new(),
            direct,
            Some("[::ffff:198.51.100.1]:0".parse().unwrap()),
            &policy(ClientIpMode::None),
        );
        assert_eq!(
            mapped.server,
            Some(ServerAddr {
                ip: "198.51.100.1".parse().unwrap(),
                port: None
            })
        );
        // A client that reaches the server directly cannot choose where it
        // arrived: its headers are ignored (but mark the request forwarded).
        let spoofed = headers(&[
            ("x-forwarded-for", "6.6.6.6"),
            ("x-hz-server-ip", "6.6.6.7"),
            ("x-hz-server-port", "1"),
        ]);
        let resolved = ClientIp::resolve_at(
            &spoofed,
            direct,
            local,
            &policy(ClientIpMode::XForwardedFor),
        );
        assert_eq!(resolved.ip_string(), "203.0.113.50");
        assert_eq!(
            resolved.server,
            Some(ServerAddr {
                ip: "198.51.100.1".parse().unwrap(),
                port: Some(443)
            })
        );
        assert!(resolved.forwarded);
        // Unknown stays unknown: no local address, or no peer at all.
        assert_eq!(
            via(&HeaderMap::new(), direct, ClientIpMode::XForwardedFor).server,
            None
        );
        assert_eq!(
            ClientIp::resolve_at(
                &HeaderMap::new(),
                None,
                local,
                &policy(ClientIpMode::XForwardedFor)
            )
            .server,
            None
        );
        assert_eq!(
            format!("{:?}", resolved.server.unwrap()),
            "ServerAddr(<sealed>)"
        );
        let connection = Connection {
            peer: direct_peer,
            local,
        };
        assert_eq!(format!("{connection:?}"), "Connection(<addresses>)");
    }

    #[test]
    fn behind_a_trusted_proxy_the_arrival_address_comes_from_its_headers() {
        // The socket's own local address is the proxy's loopback connection.
        let local = Some("127.0.0.1:4646".parse().unwrap());
        let proxied = |pairs: &[(&'static str, &'static str)]| {
            let mut all = vec![("x-forwarded-for", "203.0.113.7")];
            all.extend_from_slice(pairs);
            ClientIp::resolve_at(
                &headers(&all),
                peer(),
                local,
                &policy(ClientIpMode::XForwardedFor),
            )
        };
        let addr = |ip: &str, port: Option<u16>| {
            Some(ServerAddr {
                ip: ip.parse().unwrap(),
                port,
            })
        };
        let both = proxied(&[
            ("x-hz-server-ip", "198.51.100.1"),
            ("x-hz-server-port", "443"),
        ]);
        assert_eq!(both.ip_string(), "203.0.113.7");
        assert_eq!(both.server, addr("198.51.100.1", Some(443)));
        assert!(both.forwarded);
        // The address alone is kept; a port alone is not an address.
        assert_eq!(
            proxied(&[("x-hz-server-ip", "198.51.100.1")]).server,
            addr("198.51.100.1", None)
        );
        assert_eq!(proxied(&[("x-hz-server-port", "443")]).server, None);
        // Without the headers the arrival address is unknown, never the
        // loopback socket.
        assert_eq!(proxied(&[]).server, None);
        // IPv6, bracketed or mapped; the last header line wins.
        assert_eq!(
            proxied(&[("x-hz-server-ip", "[2001:db8::1]")]).server,
            addr("2001:db8::1", None)
        );
        assert_eq!(
            proxied(&[("x-hz-server-ip", " ::ffff:198.51.100.9 ")]).server,
            addr("198.51.100.9", None)
        );
        let mut lines = headers(&[("x-forwarded-for", "203.0.113.7")]);
        lines.append("x-hz-server-ip", HeaderValue::from_static("6.6.6.6"));
        lines.append("x-hz-server-ip", HeaderValue::from_static("198.51.100.2"));
        assert_eq!(
            ClientIp::resolve_at(&lines, peer(), local, &policy(ClientIpMode::XForwardedFor))
                .server,
            addr("198.51.100.2", None)
        );
        // Anything that is not one address, or not a port, is dropped.
        for bad in [
            "",
            "198.51.100.1:443",
            "a.example",
            "198.51.100.1, 6.6.6.6",
            "::",
            "[::]",
            "0.0.0.0",
            "::ffff:0.0.0.0",
        ] {
            assert_eq!(
                proxied(&[("x-hz-server-ip", bad), ("x-hz-server-port", "443")]).server,
                None,
                "{bad:?}"
            );
        }
        for bad in ["0", "65536", "https", ""] {
            assert_eq!(
                proxied(&[
                    ("x-hz-server-ip", "198.51.100.1"),
                    ("x-hz-server-port", bad)
                ])
                .server,
                addr("198.51.100.1", None),
                "{bad:?}"
            );
        }
        // Headers that are not configured are not read.
        let mut none = policy(ClientIpMode::XForwardedFor);
        none.server_ip_header = None;
        none.server_port_header = None;
        let resolved = ClientIp::resolve_at(
            &headers(&[
                ("x-forwarded-for", "203.0.113.7"),
                ("x-hz-server-ip", "198.51.100.1"),
                ("x-hz-server-port", "443"),
            ]),
            peer(),
            local,
            &none,
        );
        assert_eq!(resolved.server, None);
        // A trusted peer that sends no client address is itself the client,
        // and arrived at the socket's local address (its own server headers
        // are not mixed in).
        let own = ClientIp::resolve_at(
            &headers(&[
                ("x-hz-server-ip", "198.51.100.1"),
                ("x-hz-server-port", "443"),
            ]),
            peer(),
            local,
            &policy(ClientIpMode::XForwardedFor),
        );
        assert_eq!(own.ip_string(), "10.1.2.3");
        assert_eq!(own.server, addr("127.0.0.1", Some(4646)));
        // A server header alone marks the request as forwarded (no MCP
        // loopback access through a proxy).
        let loopback = Some("127.0.0.1:9".parse().unwrap());
        for name in [
            "x-hz-server-ip",
            "x-hz-server-port",
            "x-hz-http-proto",
            "x-hz-tls-version",
            "x-hz-tls-cipher",
            "x-hz-tls-ech",
            "x-hz-tls-group",
        ] {
            let resolved = via(&headers(&[(name, "1")]), loopback, ClientIpMode::None);
            assert!(!resolved.is_loopback_peer(), "{name}");
            assert!(!resolved.proxied, "{name}: no client address header");
        }
    }

    #[test]
    fn proxied_is_true_only_when_resolved_from_trusted_header() {
        let h = headers(&[("x-forwarded-for", "203.0.113.7")]);
        assert!(via(&h, peer(), ClientIpMode::XForwardedFor).proxied);
        assert!(!via(&h, peer(), ClientIpMode::None).proxied);
        assert!(
            !via(
                &headers(&[("x-forwarded-for", "not-an-ip")]),
                peer(),
                ClientIpMode::XForwardedFor
            )
            .proxied
        );
        let untrusted = Some("203.0.113.50:40123".parse().unwrap());
        let direct = via(&h, untrusted, ClientIpMode::XForwardedFor);
        assert!(!direct.proxied);
        assert!(direct.forwarded);
    }

    #[test]
    fn address_ranges_parse_and_match() {
        let net = |raw: &str| raw.parse::<IpNet>();
        let v4 = net("10.0.0.0/8").unwrap();
        assert!(v4.contains("10.255.1.2".parse().unwrap()));
        assert!(v4.contains("::ffff:10.1.2.3".parse().unwrap()));
        assert!(!v4.contains("11.0.0.1".parse().unwrap()));
        assert!(!v4.contains("::1".parse().unwrap()));
        let single = net("192.0.2.7").unwrap();
        assert_eq!(single.prefix(), 32);
        assert!(single.contains("192.0.2.7".parse().unwrap()));
        assert!(!single.contains("192.0.2.8".parse().unwrap()));
        let v6 = net("fd00::/8").unwrap();
        assert!(v6.contains("fd12:3456::1".parse().unwrap()));
        assert!(!v6.contains("fe80::1".parse().unwrap()));
        assert_eq!(net("[::1]").unwrap().prefix(), 128);
        assert_eq!(net("::ffff:127.0.0.1").unwrap(), net("127.0.0.1").unwrap());
        let all = net("0.0.0.0/0").unwrap();
        assert_eq!(all.prefix(), 0);
        assert!(all.contains("198.51.100.1".parse().unwrap()));
        assert_eq!(net("10.1.2.3/8").unwrap().to_string(), "10.1.2.3/8");
        for bad in [
            "",
            "abc",
            "10.0.0.0/33",
            "::/129",
            "10.0.0.0/",
            "10.0.0.0/x",
            "300.0.0.1",
        ] {
            assert!(net(bad).is_err(), "{bad:?}");
        }
        assert!(
            IpNet::loopback()
                .iter()
                .any(|n| n.contains("127.1.2.3".parse().unwrap()))
        );
        assert!(
            IpNet::loopback()
                .iter()
                .any(|n| n.contains("::1".parse().unwrap()))
        );
    }

    #[test]
    fn the_source_port_is_kept_only_for_a_direct_peer() {
        let direct = via(&HeaderMap::new(), peer(), ClientIpMode::XForwardedFor);
        assert_eq!(
            (direct.ip_string(), direct.port),
            ("10.1.2.3".into(), Some(5555))
        );
        // Behind a proxy the peer port is the proxy's: never the client's.
        let proxied = headers(&[("x-forwarded-for", "203.0.113.7:6000")]);
        let resolved = via(&proxied, peer(), ClientIpMode::XForwardedFor);
        assert_eq!(
            (resolved.ip_string(), resolved.port),
            ("203.0.113.7".into(), None)
        );
        // A header that does not parse falls back to the peer, port included.
        let broken = headers(&[("x-forwarded-for", "not-an-ip")]);
        assert_eq!(
            via(&broken, peer(), ClientIpMode::XForwardedFor).port,
            Some(5555)
        );
        assert_eq!(via(&HeaderMap::new(), None, ClientIpMode::None).port, None);
    }
}
