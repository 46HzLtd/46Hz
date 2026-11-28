//! `hz-server verify-register` and `hz-server compliance report`: what the
//! representative runs at the server console for the disclosure register
//! (compliance plan P9, decisions record section 8).
//!
//! ```text
//! hz-server verify-register [--env-file <path>] [--json]
//! hz-server compliance report (--half <yyyy>-H1|H2 | --from <RFC 3339> --to <RFC 3339>) [--env-file <path>] [--json]
//! ```
//!
//! - `verify-register` walks the whole disclosure register and checks that
//!   every entry continues the hash chain. It exits 1 when one does not and
//!   says which position (never the content of an entry). It prints the head
//!   of the chain (entry number and hash); the representative keeps that line
//!   offline with each half-yearly report, the register's only anchor off the
//!   server (the monthly manifest is gone since schema 17).
//! - `compliance report` prints the counts for the half-yearly report (no id
//!   and no content of any request). A half year is counted in Korea
//!   Standard Time.
//!
//! Every command only reads the database: it is opened as it is
//! ([`hz_storage::connect_existing`]: no migration, safe next to a running
//! server). With `--env-file` (the Windows service's environment file) a
//! command works from that file's folder, like `hz-server staff`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use hz_core::compliance::{kst_text, month_bounds, utc_text};
use hz_storage::{DisclosureReport, DynStorage, RegisterVerification, StorageEngine};
use serde::Serialize;

use crate::config::ServerConfig;
use crate::staff_cli::ensure_database_exists;

pub const USAGE: &str = "hz-server verify-register [--env-file <path>] [--json]
       hz-server compliance report (--half <yyyy>-H1|H2 | --from <RFC 3339> --to <RFC 3339>) [--env-file <path>] [--json]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComplianceCommand {
    /// `hz-server verify-register`.
    VerifyRegister,
    /// `hz-server compliance report` over `[from, to)`.
    Report {
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceArgs {
    pub command: ComplianceCommand,
    pub env_file: Option<PathBuf>,
    /// Print one JSON object instead of text.
    pub json: bool,
}

/// What a command prints on stdout, and whether it found everything in
/// order (`false`: exit code 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub output: String,
    pub ok: bool,
}

#[derive(Debug, Default)]
struct Options {
    positional: Vec<String>,
    values: BTreeMap<&'static str, String>,
    json: bool,
}

/// Splits `args` into positional words, the options of `value_flags` (each
/// with a value, at most once) and `--json`.
fn read_options(args: &[String], value_flags: &[&'static str]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        if let Some(known) = value_flags.iter().find(|known| **known == flag) {
            let value = match inline {
                Some(value) => value,
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{flag} needs a value"))?,
            };
            if value.is_empty() {
                return Err(format!("{flag} needs a value"));
            }
            if options.values.insert(*known, value).is_some() {
                return Err(format!("{flag} is given twice"));
            }
        } else if flag == "--json" && inline.is_none() {
            options.json = true;
        } else if flag.starts_with('-') {
            return Err(format!("unknown option `{flag}`"));
        } else {
            options.positional.push(arg.clone());
        }
    }
    Ok(options)
}

/// Parses the arguments after `verify-register`.
pub fn parse_verify_args(args: &[String]) -> Result<ComplianceArgs, String> {
    let mut options = read_options(args, &["--env-file"])?;
    if let Some(extra) = options.positional.first() {
        return Err(format!("unexpected argument `{extra}`"));
    }
    Ok(ComplianceArgs {
        command: ComplianceCommand::VerifyRegister,
        env_file: options.values.remove("--env-file").map(PathBuf::from),
        json: options.json,
    })
}

