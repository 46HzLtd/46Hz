//! `hz-server seal-existing`: seals pre-existing unsealed letters, replies and
//! passage comments into `46hz-raw-v1`, replaces their readable columns with
//! masked text (counselor replies keep their staff-authored text as written),
//! and reclaims dead tuples (`VACUUM` on SQLite, `VACUUM FULL` on PostgreSQL)
//! so no old plaintext remains in the database files.
//!
//! ```text
//! hz-server seal-existing [--env-file <path>] [--dry-run] [--no-vacuum] [--json]
//! ```
//!
//! Safe to re-run: rows already sealed (`raw_sealed IS NOT NULL`) are skipped.
//! Output carries counts only — never text, handles or record ids.

use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use hz_ai::pii_local::{LocalPiiClient, MaskKind};
use hz_core::{MaskState, OriginTargetType, RawSealState};
use hz_storage::{
    ApplySealedRawComment, ApplySealedRawLetter, ApplySealedRawReply, DynStorage, UnsealedRawCounts,
};
use serde::Serialize;
use zeroize::Zeroize;

use crate::config::ServerConfig;
use crate::origin::{self, OriginSeal};
use crate::pii;
use crate::serve;
use crate::staff_cli::ensure_database_exists;

pub const USAGE: &str =
    "hz-server seal-existing [--env-file <path>] [--dry-run] [--no-vacuum] [--json]";

const BATCH_SIZE: u32 = 100;

/// Parsed arguments of `hz-server seal-existing`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealExistingArgs {
    pub env_file: Option<PathBuf>,
    pub dry_run: bool,
    pub no_vacuum: bool,
    pub json: bool,
}

/// Parses the arguments after `seal-existing`.
pub fn parse_args(args: &[String]) -> Result<SealExistingArgs, String> {
    let mut env_file = None;
    let mut dry_run = false;
    let mut no_vacuum = false;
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
            "--dry-run" if inline.is_none() => dry_run = true,
            "--no-vacuum" if inline.is_none() => no_vacuum = true,
            "--json" if inline.is_none() => json = true,
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    Ok(SealExistingArgs {
        env_file,
        dry_run,
        no_vacuum,
        json,
    })
}

/// Counts reported by `hz-server seal-existing` (never includes text or ids).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealExistingReport {
    pub dry_run: bool,
    pub letters: i64,
    pub replies: i64,
    pub comments: i64,
    pub vacuumed: bool,
}

impl SealExistingReport {
    pub fn total(&self) -> i64 {
        self.letters + self.replies + self.comments
    }

    pub fn to_text(&self) -> String {
        if self.dry_run {
            format!(
                "dry run: {} unsealed rows would be sealed and masked (letters: {}, replies: {}, comments: {})",
                self.total(),
                self.letters,
                self.replies,
                self.comments
            )
        } else {
            format!(
                "sealed and masked {} rows (letters: {}, replies: {}, comments: {}; vacuumed: {})",
                self.total(),
                self.letters,
                self.replies,
                self.comments,
                self.vacuumed
            )
        }
    }
}

async fn mask_for_upgrade(
    local_pii: Option<&LocalPiiClient>,
    require_local_pii: bool,
    text: &str,
    lang: &str,
    kind: MaskKind,
) -> Result<String, String> {
    let outcome = pii::mask_text(local_pii, require_local_pii, text, lang, kind).await;
    if !outcome.external_ai_allowed {
        return Err(
            "local Stage 1 PII model failed or is unavailable; fix HZ_AI_PII_* and re-run `hz-server seal-existing`"
                .to_owned(),
        );
    }
    Ok(outcome.text)
}

