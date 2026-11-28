//! `GET /api/v1/health` (contract §9; the indexer relies on `service`).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The `service` value identifying a 46Hz server.
pub const SERVICE_NAME: &str = "46hz-server";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    Ok,
    /// The database probe failed (still HTTP 200).
    Degraded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: HealthStatus,
    /// Always `46hz-server`.
    pub service: String,
    /// `HZ_SERVER_ID` (matched by the indexer against its configured id).
    #[schema(required = true)]
    pub server_id: Option<String>,
    pub version: String,
    /// `embedded` | `postgres`.
    pub db_engine: String,
    /// Highest applied migration (`null` while degraded).
    #[schema(required = true)]
    pub schema_version: Option<i64>,
    pub uptime_seconds: u64,
}