/// Parses the arguments after `compliance`.
pub fn parse_args(args: &[String]) -> Result<ComplianceArgs, String> {
    let mut options = read_options(args, &["--env-file", "--half", "--from", "--to"])?;
    let env_file = options.values.remove("--env-file").map(PathBuf::from);
    let positional = std::mem::take(&mut options.positional);
    let words: Vec<&str> = positional.iter().map(String::as_str).collect();
    let command = match words.as_slice() {
        [] => return Err("compliance needs a command: report".to_owned()),
        ["report", extra, ..] => {
            return Err(format!("unexpected argument `{extra}`"));
        }
        ["report"] => {
            let (from, to) = report_period(
                options.values.remove("--half"),
                options.values.remove("--from"),
                options.values.remove("--to"),
            )?;
            ComplianceCommand::Report { from, to }
        }
        [other, ..] => return Err(format!("unknown compliance command `{other}`")),
    };
    if let Some(flag) = options.values.keys().next() {
        return Err(format!("{flag} does not belong to this command"));
    }
    Ok(ComplianceArgs {
        command,
        env_file,
        json: options.json,
    })
}

/// The half year `<yyyy>-H1` (January to June) or `<yyyy>-H2` (July to
/// December) as `[from, to)`, counted in Korea Standard Time.
pub fn half_bounds(half: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let (year, part) = half.split_once('-')?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (first, last) = match part.to_ascii_uppercase().as_str() {
        "H1" => ("01", "06"),
        "H2" => ("07", "12"),
        _ => return None,
    };
    let from = month_bounds(&format!("{year}-{first}"))?.0;
    let to = month_bounds(&format!("{year}-{last}"))?.1;
    Some((from, to))
}

fn report_period(
    half: Option<String>,
    from: Option<String>,
    to: Option<String>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), String> {
    let time = |flag: &str, value: &str| {
        DateTime::parse_from_rfc3339(value)
            .map(|at| at.with_timezone(&Utc))
            .map_err(|_| {
                format!("{flag} `{value}` is not an RFC 3339 time (2026-07-01T00:00:00+09:00)")
            })
    };
    match (half, from, to) {
        (Some(half), None, None) => half_bounds(&half)
            .ok_or_else(|| format!("`{half}` is not a half year (yyyy-H1 or yyyy-H2)")),
        (None, Some(from), Some(to)) => {
            let from = time("--from", &from)?;
            let to = time("--to", &to)?;
            if to <= from {
                return Err("--to must be after --from".to_owned());
            }
            Ok((from, to))
        }
        _ => Err("compliance report needs --half <yyyy>-H1|H2, or both --from and --to".to_owned()),
    }
}

// ───────────────────────────── verify-register ─────────────────────────────

/// What `hz-server verify-register --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyReport {
    /// Every entry continues the chain.
    pub ok: bool,
    /// Entries that continue the chain, counted from the first.
    pub verified: i64,
    /// Position of the last entry that continues the chain (0: none).
    pub head_seq: i64,
    /// Its hash (64 zeros while the register is empty).
    pub head_hash: String,
    /// Position of the first entry that does not; `null` when all do.
    pub fault_seq: Option<i64>,
    /// What is wrong with it (no content of the entry).
    pub fault: Option<String>,
}

impl VerifyReport {
    pub fn new(verification: &RegisterVerification) -> Self {
        Self {
            ok: verification.ok(),
            verified: verification.verified,
            head_seq: verification.head.seq,
            head_hash: verification.head.entry_hash.clone(),
            fault_seq: verification.fault_seq,
            fault: verification.fault.clone(),
        }
    }

    /// The report as the representative reads it.
    pub fn to_text(&self) -> String {
        match (&self.fault, self.verified) {
            (None, 0) => "the disclosure register is empty (nothing to verify)".to_owned(),
            (None, verified) => format!(
                "the disclosure register verifies: {verified} entries, each continuing the chain\nhead: entry {} {}",
                self.head_seq, self.head_hash
            ),
            (Some(fault), verified) => format!(
                "the disclosure register does NOT verify at entry {}: {fault}\n{verified} entries before it continue the chain (last good: entry {} {})\nthe register was changed outside the server, or an entry is missing: keep the database as it is and compare with the last register head kept offline (the head line of `hz-server verify-register`, kept with each half-yearly report)",
                self.fault_seq.unwrap_or_default(),
                self.head_seq,
                self.head_hash
            ),
        }
    }
}

// ───────────────────────────── compliance report ─────────────────────────────

