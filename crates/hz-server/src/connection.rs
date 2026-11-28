//! Client-facing HTTP protocol, TLS and ECH connection metadata for
//! `/diagnosis` (`GET /api/v1/diagnosis`), read from opt-in trusted proxy
//! headers (`HZ_HTTP_PROTO_HEADER`, `HZ_TLS_VERSION_HEADER`,
//! `HZ_TLS_CIPHER_HEADER`, `HZ_TLS_ECH_HEADER`, `HZ_TLS_GROUP_HEADER`).
//!
//! Display-only: values are echoed to the requester alone with
//! `Cache-Control: no-store`, never stored, logged, traced, or used in
//! decisions, and are believed only when [`ClientIp::proxied`] is `true` (and
//! only behind a proxy configured to overwrite those headers).

use axum::http::{HeaderMap, Version};

use crate::client_ip::{ClientIp, ClientIpPolicy};

/// Connection properties echoed to the requester by `GET /api/v1/diagnosis`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub http_version: Option<String>,
    pub tls_version: Option<String>,
    pub tls_cipher_suite: Option<String>,
    /// The TLS key exchange group (`X25519MLKEM768`, `X25519`, `CurveP256`, ...).
    pub tls_group: Option<String>,
    pub ech_accepted: Option<bool>,
    pub secure: Option<bool>,
}

fn last_trimmed_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(name)
        .iter()
        .next_back()?
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_http_proto(raw: &str) -> Option<&'static str> {
    match raw.to_ascii_lowercase().as_str() {
        "http/3.0" | "http/3" | "h3" => Some("HTTP/3"),
        "http/2.0" | "http/2" | "h2" => Some("HTTP/2"),
        "http/1.1" => Some("HTTP/1.1"),
        "http/1.0" => Some("HTTP/1.0"),
        _ => None,
    }
}

fn http_version_from_axum(version: Version) -> Option<&'static str> {
    match version {
        Version::HTTP_3 => Some("HTTP/3"),
        Version::HTTP_2 => Some("HTTP/2"),
        Version::HTTP_11 => Some("HTTP/1.1"),
        Version::HTTP_10 => Some("HTTP/1.0"),
        _ => None,
    }
}

fn parse_tls_version(raw: &str) -> Option<&'static str> {
    match raw.to_ascii_lowercase().as_str() {
        "tls1.3" | "tlsv1.3" | "tls 1.3" => Some("TLS 1.3"),
        "tls1.2" | "tlsv1.2" | "tls 1.2" => Some("TLS 1.2"),
        "tls1.1" | "tlsv1.1" | "tls 1.1" => Some("TLS 1.1"),
        "tls1.0" | "tlsv1" | "tlsv1.0" | "tls 1.0" => Some("TLS 1.0"),
        _ => None,
    }
}

fn parse_tls_cipher(raw: &str) -> Option<String> {
    let ok = (4..=64).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && raw.bytes().any(|b| b.is_ascii_alphabetic())
        && raw.bytes().any(|b| b == b'_' || b == b'-');
    ok.then(|| raw.to_owned())
}

/// A key exchange group name: what Go's crypto/tls calls it (`X25519MLKEM768`,
/// `SecP256r1MLKEM768`, `X25519`, `CurveP256`; the 46Hz Caddy module) or what
/// nginx's `$ssl_curve` reports from OpenSSL (`X25519`, `prime256v1`,
/// `secp384r1`, or the codepoint, such as `0x11ec` for X25519MLKEM768, of a
/// group OpenSSL has no name for). ASCII letters, digits, `_` and `-` only,
/// with a letter, at most 48 bytes; an unexpanded placeholder
/// (`{hz.tls.group}`) or Go's `CurveID(4588)` for an unnamed group is not one.
fn parse_tls_group(raw: &str) -> Option<String> {
    let ok = (2..=48).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && raw.bytes().any(|b| b.is_ascii_alphabetic());
    ok.then(|| raw.to_owned())
}

