//! `hz-server origin stats`: what an operator (and the server manager app)
//! may know about the stored origin records without opening one.
//!
//! ```text
//! hz-server origin stats [--env-file <path>] [--json]
//! ```
//!
//! Counts per seal state (the last 24 hours, the last 30 days, all stored
//! records), when the newest `FAILED` record was collected, the live
//! `originRetentionMonths`, and the fingerprints the server signs with and
//! seals to (with each recipient key's expiry). No record content, no ids,
//! no address: nothing here reads a sealed value.
//!
//! The command only reads. It opens the server's database as it is
//! ([`hz_storage::connect_existing`]: no migration, so it is safe next to a
//! running server and refuses a database of another schema version), reads
//! the settings layers and the key files, and writes nothing. With
//! `--env-file` (the Windows service's environment file) it works from that
//! file's folder, like `hz-server staff`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use hz_core::SealState;
use hz_storage::{DynStorage, OriginStats, PendingMaskingCounts};
use serde::Serialize;

use crate::api::rfc3339;
use crate::config::ServerConfig;
use crate::origin::OriginSeal;
use crate::secrets::SettingsCipher;
use crate::settings_store::{SettingsPaths, SettingsStore};
use crate::staff_cli::ensure_database_exists;

pub const USAGE: &str = "hz-server origin stats [--env-file <path>] [--json]";

/// `hz-server origin …`, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginArgs {
    pub env_file: Option<PathBuf>,
    /// Print the report as JSON (one object) instead of text.
    pub json: bool,
}

/// Parses the arguments after `origin`.
pub fn parse_args(args: &[String]) -> Result<OriginArgs, String> {
    let mut positional = Vec::new();
    let mut env_file = None;
    let mut json = false;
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
                env_file = Some(PathBuf::from(value));
            }
            "--json" if inline.is_none() => json = true,
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            _ => positional.push(arg.as_str()),
        }
    }
    match positional.as_slice() {
        ["stats"] => Ok(OriginArgs { env_file, json }),
        [] => Err("origin needs a command: stats".to_owned()),
        ["stats", extra, ..] => Err(format!("unexpected argument `{extra}`")),
        [other, ..] => Err(format!("unknown origin command `{other}`")),
    }
}

/// How many origin records are in one seal state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateCount {
    /// `SEALED` | `NO_KEY` | `NO_ADDRESS` | `FAILED`.
    pub seal_state: SealState,
    pub last_24_hours: i64,
    pub last_30_days: i64,
    /// Every record still stored (ordinary ones are deleted after
    /// `retentionMonths`).
    pub all_time: i64,
}

/// One key origins are sealed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipientKey {
    /// Primary key fingerprint, uppercase hex.
    pub fingerprint: String,
    /// When the key expires (RFC 3339 UTC); `null` when it never does.
    pub expires_at: Option<String>,
    /// It expires within `hz_seal::EXPIRY_WARNING_DAYS` days (or has).
    pub expires_soon: bool,
    /// It has expired (origins are still sealed to it).
    pub expired: bool,
}

/// The keys the server seals with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealKeysReport {
    /// Fingerprint of the server's own signing key.
    pub signer_fingerprint: String,
    /// The representative's key(s), in the configured order.
    pub recipients: Vec<RecipientKey>,
}

/// Counts of rows temporarily waiting for Stage 1 local PII masking
/// (`mask_state = 'PENDING'`). Counts only — never text or ids.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMaskingSummary {
    pub letters: i64,
    pub replies: i64,
    pub comments: i64,
    pub total: i64,
}

impl From<PendingMaskingCounts> for PendingMaskingSummary {
    fn from(counts: PendingMaskingCounts) -> Self {
        Self {
            letters: counts.letters,
            replies: counts.replies,
            comments: counts.comments,
            total: counts.total(),
        }
    }
}

