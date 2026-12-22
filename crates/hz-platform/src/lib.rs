//! Operating-system integration shared by `hz-server` and `hz-indexer`.
//!
//! - [`private_fs`]: directories and files only their owner (and, on
//!   Windows, optionally SYSTEM and Administrators) can open: mode
//!   `0700` / `0600` on Unix, a protected DACL on Windows.
//! - [`env_file`]: `KEY=VALUE` files that hold a Windows service's
//!   environment (the counterpart of systemd's `EnvironmentFile=`).
//! - [`log_file`]: a daily log file with a retention window, for processes
//!   that have no console (Windows services).
//! - [`service`]: the Windows service host: install, uninstall and run under
//!   the Service Control Manager, and start, stop, restart and status for the
//!   server manager. Other platforms get [`service::ServiceError::Unsupported`].
//! - [`config_history`]: the local configuration history, a standard Git
//!   repository written without git (no remote, no network, never a secret
//!   value).

pub mod config_history;
pub mod env_file;
pub mod log_file;
pub mod private_fs;
pub mod service;

/// Monotonic build number since tag `v<CARGO_PKG_VERSION>` (`0` on the tag or without git).
pub const BUILD_NUMBER: &str = env!("HZ_BUILD_NUMBER");
/// Full 4-part build version (e.g. `1.2.0.3`), matching `hz_core::BUILD_VERSION`.
pub const BUILD_VERSION: &str = env!("HZ_BUILD_VERSION");