fn report_text(report: &DisclosureReport) -> String {
    let mut out = format!(
        "requests from authorities, {} to {} ({} to {})\npreservation requests received: {}\nprovisions: {}\npeople whose records were provided: {}",
        utc_text(report.from),
        utc_text(report.to),
        kst_text(report.from),
        kst_text(report.to),
        report.preservation_requests,
        report.provisions_by_ground.values().sum::<i64>(),
        report.people
    );
    for (title, counts) in [
        ("provisions by ground", &report.provisions_by_ground),
        ("items provided by kind", &report.items_by_kind),
        ("register entries by kind", &report.entries_by_kind),
    ] {
        out.push_str(&format!("\n{title}:"));
        for (name, count) in counts {
            out.push_str(&format!("\n  {name:<24}{count:>8}"));
        }
    }
    out
}

// ───────────────────────────── running ─────────────────────────────

/// Runs one command against an open engine.
pub async fn execute(
    storage: &dyn StorageEngine,
    args: &ComplianceArgs,
) -> Result<Outcome, String> {
    match &args.command {
        ComplianceCommand::VerifyRegister => {
            let verification = storage
                .verify_disclosure_register()
                .await
                .map_err(|error| error.to_string())?;
            let report = VerifyReport::new(&verification);
            let output = if args.json {
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
            } else {
                report.to_text()
            };
            Ok(Outcome {
                output,
                ok: report.ok,
            })
        }
        ComplianceCommand::Report { from, to } => {
            let report = storage
                .disclosure_report(*from, *to)
                .await
                .map_err(|error| error.to_string())?;
            let output = if args.json {
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
            } else {
                report_text(&report)
            };
            Ok(Outcome { output, ok: true })
        }
    }
}

/// Runs one command against the configured database, which is only read.
pub async fn run(config: &ServerConfig, args: &ComplianceArgs) -> Result<Outcome, String> {
    ensure_database_exists(config)?;
    let sql = hz_storage::connect_existing(&config.storage)
        .await
        .map_err(|error| error.to_string())?;
    let storage: DynStorage = Arc::new(sql.clone());
    let result = execute(storage.as_ref(), args).await;
    sql.close().await;
    result
}

#[cfg(test)]
mod tests {
    use hz_core::compliance::{REGISTER_GENESIS_HASH, RegisterHead, iso_secs};

    use super::*;

    fn parse(args: &[&str]) -> Result<ComplianceArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    fn parse_verify(args: &[&str]) -> Result<ComplianceArgs, String> {
        parse_verify_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse_verify(&[]).unwrap(),
            ComplianceArgs {
                command: ComplianceCommand::VerifyRegister,
                env_file: None,
                json: false,
            }
        );
        assert_eq!(
            parse_verify(&["--json", "--env-file=a.env"]).unwrap(),
            ComplianceArgs {
                command: ComplianceCommand::VerifyRegister,
                env_file: Some(PathBuf::from("a.env")),
                json: true,
            }
        );
        for bad in [
            &["extra"][..],
            &["--env-file"][..],
            &["--month", "2026-10"][..],
            &["--json=1"][..],
        ] {
            assert!(parse_verify(bad).is_err(), "{bad:?}");
        }

