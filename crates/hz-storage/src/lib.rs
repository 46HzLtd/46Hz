//! # hz-storage
//!
//! Pluggable dual-engine persistence for 46Hz. One SQL implementation runs on
//! `sqlx::AnyPool` against either an embedded SQLite (WAL) file — the
//! zero-dependency single-binary mode for B2G/edge appliances — or PostgreSQL
//! for cloud scale. Callers depend only on [`engine::StorageEngine`].
//!
//! - [`config`]: `HZ_DB_ENGINE` / `HZ_DATABASE_PATH` / `DATABASE_URL` and [`connect`].
//! - [`backup`]: consistent, private copies of the embedded database next to
//!   a running server (`hz-server backup`).
//! - [`migrate`]: the embedded, checksum-verified migration runner.
//! - [`seed`]: crisis-resource seed and the dev-only demo data set.
//! - [`transfer`]: the one-time copy of an embedded database into an empty
//!   PostgreSQL database (`hz-server transfer`).
//! - `testing` (feature `testing`): temporary databases for tests.

pub mod backup;
pub mod config;
pub mod engine;
pub mod error;
pub mod migrate;
pub mod seed;
mod sql;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod transfer;

pub use config::{StorageConfig, connect, connect_existing, plan_migrations};
pub use engine::*;
pub use error::{StorageError, StorageResult};
pub use sql::{Dialect, SqlStorage};
