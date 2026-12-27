//! Tiny embedded migration runner.
//!
//! `sqlx::migrate!` needs a typed pool, so 46Hz ships its own runner keyed on
//! `_hz_schema_migrations(version, name, checksum, applied_at)`. Migrations are
//! compiled into the binary per engine; an applied migration whose checksum no
//! longer matches the embedded file — or a database migrated by a newer build —
//! refuses to start.

use std::collections::BTreeMap;

use chrono::Utc;
use hz_core::crypto::sha256_hex;
use serde::Serialize;
use sqlx::AnyConnection;

use crate::error::{StorageError, StorageResult};
use crate::sql::{Dialect, RowExt, SqlStorage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

const SQLITE_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations/sqlite/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "user_sessions",
        sql: include_str!("../migrations/sqlite/0002_user_sessions.sql"),
    },
    Migration {
        version: 3,
        name: "staff_token_revocations",
        sql: include_str!("../migrations/sqlite/0003_staff_token_revocations.sql"),
    },
    Migration {
        version: 4,
        name: "origin_records",
        sql: include_str!("../migrations/sqlite/0004_origin_records.sql"),
    },
    Migration {
        version: 5,
        name: "winui_client",
        sql: include_str!("../migrations/sqlite/0005_winui_client.sql"),
    },
    Migration {
        version: 6,
        name: "staff_accounts",
        sql: include_str!("../migrations/sqlite/0006_staff_accounts.sql"),
    },
    Migration {
        version: 7,
        name: "origin_records_v2",
        sql: include_str!("../migrations/sqlite/0007_origin_records_v2.sql"),
    },
    Migration {
        version: 8,
        name: "staff_access_log",
        sql: include_str!("../migrations/sqlite/0008_staff_access_log.sql"),
    },
    Migration {
        version: 9,
        name: "retention_tiers_and_sealed_items",
        sql: include_str!("../migrations/sqlite/0009_retention_tiers_and_sealed_items.sql"),
    },
    Migration {
        version: 10,
        name: "sensitive_consent",
        sql: include_str!("../migrations/sqlite/0010_sensitive_consent.sql"),
    },
    Migration {
        version: 11,
        name: "disclosure_register",
        sql: include_str!("../migrations/sqlite/0011_disclosure_register.sql"),
    },
    Migration {
        version: 12,
        name: "scheduler_clock",
        sql: include_str!("../migrations/sqlite/0012_scheduler_clock.sql"),
    },
    Migration {
        version: 13,
        name: "mailbox_session_expiry",
        sql: include_str!("../migrations/sqlite/0013_mailbox_session_expiry.sql"),
    },
    Migration {
        version: 14,
        name: "staff_passkeys",
        sql: include_str!("../migrations/sqlite/0014_staff_passkeys.sql"),
    },
    Migration {
        version: 15,
        name: "reply_risk_and_no_asn",
        sql: include_str!("../migrations/sqlite/0015_reply_risk_and_no_asn.sql"),
    },
    Migration {
        version: 16,
        name: "counselor_pool",
        sql: include_str!("../migrations/sqlite/0016_counselor_pool.sql"),
    },
    Migration {
        version: 17,
        name: "seal_reset",
        sql: include_str!("../migrations/sqlite/0017_seal_reset.sql"),
    },
    Migration {
        version: 18,
        name: "raw_text_sealing",
        sql: include_str!("../migrations/sqlite/0018_raw_text_sealing.sql"),
    },
    Migration {
        version: 19,
        name: "staff_passphrases",
        sql: include_str!("../migrations/sqlite/0019_staff_passphrases.sql"),
    },
    Migration {
        version: 20,
        name: "unify_counselor_moderator",
        sql: include_str!("../migrations/sqlite/0020_unify_counselor_moderator.sql"),
    },
    Migration {
        version: 21,
        name: "content_translations",
        sql: include_str!("../migrations/sqlite/0021_content_translations.sql"),
    },
    Migration {
        version: 22,
        name: "anonymous_satisfaction",
        sql: include_str!("../migrations/sqlite/0022_anonymous_satisfaction.sql"),
    },
    Migration {
        version: 23,
        name: "own_records",
        sql: include_str!("../migrations/sqlite/0023_own_records.sql"),
    },
    Migration {
        version: 24,
        name: "staff_authenticator",
        sql: include_str!("../migrations/sqlite/0024_staff_authenticator.sql"),
    },
    Migration {
        version: 25,
        name: "ai_usage",
        sql: include_str!("../migrations/sqlite/0025_ai_usage.sql"),
    },
    Migration {
        version: 26,
        name: "staff_push",
        sql: include_str!("../migrations/sqlite/0026_staff_push.sql"),
    },
    Migration {
        version: 27,
        name: "staff_wrong_codes",
        sql: include_str!("../migrations/sqlite/0027_staff_wrong_codes.sql"),
    },
];