        let report = parse(&[
            "report",
            "--half",
            "2026-h2",
            "--json",
            "--env-file",
            "a.env",
        ])
        .unwrap();
        assert_eq!(report.env_file, Some(PathBuf::from("a.env")));
        assert!(report.json);
        let ComplianceCommand::Report { from, to } = report.command else {
            panic!("a report")
        };
        // July to December, counted in Korea Standard Time.
        assert_eq!(iso_secs(from), "2026-06-30T15:00:00Z");
        assert_eq!(iso_secs(to), "2026-12-31T15:00:00Z");
        let exact = parse(&[
            "report",
            "--from",
            "2026-01-01T00:00:00+09:00",
            "--to=2026-07-01T00:00:00+09:00",
        ])
        .unwrap();
        assert_eq!(
            exact.command,
            ComplianceCommand::Report {
                from: half_bounds("2026-H1").unwrap().0,
                to: half_bounds("2026-H1").unwrap().1,
            }
        );
        for bad in [
            &[][..],
            // The monthly manifest is gone (schema 17).
            &["manifest"][..],
            &["manifest", "--month", "2026-10"][..],
            &["report", "--month", "2026-10"][..],
            &["report", "--half", "2026-H1", "--out", "x.json"][..],
            &["report"][..],
            &["report", "--half", "2026-H3"][..],
            &[
                "report",
                "--half",
                "2026-H1",
                "--from",
                "2026-01-01T00:00:00Z",
            ][..],
            &["report", "--from", "2026-01-01T00:00:00Z"][..],
            &[
                "report",
                "--from",
                "2026-07-01T00:00:00Z",
                "--to",
                "2026-01-01T00:00:00Z",
            ][..],
            &["report", "--from", "january", "--to", "july"][..],
            &["report", "--half", "2026-H1", "--month", "2026-10"][..],
            &["export"][..],
            &["report", "--ids"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        for bad in ["2026", "26-H1", "2026-H0", "2026H1", ""] {
            assert!(half_bounds(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_verification_is_reported_without_any_content() {
        let fine = VerifyReport::new(&RegisterVerification {
            verified: 2,
            head: RegisterHead {
                seq: 2,
                entry_hash: "ab".repeat(32),
            },
            fault_seq: None,
            fault: None,
        });
        assert!(fine.ok);
        assert!(fine.to_text().contains("verifies: 2 entries"));
        assert_eq!(
            serde_json::to_value(&fine).unwrap(),
            serde_json::json!({
                "ok": true,
                "verified": 2,
                "headSeq": 2,
                "headHash": "ab".repeat(32),
                "faultSeq": null,
                "fault": null,
            })
        );
        let empty = VerifyReport::new(&RegisterVerification {
            verified: 0,
            head: RegisterHead::empty(),
            fault_seq: None,
            fault: None,
        });
        assert!(empty.ok && empty.to_text().contains("empty"));
        assert_eq!(empty.head_hash, REGISTER_GENESIS_HASH);
        let broken = VerifyReport::new(&RegisterVerification {
            verified: 1,
            head: RegisterHead {
                seq: 1,
                entry_hash: "ab".repeat(32),
            },
            fault_seq: Some(2),
            fault: Some("entry 2 was changed after it was written".into()),
        });
        assert!(!broken.ok);
        let text = broken.to_text();
        assert!(text.contains("does NOT verify at entry 2"), "{text}");
        assert!(text.contains("last good: entry 1"), "{text}");
        assert!(text.contains("register head kept offline"), "{text}");
        assert!(!text.contains("manifest"), "{text}");
    }

    #[test]
    fn the_report_lists_every_count_and_no_id() {
        let (from, to) = half_bounds("2026-H2").unwrap();
        let report = DisclosureReport {
            from,
            to,
            entries_by_kind: BTreeMap::from([
                ("PRESERVATION".to_owned(), 2),
                ("PROVISION".to_owned(), 3),
            ]),
            provisions_by_ground: BTreeMap::from([
                ("EMERGENCY".to_owned(), 1),
                ("WARRANT".to_owned(), 2),
            ]),
            items_by_kind: BTreeMap::from([("ORIGIN".to_owned(), 4), ("TEXT".to_owned(), 1)]),
            people: 3,
            preservation_requests: 2,
        };
        let text = report_text(&report);
        assert!(text.contains("2026-06-30 15:00:00 UTC"), "{text}");
        assert!(text.contains("2026-07-01 00:00:00 KST"), "{text}");
        assert!(text.contains("preservation requests received: 2"), "{text}");
        assert!(text.contains("provisions: 3"), "{text}");
        assert!(
            text.contains("people whose records were provided: 3"),
            "{text}"
        );
        let warrant = text
            .lines()
            .find(|line| line.trim_start().starts_with("WARRANT"))
            .unwrap();
        assert_eq!(
            warrant.split_whitespace().collect::<Vec<_>>(),
            ["WARRANT", "2"]
        );
    }
}