/// What `hz-server origin stats --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginStatsReport {
    /// When the counts were taken (RFC 3339 UTC with milliseconds, like the
    /// API's timestamps).
    pub generated_at: String,
    /// The live `originRetentionMonths`.
    pub retention_months: u32,
    /// One entry per seal state, zeros included.
    pub counts: Vec<StateCount>,
    /// When the newest `FAILED` record was collected; `null` without one.
    pub newest_failed_at: Option<String>,
    /// The configured seal keys. `null` when none are configured (then
    /// `sealError` is `null` too) or when they could not be loaded.
    pub seal: Option<SealKeysReport>,
    /// Why the configured seal keys could not be loaded (an expired key, a
    /// missing file); the running server refuses to start on the same error.
    pub seal_error: Option<String>,
    /// Rows waiting for Stage 1 local PII masking (`mask_state = 'PENDING'`).
    pub pending_masking: PendingMaskingSummary,
}

impl OriginStatsReport {
    fn new(
        stats: &OriginStats,
        pending_masking: PendingMaskingCounts,
        retention_months: u32,
        seal: Result<Option<SealKeysReport>, String>,
        now: DateTime<Utc>,
    ) -> Self {
        let (seal, seal_error) = match seal {
            Ok(seal) => (seal, None),
            Err(error) => (None, Some(error)),
        };
        Self {
            generated_at: rfc3339(now),
            retention_months,
            counts: stats
                .states
                .iter()
                .map(|count| StateCount {
                    seal_state: count.seal_state,
                    last_24_hours: count.last_24_hours,
                    last_30_days: count.last_30_days,
                    all_time: count.all_time,
                })
                .collect(),
            newest_failed_at: stats.newest_failed_at.map(rfc3339),
            seal,
            seal_error,
            pending_masking: pending_masking.into(),
        }
    }

    /// The report as an operator reads it.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "origin records at {} (ordinary records are kept {} months)\n{:<12}{:>10}{:>10}{:>10}\n",
            self.generated_at, self.retention_months, "state", "24 hours", "30 days", "all"
        );
        for count in &self.counts {
            out.push_str(&format!(
                "{:<12}{:>10}{:>10}{:>10}\n",
                count.seal_state.as_str(),
                count.last_24_hours,
                count.last_30_days,
                count.all_time
            ));
        }
        out.push_str(&format!(
            "newest FAILED: {}\n",
            self.newest_failed_at.as_deref().unwrap_or("none")
        ));
        match (&self.seal, &self.seal_error) {
            (Some(seal), _) => {
                out.push_str(&format!("signed with: {}\n", seal.signer_fingerprint));
                for recipient in &seal.recipients {
                    out.push_str(&format!(
                        "sealed to:   {} (expires {}{})\n",
                        recipient.fingerprint,
                        recipient.expires_at.as_deref().unwrap_or("never"),
                        if recipient.expired {
                            ", EXPIRED: make a new key with hz-unseal"
                        } else if recipient.expires_soon {
                            ", soon"
                        } else {
                            ""
                        }
                    ));
                }
            }
            (None, Some(error)) => out.push_str(&format!("seal keys: cannot be loaded: {error}\n")),
            (None, None) => out.push_str("seal keys: not configured (records are NO_KEY)\n"),
        }
        if self.pending_masking.total > 0 {
            out.push_str(&format!(
                "pending local PII masking: {} (letters: {}, replies: {}, comments: {})\n",
                self.pending_masking.total,
                self.pending_masking.letters,
                self.pending_masking.replies,
                self.pending_masking.comments,
            ));
        }
        out.trim_end().to_owned()
    }
}

/// The seal keys the configuration names: `Ok(None)` without any, `Err`
/// with the reason they cannot be loaded.
fn seal_keys(config: &ServerConfig, now: SystemTime) -> Result<Option<SealKeysReport>, String> {
    let Some(signing_key) = &config.seal_signing_key else {
        return Ok(None);
    };
    let seal = OriginSeal::load(signing_key, &config.seal_public_keys, now)
        .map_err(|error| error.to_string())?;
    Ok(Some(SealKeysReport {
        signer_fingerprint: seal.signer_fingerprint().to_owned(),
        recipients: seal
            .keys()
            .recipients()
            .map(|recipient| RecipientKey {
                fingerprint: recipient.fingerprint.clone(),
                expires_at: recipient.expires_at.map(rfc3339),
                expires_soon: recipient.expires_within(now),
                expired: recipient.is_expired(now),
            })
            .collect(),
    }))
}

