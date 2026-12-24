//! `verify_data_contract`: proves the live database still matches the domain
//! (tables, columns, enum CHECK lists) — the Rust successor of v0.2.2
//! `lib/data-contract.ts`, also exposed as an MCP tool.

use std::collections::BTreeMap;

use hz_core::{
    AccessLogOutcome, ActorRole, AgeRange, DisclosureGround, DisclosureItemKind, HoldEnd,
    HoldTargetType, LetterPool, LetterStatus, MaskState, MatchStatus, ModerationTargetType,
    OriginTargetType, OriginTier, OsFamily, RawSealState, RegisterEntryKind, ReplyStatus,
    ReplyType, RiskLevel, SealState, SealedCopyTargetType, StaffAccountStatus, StaffEventAction,
    StaffRole, TranslationTargetType, UserKind,
};

use super::{Dialect, RowExt, SqlStorage};
use crate::engine::{DataContractReport, SessionClient};
use crate::error::StorageResult;
use crate::migrate;

/// Domain model → (table, required columns).
const MODELS: &[(&str, &str, &[&str])] = &[
    (
        "AnonymousSatisfactionBucket",
        "anonymous_satisfaction_buckets",
        &["bucket_date", "score", "response_count"],
    ),
    (
        "ContentTranslation",
        "content_translations",
        &[
            "id",
            "target_type",
            "target_id",
            "target_locale",
            "source_locale",
            "source_hash",
            "translated_text",
            "model",
            "created_at",
        ],
    ),
    (
        "DisclosureCase",
        "disclosure_cases",
        &[
            "id",
            "ground",
            "agency",
            "document_number",
            "request_sha256",
            "period_from",
            "period_to",
            "note",
            "bundle_sha256",
            "bundle_bytes",
            "signer",
            "recipients",
            "item_count",
            "staff_id",
            "staff_login",
            "created_at",
            "notice_from",
            "secrecy",
            "receipt_sha256",
            "receipt_at",
        ],
    ),
    (
        "DisclosureItem",
        "disclosure_items",
        &[
            "id",
            "case_id",
            "ordinal",
            "kind",
            "target_type",
            "target_id",
            "user_id",
            "record_id",
            "sealed_sha256",
        ],
    ),
    (
        "DisclosureRegisterEntry",
        "disclosure_register",
        &[
            "seq",
            "id",
            "kind",
            "case_id",
            "hold_id",
            "created_at",
            "staff_id",
            "staff_login",
            "payload",
            "prev_hash",
            "entry_hash",
        ],
    ),
    (
        "Feedback",
        "feedback",
        &[
            "id",
            "reply_id",
            "from_user_id",
            "felt_understood",
            "helpful",
            "too_judgmental",
            "too_much_advice",
            "report_reason",
            "created_at",
        ],
    ),
    (
        "HoldItem",
        "hold_items",
        &["hold_id", "target_type", "target_id"],
    ),
    (
        "Letter",
        "letters",
        &[
            "id",
            "author_id",
            "raw_text",
            "processed_text",
            "emotion_tags",
            "situation_tags",
            "desired_reply_type",
            "risk_level",
            "language",
            "status",
            "max_replies",
            "pool",
            "available_at",
            "dispatched_at",
            "created_at",
            "updated_at",
            "raw_sealed",
            "raw_seal_state",
            "raw_seal_signer",
            "raw_seal_recipients",
            "edit_sealed",
            "mask_state",
            "pending_text",
        ],
    ),
    (
        "LetterComment",
        "letter_comments",
        &[
            "id",
            "letter_id",
            "author_id",
            "selected_text",
            "content",
            "created_at",
            "updated_at",
            "raw_sealed",
            "raw_seal_state",
            "raw_seal_signer",
            "raw_seal_recipients",
            "mask_state",
            "pending_text",
        ],
    ),
    (
        "Match",
        "matches",
        &[
            "id",
            "letter_id",
            "responder_id",
            "status",
            "match_reason",
            "created_at",
        ],
    ),
    (
        "ModerationEvent",
        "moderation_events",
        &[
            "id",
            "target_type",
            "target_id",
            "actor_role",
            "actor_id",
            "action",
            "reason",
            "previous_status",
            "new_status",
            "created_at",
        ],
    ),
    (
        "OriginRecord",
        "origin_records",
        &[
            "id",
            "target_type",
            "target_id",
            "user_id",
            "collected_at",
            "client",
            "os_family",
            "seal_state",
            "sealed",
            "seal_signer",
            "seal_recipients",
            "content_sha256",
            "tier",
            "troubling_since",
            "troubling_reason",
            "hold_only",
        ],
    ),
    (
        "PreservationHold",
        "preservation_holds",
        &[
            "id",
            "agency",
            "document_number",
            "request_sha256",
            "note",
            "received_at",
            "expires_at",
            "extended_at",
            "released_at",
            "end_kind",
            "staff_id",
            "staff_login",
            "created_at",
        ],
    ),
    (
        "Reply",
        "replies",
        &[
            "id",
            "letter_id",
            "responder_id",
            "raw_text",
            "coached_text",
            "status",
            "risk_level",
            "delivered_at",
            "dispatched_at",
            "created_at",
            "updated_at",
            "raw_sealed",
            "raw_seal_state",
            "raw_seal_signer",
            "raw_seal_recipients",
            "mask_state",
            "pending_text",
        ],
    ),
    (
        "SatisfactionReceipt",
        "satisfaction_receipts",
        &["reply_id"],
    ),
    (
        "SealedItem",
        "sealed_items",
        &[
            "id",
            "target_type",
            "letter_id",
            "user_id",
            "troubling_since",
            "troubling_reason",
            "sealed",
            "seal_signer",
            "seal_recipients",
            "content_sha256",
            "created_at",
            "hold_only",
            "raw_sealed",
        ],
    ),
    (
        "StaffAccessLog",
        "staff_access_log",
        &[
            "id",
            "staff_id",
            "login_id",
            "accessed_at",
            "client_ip",
            "task",
            "target_kind",
            "target_id",
            "target_user_id",
            "outcome",
        ],
    ),
    (
        "StaffAccessLogReview",
        "staff_access_log_reviews",
        &["id", "staff_id", "login_id", "reviewed_at", "note"],
    ),
    (
        "StaffAccount",
        "staff_accounts",
        &[
            "id",
            "login_id",
            "display_name",
            "role",
            "status",
            "passphrase_digest",
            "passphrase_iterations",
            "enrollment_expires_at",
            "credential_version",
            "dev_seeded",
            "created_at",
            "updated_at",
            "last_login_at",
            "created_by",
            "is_representative",
            "counselor_user_id",
        ],
    ),
    (
        "StaffAccountEvent",
        "staff_account_events",
        &[
            "id",
            "account_id",
            "action",
            "actor_id",
            "detail",
            "created_at",
        ],
    ),
    (
        "SupportResource",
        "support_resources",
        &[
            "id",
            "title",
            "description",
            "region",
            "language",
            "url",
            "phone",
            "active",
            "created_at",
            "updated_at",
        ],
    ),
    (
        "User",
        "users",
        &[
            "id",
            "anonymous_handle",
            "migration_code_hash",
            "session_token_hash",
            "language",
            "theme_preference",
            "age_range",
            "preferred_reply_type",
            "trust_score",
            "suspended_at",
            "created_at",
            "sensitive_consent_at",
            "consent_version",
            "kind",
        ],
    ),
    (
        "UserSession",
        "user_sessions",
        &[
            "token_hash",
            "user_id",
            "created_at",
            "last_seen_at",
            "client",
        ],
    ),
];

