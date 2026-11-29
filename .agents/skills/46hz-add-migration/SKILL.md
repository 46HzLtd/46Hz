---
name: 46hz-add-migration
description: >-
  Add a database schema change to 46Hz: a migration for BOTH engines (embedded SQLite and PostgreSQL), registered,
  with the data contract, version assertions, an upgrade test and the second StorageEngine implementation updated.
  Use whenever a table, column, index or CHECK constraint changes.
---

# Add a migration (SQLite + PostgreSQL)

Every database change goes through `hz-storage`; the web and native apps never touch the database.

## 1. Write both files
`crates/hz-storage/migrations/sqlite/000N_<name>.sql` and `crates/hz-storage/migrations/postgres/000N_<name>.sql`,
the same `N` and name in both. Start each with a comment that says what changes and why (look at 0004 and 0005).
- **Never edit a migration once it is committed**: the runner stores a checksum and refuses to start on a mismatch
  ("modified after it was applied"). Before the commit you may still change it.
- **SQLite cannot alter a CHECK constraint or most column definitions.** Rebuild the table: `CREATE TABLE x_vN (...)`
  with the full new definition (keep `STRICT`, every named `CONSTRAINT`, foreign keys, defaults), `INSERT INTO x_vN
  (cols) SELECT cols FROM x`, `DROP TABLE x`, `ALTER TABLE x_vN RENAME TO x`, then recreate every index of the old
  table under the same names. Do not toggle `PRAGMA foreign_keys` (a no-op inside the migration transaction).
  Example: `0005_winui_client.sql`.
- **PostgreSQL**: `ALTER TABLE x DROP CONSTRAINT ck_...; ALTER TABLE x ADD CONSTRAINT ck_... CHECK (...)`.
- Keep column types aligned: SQLite `INTEGER` timestamps (ms) are PostgreSQL `BIGINT`; booleans are `INTEGER 0/1` vs
  `BOOLEAN`. No client IP in any new column (AGENTS.md: only the origin seal holds network addresses).

## 2. Register
Add a `Migration { version: N, name: "<name>", sql: include_str!(...) }` to BOTH arrays in
`crates/hz-storage/src/migrate.rs`, and append `(N, "<sha256>")` to `FROZEN_SQLITE` and `FROZEN_POSTGRES` in its
tests (the value `committed_migrations_never_change` prints when it fails). That list is what stops an edit to a
committed migration: the test fails instead of every deployed server refusing to start.

## 3. Contract and code
- New enum-backed columns: add the Rust enum's `ALL`/`as_str` and an entry in `crates/hz-storage/src/sql/contract.rs`
  so `verify_data_contract` compares the wire values with the CHECK literals.
- New `StorageEngine` methods: implement them in `crates/hz-storage/src/sql/*.rs` AND in the second implementation
  `TestStorage` in `crates/hz-scheduler/tests/common/mod.rs` (or the scheduler tests stop compiling).
- A new or changed table or column: update the engine-transfer list `TABLES` in `crates/hz-storage/src/transfer.rs`
  (table in foreign-key order, every column with its kind: Text, Int, Flag for `INTEGER 0/1` vs `BOOLEAN`, Bytes).
  `hz-server transfer` copies only what that list names; the tests `the_table_list_is_the_sqlite_schema` (runs
  everywhere) and `the_table_list_is_the_postgres_schema` fail when a table or column is missing or has another kind.

## 4. Version assertions to bump
- `crates/hz-storage/tests/platform.rs` `data_contract_verifies` (`schema_version`, `s.schema_version()`, the model
  and enum lists).
- `crates/hz-storage/tests/sessions.rs` `migration_moves_legacy_session_hashes` (`run_migrations()` count).
- `crates/hz-server/tests/platform.rs` (`body["schemaVersion"]` of `/api/v1/health`).
- `scripts/verify_backend.ts` (its schemaVersion check).
Search for the old number to catch others: `Select-String -Path crates\*\tests\*.rs,scripts\*.ts -Pattern 'schema'`.

## 5. Upgrade test (both engines)
Build a database the way the previous release left it, write rows, migrate, check they survived:

```rust
let (storage, _dir) = hz_storage::testing::temp_storage_at(N - 1).await;       // SQLite
let storage = hz_storage::testing::postgres_storage_at(N - 1).await;            // Option: None without the URL
assert_eq!(storage.run_migrations().await.unwrap(), N);
```

Example: `upgrade_to_v5_keeps_sessions_and_origins` in `crates/hz-storage/tests/sessions.rs`.

## 6. Gates (on Windows read 46hz-windows-shell first)
```powershell
$env:HZ_TEST_DATABASE_URL = 'postgres://<role>:<password>@localhost:5432/<throwaway database>'
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings
cargo test --workspace --locked
npm run verify:backend
```
If an API schema changed too, follow 46hz-add-api-route (contracts).