/// Seals and masks every unsealed row in `storage` using `seal`, then reclaims
/// dead tuples unless `no_vacuum` is set.
pub async fn seal_existing_with(
    storage: DynStorage,
    seal: &OriginSeal,
    local_pii: Option<&LocalPiiClient>,
    require_local_pii: bool,
    no_vacuum: bool,
    now: DateTime<Utc>,
) -> Result<SealExistingReport, String> {
    if require_local_pii && local_pii.is_none() {
        return Err(
            "HZ_AI_PII_REQUIRED is true but HZ_AI_PII_ENABLED is off: enable the local PII model first"
                .to_owned(),
        );
    }
    let mut sealed_letters: i64 = 0;
    let mut sealed_replies: i64 = 0;
    let mut sealed_comments: i64 = 0;

    loop {
        let batch = storage
            .list_unsealed_raw_letters(BATCH_SIZE)
            .await
            .map_err(|e| e.to_string())?;
        if batch.is_empty() {
            break;
        }
        for mut row in batch {
            let raw_seal = origin::seal_raw_text(
                Some(seal),
                OriginTargetType::Letter,
                &row.id,
                &row.raw_text,
                None,
                None,
                now,
            );
            if raw_seal.state != RawSealState::Sealed {
                row.raw_text.zeroize();
                row.processed_text.zeroize();
                return Err("failed to seal an existing letter; aborting".to_owned());
            }
            let masked_raw = mask_for_upgrade(
                local_pii,
                require_local_pii,
                &row.raw_text,
                &row.language,
                MaskKind::Letter,
            )
            .await?;
            let masked_processed = mask_for_upgrade(
                local_pii,
                require_local_pii,
                &row.processed_text,
                &row.language,
                MaskKind::Letter,
            )
            .await?;
            row.raw_text.zeroize();
            row.processed_text.zeroize();
            storage
                .apply_sealed_raw_letter(ApplySealedRawLetter {
                    id: row.id,
                    raw_text: masked_raw,
                    processed_text: masked_processed,
                    raw_seal,
                    mask_state: MaskState::Full,
                    pending_text: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            sealed_letters += 1;
        }
    }

    loop {
        let batch = storage
            .list_unsealed_raw_replies(BATCH_SIZE)
            .await
            .map_err(|e| e.to_string())?;
        if batch.is_empty() {
            break;
        }
        for mut row in batch {
            let raw_seal = origin::seal_raw_text(
                Some(seal),
                OriginTargetType::Reply,
                &row.id,
                &row.raw_text,
                Some(&row.coached_text),
                None,
                now,
            );
            if raw_seal.state != RawSealState::Sealed {
                row.raw_text.zeroize();
                row.coached_text.zeroize();
                return Err("failed to seal an existing reply; aborting".to_owned());
            }
            // Counselor replies are staff-authored and stay as written.
            let (masked_raw, masked_coached) = if row.from_counselor {
                (row.raw_text.clone(), row.coached_text.clone())
            } else {
                let raw = mask_for_upgrade(
                    local_pii,
                    require_local_pii,
                    &row.raw_text,
                    &row.letter_language,
                    MaskKind::Reply,
                )
                .await?;
                let coached = mask_for_upgrade(
                    local_pii,
                    require_local_pii,
                    &row.coached_text,
                    &row.letter_language,
                    MaskKind::Reply,
                )
                .await?;
                (raw, coached)
            };
            row.raw_text.zeroize();
            row.coached_text.zeroize();
            storage
                .apply_sealed_raw_reply(ApplySealedRawReply {
                    id: row.id,
                    raw_text: masked_raw,
                    coached_text: masked_coached,
                    raw_seal,
                    mask_state: MaskState::Full,
                    pending_text: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            sealed_replies += 1;
        }
    }

    loop {
        let batch = storage
            .list_unsealed_raw_comments(BATCH_SIZE)
            .await
            .map_err(|e| e.to_string())?;
        if batch.is_empty() {
            break;
        }
        for mut row in batch {
            let raw_seal = origin::seal_raw_text(
                Some(seal),
                OriginTargetType::Comment,
                &row.id,
                &row.content,
                None,
                (!row.selected_text.is_empty()).then_some(row.selected_text.as_str()),
                now,
            );
            if raw_seal.state != RawSealState::Sealed {
                row.content.zeroize();
                row.selected_text.zeroize();
                return Err("failed to seal an existing comment; aborting".to_owned());
            }
            let masked_content = mask_for_upgrade(
                local_pii,
                require_local_pii,
                &row.content,
                &row.letter_language,
                MaskKind::Comment,
            )
            .await?;
            let masked_selected = if row.selected_text.is_empty() {
                String::new()
            } else {
                mask_for_upgrade(
                    local_pii,
                    require_local_pii,
                    &row.selected_text,
                    &row.letter_language,
                    MaskKind::Comment,
                )
                .await?
            };
            row.content.zeroize();
            row.selected_text.zeroize();
            storage
                .apply_sealed_raw_comment(ApplySealedRawComment {
                    id: row.id,
                    selected_text: masked_selected,
                    content: masked_content,
                    raw_seal,
                    mask_state: MaskState::Full,
                    pending_text: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            sealed_comments += 1;
        }
    }

    let total = sealed_letters + sealed_replies + sealed_comments;
    let vacuumed = if !no_vacuum && total > 0 {
        storage
            .vacuum_raw_tables()
            .await
            .map_err(|e| e.to_string())?;
        true
    } else {
        false
    };

    Ok(SealExistingReport {
        dry_run: false,
        letters: sealed_letters,
        replies: sealed_replies,
        comments: sealed_comments,
        vacuumed,
    })
}

fn dry_run_report(counts: UnsealedRawCounts) -> SealExistingReport {
    SealExistingReport {
        dry_run: true,
        letters: counts.letters,
        replies: counts.replies,
        comments: counts.comments,
        vacuumed: false,
    }
}

/// Executes `hz-server seal-existing` against the configured database.
pub async fn run(config: &ServerConfig, args: &SealExistingArgs) -> Result<String, String> {
    ensure_database_exists(config)?;
    let sql = hz_storage::connect_existing(&config.storage)
        .await
        .map_err(|e| e.to_string())?;
    let storage: DynStorage = Arc::new(sql.clone());

    let report = if args.dry_run {
        storage
            .count_unsealed_raw()
            .await
            .map(dry_run_report)
            .map_err(|e| e.to_string())
    } else {
        let seal = match serve::load_seal(config).map_err(|e| e.to_string())? {
            Some(seal) => seal,
            None => {
                sql.close().await;
                return Err(
                    "HZ_SEAL_SIGNING_KEY and HZ_SEAL_PUBLIC_KEYS must be configured to run `seal-existing`"
                        .to_owned(),
                );
            }
        };
        let local_pii = if config.local_pii.enabled {
            Some(LocalPiiClient::new(config.local_pii.clone()).map_err(|e| e.to_string())?)
        } else {
            None
        };
        seal_existing_with(
            storage,
            &seal,
            local_pii.as_ref(),
            config.local_pii.required,
            args.no_vacuum,
            Utc::now(),
        )
        .await
    };

    sql.close().await;
    let report = report?;
    if args.json {
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
    } else {
        Ok(report.to_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<SealExistingArgs, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            parse(&[]).unwrap(),
            SealExistingArgs {
                env_file: None,
                dry_run: false,
                no_vacuum: false,
                json: false,
            }
        );
        assert_eq!(
            parse(&["--env-file", "a.env", "--dry-run", "--no-vacuum", "--json"]).unwrap(),
            SealExistingArgs {
                env_file: Some(PathBuf::from("a.env")),
                dry_run: true,
                no_vacuum: true,
                json: true,
            }
        );
        for bad in [
            &["extra"][..],
            &["--env-file"][..],
            &["--env-file="][..],
            &["--dry-run=1"][..],
            &["--unknown"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