fn wire<E: Copy>(all: &[E], as_str: fn(E) -> &'static str) -> Vec<String> {
    all.iter().map(|v| as_str(*v).to_owned()).collect()
}

/// Domain enum → (hz-core wire values, CHECK constraints `(table, name)` that must list exactly them).
/// (enum name, hz-core wire values, CHECK constraints as (table, name)).
type EnumContract = (
    &'static str,
    Vec<String>,
    &'static [(&'static str, &'static str)],
);

fn enum_contract() -> Vec<EnumContract> {
    vec![
        (
            "AccessLogOutcome",
            wire(AccessLogOutcome::ALL, AccessLogOutcome::as_str),
            &[("staff_access_log", "ck_staff_access_log_outcome")],
        ),
        (
            "ActorRole",
            wire(ActorRole::ALL, ActorRole::as_str),
            &[("moderation_events", "ck_moderation_events_actor_role")],
        ),
        (
            "AgeRange",
            wire(AgeRange::ALL, AgeRange::as_str),
            &[("users", "ck_users_age_range")],
        ),
        (
            "DisclosureGround",
            wire(DisclosureGround::ALL, DisclosureGround::as_str),
            &[("disclosure_cases", "ck_disclosure_cases_ground")],
        ),
        (
            "DisclosureItemKind",
            wire(DisclosureItemKind::ALL, DisclosureItemKind::as_str),
            &[("disclosure_items", "ck_disclosure_items_kind")],
        ),
        (
            "HoldEnd",
            wire(HoldEnd::ALL, HoldEnd::as_str),
            &[("preservation_holds", "ck_preservation_holds_end_kind")],
        ),
        (
            "HoldTargetType",
            wire(HoldTargetType::ALL, HoldTargetType::as_str),
            &[("hold_items", "ck_hold_items_target_type")],
        ),
        (
            "LetterPool",
            wire(LetterPool::ALL, LetterPool::as_str),
            &[("letters", "ck_letters_pool")],
        ),
        (
            "LetterStatus",
            wire(LetterStatus::ALL, LetterStatus::as_str),
            &[("letters", "ck_letters_status")],
        ),
        (
            "MaskState",
            wire(MaskState::ALL, MaskState::as_str),
            &[
                ("letters", "ck_letters_mask_state"),
                ("replies", "ck_replies_mask_state"),
                ("letter_comments", "ck_letter_comments_mask_state"),
            ],
        ),
        (
            "MatchStatus",
            wire(MatchStatus::ALL, MatchStatus::as_str),
            &[("matches", "ck_matches_status")],
        ),
        (
            "ModerationTargetType",
            wire(ModerationTargetType::ALL, ModerationTargetType::as_str),
            &[("moderation_events", "ck_moderation_events_target_type")],
        ),
        (
            "OriginTargetType",
            wire(OriginTargetType::ALL, OriginTargetType::as_str),
            &[
                ("origin_records", "ck_origin_records_target_type"),
                ("disclosure_items", "ck_disclosure_items_target_type"),
            ],
        ),
        (
            "OriginTier",
            wire(OriginTier::ALL, OriginTier::as_str),
            &[("origin_records", "ck_origin_records_tier")],
        ),
        (
            "OsFamily",
            wire(OsFamily::ALL, OsFamily::as_str),
            &[("origin_records", "ck_origin_records_os_family")],
        ),
        (
            "RawSealState",
            wire(RawSealState::ALL, RawSealState::as_str),
            &[
                ("letters", "ck_letters_raw_seal_state"),
                ("replies", "ck_replies_raw_seal_state"),
                ("letter_comments", "ck_letter_comments_raw_seal_state"),
            ],
        ),
        (
            "RegisterEntryKind",
            wire(RegisterEntryKind::ALL, RegisterEntryKind::as_str),
            &[("disclosure_register", "ck_disclosure_register_kind")],
        ),
        (
            "ReplyStatus",
            wire(ReplyStatus::ALL, ReplyStatus::as_str),
            &[("replies", "ck_replies_status")],
        ),
        (
            "ReplyType",
            wire(ReplyType::ALL, ReplyType::as_str),
            &[
                ("users", "ck_users_preferred_reply_type"),
                ("letters", "ck_letters_desired_reply_type"),
            ],
        ),
        (
            "RiskLevel",
            wire(RiskLevel::ALL, RiskLevel::as_str),
            &[
                ("letters", "ck_letters_risk_level"),
                ("replies", "ck_replies_risk_level"),
            ],
        ),
        (
            "SealState",
            wire(SealState::ALL, SealState::as_str),
            &[("origin_records", "ck_origin_records_seal_state")],
        ),
        (
            "SealedCopyTargetType",
            wire(SealedCopyTargetType::ALL, SealedCopyTargetType::as_str),
            &[("sealed_items", "ck_sealed_items_target_type")],
        ),
        (
            "SessionClient",
            wire(SessionClient::ALL, SessionClient::as_str),
            &[
                ("user_sessions", "ck_user_sessions_client"),
                ("origin_records", "ck_origin_records_client"),
            ],
        ),
        (
            "StaffAccountStatus",
            wire(StaffAccountStatus::ALL, StaffAccountStatus::as_str),
            &[("staff_accounts", "ck_staff_accounts_status")],
        ),
        (
            "StaffEventAction",
            wire(StaffEventAction::ALL, StaffEventAction::as_str),
            &[("staff_account_events", "ck_staff_account_events_action")],
        ),
        (
            "StaffRole",
            wire(StaffRole::ALL, StaffRole::as_str),
            &[("staff_accounts", "ck_staff_accounts_role")],
        ),
        (
            "TranslationTargetType",
            wire(TranslationTargetType::ALL, TranslationTargetType::as_str),
            &[(
                "content_translations",
                "ck_content_translations_target_type",
            )],
        ),
        (
            "UserKind",
            wire(UserKind::ALL, UserKind::as_str),
            &[("users", "ck_users_kind")],
        ),
    ]
}