const POSTGRES_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations/postgres/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "user_sessions",
        sql: include_str!("../migrations/postgres/0002_user_sessions.sql"),
    },
    Migration {
        version: 3,
        name: "staff_token_revocations",
        sql: include_str!("../migrations/postgres/0003_staff_token_revocations.sql"),
    },
    Migration {
        version: 4,
        name: "origin_records",
        sql: include_str!("../migrations/postgres/0004_origin_records.sql"),
    },
    Migration {
        version: 5,
        name: "winui_client",
        sql: include_str!("../migrations/postgres/0005_winui_client.sql"),
    },
    Migration {
        version: 6,
        name: "staff_accounts",
        sql: include_str!("../migrations/postgres/0006_staff_accounts.sql"),
    },
    Migration {
        version: 7,
        name: "origin_records_v2",
        sql: include_str!("../migrations/postgres/0007_origin_records_v2.sql"),
    },
    Migration {
        version: 8,
        name: "staff_access_log",
        sql: include_str!("../migrations/postgres/0008_staff_access_log.sql"),
    },
    Migration {
        version: 9,
        name: "retention_tiers_and_sealed_items",
        sql: include_str!("../migrations/postgres/0009_retention_tiers_and_sealed_items.sql"),
    },
    Migration {
        version: 10,
        name: "sensitive_consent",
        sql: include_str!("../migrations/postgres/0010_sensitive_consent.sql"),
    },
    Migration {
        version: 11,
        name: "disclosure_register",
        sql: include_str!("../migrations/postgres/0011_disclosure_register.sql"),
    },
    Migration {
        version: 12,
        name: "scheduler_clock",
        sql: include_str!("../migrations/postgres/0012_scheduler_clock.sql"),
    },
    Migration {
        version: 13,
        name: "mailbox_session_expiry",
        sql: include_str!("../migrations/postgres/0013_mailbox_session_expiry.sql"),
    },
    Migration {
        version: 14,
        name: "staff_passkeys",
        sql: include_str!("../migrations/postgres/0014_staff_passkeys.sql"),
    },
    Migration {
        version: 15,
        name: "reply_risk_and_no_asn",
        sql: include_str!("../migrations/postgres/0015_reply_risk_and_no_asn.sql"),
    },
    Migration {
        version: 16,
        name: "counselor_pool",
        sql: include_str!("../migrations/postgres/0016_counselor_pool.sql"),
    },
    Migration {
        version: 17,
        name: "seal_reset",
        sql: include_str!("../migrations/postgres/0017_seal_reset.sql"),
    },
    Migration {
        version: 18,
        name: "raw_text_sealing",
        sql: include_str!("../migrations/postgres/0018_raw_text_sealing.sql"),
    },
    Migration {
        version: 19,
        name: "staff_passphrases",
        sql: include_str!("../migrations/postgres/0019_staff_passphrases.sql"),
    },
    Migration {
        version: 20,
        name: "unify_counselor_moderator",
        sql: include_str!("../migrations/postgres/0020_unify_counselor_moderator.sql"),
    },
    Migration {
        version: 21,
        name: "content_translations",
        sql: include_str!("../migrations/postgres/0021_content_translations.sql"),
    },
    Migration {
        version: 22,
        name: "anonymous_satisfaction",
        sql: include_str!("../migrations/postgres/0022_anonymous_satisfaction.sql"),
    },
    Migration {
        version: 23,
        name: "own_records",
        sql: include_str!("../migrations/postgres/0023_own_records.sql"),
    },
    Migration {
        version: 24,
        name: "staff_authenticator",
        sql: include_str!("../migrations/postgres/0024_staff_authenticator.sql"),
    },
    Migration {
        version: 25,
        name: "ai_usage",
        sql: include_str!("../migrations/postgres/0025_ai_usage.sql"),
    },
    Migration {
        version: 26,
        name: "staff_push",
        sql: include_str!("../migrations/postgres/0026_staff_push.sql"),
    },
    Migration {
        version: 27,
        name: "staff_wrong_codes",
        sql: include_str!("../migrations/postgres/0027_staff_wrong_codes.sql"),
    },
];

