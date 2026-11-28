//! `hz-unseal`: the representative's offline unified unsealer for the pure
//! post-quantum v4 origin seal, on the key PC. Run `hz-unseal --help` for the
//! commands.
//!
//! - It makes the pure post-quantum v4 seal key (`generate`: FIPS 205
//!   `SLH-DSA-SHAKE-256s` root + FIPS 203 `ML-KEM-1024` encryption key,
//!   protected by Argon2id + AES-256-GCM, with its OpenSSL 3.5+ emergency
//!   PKCS#8 PEM copy `secret-openssl.pem`, public half, revocation and
//!   fingerprint card), describes and backs it up (`key-info`,
//!   `export-public`, `backup`) and drills its restore (`practice`).
//! - It opens origin records (`46hz-origin-v4`), sealed copies
//!   (`46hz-copy-v3`) and the bundles the server exports on an authority's
//!   paper (`46hz-bundle-v1` with `46hz-text-v3` texts) in memory, verifies
//!   the server FIPS 204 `ML-DSA-87` signature and every bound value, and
//!   writes the verified records and provision documents (`open`,
//!   `bundle-info`, `open --bundle`).
//! - OpenSSL >= 3.5 (`openssl pkeyutl -decap` / `-verify`) stays a documented
//!   independent emergency fallback through standard encrypted PKCS#8 / SPKI
//!   PEM files (`secret-openssl.pem`, `seal-signer.spki.pem`), checked by
//!   `check`, `bundle-unpack` and `check --bundle --opened`.
//!
//! Boundary: this bin-only crate is the only program of 46Hz that accepts,
//! unlocks or makes a secret key or decrypts a seal. Nothing depends on it
//! and it never ships with the server (not in the server zip, the images or
//! the Linux tarballs). It has no network code and no log file.
//!
//! With `--json` every command prints one `hz-unseal-v3` object instead of
//! text (`ok`, `result` or `error` with a stable `code`): what the key-PC app
//! Hz46.Unseal reads.

mod bundle;
mod check;
mod cli;
mod files;
mod generate;
mod open;
mod passphrase;
mod practice;
mod report;
mod secret;
mod selftest;

use std::ffi::OsString;
use std::process::ExitCode;

use serde_json::json;

use cli::{Command, JSON_FLAG, USAGE, parse_args};
use report::{Failure, Report, code, print_json};

fn main() -> ExitCode {
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    // --json may stand anywhere: it changes how the outcome is printed, never
    // what the command does.
    let json = raw.iter().any(|arg| arg == JSON_FLAG);
    // args_os: a file name that is not valid Unicode is a usage error, not a panic.
    let args: Result<Vec<String>, _> = raw
        .into_iter()
        .filter(|arg| arg != JSON_FLAG)
        .map(|arg| {
            arg.into_string()
                .map_err(|raw| format!("argument {raw:?} is not valid Unicode"))
        })
        .collect();
    let command = match args.and_then(|args| parse_args(&args)) {
        Ok(command) => command,
        Err(message) => {
            if json {
                print_json("usage", Err(&Failure::new(code::USAGE, message)));
            } else {
                eprintln!("hz-unseal: {message}\n\n{USAGE}");
            }
            return ExitCode::from(2);
        }
    };
    let outcome = match &command {
        Command::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Command::Version => Ok(Report::new(
            format!("hz-unseal {}", env!("CARGO_PKG_VERSION")),
            json!({}),
        )),
        Command::Generate {
            out,
            user_id,
            passphrase_stdin,
        } => generate::run_generate(out, user_id, *passphrase_stdin),
        Command::KeyInfo(path) => secret::run_key_info(path),
        Command::KeyCheck(paths) => check::run_key_check(paths),
        Command::ExportPublic { secret, out } => secret::run_export_public(secret, out),
        Command::Backup {
            secret,
            out,
            passphrase_stdin,
        } => practice::run_backup(secret, out, *passphrase_stdin),
        Command::Practice {
            secret,
            passphrase_stdin,
        } => practice::run_practice(secret, *passphrase_stdin),
        Command::Open(args) => open::run_open(args),
        Command::BundleInfo { bundle, signer } => bundle::run_bundle_info(bundle, signer),
        Command::OpenBundle(args) => bundle::run_open_bundle(args),
        Command::SignerCheck(path) => check::run_signer_check(path),
        Command::Check(args) => check::run_check(args),
        Command::BundleUnpack {
            bundle,
            signer,
            out,
        } => bundle::run_bundle_unpack(bundle, signer, out),
        Command::CheckBundle(args) => bundle::run_check_bundle(args),
        Command::SelfTest => selftest::run_self_test_report(),
    };
    let exit = if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    };
    if json {
        print_json(command.name(), outcome.as_ref());
        return exit;
    }
    match outcome {
        Ok(report) => {
            println!("{}", report.text);
            for warning in &report.warnings {
                eprintln!("warning: {warning}");
            }
        }
        Err(failure) => eprintln!("hz-unseal: {}", failure.message),
    }
    exit
}
