-- 46Hz schema v14 — staff sign in with passkeys (embedded SQLite engine).
-- Staff sign in only with a passkey (WebAuthn). `staff_passkeys` keeps the
-- public half of each credential: its id, its COSE public key (a public key,
-- not a secret), the COSE algorithm, the signature counter, the backup
-- flags, the holder's nickname, and when it was added and last used. Nothing
-- about the device is kept (no AAGUID, no transports), and no client address.
-- The three words become enrollment words: they enroll the first passkey once
-- and expire at `enrollment_expires_at`. `webauthn_user_handle` is the
-- account's random WebAuthn user id (unique, kept across resets).
-- The authenticator codes (`totp_secret`, `totp_pending`, `totp_last_step`)
-- and the per-account lockout (`failed_logins`, `locked_until`) are dropped.
-- `staff_account_events` gains ENROLLED, PASSKEY_ADDED, PASSKEY_REMOVED and
-- PASSKEY_RENAMED; PASSPHRASE_CHANGED, TOTP_ENABLED, TOTP_DISABLED and LOCKED
-- stay readable for older rows. SQLite cannot change a CHECK constraint, so
-- that table is rebuilt with every row kept in its order.
-- `account_id` references its account without ON DELETE CASCADE: accounts are
-- never deleted, and a cascade would let a later rebuild of `staff_accounts`
-- (SQLite enforces foreign keys and cannot switch them off inside the
-- migration transaction) silently delete every passkey. Such a rebuild fails
-- loudly instead and has to carry `staff_passkeys` across.
-- Existing accounts keep their current words as enrollment words for seven
-- days from now (the factory `staffEnrollmentDays`), each gets a random user
-- handle, and credential_version + 1 ends every session that signed in with
-- words (and an authenticator code).

ALTER TABLE staff_accounts DROP COLUMN totp_secret;
ALTER TABLE staff_accounts DROP COLUMN totp_pending;
ALTER TABLE staff_accounts DROP COLUMN totp_last_step;
ALTER TABLE staff_accounts DROP COLUMN failed_logins;
ALTER TABLE staff_accounts DROP COLUMN locked_until;
ALTER TABLE staff_accounts ADD COLUMN webauthn_user_handle TEXT;
ALTER TABLE staff_accounts ADD COLUMN enrollment_expires_at INTEGER;

UPDATE staff_accounts SET webauthn_user_handle = lower(hex(randomblob(16))),
    credential_version = credential_version + 1;

UPDATE staff_accounts
SET enrollment_expires_at = CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) + 604800000
WHERE passphrase_digest IS NOT NULL;

CREATE UNIQUE INDEX staff_accounts_webauthn_user_handle_key ON staff_accounts (webauthn_user_handle);

CREATE TABLE staff_passkeys (
    id TEXT NOT NULL PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES staff_accounts (id),
    credential_id BLOB NOT NULL,
    public_key_cose BLOB NOT NULL,
    alg INTEGER NOT NULL,
    sign_count INTEGER NOT NULL DEFAULT 0,
    backup_eligible INTEGER NOT NULL DEFAULT 0,
    backup_state INTEGER NOT NULL DEFAULT 0,
    nickname TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER,
    CONSTRAINT staff_passkeys_credential_id_key UNIQUE (credential_id),
    CONSTRAINT ck_staff_passkeys_sign_count CHECK (sign_count BETWEEN 0 AND 4294967295),
    CONSTRAINT ck_staff_passkeys_backup_eligible CHECK (backup_eligible IN (0, 1)),
    CONSTRAINT ck_staff_passkeys_backup_state CHECK (backup_state IN (0, 1))
) STRICT;

CREATE INDEX staff_passkeys_account_id_created_at_idx ON staff_passkeys (account_id, created_at);

CREATE TABLE staff_account_events_v14 (
    id TEXT NOT NULL PRIMARY KEY,
    account_id TEXT NOT NULL,
    action TEXT NOT NULL,
    actor_id TEXT,
    detail TEXT,
    created_at INTEGER NOT NULL,
    CONSTRAINT ck_staff_account_events_action CHECK (action IN ('CREATED', 'PASSPHRASE_CHANGED', 'TOTP_ENABLED',
        'TOTP_DISABLED', 'ROLE_CHANGED', 'RENAMED', 'DISABLED', 'ENABLED', 'RESET', 'LOCKED',
        'DEV_ACCOUNT_DISABLED', 'REPRESENTATIVE_SET', 'REPRESENTATIVE_CLEARED', 'ENROLLED', 'PASSKEY_ADDED',
        'PASSKEY_REMOVED', 'PASSKEY_RENAMED'))
) STRICT;

INSERT INTO staff_account_events_v14 (id, account_id, action, actor_id, detail, created_at)
SELECT id, account_id, action, actor_id, detail, created_at FROM staff_account_events ORDER BY rowid;

DROP TABLE staff_account_events;
ALTER TABLE staff_account_events_v14 RENAME TO staff_account_events;
CREATE INDEX staff_account_events_account_id_created_at_idx ON staff_account_events (account_id, created_at);