/// Arbitrary constant for `pg_advisory_xact_lock` (serializes concurrent
/// migrators across processes).
const PG_MIGRATION_LOCK_KEY: i64 = 46_046_046;

const CREATE_MIGRATIONS_TABLE: &str = "CREATE TABLE IF NOT EXISTS _hz_schema_migrations (\
     version BIGINT NOT NULL PRIMARY KEY, \
     name TEXT NOT NULL, \
     checksum TEXT NOT NULL, \
     applied_at BIGINT NOT NULL)";

/// The embedded migrations of one engine, ascending by version.
pub fn embedded(dialect: Dialect) -> &'static [Migration] {
    match dialect {
        Dialect::Sqlite => SQLITE_MIGRATIONS,
        Dialect::Postgres => POSTGRES_MIGRATIONS,
    }
}

/// Highest embedded migration version for the engine.
pub fn latest_version(dialect: Dialect) -> i64 {
    embedded(dialect)
        .iter()
        .map(|m| m.version)
        .max()
        .unwrap_or(0)
}

/// Line endings are normalized so a checkout with CRLF and one with LF agree.
fn normalized(sql: &str) -> String {
    sql.replace("\r\n", "\n")
}

/// SHA-256 of one migration file (line endings normalized).
pub fn checksum(sql: &str) -> String {
    sha256_hex(normalized(sql))
}

/// SHA-256 over the concatenated embedded migrations of the engine — the
/// `profileHash` reported by `verify_data_contract`.
pub fn profile_hash(dialect: Dialect) -> String {
    let joined: String = embedded(dialect)
        .iter()
        .map(|m| normalized(m.sql))
        .collect::<Vec<_>>()
        .join("\n");
    sha256_hex(joined)
}

fn label(m: &Migration) -> String {
    format!("{:04}_{}", m.version, m.name)
}

/// Applies every pending migration in one transaction and returns the schema
/// version. Fails without touching the schema when an applied migration was
/// modified or is unknown to this build.
pub(crate) async fn run(storage: &SqlStorage) -> StorageResult<i64> {
    let dialect = storage.dialect();
    let mut w = storage.begin_write("migrate").await?;
    let result = run_in_tx(w.conn(), dialect, latest_version(dialect)).await;
    w.finish(result).await
}

/// Applies the embedded migrations up to and including `version` only, so a
/// test can build a database the way an older release left it.
#[cfg(any(test, feature = "testing"))]
pub(crate) async fn run_until(storage: &SqlStorage, version: i64) -> StorageResult<i64> {
    let dialect = storage.dialect();
    let mut w = storage.begin_write("migrate").await?;
    let result = run_in_tx(w.conn(), dialect, version).await;
    w.finish(result).await
}

/// The migration that resets the origin seal (`0017_seal_reset`): it deletes
/// every pre-reset seal no active preservation request covers and retires
/// the register kinds `MANIFEST` and `DISC_SHREDDED`.
pub const SEAL_RESET_VERSION: i64 = 17;

