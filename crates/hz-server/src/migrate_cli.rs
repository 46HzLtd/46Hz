//! `hz-server migrate`: applies the pending migrations, or with `--dry-run`
//! says what it would do without changing anything.
//!
//! ```text
//! hz-server migrate [--env-file <path>]
//! hz-server migrate --dry-run [--env-file <path>] [--json]
//! ```
//!
//! The dry run opens the database as it is (no migration, no schema check, no
//! write lock), reads `_hz_schema_migrations` and prints the schema version,
//! the pending migrations and why `migrate` would refuse (an applied
//! migration that was modified, or one this build does not know). While
//! migration 0017 (the seal reset) is pending it also counts, with the
//! migration's own predicates, the sealed origin records and sealed copies
//! it would delete and those it keeps under an active preservation request,
//! and the stored register entries of the retired kinds (`MANIFEST`,
//! `DISC_SHREDDED`), any of which makes it fail and roll back. Counts only:
//! no id, no sealed value, no address. It exits 1 when `migrate` would not
//! apply every pending migration.
//!
//! With `--env-file` (the Windows service's environment file) the command
//! works from that file's folder, like `hz-server origin stats`.

use std::path::PathBuf;

use hz_storage::migrate::{MigrationPlan, RETIRED_REGISTER_KINDS, SEAL_RESET_VERSION};
use serde::Serialize;

use crate::config::ServerConfig;
use crate::staff_cli::ensure_database_exists;

pub const USAGE: &str = "hz-server migrate [--env-file <path>]
       hz-server migrate --dry-run [--env-file <path>] [--json]";

/// `hz-server migrate …`, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateArgs {
    /// Only say what `migrate` would do.
    pub dry_run: bool,
    pub env_file: Option<PathBuf>,
    /// Print the dry run as JSON (one object) instead of text.
    pub json: bool,
}

/// Parses the arguments after `migrate`.
pub fn parse_args(args: &[String]) -> Result<MigrateArgs, String> {
    let mut parsed = MigrateArgs {
        dry_run: false,
        env_file: None,
        json: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "--env-file" => {
                let value = match inline {
                    Some(value) => value,
                    None => iter.next().cloned().ok_or("--env-file needs a path")?,
                };
                if value.is_empty() {
                    return Err("--env-file needs a path".to_owned());
                }
                if parsed.env_file.replace(PathBuf::from(value)).is_some() {
                    return Err("--env-file is given twice".to_owned());
                }
            }
            "--dry-run" if inline.is_none() => parsed.dry_run = true,
            "--json" if inline.is_none() => parsed.json = true,
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    if parsed.json && !parsed.dry_run {
        return Err("--json belongs to migrate --dry-run".to_owned());
    }
    Ok(parsed)
}

/// What `hz-server migrate --dry-run --json` prints: the plan and whether
/// `migrate` would apply every pending migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DryRunReport {
    #[serde(flatten)]
    pub plan: MigrationPlan,
    pub would_succeed: bool,
}

impl DryRunReport {
    pub fn new(plan: MigrationPlan) -> Self {
        Self {
            would_succeed: plan.would_succeed(),
            plan,
        }
    }

    /// The dry run as an operator reads it.
    pub fn to_text(&self) -> String {
        let plan = &self.plan;
        let mut out = format!(
            "schema version {} ({}); this build carries {}\n",
            plan.schema_version, plan.engine, plan.latest_version
        );
        if let Some(refusal) = &plan.refusal {
            out.push_str(&format!(
                "migrate would refuse and change nothing: {refusal}\n"
            ));
            return out.trim_end().to_owned();
        }
        if plan.pending.is_empty() {
            out.push_str("up to date: nothing to migrate");
            return out;
        }
        let names: Vec<String> = plan
            .pending
            .iter()
            .map(|m| format!("{:04}_{}", m.version, m.name))
            .collect();
        out.push_str(&format!("pending: {}\n", names.join(", ")));
        let reset_label = plan
            .pending
            .iter()
            .find(|m| m.version == SEAL_RESET_VERSION)
            .map(|m| format!("{:04}_{}", m.version, m.name));
        match (&plan.seal_reset, reset_label) {
            (Some(reset), Some(label)) => {
                out.push_str(&format!(
                    "{label} would delete {} sealed origin records ({} kept under an active preservation request)\n",
                    reset.sealed_origins_deleted, reset.sealed_origins_held
                ));
                out.push_str(&format!(
                    "{label} would delete {} sealed copies ({} kept under an active preservation request)\n",
                    reset.sealed_copies_deleted, reset.sealed_copies_held
                ));
                let retired: Vec<String> = RETIRED_REGISTER_KINDS
                    .iter()
                    .map(|kind| {
                        format!(
                            "{kind} {}",
                            reset.retired_register_entries.get(*kind).unwrap_or(&0)
                        )
                    })
                    .collect();
                out.push_str(&format!(
                    "register entries of the retired kinds: {}\n",
                    retired.join(", ")
                ));
                if reset.would_fail() {
                    out.push_str(&format!(
                        "{label} would FAIL on those entries and roll back: the database would stay at schema {}\n",
                        plan.schema_version
                    ));
                }
            }
            (None, Some(label)) => out.push_str(&format!(
                "{label}: no counts below schema 11 (every sealed origin record and sealed copy would be deleted)\n"
            )),
            (_, None) => {}
        }
        if self.would_succeed {
            out.push_str(&format!(
                "migrate would apply {} migration(s); nothing was changed",
                plan.pending.len()
            ));
        } else {
            out.push_str("migrate would not finish; nothing was changed");
        }
        out
    }
}

