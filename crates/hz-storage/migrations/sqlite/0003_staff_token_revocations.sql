-- 46Hz schema v3 — staff token revocations (embedded SQLite engine).
-- A staff logout revokes the presented signed token until its own expiry. Only
-- the SHA-256 digest of the token is stored (never the token), with the token's
-- expiry so the scheduler can purge a row once the token is dead anyway. The
-- server loads the unexpired rows at boot, so a restart no longer revives a
-- logged-out token.

CREATE TABLE staff_token_revocations (
    token_digest TEXT NOT NULL PRIMARY KEY,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX staff_token_revocations_expires_at_idx ON staff_token_revocations (expires_at);