/// The register kinds [`SEAL_RESET_VERSION`] retires: a stored entry of one
/// makes that migration fail (and roll back).
pub const RETIRED_REGISTER_KINDS: [&str; 2] = ["MANIFEST", "DISC_SHREDDED"];

/// The first schema with every table [`SealResetPlan`] reads (the
/// preservation requests and the register, migration 0011).
const SEAL_RESET_COUNTS_FROM: i64 = 11;

/// One embedded migration the database does not have yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMigration {
    pub version: i64,
    pub name: String,
}

/// What [`SEAL_RESET_VERSION`] would do to a database, counted with its own
/// predicates. Counts only: no id, no sealed value, no address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SealResetPlan {
    /// `SEALED` origin records no active preservation request covers:
    /// deleted.
    pub sealed_origins_deleted: i64,
    /// `SEALED` origin records an active preservation request covers: kept
    /// (pre-reset records are not opened by the v4 pure post-quantum unsealer).
    pub sealed_origins_held: i64,
    /// Sealed copies no active preservation request covers: deleted.
    pub sealed_copies_deleted: i64,
    /// Sealed copies an active preservation request covers: kept.
    pub sealed_copies_held: i64,
    /// Stored register entries of a retired kind, per kind (zeros
    /// included). Any entry makes the migration fail and roll back.
    pub retired_register_entries: BTreeMap<String, i64>,
}

impl SealResetPlan {
    /// A stored entry of a retired register kind makes the migration fail.
    pub fn would_fail(&self) -> bool {
        self.retired_register_entries.values().any(|n| *n > 0)
    }
}

/// What `hz-server migrate` would do, read without changing anything
/// (`hz-server migrate --dry-run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationPlan {
    /// `embedded` | `postgres`.
    pub engine: String,
    /// The highest applied migration (0 for a database never migrated).
    pub schema_version: i64,
    /// The highest migration this build carries.
    pub latest_version: i64,
    /// The migrations `migrate` would apply, ascending.
    pub pending: Vec<PendingMigration>,
    /// Why `migrate` would refuse before applying anything: an applied
    /// migration was modified, or this build does not know it.
    pub refusal: Option<String>,
    /// While [`SEAL_RESET_VERSION`] is pending (and the database is at schema
    /// 11 or later, so every table it reads exists): what it would do.
    pub seal_reset: Option<SealResetPlan>,
}

impl MigrationPlan {
    /// `migrate` would apply every pending migration.
    pub fn would_succeed(&self) -> bool {
        self.refusal.is_none()
            && !self
                .seal_reset
                .as_ref()
                .is_some_and(SealResetPlan::would_fail)
    }
}

