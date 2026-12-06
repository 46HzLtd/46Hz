-- 46Hz schema v20 — unify COUNSELOR into MODERATOR (embedded SQLite engine).
-- The separate COUNSELOR staff role is retired: MODERATOR accounts now answer
-- the counselor pool (letters of people aged 14 to 17 on `/admin/counsel`) as
-- well as moderating peer content. Existing COUNSELOR accounts keep their
-- three sign-in words and become MODERATOR (`credential_version + 1` ends
-- sessions carrying the retired role). The retired development `counselor`
-- account is disabled and its words erased.
-- `letters.pool` ('COUNSELOR'), `users.kind` ('COUNSELOR'),
-- `staff_accounts.counselor_user_id` and `moderation_events.actor_role`
-- ('COUNSELOR') are unchanged: 14 to 17 letters stay isolated from the peer
-- pool and older audit rows still read.

UPDATE staff_accounts
SET status = 'DISABLED',
    passphrase_digest = NULL,
    passphrase_iterations = NULL,
    enrollment_expires_at = NULL,
    credential_version = credential_version + 1
WHERE dev_seeded = 1 AND login_id = 'counselor';

UPDATE staff_accounts
SET role = 'MODERATOR',
    credential_version = credential_version + 1
WHERE role = 'COUNSELOR';

PRAGMA defer_foreign_keys = ON;

CREATE TABLE staff_accounts_v20_rows AS SELECT * FROM staff_accounts;

DROP TABLE staff_accounts;

CREATE TABLE staff_accounts (
    id TEXT NOT NULL PRIMARY KEY,
    login_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    role TEXT NOT NULL,
    status TEXT NOT NULL,
    passphrase_digest TEXT,
    passphrase_iterations INTEGER,
    credential_version INTEGER NOT NULL DEFAULT 1,
    dev_seeded INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    last_login_at INTEGER,
    created_by TEXT,
    is_representative INTEGER NOT NULL DEFAULT 0,
    enrollment_expires_at INTEGER,
    counselor_user_id TEXT REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT staff_accounts_login_id_key UNIQUE (login_id),
    CONSTRAINT ck_staff_accounts_role CHECK (role IN ('ADMIN', 'MODERATOR')),
    CONSTRAINT ck_staff_accounts_status CHECK (status IN ('ACTIVE', 'DISABLED')),
    CONSTRAINT ck_staff_accounts_dev_seeded CHECK (dev_seeded IN (0, 1)),
    CONSTRAINT ck_staff_accounts_is_representative CHECK (is_representative IN (0, 1))
) STRICT;

INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest,
    passphrase_iterations, credential_version, dev_seeded, created_at, updated_at, last_login_at,
    created_by, is_representative, enrollment_expires_at, counselor_user_id)
SELECT id, login_id, display_name, role, status, passphrase_digest, passphrase_iterations,
    credential_version, dev_seeded, created_at, updated_at, last_login_at, created_by,
    is_representative, enrollment_expires_at, counselor_user_id
FROM staff_accounts_v20_rows ORDER BY rowid;

DROP TABLE staff_accounts_v20_rows;

CREATE INDEX staff_accounts_role_status_idx ON staff_accounts (role, status);
CREATE UNIQUE INDEX staff_accounts_passphrase_digest_key ON staff_accounts (passphrase_digest)
    WHERE passphrase_digest IS NOT NULL;
CREATE UNIQUE INDEX staff_accounts_counselor_user_id_key ON staff_accounts (counselor_user_id)
    WHERE counselor_user_id IS NOT NULL;