/// Single-quoted literals inside the first balanced `( … )` after `CHECK`
/// (following `anchor` when given). Works on SQLite's stored `CREATE TABLE`
/// text and on Postgres `pg_get_constraintdef` output alike.
pub(crate) fn check_literals(def: &str, anchor: Option<&str>) -> Option<Vec<String>> {
    let start = match anchor {
        Some(a) => def.find(a)? + a.len(),
        None => 0,
    };
    let rest = &def[start..];
    let check = rest.to_ascii_uppercase().find("CHECK")?;
    let body = &rest[check..];
    let open = body.find('(')?;
    let mut depth = 0usize;
    let mut literals = Vec::new();
    let mut chars = body[open..].chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(literals);
                }
            }
            '\'' => {
                let mut literal = String::new();
                loop {
                    match chars.next()? {
                        '\'' if chars.peek() == Some(&'\'') => {
                            chars.next();
                            literal.push('\'');
                        }
                        '\'' => break,
                        other => literal.push(other),
                    }
                }
                literals.push(literal);
            }
            _ => {}
        }
    }
    None
}

impl SqlStorage {
    pub(super) async fn schema_version_impl(&self) -> StorageResult<i64> {
        let row = sqlx::query("SELECT MAX(version) AS v FROM _hz_schema_migrations")
            .fetch_one(&self.pool)
            .await?;
        Ok(row.opt_int("v")?.unwrap_or(0))
    }