fn parse_tls_ech(raw: &str) -> Option<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Resolves the connection metadata for `GET /api/v1/diagnosis` using the same
/// trusted-proxy check (`client.proxied`) that guards port and server-address
/// headers.
pub fn resolve(
    headers: &HeaderMap,
    version: Version,
    client: &ClientIp,
    policy: &ClientIpPolicy,
) -> ConnectionInfo {
    let proxy_header = |name: Option<&str>| -> Option<&str> {
        if !client.proxied {
            return None;
        }
        last_trimmed_header(headers, name?)
    };
    let http_version = proxy_header(policy.http_proto_header.as_deref())
        .and_then(parse_http_proto)
        .or_else(|| http_version_from_axum(version))
        .map(str::to_owned);
    let tls_version = proxy_header(policy.tls_version_header.as_deref())
        .and_then(parse_tls_version)
        .map(str::to_owned);
    let tls_cipher_suite =
        proxy_header(policy.tls_cipher_header.as_deref()).and_then(parse_tls_cipher);
    let tls_group = proxy_header(policy.tls_group_header.as_deref()).and_then(parse_tls_group);
    let ech_accepted = proxy_header(policy.tls_ech_header.as_deref()).and_then(parse_tls_ech);
    let secure = if !client.proxied {
        Some(false)
    } else if tls_version.is_some() {
        Some(true)
    } else {
        None
    };
    ConnectionInfo {
        http_version,
        tls_version,
        tls_cipher_suite,
        tls_group,
        ech_accepted,
        secure,
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::http::HeaderValue;

    use super::*;
    use crate::config::ClientIpMode;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn untrusted_peers_ignore_proxy_connection_headers_and_use_axum_version() {
        let policy = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor);
        let h = headers(&[
            ("x-forwarded-for", "6.6.6.6"),
            ("x-hz-http-proto", "HTTP/3.0"),
            ("x-hz-tls-version", "tls1.3"),
            ("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256"),
            ("x-hz-tls-ech", "true"),
            ("x-hz-tls-group", "X25519MLKEM768"),
        ]);
        let direct_peer: Option<SocketAddr> = Some("203.0.113.50:40123".parse().unwrap());
        let client = ClientIp::resolve(&h, direct_peer, &policy);
        assert!(!client.proxied);

        assert_eq!(
            resolve(&h, Version::HTTP_11, &client, &policy),
            ConnectionInfo {
                http_version: Some("HTTP/1.1".into()),
                tls_version: None,
                tls_cipher_suite: None,
                tls_group: None,
                ech_accepted: None,
                secure: Some(false),
            }
        );
        assert_eq!(
            resolve(&h, Version::HTTP_10, &client, &policy)
                .http_version
                .as_deref(),
            Some("HTTP/1.0")
        );
        assert_eq!(
            resolve(&h, Version::HTTP_2, &client, &policy)
                .http_version
                .as_deref(),
            Some("HTTP/2")
        );
        assert_eq!(
            resolve(&h, Version::HTTP_3, &client, &policy)
                .http_version
                .as_deref(),
            Some("HTTP/3")
        );
    }

    #[test]
    fn trusted_proxy_parses_caddy_and_nginx_formats_and_last_line_wins() {
        let policy = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor);
        let loopback: Option<SocketAddr> = Some("127.0.0.1:40000".parse().unwrap());

        let caddy_h3 = headers(&[
            ("x-forwarded-for", "203.0.113.7"),
            ("x-hz-http-proto", "HTTP/3.0"),
            ("x-hz-tls-version", "tls1.3"),
            ("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256"),
            ("x-hz-tls-ech", "true"),
            ("x-hz-tls-group", "X25519MLKEM768"),
        ]);
        let client = ClientIp::resolve(&caddy_h3, loopback, &policy);
        assert!(client.proxied);
        assert_eq!(
            resolve(&caddy_h3, Version::HTTP_11, &client, &policy),
            ConnectionInfo {
                http_version: Some("HTTP/3".into()),
                tls_version: Some("TLS 1.3".into()),
                tls_cipher_suite: Some("TLS_AES_128_GCM_SHA256".into()),
                tls_group: Some("X25519MLKEM768".into()),
                ech_accepted: Some(true),
                secure: Some(true),
            }
        );

        let nginx = headers(&[
            ("x-forwarded-for", "203.0.113.8"),
            ("x-hz-http-proto", "h2"),
            ("x-hz-tls-version", "TLSv1.2"),
            ("x-hz-tls-cipher", "ECDHE-RSA-AES128-GCM-SHA256"),
            ("x-hz-tls-ech", "0"),
            ("x-hz-tls-group", "x25519"),
        ]);
        assert_eq!(
            resolve(&nginx, Version::HTTP_11, &client, &policy),
            ConnectionInfo {
                http_version: Some("HTTP/2".into()),
                tls_version: Some("TLS 1.2".into()),
                tls_cipher_suite: Some("ECDHE-RSA-AES128-GCM-SHA256".into()),
                tls_group: Some("x25519".into()),
                ech_accepted: Some(false),
                secure: Some(true),
            }
        );

        for (raw_tls, expected) in [
            ("TLS 1.3", "TLS 1.3"),
            ("tlsv1.3", "TLS 1.3"),
            ("tls1.2", "TLS 1.2"),
            ("TLS 1.2", "TLS 1.2"),
            ("tls1.1", "TLS 1.1"),
            ("TLSv1.1", "TLS 1.1"),
            ("TLS 1.1", "TLS 1.1"),
            ("tls1.0", "TLS 1.0"),
            ("TLSv1", "TLS 1.0"),
            ("TLS 1.0", "TLS 1.0"),
        ] {
            let h = headers(&[
                ("x-forwarded-for", "203.0.113.8"),
                ("x-hz-tls-version", raw_tls),
            ]);
            assert_eq!(
                resolve(&h, Version::HTTP_11, &client, &policy)
                    .tls_version
                    .as_deref(),
                Some(expected),
                "{raw_tls}"
            );
        }

        // Spoofed first line followed by proxy-overwritten second line: last wins.
        let layered = headers(&[
            ("x-forwarded-for", "203.0.113.9"),
            ("x-hz-http-proto", "HTTP/3.0"),
            ("x-hz-http-proto", " h3 "),
            ("x-hz-tls-version", "tls1.0"),
            ("x-hz-tls-version", " tls1.3 "),
            ("x-hz-tls-cipher", "BAD_CIPHER"),
            ("x-hz-tls-cipher", " TLS_CHACHA20_POLY1305_SHA256 "),
            ("x-hz-tls-ech", "false"),
            ("x-hz-tls-ech", " 1 "),
            ("x-hz-tls-group", "X25519"),
            ("x-hz-tls-group", " SecP256r1MLKEM768 "),
        ]);
        assert_eq!(
            resolve(&layered, Version::HTTP_11, &client, &policy),
            ConnectionInfo {
                http_version: Some("HTTP/3".into()),
                tls_version: Some("TLS 1.3".into()),
                tls_cipher_suite: Some("TLS_CHACHA20_POLY1305_SHA256".into()),
                tls_group: Some("SecP256r1MLKEM768".into()),
                ech_accepted: Some(true),
                secure: Some(true),
            }
        );
    }

    #[test]
    fn placeholders_invalid_values_and_unconfigured_headers_return_none() {
        let policy = ClientIpPolicy::behind_local_proxy(ClientIpMode::XForwardedFor);
        let loopback: Option<SocketAddr> = Some("127.0.0.1:40000".parse().unwrap());
        let placeholder_headers = headers(&[
            ("x-forwarded-for", "203.0.113.7"),
            ("x-hz-http-proto", "{http.request.proto}"),
            ("x-hz-tls-version", "{http.request.tls.version}"),
            ("x-hz-tls-cipher", "{http.request.tls.cipher_suite}"),
            ("x-hz-tls-ech", "{http.request.tls.ech}"),
            ("x-hz-tls-group", "{hz.tls.group}"),
        ]);
        let client = ClientIp::resolve(&placeholder_headers, loopback, &policy);
        assert_eq!(
            resolve(&placeholder_headers, Version::HTTP_11, &client, &policy),
            ConnectionInfo {
                http_version: Some("HTTP/1.1".into()),
                tls_version: None,
                tls_cipher_suite: None,
                tls_group: None,
                ech_accepted: None,
                secure: None,
            }
        );

        let too_long = "A_".repeat(33);
        for bad_cipher in [
            "a_b",
            "none",
            "1234_5678",
            "TLS AES",
            "{TLS_AES}",
            too_long.as_str(),
        ] {
            let h = headers(&[
                ("x-forwarded-for", "203.0.113.7"),
                ("x-hz-tls-cipher", bad_cipher),
            ]);
            assert_eq!(
                resolve(&h, Version::HTTP_11, &client, &policy).tls_cipher_suite,
                None,
                "{bad_cipher:?}"
            );
        }

        let too_long_group = "X".repeat(49);
        for bad_group in [
            "X",
            "4588",
            "CurveID(4588)",
            "X25519 MLKEM768",
            "X25519,MLKEM768",
            "{hz.tls.group}",
            "hz.tls.group",
            "X25519MLKEM768;",
            too_long_group.as_str(),
        ] {
            let h = headers(&[
                ("x-forwarded-for", "203.0.113.7"),
                ("x-hz-tls-group", bad_group),
            ]);
            assert_eq!(
                resolve(&h, Version::HTTP_11, &client, &policy).tls_group,
                None,
                "{bad_group:?}"
            );
        }
        for good_group in [
            "X25519MLKEM768",
            "SecP384r1MLKEM1024",
            "MLKEM1024",
            "CurveP521",
            "prime256v1",
            "0x11ec",
            "x25519_kyber768",
        ] {
            let h = headers(&[
                ("x-forwarded-for", "203.0.113.7"),
                ("x-hz-tls-group", good_group),
            ]);
            assert_eq!(
                resolve(&h, Version::HTTP_11, &client, &policy)
                    .tls_group
                    .as_deref(),
                Some(good_group),
            );
        }
        // An empty value (Caddy's module on a connection without TLS) is none.
        let empty = headers(&[("x-forwarded-for", "203.0.113.7"), ("x-hz-tls-group", " ")]);
        assert_eq!(
            resolve(&empty, Version::HTTP_11, &client, &policy).tls_group,
            None
        );

        let mut opt_out = policy.clone();
        opt_out.http_proto_header = None;
        opt_out.tls_version_header = None;
        opt_out.tls_cipher_header = None;
        opt_out.tls_ech_header = None;
        opt_out.tls_group_header = None;
        let full = headers(&[
            ("x-forwarded-for", "203.0.113.7"),
            ("x-hz-http-proto", "HTTP/3.0"),
            ("x-hz-tls-version", "tls1.3"),
            ("x-hz-tls-cipher", "TLS_AES_128_GCM_SHA256"),
            ("x-hz-tls-ech", "true"),
            ("x-hz-tls-group", "X25519MLKEM768"),
        ]);
        assert_eq!(
            resolve(&full, Version::HTTP_11, &client, &opt_out),
            ConnectionInfo {
                http_version: Some("HTTP/1.1".into()),
                tls_version: None,
                tls_cipher_suite: None,
                tls_group: None,
                ech_accepted: None,
                secure: None,
            }
        );
    }
}