/// [`MigrationPlan`] of an open engine: reads `_hz_schema_migrations` and,
/// while the seal reset is pending, counts what it would delete. Nothing is
/// written and no write lock is taken.
pub(crate) async fn plan(storage: &SqlStorage) -> StorageResult<MigrationPlan> {
    let dialect = storage.dialect();
    let migrations = embedded(dialect);
    let exists_sql = match dialect {
        Dialect::Sqlite => {
            "SELECT COUNT(*) AS n FROM sqlite_master WHERE type = 'table' AND name = '_hz_schema_migrations'"
        }
        Dialect::Postgres => {
            "SELECT COUNT(*) AS n FROM information_schema.tables \
             WHERE table_schema = current_schema() AND table_name = '_hz_schema_migrations'"
        }
    };
    let exists = sqlx::query(exists_sql)
        .fetch_one(storage.pool())
        .await?
        .int("n")?
        > 0;
    let applied = if exists {
        sqlx::query("SELECT version, checksum FROM _hz_schema_migrations ORDER BY version ASC")
            .fetch_all(storage.pool())
            .await?
    } else {
        Vec::new()
    };
    let mut refusal = None;
    let mut applied_versions = Vec::with_capacity(applied.len());
    for row in &applied {
        let version = row.int("version")?;
        let stored = row.text("checksum")?;
        applied_versions.push(version);
        if refusal.is_some() {
            continue;
        }
        // The same refusals, in the same words, as `run_in_tx`.
        match migrations.iter().find(|m| m.version == version) {
            None => {
                refusal = Some(format!(
                    "database schema version {version} is newer than this build supports ({})",
                    latest_version(dialect)
                ));
            }
            Some(migration) if checksum(migration.sql) != stored => {
                refusal = Some(format!(
                    "migration {} was modified after it was applied (checksum mismatch); refusing to start",
                    label(migration)
                ));
            }
            Some(_) => {}
        }
    }
    let schema_version = applied_versions.iter().copied().max().unwrap_or(0);
    let pending: Vec<PendingMigration> = migrations
        .iter()
        .filter(|m| !applied_versions.contains(&m.version))
        .map(|m| PendingMigration {
            version: m.version,
            name: m.name.to_owned(),
        })
        .collect();
    let seal_reset = if refusal.is_none()
        && schema_version >= SEAL_RESET_COUNTS_FROM
        && pending.iter().any(|m| m.version == SEAL_RESET_VERSION)
    {
        Some(storage.seal_reset_plan_impl().await?)
    } else {
        None
    };
    Ok(MigrationPlan {
        engine: match dialect {
            Dialect::Sqlite => "embedded",
            Dialect::Postgres => "postgres",
        }
        .to_owned(),
        schema_version,
        latest_version: latest_version(dialect),
        pending,
        refusal,
        seal_reset,
    })
}

