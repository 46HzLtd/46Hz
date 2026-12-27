//! # hz-core
//!
//! Shared domain for the 46Hz Trinity architecture: entities and enums, the
//! live-editable [`settings::EditableSystemSettings`], the
//! [`ai::AiMiddleware`] contract, Zero-PII credential primitives, the
//! Schumann harmonic caps and 15-minute reply lease rules, safety routing,
//! user-agent classification, the origin record vocabulary (the origin itself
//! is sealed by `hz-seal`), personal staff account rules (three-word sign-in
//! phrases, generation, normalization and keyed PBKDF2 digests, and the codes of
//! authenticator apps), the embedded
//! localization catalog, audit
//! vocabulary, the SSE event bus, and the vocabulary of requests from
//! authorities: the bundle that leaves the server (`46hz-bundle-v1`), the
//! hash chain of the disclosure register (the retired `46HZ-LE-PACKET-V1`
//! generator stays for the published contract).

pub mod ai;
pub mod compliance;
pub mod crypto;
pub mod domain;
pub mod error;
pub mod events;
pub mod i18n;
pub mod ip;
pub mod lease;
pub mod moderation;
pub mod resources;
pub mod routing;
pub mod settings;
pub mod staff;
pub mod text;
pub mod totp;

pub use domain::*;
pub use error::{DomainError, ErrorCode};
pub use settings::EditableSystemSettings;

/// Monotonic build number since tag `v<CARGO_PKG_VERSION>` (`0` on the tag or without git).
pub const BUILD_NUMBER: &str = env!("HZ_BUILD_NUMBER");
/// Full 4-part build version (e.g. `1.2.0.3`), kept deterministic from Git commit distance or `HZ_BUILD_NUMBER`.
pub const BUILD_VERSION: &str = env!("HZ_BUILD_VERSION");
