-- 46Hz schema v6 — personal staff accounts (embedded SQLite engine).
-- Staff sign in with their own account instead of a shared passcode: by
-- typing three words the server generated. An account is never deleted
-- (only disabled), so every audit row keeps naming a real account.
-- `login_id` is the account's handle (server console, staff list, records;
-- never typed at sign-in); hz-core normalizes it before it is stored
-- (lowercase `[a-z0-9._-]`), so uniqueness does not depend on a collation.
-- Secrets are never stored in clear: `passphrase_digest` is
-- hex(HMAC-SHA256(staff key, PBKDF2-HMAC-SHA256(words, fixed context,
-- `passphrase_iterations`))) with a staff key derived from
-- HZ_SESSION_SECRET, and the account is looked up by it (so it is unique);
-- the authenticator secrets (`totp_secret`, `totp_pending`) are AES-256-GCM
-- sealed with another key derived from HZ_SESSION_SECRET. No client address
-- is recorded anywhere here.
-- `moderation_events.actor_id` names the staff account behind a staff
-- action (NULL for system actions and for rows written before this version).

CREATE TABLE staff_accounts (
    id TEXT NOT NULL PRIMARY KEY,
    login_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    role TEXT NOT NULL,
    status TEXT NOT NULL,
    passphrase_digest TEXT,
    passphrase_iterations INTEGER,
    totp_secret TEXT,
    totp_pending TEXT,
    totp_last_step INTEGER,
    credential_version INTEGER NOT NULL DEFAULT 1,
    failed_logins INTEGER NOT NULL DEFAULT 0,
    locked_until INTEGER,
    dev_seeded INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    last_login_at INTEGER,
    created_by TEXT,
    CONSTRAINT staff_accounts_login_id_key UNIQUE (login_id),
    CONSTRAINT ck_staff_accounts_role CHECK (role IN ('ADMIN', 'MODERATOR')),
    CONSTRAINT ck_staff_accounts_status CHECK (status IN ('ACTIVE', 'DISABLED')),
    CONSTRAINT ck_staff_accounts_dev_seeded CHECK (dev_seeded IN (0, 1))
) STRICT;

CREATE INDEX staff_accounts_role_status_idx ON staff_accounts (role, status);

CREATE UNIQUE INDEX staff_accounts_passphrase_digest_key ON staff_accounts (passphrase_digest)
    WHERE passphrase_digest IS NOT NULL;

CREATE TABLE staff_account_events (
    id TEXT NOT NULL PRIMARY KEY,
    account_id TEXT NOT NULL,
    action TEXT NOT NULL,
    actor_id TEXT,
    detail TEXT,
    created_at INTEGER NOT NULL,
    CONSTRAINT ck_staff_account_events_action CHECK (action IN ('CREATED', 'PASSPHRASE_CHANGED', 'TOTP_ENABLED',
        'TOTP_DISABLED', 'ROLE_CHANGED', 'RENAMED', 'DISABLED', 'ENABLED', 'RESET', 'LOCKED',
        'DEV_ACCOUNT_DISABLED'))
) STRICT;

CREATE INDEX staff_account_events_account_id_created_at_idx ON staff_account_events (account_id, created_at);

ALTER TABLE moderation_events ADD COLUMN actor_id TEXT;
