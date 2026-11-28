-- 46Hz schema v14 — staff sign in with passkeys (PostgreSQL engine).
-- Staff sign in only with a passkey (WebAuthn). `staff_passkeys` keeps the
-- public half of each credential: its id, its COSE public key (a public key,
-- not a secret), the COSE algorithm, the signature counter, the backup
-- flags, the holder's nickname, and when it was added and last used. Nothing
-- about the device is kept (no AAGUID, no transports), and no client address.
-- The three words become enrollment words: they enroll the first passkey once
-- and expire at `enrollment_expires_at`. `webauthn_user_handle` is the
-- account's random WebAuthn user id (unique, kept across resets;
-- `gen_random_uuid()` is built into PostgreSQL 13 and later).
-- The authenticator codes (`totp_secret`, `totp_pending`, `totp_last_step`)
-- and the per-account lockout (`failed_logins`, `locked_until`) are dropped.
-- `staff_account_events` gains ENROLLED, PASSKEY_ADDED, PASSKEY_REMOVED and
-- PASSKEY_RENAMED; PASSPHRASE_CHANGED, TOTP_ENABLED, TOTP_DISABLED and LOCKED
-- stay readable for older rows.
-- `account_id` references its account without ON DELETE CASCADE: accounts are
-- never deleted, and a cascade would let a later rebuild of `staff_accounts`
-- (SQLite enforces foreign keys and cannot switch them off inside the
-- migration transaction) silently delete every passkey. Such a rebuild fails
-- loudly instead and has to carry `staff_passkeys` across.
-- Existing accounts keep their current words as enrollment words for seven
-- days from now (the factory `staffEnrollmentDays`), each gets a random user
-- handle, and credential_version + 1 ends every session that signed in with
-- words (and an authenticator code).

ALTER TABLE staff_accounts
    DROP COLUMN totp_secret,
    DROP COLUMN totp_pending,
    DROP COLUMN totp_last_step,
    DROP COLUMN failed_logins,
    DROP COLUMN locked_until,
    ADD COLUMN webauthn_user_handle TEXT,
    ADD COLUMN enrollment_expires_at BIGINT;

UPDATE staff_accounts SET webauthn_user_handle = replace(gen_random_uuid()::text, '-', ''),
    credential_version = credential_version + 1;

UPDATE staff_accounts
SET enrollment_expires_at = (EXTRACT(EPOCH FROM clock_timestamp()) * 1000)::BIGINT + 604800000
WHERE passphrase_digest IS NOT NULL;

CREATE UNIQUE INDEX staff_accounts_webauthn_user_handle_key ON staff_accounts (webauthn_user_handle);

CREATE TABLE staff_passkeys (
    id TEXT NOT NULL PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES staff_accounts (id),
    credential_id BYTEA NOT NULL,
    public_key_cose BYTEA NOT NULL,
    alg BIGINT NOT NULL,
    sign_count BIGINT NOT NULL DEFAULT 0,
    backup_eligible BOOLEAN NOT NULL DEFAULT FALSE,
    backup_state BOOLEAN NOT NULL DEFAULT FALSE,
    nickname TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    last_used_at BIGINT,
    CONSTRAINT staff_passkeys_credential_id_key UNIQUE (credential_id),
    CONSTRAINT ck_staff_passkeys_sign_count CHECK (sign_count BETWEEN 0 AND 4294967295)
);

CREATE INDEX staff_passkeys_account_id_created_at_idx ON staff_passkeys (account_id, created_at);

ALTER TABLE staff_account_events DROP CONSTRAINT ck_staff_account_events_action;
ALTER TABLE staff_account_events ADD CONSTRAINT ck_staff_account_events_action CHECK (action IN ('CREATED',
    'PASSPHRASE_CHANGED', 'TOTP_ENABLED', 'TOTP_DISABLED', 'ROLE_CHANGED', 'RENAMED', 'DISABLED', 'ENABLED', 'RESET',
    'LOCKED', 'DEV_ACCOUNT_DISABLED', 'REPRESENTATIVE_SET', 'REPRESENTATIVE_CLEARED', 'ENROLLED', 'PASSKEY_ADDED',
    'PASSKEY_REMOVED', 'PASSKEY_RENAMED'));
