//! What a command prints: the text for a person, or with `--json` one
//! `hz-unseal-v3` object for the key-PC app, with a stable error code.
//!
//! Neither ever carries an opened value (address, User-Agent, device, OS,
//! server address, letter text), the passphrase or secret key material:
//! opened records go only into the files `--out` names.

use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use hz_seal::SealError;
use serde_json::{Value, json};

/// The shape of `--json` output; bumped to `hz-unseal-v3` for the pure
/// post-quantum v4 seal so a stale v1/v2 binary fails loudly in `Hz46.Unseal`.
pub const JSON_SCHEMA: &str = "hz-unseal-v3";

/// The stable error codes of `--json` (`error.code`). The key-PC app picks
/// its own words by them (`unseal.error.<CODE>` in shared/locales).
pub mod code {
    pub const USAGE: &str = "USAGE";
    pub const LOCALE: &str = "LOCALE";
    pub const IO: &str = "IO";
    pub const EXISTS: &str = "EXISTS";
    pub const FORMAT: &str = "FORMAT";
    pub const MISMATCH: &str = "MISMATCH";
    pub const SELFTEST: &str = "SELFTEST";
    pub const NOT_OPENED: &str = "NOT_OPENED";
    pub const KEY_NOT_SECRET: &str = "KEY_NOT_SECRET";
    pub const KEY_UNPROTECTED: &str = "KEY_UNPROTECTED";
    pub const KEY_DAMAGED: &str = "KEY_DAMAGED";
    pub const PASSPHRASE_MISSING: &str = "PASSPHRASE_MISSING";
    pub const PASSPHRASE_WEAK: &str = "PASSPHRASE_WEAK";
    pub const PASSPHRASE_MISMATCH: &str = "PASSPHRASE_MISMATCH";
    pub const BAD_PASSPHRASE: &str = "BAD_PASSPHRASE";
    pub const TRANSFER_COPY: &str = "TRANSFER_COPY";
    pub const NOT_RECIPIENT: &str = "NOT_RECIPIENT";
    pub const SEALED_CLASSICAL: &str = "SEALED_CLASSICAL";
}

/// What a command found: the text it prints, warnings for standard error,
/// and the same facts as the `result` of `--json`.
#[derive(Debug)]
pub struct Report {
    pub text: String,
    pub warnings: Vec<String>,
    pub json: Value,
}

impl Report {
    pub fn new(text: String, json: Value) -> Self {
        Self {
            text,
            warnings: Vec::new(),
            json,
        }
    }

    pub fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        for warning in warnings {
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        self
    }
}

/// Why a command failed: the sentence it prints, a stable code, the file at
/// fault and, for the bundle commands, what is known of every item.
#[derive(Debug)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub path: Option<PathBuf>,
    pub result: Option<Value>,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: None,
            result: None,
        }
    }

    /// A seal error told in the caller's own sentence.
    pub fn of(err: &SealError, message: impl Into<String>) -> Self {
        Self {
            code: seal_code(err),
            message: message.into(),
            path: match err {
                SealError::KeyFile { path, .. } => Some(path.clone()),
                _ => None,
            },
            result: None,
        }
    }

    pub fn at(mut self, path: &Path) -> Self {
        self.path = Some(path.to_path_buf());
        self
    }

    pub fn with_result(mut self, result: Value) -> Self {
        self.result = Some(result);
        self
    }
}

impl From<SealError> for Failure {
    fn from(err: SealError) -> Self {
        Self::of(&err, err.to_string())
    }
}

/// The `--json` error code of a seal error.
pub fn seal_code(err: &SealError) -> &'static str {
    match err {
        SealError::SecretKey => "KEY_SECRET",
        SealError::NotArmoredPublicKey => "KEY_NOT_PUBLIC",
        SealError::MultipleKeys => "KEY_MULTIPLE",
        SealError::Parse(_)
        | SealError::UnsupportedVersion { .. }
        | SealError::NoSelfSignature { .. } => "KEY_INVALID",
        SealError::PrimaryAlgorithm { .. } => "KEY_PRIMARY_ALGORITHM",
        SealError::ClassicalKey { .. } => "KEY_CLASSICAL",
        SealError::Revoked { .. } => "KEY_REVOKED",
        SealError::Expired { .. } => "KEY_EXPIRED",
        SealError::NoEncryptionSubkey { .. } => "KEY_NO_ENCRYPTION",
        SealError::NoKeys | SealError::TooManyKeys(_) => "KEY_COUNT",
        SealError::DuplicateKey { .. } => "KEY_DUPLICATE",
        SealError::KeyFile { error, .. } => seal_code(error),
        SealError::Io(_) => code::IO,
        SealError::Format(_) => code::FORMAT,
        SealError::Encrypt(_) => "ENCRYPT",
        SealError::Signer(_) => "SIGNER",
        SealError::Signature(_) => "SIGNATURE",
        SealError::Mismatch(_) => code::MISMATCH,
    }
}

/// Prints the one JSON object `--json` promises.
pub fn print_json(command: &str, outcome: Result<&Report, &Failure>) {
    let mut envelope = json!({
        "schema": JSON_SCHEMA,
        "version": env!("CARGO_PKG_VERSION"),
        "command": command,
        "ok": outcome.is_ok(),
    });
    match outcome {
        Ok(report) => {
            envelope["result"] = report.json.clone();
            envelope["warnings"] = json!(report.warnings);
        }
        Err(failure) => {
            envelope["error"] = json!({
                "code": failure.code,
                "message": failure.message,
                "path": failure.path.as_ref().map(|p| p.display().to_string()),
            });
            if let Some(result) = &failure.result {
                envelope["result"] = result.clone();
            }
        }
    }
    println!("{envelope}");
}

pub fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn signed_text(at: Option<DateTime<Utc>>) -> String {
    at.map_or_else(
        || "an unknown time".to_owned(),
        |at| at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
    )
}
