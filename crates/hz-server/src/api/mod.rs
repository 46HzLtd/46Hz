//! Wire DTOs of `/api/v1` (contract §9: DTOs live here, not in hz-core).
//!
//! Conventions for every module:
//! - `#[derive(Serialize, ToSchema)]` + `#[serde(rename_all = "camelCase")]`;
//!   enums use hz-core wire types (UPPER_SNAKE).
//! - Timestamps are `String` fields built with [`rfc3339`] (UTC, milliseconds)
//!   and annotated `#[schema(format = DateTime)]`.
//! - A field with a person's text serializes through [`text_lines`] or
//!   [`opt_text_lines`] (one kind of line end), except in a compliance packet,
//!   whose text goes with its hash.
//! - Request DTOs document the body for OpenAPI; handlers parse the raw
//!   object with [`crate::extract::Fields`] so wrong types become `422 type`.
//! - Never serialize another user's id, letter raw text to non-authors,
//!   hashes or network origins (staff get an origin summary only; the single
//!   narrow exception is [`diagnosis`], which echoes the requester's own live
//!   origin and connection values back to them alone on `GET /api/v1/diagnosis`
//!   with `Cache-Control: no-store`, never stored, logged, traced, or shown to
//!   staff).

pub mod admin;
pub mod ai;
pub mod common;
pub mod config;
pub mod counsel;
pub mod diagnosis;
pub mod events;
pub mod health;
pub mod letters;
pub mod limits;
pub mod mcp;
pub mod pool;
pub mod replies;
pub mod requests;
pub mod session;
pub mod support;
pub mod translations;

pub use common::{ErrorBody, ErrorDetail, opt_text_lines, rfc3339, rfc3339_opt, text_lines};