async fn run_in_tx(conn: &mut AnyConnection, dialect: Dialect, until: i64) -> StorageResult<i64> {
    if dialect == Dialect::Postgres {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PG_MIGRATION_LOCK_KEY)
            .execute(&mut *conn)
            .await?;
    }
    sqlx::raw_sql(CREATE_MIGRATIONS_TABLE)
        .execute(&mut *conn)
        .await?;

    let applied = sqlx::query(
        "SELECT version, name, checksum FROM _hz_schema_migrations ORDER BY version ASC",
    )
    .fetch_all(&mut *conn)
    .await?;
    let migrations = embedded(dialect);
    let mut applied_versions = Vec::with_capacity(applied.len());
    for row in &applied {
        let version = row.int("version")?;
        let stored = row.text("checksum")?;
        let Some(migration) = migrations.iter().find(|m| m.version == version) else {
            return Err(StorageError::Database(format!(
                "database schema version {version} is newer than this build supports ({})",
                latest_version(dialect)
            )));
        };
        if checksum(migration.sql) != stored {
            return Err(StorageError::Database(format!(
                "migration {} was modified after it was applied (checksum mismatch); refusing to start",
                label(migration)
            )));
        }
        applied_versions.push(version);
    }

    for migration in migrations
        .iter()
        .filter(|m| m.version <= until && !applied_versions.contains(&m.version))
    {
        sqlx::raw_sql(migration.sql).execute(&mut *conn).await?;
        sqlx::query("INSERT INTO _hz_schema_migrations (version, name, checksum, applied_at) VALUES ($1, $2, $3, $4)")
            .bind(migration.version)
            .bind(migration.name)
            .bind(checksum(migration.sql))
            .bind(Utc::now().timestamp_millis())
            .execute(&mut *conn)
            .await?;
        tracing::debug!(migration = %label(migration), "applied migration");
    }
    Ok(until.min(latest_version(dialect)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine transfer (`crate::transfer`) copies an embedded database
    /// into a PostgreSQL one of the same schema version: the two migration
    /// sets must stay in step, version by version.
    #[test]
    fn both_engines_carry_the_same_migrations() {
        let list = |dialect| {
            embedded(dialect)
                .iter()
                .map(|m| (m.version, m.name))
                .collect::<Vec<_>>()
        };
        assert_eq!(list(Dialect::Sqlite), list(Dialect::Postgres));
        assert_eq!(
            latest_version(Dialect::Sqlite),
            latest_version(Dialect::Postgres)
        );
    }

    /// The checksum of every committed migration, per engine. A deployed
    /// server refuses to start when an applied migration's checksum changed
    /// ("modified after it was applied"), and fresh-database tests cannot see
    /// that, so a released migration is frozen here: never edit one (not even
    /// a comment, a trailing space or a BOM). A new migration appends a line.
    const FROZEN_SQLITE: &[(i64, &str)] = &[
        (
            1,
            "30b1b54e8fc4a4ea9f3e2b4d60669959c964ad05d4f4e36f1e48f10cbf5761f9",
        ),
        (
            2,
            "de8312d578ba06b520b95e2653b89d67f96e45b254c803e3aeb1bda0272b4f21",
        ),
        (
            3,
            "35736b7498a6da44376a38730d712cd1ac11e62cab20335224f5b876a9374602",
        ),
        (
            4,
            "2629b3c02edb3bcd71e353f9b614d344af404250aa3cb05e6b890b5d7079dfab",
        ),
        (
            5,
            "bc164d49c0477481a4d92c181b54c9ab5d783700a77cb624a7688130e9054cbd",
        ),
        (
            6,
            "56afc88b1223e558fb8036d59f1033a342e69d7c81b1c2127debe1e0d3411a31",
        ),
        (
            7,
            "be4bb9199febfb9da7cd34003c9b83dbf5ae1fd9e49fa6376efb4061defd8b8d",
        ),
        (
            8,
            "088b2bda44dd199a40ad320a0edb4e8221e49e137149c21e440484022d5c80ba",
        ),
        (
            9,
            "a78deb321fcd78d4eda2b1d5674487577d2417fb4e9039b7b7c50d1aabe377ec",
        ),
        (
            10,
            "0c77e4e9e4269d6f5181286a750f7da5672d057644e9693a85afab4f4c2df88f",
        ),
        (
            11,
            "6868830b577106817662c9d86b6cd4f28c20c56e5679e2324704e8ddbef51f89",
        ),
        (
            12,
            "7795aca1d52a24a55130bdee2de4c0cba05f7eb941f9e40f2dbecbb723e066df",
        ),
        (
            13,
            "ac6581cb7d5d1d9eb043a8ef6ab5f9c9d565c956536c2ca67ebd3ed5cdc6ad16",
        ),
        (
            14,
            "6d7b0130f2770f5d725198b19c499e13f0a8f735624322d5df2a473091c1ac33",
        ),
        (
            15,
            "be050502b26d3ec3195cc0f79572f819d0df0f785c2b6fe35bc4a66be108ab90",
        ),
        (
            16,
            "922eebcc994fb77167d58f139c64c3ce9b662fe9c75f146812b4d83f1cecf58f",
        ),
        (
            17,
            "bfdc06a68eddd3a540282ae845be8b63b7b12a4f0c5e340ecc780c48b09fbd03",
        ),
        (
            18,
            "47140eff5f3985855349311d032acf5ed70e9de06558d997c273c3b7e4495301",
        ),
        (
            19,
            "10fcf705cbd1deed6683be200542c957e217009c50de315e25732dc209ee5bfd",
        ),
        (
            20,
            "2a48ff20063629abee098610538dd09f842048676bb01878df4489984d3295fc",
        ),
        (
            21,
            "da846af4a4f9e45d97f379cf2e5d3827a28502cc592945b5b6060ca1ce16f374",
        ),
        (
            22,
            "87319f06117838d9180aaa9bef21ec3100cc5b893ecef84e6210b468444db608",
        ),
        (
            23,
            "53f3d422e8b7ea5b638ff2acfb9214d6b16ce5a2b3a812cda057ee379ff082fa",
        ),
        (
            24,
            "17e95f9acb3e55676ac6a6089d66897a45ed6e0ac31f27e0645774cdf81cab2b",
        ),
        (
            25,
            "4c236cabaff78d950885931aa41374d2637f0425d7a93948b96365823f6f43f9",
        ),
        (
            26,
            "ee2015f3b3507234a0b40f121feca4aded502ede5f7b4db4dbd1fb78942baa04",
        ),
        (
            27,
            "761e0b5fa2f1942b1236b5174d82a139963b49b1b87a08c62151dd25d4d5f62f",
        ),
    ];
    const FROZEN_POSTGRES: &[(i64, &str)] = &[
        (
            1,
            "c21490f21ef1c1e49095145b333c764313b1a3778748bc67de5ae6ec231b04c5",
        ),
        (
            2,
            "c3695ee1a9b97b5085d9be3787c1e49af6c862e160ccf93d5797e9b3a902b837",
        ),
        (
            3,
            "7908e9d1cf140946baf3fa7f96cacfe92789a648766327c1b8116542f26ad5db",
        ),
        (
            4,
            "6db0bfcd734daa9a3aa018a70acab109fd04921ce8c24e636bfb71e6a0b3f898",
        ),
        (
            5,
            "30df6cdae710118284389e332e352db3b2e28b94c3344b07ebc56e80226d6184",
        ),
        (
            6,
            "543b186d6068e3040eac9bb60432d16a961c961dd9bb202208dc2cf046af68b4",
        ),
        (
            7,
            "765eef27ae5f2a89ae3fd1ce8f4958b3c257ca9ef890948488e142ba13caccb2",
        ),
        (
            8,
            "f7148bffd06c641e19badb40f7b33e488fe61eb89ffe8303e4089738bc4e1e6b",
        ),
        (
            9,
            "a4743594f110c45207aa436ae1b4c74df02ac52287ea9881b37f7900066ff330",
        ),
        (
            10,
            "abb3ac5f1cb3724648f34ee1a5a7403b34b3463f08ea087659d3d4556a32988d",
        ),
        (
            11,
            "a50d460d3a12445dc9e9ec37a9c6975d5256ec00bae6f96c9a2c01ea1f555f40",
        ),
        (
            12,
            "9ea1df93257df30e0317474d03b03b0d715fa2a325354e571b90b77845735418",
        ),
        (
            13,
            "230dc0fe29fd892e5bda552079faac4428da83634f8c7b72861290b6942df357",
        ),
        (
            14,
            "eebadd1d7c40e3c286ff248bc1979661cd2a37a423e5c971e304d70176910530",
        ),
        (
            15,
            "085b4681e764e89472959439de2f523d7cd83f7f50a02595ce4445a832eff25b",
        ),
        (
            16,
            "ccb04469ae26d7aad8dbefbf8da2c56480a7bd66e375229deabc8856de76f97a",
        ),
        (
            17,
            "60715cf1d314d672291347b7614f35d770f6e6996fef94bdaa9590d9fcea241e",
        ),
        (
            18,
            "1040a6ef65a1c537a745f294953a958f783eb151e3d96ac972d02953d6a27311",
        ),
        (
            19,
            "f0221f0c60baae4437e83b19a9ba707b9679d4e8e0b1e364f242e3e7e2d4a66c",
        ),
        (
            20,
            "d89f22d08a26940fdac5627bf7e98cec453af2f9ef80b618bdc9098c0560edb1",
        ),
        (
            21,
            "1a789ff9b185a1a9954c1b69f17395cce018084af46752aa1c7765c6d9228e6b",
        ),
        (
            22,
            "b3f10853b7fda3cbddd787804168d7602b342cb3422daec309741aaf976bad10",
        ),
        (
            23,
            "c8e9ad1e13d6f7a752ef5ea5356efd49d8f9850ff571026b71cde9b7f3d4edbb",
        ),
        (
            24,
            "57cf0aaa04ecd22ce97962b8a474c4190a169dcc02065eaf89fa2cd2c6baab47",
        ),
        (
            25,
            "c71b286d055d14dbb07fe05d9048dfb278b25e1d334dc3f9e7646319a2ea5475",
        ),
        (
            26,
            "3f9c7cfd4cb735cefaceb9b47395c690a3e941d3da8599fb4d8b0cad9918eb6a",
        ),
        (
            27,
            "631ceda8a5c0baff3885bb8b394a008810d22ce8d12c09c87f16090713ce14da",
        ),
    ];

    #[test]
    fn committed_migrations_never_change() {
        for (dialect, frozen) in [
            (Dialect::Sqlite, FROZEN_SQLITE),
            (Dialect::Postgres, FROZEN_POSTGRES),
        ] {
            let list = embedded(dialect);
            let missing: Vec<String> = list
                .iter()
                .skip(frozen.len())
                .map(|m| format!("({}, \"{}\"),", m.version, checksum(m.sql)))
                .collect();
            assert_eq!(
                list.len(),
                frozen.len(),
                "{dialect:?}: a new migration appends its version and checksum to the frozen list: {}",
                missing.join(" ")
            );
            for (migration, (version, sum)) in list.iter().zip(frozen) {
                assert_eq!(migration.version, *version, "{dialect:?}");
                assert_eq!(
                    checksum(migration.sql),
                    *sum,
                    "{dialect:?}: migration {} changed after it was committed; a deployed server would refuse to start. Undo the edit and put the change in a new migration",
                    label(migration)
                );
            }
        }
        // A BOM or a trailing space is a change; only line endings are not.
        assert_ne!(checksum("SELECT 1;\n"), checksum("\u{feff}SELECT 1;\n"));
        assert_ne!(checksum("SELECT 1;\n"), checksum("SELECT 1; \n"));
        assert_eq!(checksum("SELECT 1;\n"), checksum("SELECT 1;\r\n"));
    }

    /// PostgreSQL's DROP COLUMN only hides a column, so the old ASN values
    /// would stay inside every live row unless 0015 empties them first. The
    /// upgrade test cannot see this (the dropped column is unreadable either
    /// way), so the order of the two statements is guarded here.
    #[test]
    fn postgres_0015_empties_the_asn_columns_before_dropping_them() {
        let migration = POSTGRES_MIGRATIONS
            .iter()
            .find(|m| m.version == 15)
            .expect("postgres migration 0015");
        let sql = normalized(migration.sql);
        let update = sql
            .find("UPDATE origin_records SET asn = NULL, asn_name = NULL")
            .expect("0015 empties asn and asn_name");
        let drop = sql
            .find("DROP COLUMN asn")
            .expect("0015 drops the asn columns");
        assert!(
            update < drop,
            "postgres 0015 must empty origin_records.asn / asn_name before DROP COLUMN asn"
        );
    }

    #[test]
    fn postgres_0019_empties_the_user_handle_before_dropping_it() {
        let migration = POSTGRES_MIGRATIONS
            .iter()
            .find(|m| m.version == 19)
            .expect("postgres migration 0019");
        let sql = normalized(migration.sql);
        let update = sql
            .find("UPDATE staff_accounts SET webauthn_user_handle = NULL")
            .expect("0019 empties webauthn_user_handle");
        let drop = sql
            .find("DROP COLUMN webauthn_user_handle")
            .expect("0019 drops webauthn_user_handle");
        assert!(
            update < drop,
            "postgres 0019 must empty staff_accounts.webauthn_user_handle before DROP COLUMN"
        );
    }

    #[test]
    fn embedded_migrations_are_ordered_and_hashed() {
        for dialect in [Dialect::Sqlite, Dialect::Postgres] {
            let list = embedded(dialect);
            assert!(!list.is_empty());
            assert!(list.windows(2).all(|w| w[0].version < w[1].version));
            assert_eq!(latest_version(dialect), list.last().unwrap().version);
            assert_eq!(profile_hash(dialect).len(), 64);
        }
        assert_ne!(
            profile_hash(Dialect::Sqlite),
            profile_hash(Dialect::Postgres)
        );
        assert_eq!(checksum("a\r\nb"), checksum("a\nb"));
    }
}