/// Builds the report from an open engine: reads the counts, the settings
/// layers and the key files, and writes nothing.
pub async fn report(
    config: &ServerConfig,
    storage: DynStorage,
    now: DateTime<Utc>,
) -> Result<OriginStatsReport, String> {
    let stats = storage
        .origin_stats(now)
        .await
        .map_err(|error| error.to_string())?;
    let pending_masking = storage
        .count_pending_masking()
        .await
        .map_err(|error| error.to_string())?;
    let settings = SettingsStore::load(
        storage,
        SettingsPaths {
            toml: config.settings_path.clone(),
            override_json: config.settings_override_path.clone(),
        },
        SettingsCipher::from_config(config),
    )
    .await
    .map_err(|error| format!("settings: {error}"))?;
    Ok(OriginStatsReport::new(
        &stats,
        pending_masking,
        settings.snapshot().origin_retention_months,
        // The keys are checked against the real clock, like a starting
        // server does; `now` only places the counting windows.
        seal_keys(config, SystemTime::now()),
        now,
    ))
}

/// `hz-server origin stats` against the configured database: what to print
/// on stdout.
pub async fn run(config: &ServerConfig, args: &OriginArgs) -> Result<String, String> {
    ensure_database_exists(config)?;
    let sql = hz_storage::connect_existing(&config.storage)
        .await
        .map_err(|error| error.to_string())?;
    let result = report(config, Arc::new(sql.clone()), Utc::now()).await;
    sql.close().await;
    let report = result?;
    if args.json {
        serde_json::to_string_pretty(&report).map_err(|error| error.to_string())
    } else {
        Ok(report.to_text())
    }
}

#[cfg(test)]
mod tests {
    use hz_storage::OriginStateCount;

    use super::*;

