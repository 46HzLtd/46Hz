//! # hz-server
//!
//! The 46Hz `/api/v1` server: axum REST + Server-Sent Events over the
//! [`hz_storage::StorageEngine`] contract, with live settings, per-device user
//! sessions, personal staff accounts with signed staff sessions and (feature `embed-web`) the static web UI.
//!
//! | module | role |
//! |---|---|
//! | [`config`] | `HZ_*` environment (injectable lookup) and production hardening |
//! | [`secrets`] | migration-code pepper, settings encryption (AES-256-GCM `enc:v1:`) |
//! | [`settings_store`] | layered live settings (factory → toml → override json → DB) |
//! | [`state`] | [`AppState`] shared by every handler |
//! | [`error`] | [`ApiError`] → `{ "error": { "code", "fields"? } }` |
//! | [`extract`] | JSON body extractor and field validation helpers |
//! | [`auth`] / [`cookies`] | user (cookie or Bearer) and staff extractors, cookie builders |
//! | [`staff`] / [`staff_cli`] | personal staff accounts: the three enrollment words (issuing, keyed digests, the account they enroll), development accounts; `hz-server staff …` |
//! | [`passkey`] | staff passkeys: the relying party, one-time stateless challenges, the WebAuthn JSON and options, the checks every ceremony shares |
//! | [`client_ip`] / [`rate_limit`] | client IP policy (and the address a request arrived at) and the sliding-window limiter |
//! | [`connection`] | display-only HTTP/TLS/ECH connection metadata from trusted proxy headers for `/diagnosis` |
//! | [`origin`] | sealed network origins and receipt-time sealed raw texts (`46hz-raw-v1`) |
//! | [`origin_cli`] | `hz-server origin stats`: counts of the stored origin records and the seal keys, for the operator |
//! | [`pii`] | Stage 1 local PII masking helper and external AI gate |
//! | [`seal_existing_cli`] | `hz-server seal-existing`: seals and masks pre-existing unsealed rows and reclaims dead tuples |
//! | [`compliance_cli`] | `hz-server verify-register` (the hash chain of the disclosure register) and `hz-server compliance report` (the half-yearly counts) |
//! | [`migrate_cli`] | `hz-server migrate` and its read-only `--dry-run` (the pending migrations and what the seal reset of schema 17 would delete) |
//! | [`backup_cli`] | `hz-server backup`: a consistent, private, checked copy of the embedded database next to a running server |
//! | [`transfer_cli`] | `hz-server transfer`: the one-time move of an embedded database into an empty PostgreSQL database (`hz_storage::transfer`) |
//! | [`env_vars`] / [`config_cli`] | every environment variable (`config describe`), and `hz-server config show|check|set|generate-secret|history|diff|restore|snapshot` over the service environment file and the local configuration history |
//! | [`manage_cli`] | `hz-server manage status`, `service start|stop|restart|status` and `seal status` for the server manager app |
//! | [`device`] | the device model and OS a submission reports (client hints, native app headers, User-Agent): sealed, with only the OS family in clear |
//! | [`security`] | security headers, CORS, CSRF origin guard, request ids |
//! | [`sse`] | event-bus fan-out with per-audience filtering and heartbeats |
//! | [`web`] | static web export resolver (SPA fallbacks) |
//! | [`routes`] | the HTTP surface (`routes::diagnosis` is the single narrow self-echo exception: echoes the caller's own live values with `Cache-Control: no-store`, never stored, logged, traced, or shown to staff); [`routes::router`] assembles the app |
//! | [`mcp`] | the MCP JSON-RPC server (`/api/v1/mcp`) |
//! | [`api`] | wire DTOs (`camelCase`, `utoipa::ToSchema`) |
//! | [`openapi`] | the OpenAPI 3.1 document (`hz-server emit-openapi`) |
//! | [`serve`] | process bootstrap, scheduler daemons, graceful shutdown |
//!
//! The AI implementation is injected as `Arc<dyn hz_core::ai::AiMiddleware>`
//! through [`serve::AiSource`]: the binary builds `hz_ai::LlmMiddleware`
//! over the live settings ([`serve::AiSource::llm_middleware`]); tests
//! use deterministic doubles; [`ai_fallback::HoldForReviewAi`] is a minimal
//! hold-everything fail-safe.

pub mod access_log;
pub mod ai_fallback;
pub mod api;
pub mod asn;
pub mod auth;
pub mod backup_cli;
pub mod client_ip;
pub mod compliance_cli;
pub mod config;
pub mod config_cli;
pub mod connection;
pub mod cookies;
pub mod device;
pub mod env_vars;
pub mod error;
pub mod extract;
pub mod locale;
pub mod manage_cli;
pub mod mcp;
pub mod migrate_cli;
pub mod openapi;
pub mod origin;
pub mod origin_cli;
pub mod passkey;
pub mod pending_drain;
pub mod pii;
pub mod rate_limit;
pub mod routes;
pub mod seal_existing_cli;
pub mod secrets;
pub mod security;
pub mod serve;
pub mod service;
pub mod settings_store;
pub mod sse;
pub mod staff;
pub mod staff_cli;
pub mod state;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod transfer_cli;
pub mod web;

pub use config::ServerConfig;
pub use error::{ApiError, ApiResult};
pub use routes::router;
pub use state::AppState;
