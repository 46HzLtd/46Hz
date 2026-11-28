//! # hz-core
//!
//! Shared domain for the 46Hz Trinity architecture: entities and enums, the
//! live-editable [`settings::EditableSystemSettings`], the
//! [`ai::AiMiddleware`] contract, Zero-PII credential primitives, the
//! Schumann harmonic caps and 15-minute reply lease rules, safety routing,
//! user-agent classification, the origin record vocabulary (the origin itself
//! is sealed by `hz-seal`), personal staff account rules (three-word
//! enrollment words and passkey (WebAuthn) verification, with the small CBOR
//! reader it needs), the embedded localization catalog, audit
//! vocabulary, the SSE event bus, and the vocabulary of requests from
//! authorities: the bundle that leaves the server (`46hz-bundle-v1`), the
//! hash chain of the disclosure register (the retired `46HZ-LE-PACKET-V1`
//! generator stays for the published contract).

pub mod ai;
pub mod cbor;
pub mod compliance;
pub mod crypto;
pub mod domain;
pub mod error;
pub mod events;
pub mod i18n;
pub mod ip;
pub mod lease;
pub mod moderation;
pub mod passkey;
pub mod resources;
pub mod routing;
pub mod settings;
pub mod staff;
pub mod text;

pub use domain::*;
pub use error::{DomainError, ErrorCode};
pub use settings::EditableSystemSettings;