    async fn table_names(&self) -> StorageResult<Vec<String>> {
        let sql = match self.dialect {
            Dialect::Sqlite => "SELECT name FROM sqlite_master WHERE type = 'table'",
            Dialect::Postgres => {
                "SELECT table_name::text AS name FROM information_schema.tables WHERE table_schema = current_schema()"
            }
        };
        let rows = sqlx::query(sql).fetch_all(&self.pool).await?;
        rows.iter().map(|r| r.text("name")).collect()
    }

    async fn column_names(&self, table: &str) -> StorageResult<Vec<String>> {
        let rows = match self.dialect {
            Dialect::Sqlite => {
                // `table` comes from the compiled-in MODELS list, never from input.
                sqlx::query(&format!("SELECT name FROM pragma_table_info('{table}')"))
                    .fetch_all(&self.pool)
                    .await?
            }
            Dialect::Postgres => {
                sqlx::query(
                    "SELECT column_name::text AS name FROM information_schema.columns \
                     WHERE table_schema = current_schema() AND table_name = $1",
                )
                .bind(table)
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter().map(|r| r.text("name")).collect()
    }

    /// The literal list of a named CHECK constraint, as stored by the engine.
    async fn constraint_values(
        &self,
        table: &str,
        constraint: &str,
    ) -> StorageResult<Option<Vec<String>>> {
        match self.dialect {
            Dialect::Sqlite => {
                let row =
                    sqlx::query("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = $1")
                        .bind(table)
                        .fetch_optional(&self.pool)
                        .await?;
                let Some(row) = row else { return Ok(None) };
                let ddl = row.text("sql")?;
                Ok(check_literals(
                    &ddl,
                    Some(&format!("CONSTRAINT {constraint} ")),
                ))
            }
            Dialect::Postgres => {
                let row = sqlx::query(
                    "SELECT pg_get_constraintdef(c.oid) AS def FROM pg_constraint c \
                     JOIN pg_class t ON t.oid = c.conrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
                     WHERE n.nspname = current_schema() AND t.relname::text = $1 AND c.conname::text = $2",
                )
                .bind(table)
                .bind(constraint)
                .fetch_optional(&self.pool)
                .await?;
                let Some(row) = row else { return Ok(None) };
                Ok(check_literals(&row.text("def")?, None))
            }
        }
    }

    pub(super) async fn verify_data_contract_impl(&self) -> StorageResult<DataContractReport> {
        let mut errors = Vec::new();
        let tables = self.table_names().await?;
        let mut models = Vec::new();
        for (model, table, columns) in MODELS {
            if !tables.iter().any(|t| t == table) {
                errors.push(format!(
                    "Model '{model}' is missing from the database schema (table '{table}')."
                ));
                continue;
            }
            models.push((*model).to_owned());
            let present = self.column_names(table).await?;
            for column in *columns {
                if !present.iter().any(|c| c == column) {
                    errors.push(format!(
                        "Model '{model}' column '{column}' is missing from table '{table}'."
                    ));
                }
            }
        }

        let mut enums = BTreeMap::new();
        for (name, expected, constraints) in enum_contract() {
            for (table, constraint) in constraints {
                match self.constraint_values(table, constraint).await? {
                    None => errors.push(format!(
                        "Enum '{name}' is missing from the database schema (constraint '{constraint}')."
                    )),
                    Some(actual) => {
                        for value in expected.iter().filter(|v| !actual.contains(v)) {
                            errors.push(format!(
                                "Enum '{name}' value '{value}' in hz-core is missing from the database schema ({table})."
                            ));
                        }
                        for value in actual.iter().filter(|v| !expected.contains(v)) {
                            errors.push(format!(
                                "Enum '{name}' value '{value}' in the database schema ({table}) is missing from hz-core."
                            ));
                        }
                    }
                }
            }
            enums.insert(name.to_owned(), expected);
        }

        let version = self.schema_version_impl().await?;
        let latest = migrate::latest_version(self.dialect);
        if version != latest {
            errors.push(format!(
                "Schema version {version} does not match the embedded migrations ({latest})."
            ));
        }

        Ok(DataContractReport {
            ok: errors.is_empty(),
            engine: self.dialect.kind(),
            schema_version: version.to_string(),
            profile_hash: migrate::profile_hash(self.dialect),
            models,
            enums,
            errors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_check_literals_from_both_engines() {
        let sqlite = "CREATE TABLE x (status TEXT, CONSTRAINT ck_x_status CHECK (status IN ('A', 'B''s')), \
                      CONSTRAINT ck_other CHECK (other IN ('Z')))";
        assert_eq!(
            check_literals(sqlite, Some("CONSTRAINT ck_x_status ")).unwrap(),
            vec!["A", "B's"]
        );
        assert_eq!(
            check_literals(sqlite, Some("CONSTRAINT ck_other ")).unwrap(),
            vec!["Z"]
        );
        assert!(check_literals(sqlite, Some("CONSTRAINT ck_missing ")).is_none());
        let pg = "CHECK ((status = ANY (ARRAY['DRAFT'::text, 'PENDING'::text])))";
        assert_eq!(check_literals(pg, None).unwrap(), vec!["DRAFT", "PENDING"]);
    }

    #[test]
    fn enum_contract_covers_every_db_enum() {
        let names: Vec<_> = enum_contract().into_iter().map(|(n, _, _)| n).collect();
        assert_eq!(names.len(), 28);
        assert_eq!(MODELS.len(), 23);
        // Both lists are reported in this order.
        assert!(names.is_sorted());
        assert!(MODELS.iter().map(|(model, _, _)| *model).is_sorted());
    }
}
