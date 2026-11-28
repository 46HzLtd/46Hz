-- 46Hz schema v16 — counselors answer the letters of people aged 14 to 17 (embedded SQLite engine).
-- A new staff role COUNSELOR answers, from the staff console, the letters of
-- people whose self-chosen age band is UNDER_18; those letters never enter
-- the peer pool, and people aged 14 to 17 cannot claim or answer peer letters.
-- `staff_accounts.role` and `moderation_events.actor_role` accept COUNSELOR.
-- SQLite cannot change a CHECK constraint, so both tables are rebuilt with
-- every column, constraint, index and row. `staff_passkeys` references
-- `staff_accounts` and foreign keys stay on inside the migration transaction:
-- with `defer_foreign_keys` the check waits for the commit, the accounts are
-- copied aside, the table is dropped and created again under its own name,
-- and the rows go back, so every passkey still has its account when the
-- transaction commits (the setting ends with the transaction).
-- `moderation_events` has no foreign key children; its rows are copied in
-- rowid order, which the moderation log uses to order rows of the same time.
-- `staff_accounts.counselor_user_id`: the `users` row behind a counselor's
-- replies (a reply needs a responder), created with the counselor's first
-- reply. `users.kind` (PERSON or COUNSELOR) marks such rows: they have no
-- session, no migration code, and are left out of user counts and lists, the
-- mailbox expiry and trust scores. Both `users` and `letters` gain their
-- column in place: they are never rebuilt, because dropping either inside the
-- transaction would cascade-delete their letters, replies and feedback.
-- `letters.pool` (PEER or COUNSELOR) is set from the author's age band when a
-- letter is written. Existing letters of UNDER_18 authors move to the
-- counselor pool, and the open reply leases on them end (EXPIRED). Replies
-- already submitted to them, and replies of UNDER_18 people to peer letters,
-- stay for the moderators to decide.

PRAGMA defer_foreign_keys = ON;

CREATE TABLE staff_accounts_v16_rows AS SELECT * FROM staff_accounts;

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
    webauthn_user_handle TEXT,
    enrollment_expires_at INTEGER,
    counselor_user_id TEXT REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT staff_accounts_login_id_key UNIQUE (login_id),
    CONSTRAINT ck_staff_accounts_role CHECK (role IN ('ADMIN', 'MODERATOR', 'COUNSELOR')),
    CONSTRAINT ck_staff_accounts_status CHECK (status IN ('ACTIVE', 'DISABLED')),
    CONSTRAINT ck_staff_accounts_dev_seeded CHECK (dev_seeded IN (0, 1)),
    CONSTRAINT ck_staff_accounts_is_representative CHECK (is_representative IN (0, 1))
) STRICT;

INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest,
    passphrase_iterations, credential_version, dev_seeded, created_at, updated_at, last_login_at,
    created_by, is_representative, webauthn_user_handle, enrollment_expires_at)
SELECT id, login_id, display_name, role, status, passphrase_digest, passphrase_iterations,
    credential_version, dev_seeded, created_at, updated_at, last_login_at, created_by,
    is_representative, webauthn_user_handle, enrollment_expires_at
FROM staff_accounts_v16_rows ORDER BY rowid;

DROP TABLE staff_accounts_v16_rows;

CREATE INDEX staff_accounts_role_status_idx ON staff_accounts (role, status);
CREATE UNIQUE INDEX staff_accounts_passphrase_digest_key ON staff_accounts (passphrase_digest)
    WHERE passphrase_digest IS NOT NULL;
CREATE UNIQUE INDEX staff_accounts_webauthn_user_handle_key ON staff_accounts (webauthn_user_handle);
CREATE UNIQUE INDEX staff_accounts_counselor_user_id_key ON staff_accounts (counselor_user_id)
    WHERE counselor_user_id IS NOT NULL;

CREATE TABLE moderation_events_v16 (
    id TEXT NOT NULL PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    actor_role TEXT NOT NULL DEFAULT 'SYSTEM',
    action TEXT NOT NULL,
    reason TEXT,
    previous_status TEXT,
    new_status TEXT,
    created_at INTEGER NOT NULL,
    actor_id TEXT,
    CONSTRAINT ck_moderation_events_target_type CHECK (target_type IN ('LETTER', 'REPLY', 'USER', 'SUPPORT_RESOURCE', 'SYSTEM_SETTINGS')),
    CONSTRAINT ck_moderation_events_actor_role CHECK (actor_role IN ('ADMIN', 'MODERATOR', 'SYSTEM', 'COUNSELOR'))
) STRICT;

INSERT INTO moderation_events_v16 (id, target_type, target_id, actor_role, action, reason,
    previous_status, new_status, created_at, actor_id)
SELECT id, target_type, target_id, actor_role, action, reason, previous_status, new_status,
    created_at, actor_id
FROM moderation_events ORDER BY rowid;

DROP TABLE moderation_events;
ALTER TABLE moderation_events_v16 RENAME TO moderation_events;
CREATE INDEX moderation_events_target_type_target_id_created_at_idx ON moderation_events (target_type, target_id, created_at);
CREATE INDEX moderation_events_created_at_idx ON moderation_events (created_at);

ALTER TABLE users ADD COLUMN kind TEXT NOT NULL DEFAULT 'PERSON'
    CONSTRAINT ck_users_kind CHECK (kind IN ('PERSON', 'COUNSELOR'));

ALTER TABLE letters ADD COLUMN pool TEXT NOT NULL DEFAULT 'PEER'
    CONSTRAINT ck_letters_pool CHECK (pool IN ('PEER', 'COUNSELOR'));

CREATE INDEX letters_pool_status_created_at_idx ON letters (pool, status, created_at);

UPDATE letters SET pool = 'COUNSELOR'
WHERE author_id IN (SELECT id FROM users WHERE age_range = 'UNDER_18');

UPDATE matches SET status = 'EXPIRED'
WHERE status = 'OFFERED' AND letter_id IN (SELECT id FROM letters WHERE pool = 'COUNSELOR');