/// `hz-server migrate --dry-run` against the configured database: the report
/// and whether `migrate` would apply every pending migration.
pub async fn dry_run(config: &ServerConfig, args: &MigrateArgs) -> Result<(String, bool), String> {
    ensure_database_exists(config)?;
    let plan = hz_storage::plan_migrations(&config.storage)
        .await
        .map_err(|error| error.to_string())?;
    let report = DryRunReport::new(plan);
    let output = if args.json {
        serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
    } else {
        report.to_text()
    };
    Ok((output, report.would_succeed))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hz_storage::migrate::{PendingMigration, SealResetPlan};

    use super::*;

    fn parse(args: &[&str]) -> Result<MigrateArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse(&[]).unwrap(),
            MigrateArgs {
                dry_run: false,
                env_file: None,
                json: false
            }
        );
        let full = MigrateArgs {
            dry_run: true,
            env_file: Some(PathBuf::from("a.env")),
            json: true,
        };
        assert_eq!(
            parse(&["--dry-run", "--env-file", "a.env", "--json"]).unwrap(),
            full
        );
        assert_eq!(
            parse(&["--json", "--env-file=a.env", "--dry-run"]).unwrap(),
            full
        );
        assert_eq!(
            parse(&["--env-file", "a.env"]).unwrap().env_file,
            Some(PathBuf::from("a.env"))
        );
        for bad in [
            &["--json"][..],
            &["--dry-run", "extra"][..],
            &["status"][..],
            &["--dry-run=1"][..],
            &["--env-file"][..],
            &["--env-file="][..],
            &["--env-file", "a", "--env-file", "b"][..],
            &["--yes"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    fn plan(seal_reset: Option<SealResetPlan>) -> MigrationPlan {
        MigrationPlan {
            engine: "embedded".into(),
            schema_version: 16,
            latest_version: 17,
            pending: vec![PendingMigration {
                version: 17,
                name: "seal_reset".into(),
            }],
            refusal: None,
            seal_reset,
        }
    }

    fn reset(manifests: i64) -> SealResetPlan {
        SealResetPlan {
            sealed_origins_deleted: 2,
            sealed_origins_held: 0,
            sealed_copies_deleted: 0,
            sealed_copies_held: 1,
            retired_register_entries: BTreeMap::from([
                ("DISC_SHREDDED".to_owned(), 0),
                ("MANIFEST".to_owned(), manifests),
            ]),
        }
    }

    #[test]
    fn the_json_report_has_the_documented_shape() {
        let report = DryRunReport::new(plan(Some(reset(0))));
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "engine": "embedded",
                "schemaVersion": 16,
                "latestVersion": 17,
                "pending": [{ "version": 17, "name": "seal_reset" }],
                "refusal": null,
                "sealReset": {
                    "sealedOriginsDeleted": 2,
                    "sealedOriginsHeld": 0,
                    "sealedCopiesDeleted": 0,
                    "sealedCopiesHeld": 1,
                    "retiredRegisterEntries": { "DISC_SHREDDED": 0, "MANIFEST": 0 },
                },
                "wouldSucceed": true,
            })
        );
        let text = report.to_text();
        assert!(text.contains("schema version 16 (embedded)"), "{text}");
        assert!(text.contains("pending: 0017_seal_reset"), "{text}");
        assert!(
            text.contains("would delete 2 sealed origin records (0 kept"),
            "{text}"
        );
        assert!(
            text.contains("would delete 0 sealed copies (1 kept"),
            "{text}"
        );
        assert!(text.contains("MANIFEST 0, DISC_SHREDDED 0"), "{text}");
        assert!(text.contains("nothing was changed"), "{text}");
        assert!(!text.contains("FAIL"), "{text}");
    }

    #[test]
    fn a_retired_kind_a_refusal_and_an_up_to_date_database_are_told_apart() {
        let failing = DryRunReport::new(plan(Some(reset(1))));
        assert!(!failing.would_succeed);
        let text = failing.to_text();
        assert!(text.contains("would FAIL"), "{text}");
        assert!(text.contains("stay at schema 16"), "{text}");

        let mut refused = plan(None);
        refused.refusal = Some("migration 0003_x was modified after it was applied".into());
        let refused = DryRunReport::new(refused);
        assert!(!refused.would_succeed);
        assert!(
            refused
                .to_text()
                .contains("would refuse and change nothing")
        );

        let current = DryRunReport::new(MigrationPlan {
            engine: "postgres".into(),
            schema_version: 17,
            latest_version: 17,
            pending: Vec::new(),
            refusal: None,
            seal_reset: None,
        });
        assert!(current.would_succeed);
        assert!(current.to_text().contains("up to date"));

        let old = DryRunReport::new(MigrationPlan {
            schema_version: 9,
            ..plan(None)
        });
        assert!(old.to_text().contains("no counts below schema 11"));
    }
}
