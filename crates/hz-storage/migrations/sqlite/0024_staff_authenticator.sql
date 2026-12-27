-- 46Hz schema v24 — authenticator apps for staff, and the idle lock
-- (embedded SQLite engine).
--
-- `staff_accounts` gains the account's authenticator app: `totp_secret` is the
-- secret the app shares with the server, sealed with a key derived from
-- HZ_SESSION_SECRET (`enc:v1:...`, never in clear), `totp_enabled_at` when the
-- holder registered it, and `totp_last_step` the thirty-second step of the
-- last accepted code, so that no code works twice. All three are NULL until
-- the holder registers an app at their next sign-in, and again after a reset.
--
-- `staff_sessions` has one row per staff token (its SHA-256 digest, as in
-- `staff_token_revocations`): when the holder was last active, and since when
-- the session is locked. A token without a row counts as locked. A row goes
-- once its token has expired. No client address is stored.

ALTER TABLE staff_accounts ADD COLUMN totp_secret TEXT;
ALTER TABLE staff_accounts ADD COLUMN totp_enabled_at INTEGER;
ALTER TABLE staff_accounts ADD COLUMN totp_last_step INTEGER;

CREATE TABLE staff_sessions (
    token_digest TEXT NOT NULL PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    last_active_at INTEGER NOT NULL,
    locked_at INTEGER
) STRICT;

CREATE INDEX staff_sessions_expires_at_idx ON staff_sessions (expires_at);
CREATE INDEX staff_sessions_account_id_idx ON staff_sessions (account_id);
