//! Wire DTOs for `GET /api/v1/diagnosis`, `/diagnosis/ping`, and `/diagnosis/stream`.
//!
//! Narrow self-echo exception: [`DiagnosisOrigin`] and [`DiagnosisConnection`]
//! echo the requester's own live request metadata back to them alone with
//! `Cache-Control: no-store`. Never stored, logged, traced, or shown to staff.

use std::fmt;

use hz_core::{OsFamily, Redacted, redacted_presence};
use serde::Serialize;
use utoipa::ToSchema;

/// `GET /api/v1/diagnosis`: what the server sees for the current request, plus
/// the caller's mailbox summary when signed in.
#[derive(Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisResponse {
    #[schema(format = DateTime)]
    pub server_time: String,
    pub origin: DiagnosisOrigin,
    pub connection: DiagnosisConnection,
    pub seal: DiagnosisSeal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<DiagnosisMailbox>,
}

// `Debug` redacts `origin` so no handler/test log ever prints client addresses or headers.
impl fmt::Debug for DiagnosisResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiagnosisResponse")
            .field("server_time", &self.server_time)
            .field("origin", &Redacted)
            .field("connection", &self.connection)
            .field("seal", &self.seal)
            .field("mailbox", &self.mailbox.as_ref().map(|_| "<present>"))
            .finish()
    }
}

/// Origin values a submission made right now would seal (plus the coarse clear
/// fields `osFamily` and `client` it would keep), echoed to the caller alone.
/// `asn` / `asnName` are the network of the caller's address, looked up live
/// from the offline table for this echo only: no record keeps them.
#[derive(Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisOrigin {
    #[schema(required = true)]
    pub ip: Option<String>,
    #[schema(required = true)]
    pub port: Option<u16>,
    /// `"IPV4"` or `"IPV6"` when an address is known.
    #[schema(required = true)]
    pub ip_family: Option<String>,
    pub via_proxy: bool,
    #[schema(required = true)]
    pub user_agent: Option<String>,
    #[schema(required = true)]
    pub reported_device_model: Option<String>,
    #[schema(required = true)]
    pub reported_os: Option<String>,
    #[schema(required = true)]
    pub server_ip: Option<String>,
    #[schema(required = true)]
    pub server_port: Option<u16>,
    #[schema(required = true)]
    pub os_family: Option<OsFamily>,
    #[schema(required = true)]
    pub asn: Option<u32>,
    #[schema(required = true)]
    pub asn_name: Option<String>,
    /// `web` | `maui` | `winui` | `other`.
    pub client: String,
}

impl fmt::Debug for DiagnosisOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiagnosisOrigin")
            .field("ip", &redacted_presence(&self.ip))
            .field("port", &redacted_presence(&self.port))
            .field("ip_family", &self.ip_family)
            .field("via_proxy", &self.via_proxy)
            .field("user_agent", &redacted_presence(&self.user_agent))
            .field(
                "reported_device_model",
                &redacted_presence(&self.reported_device_model),
            )
            .field("reported_os", &redacted_presence(&self.reported_os))
            .field("server_ip", &redacted_presence(&self.server_ip))
            .field("server_port", &redacted_presence(&self.server_port))
            .field("os_family", &self.os_family)
            .field("asn", &self.asn)
            .field("asn_name", &self.asn_name)
            .field("client", &self.client)
            .finish()
    }
}

/// Display-only connection protocol/TLS/ECH properties reported by a trusted
/// proxy (or `axum::http::Version` when direct).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisConnection {
    #[schema(required = true)]
    pub http_version: Option<String>,
    #[schema(required = true)]
    pub tls_version: Option<String>,
    #[schema(required = true)]
    pub tls_cipher_suite: Option<String>,
    /// The TLS key exchange group the connection used (`X25519MLKEM768`,
    /// `X25519`, `CurveP256`, ...), from `HZ_TLS_GROUP_HEADER`. Absent when that
    /// header is not configured, not sent or not a group name (older servers
    /// never send it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls_group: Option<String>,
    #[schema(required = true)]
    pub ech_accepted: Option<bool>,
    #[schema(required = true)]
    pub secure: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisSeal {
    pub keys_configured: bool,
    pub address_known: bool,
}

/// Caller's own active device sessions and activity counts (never includes
/// `tokenHash` or `userId`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisMailbox {
    pub sessions: Vec<DiagnosisSession>,
    pub counts: DiagnosisCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisSession {
    /// `web` | `maui` | `winui` | `other`.
    pub client: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub last_seen_at: String,
    #[schema(format = DateTime)]
    pub expires_at: String,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisCounts {
    pub letters: i64,
    pub replies: i64,
    pub comments: i64,
}

/// `GET /api/v1/diagnosis/ping`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisPing {
    #[schema(format = DateTime)]
    pub server_time: String,
}

/// `event: diagnosis` SSE payload emitted by `GET /api/v1/diagnosis/stream`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosisStreamEvent {
    #[schema(format = DateTime)]
    pub at: String,
    pub sequence: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_origin_and_sensitive_fields() {
        let origin = DiagnosisOrigin {
            ip: Some("203.0.113.77".into()),
            port: Some(54321),
            ip_family: Some("IPV4".into()),
            via_proxy: true,
            user_agent: Some("SecretDiagnosisUA/9.0".into()),
            reported_device_model: Some("SecretModel X9".into()),
            reported_os: Some("SecretOS 15".into()),
            server_ip: Some("198.51.100.42".into()),
            server_port: Some(8443),
            os_family: Some(OsFamily::Android),
            asn: Some(4766),
            asn_name: Some("KIXS-AS-KR".into()),
            client: "web".into(),
        };
        let response = DiagnosisResponse {
            server_time: "2026-11-21T00:00:00.000Z".into(),
            origin: origin.clone(),
            connection: DiagnosisConnection {
                http_version: Some("HTTP/3".into()),
                tls_version: Some("TLS 1.3".into()),
                tls_cipher_suite: Some("TLS_AES_128_GCM_SHA256".into()),
                tls_group: Some("X25519MLKEM768".into()),
                ech_accepted: Some(true),
                secure: Some(true),
            },
            seal: DiagnosisSeal {
                keys_configured: true,
                address_known: true,
            },
            mailbox: None,
        };
        let printed = format!("{origin:?} {response:?} {origin:#?} {response:#?}");
        for secret in [
            "203.0.113.77",
            "54321",
            "SecretDiagnosisUA",
            "SecretModel",
            "SecretOS",
            "198.51.100.42",
            "8443",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("<redacted>"));
    }
}