    fn parse(args: &[&str]) -> Result<OriginArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse(&["stats"]).unwrap(),
            OriginArgs {
                env_file: None,
                json: false
            }
        );
        let full = OriginArgs {
            env_file: Some(PathBuf::from("a.env")),
            json: true,
        };
        assert_eq!(
            parse(&["stats", "--env-file", "a.env", "--json"]).unwrap(),
            full
        );
        assert_eq!(
            parse(&["--json", "--env-file=a.env", "stats"]).unwrap(),
            full
        );
        for bad in [
            &[][..],
            &["--json"][..],
            &["list"][..],
            &["stats", "extra"][..],
            &["stats", "--env-file"][..],
            &["stats", "--env-file="][..],
            &["stats", "--json=1"][..],
            &["stats", "--ids"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    fn stats() -> OriginStats {
        OriginStats::from_rows(
            [
                OriginStateCount {
                    seal_state: SealState::Sealed,
                    last_24_hours: 2,
                    last_30_days: 40,
                    all_time: 120,
                },
                OriginStateCount {
                    seal_state: SealState::Failed,
                    last_24_hours: 0,
                    last_30_days: 1,
                    all_time: 1,
                },
            ],
            DateTime::from_timestamp(1_767_225_600, 0),
        )
    }

    #[test]
    fn the_json_report_has_the_documented_shape() {
        let now = DateTime::from_timestamp(1_767_312_000, 0).unwrap();
        let seal = SealKeysReport {
            signer_fingerprint: "A".repeat(40),
            recipients: vec![RecipientKey {
                fingerprint: "B".repeat(40),
                expires_at: Some("2027-01-01T00:00:00Z".to_owned()),
                expires_soon: false,
                expired: false,
            }],
        };
        let report = OriginStatsReport::new(
            &stats(),
            PendingMaskingCounts::default(),
            3,
            Ok(Some(seal)),
            now,
        );
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "generatedAt": "2026-01-02T00:00:00.000Z",
                "retentionMonths": 3,
                "counts": [
                    { "sealState": "SEALED", "last24Hours": 2, "last30Days": 40, "allTime": 120 },
                    { "sealState": "NO_KEY", "last24Hours": 0, "last30Days": 0, "allTime": 0 },
                    { "sealState": "NO_ADDRESS", "last24Hours": 0, "last30Days": 0, "allTime": 0 },
                    { "sealState": "FAILED", "last24Hours": 0, "last30Days": 1, "allTime": 1 },
                ],
                "newestFailedAt": "2026-01-01T00:00:00.000Z",
                "seal": {
                    "signerFingerprint": "A".repeat(40),
                    "recipients": [{
                        "fingerprint": "B".repeat(40),
                        "expiresAt": "2027-01-01T00:00:00Z",
                        "expiresSoon": false,
                        "expired": false,
                    }],
                },
                "sealError": null,
                "pendingMasking": {
                    "letters": 0,
                    "replies": 0,
                    "comments": 0,
                    "total": 0,
                },
            })
        );
        let text = report.to_text();
        assert!(text.contains("kept 3 months"), "{text}");
        assert!(
            text.contains("newest FAILED: 2026-01-01T00:00:00.000Z"),
            "{text}"
        );
        assert!(
            text.contains(&format!("signed with: {}", "A".repeat(40))),
            "{text}"
        );
        assert!(text.contains("expires 2027-01-01T00:00:00Z)"), "{text}");
        let failed = text
            .lines()
            .find(|line| line.starts_with("FAILED"))
            .unwrap();
        assert_eq!(
            failed.split_whitespace().collect::<Vec<_>>(),
            ["FAILED", "0", "1", "1"]
        );
    }

    #[test]
    fn missing_and_broken_keys_are_told_apart() {
        let now = Utc::now();
        let none = OriginStatsReport::new(
            &OriginStats::from_rows([], None),
            PendingMaskingCounts::default(),
            3,
            Ok(None),
            now,
        );
        assert!(none.seal.is_none() && none.seal_error.is_none());
        assert!(none.newest_failed_at.is_none());
        assert!(none.to_text().contains("not configured"));
        assert!(none.to_text().contains("newest FAILED: none"));
        let broken = OriginStatsReport::new(
            &OriginStats::from_rows([], None),
            PendingMaskingCounts::default(),
            3,
            Err("key X expired".to_owned()),
            now,
        );
        assert!(broken.seal.is_none());
        assert_eq!(broken.seal_error.as_deref(), Some("key X expired"));
        assert!(broken.to_text().contains("cannot be loaded: key X expired"));
        let soon = OriginStatsReport::new(
            &OriginStats::from_rows([], None),
            PendingMaskingCounts::default(),
            3,
            Ok(Some(SealKeysReport {
                signer_fingerprint: "A".repeat(40),
                recipients: vec![RecipientKey {
                    fingerprint: "B".repeat(40),
                    expires_at: Some("2026-12-01T00:00:00Z".to_owned()),
                    expires_soon: true,
                    expired: false,
                }],
            })),
            now,
        );
        assert!(
            soon.to_text()
                .contains("(expires 2026-12-01T00:00:00Z, soon)")
        );
        let expired = OriginStatsReport::new(
            &OriginStats::from_rows([], None),
            PendingMaskingCounts {
                letters: 2,
                replies: 1,
                comments: 0,
            },
            3,
            Ok(Some(SealKeysReport {
                signer_fingerprint: "A".repeat(40),
                recipients: vec![RecipientKey {
                    fingerprint: "B".repeat(40),
                    expires_at: Some("2025-12-01T00:00:00Z".to_owned()),
                    expires_soon: true,
                    expired: true,
                }],
            })),
            now,
        );
        assert!(
            expired
                .to_text()
                .contains("(expires 2025-12-01T00:00:00Z, EXPIRED: make a new key with hz-unseal)")
        );
        assert!(
            expired
                .to_text()
                .contains("pending local PII masking: 3 (letters: 2, replies: 1, comments: 0)")
        );
    }
}
