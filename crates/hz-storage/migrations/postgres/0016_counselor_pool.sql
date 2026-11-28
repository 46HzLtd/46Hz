-- 46Hz schema v16 — counselors answer the letters of people aged 14 to 17 (PostgreSQL engine).
-- A new staff role COUNSELOR answers, from the staff console, the letters of
-- people whose self-chosen age band is UNDER_18; those letters never enter
-- the peer pool, and people aged 14 to 17 cannot claim or answer peer letters.
-- `staff_accounts.role` and `moderation_events.actor_role` accept COUNSELOR.
-- `staff_accounts.counselor_user_id`: the `users` row behind a counselor's
-- replies (a reply needs a responder), created with the counselor's first
-- reply. `users.kind` (PERSON or COUNSELOR) marks such rows: they have no
-- session, no migration code, and are left out of user counts and lists, the
-- mailbox expiry and trust scores.
-- `letters.pool` (PEER or COUNSELOR) is set from the author's age band when a
-- letter is written. Existing letters of UNDER_18 authors move to the
-- counselor pool, and the open reply leases on them end (EXPIRED). Replies
-- already submitted to them, and replies of UNDER_18 people to peer letters,
-- stay for the moderators to decide.

ALTER TABLE staff_accounts DROP CONSTRAINT ck_staff_accounts_role;
ALTER TABLE staff_accounts
    ADD CONSTRAINT ck_staff_accounts_role CHECK (role IN ('ADMIN', 'MODERATOR', 'COUNSELOR'));
ALTER TABLE staff_accounts
    ADD COLUMN counselor_user_id TEXT REFERENCES users (id) ON DELETE SET NULL;
CREATE UNIQUE INDEX staff_accounts_counselor_user_id_key ON staff_accounts (counselor_user_id)
    WHERE counselor_user_id IS NOT NULL;

ALTER TABLE moderation_events DROP CONSTRAINT ck_moderation_events_actor_role;
ALTER TABLE moderation_events
    ADD CONSTRAINT ck_moderation_events_actor_role
    CHECK (actor_role IN ('ADMIN', 'MODERATOR', 'SYSTEM', 'COUNSELOR'));

ALTER TABLE users ADD COLUMN kind TEXT NOT NULL DEFAULT 'PERSON';
ALTER TABLE users ADD CONSTRAINT ck_users_kind CHECK (kind IN ('PERSON', 'COUNSELOR'));

ALTER TABLE letters ADD COLUMN pool TEXT NOT NULL DEFAULT 'PEER';
ALTER TABLE letters ADD CONSTRAINT ck_letters_pool CHECK (pool IN ('PEER', 'COUNSELOR'));

CREATE INDEX letters_pool_status_created_at_idx ON letters (pool, status, created_at);

UPDATE letters SET pool = 'COUNSELOR'
WHERE author_id IN (SELECT id FROM users WHERE age_range = 'UNDER_18');

UPDATE matches SET status = 'EXPIRED'
WHERE status = 'OFFERED' AND letter_id IN (SELECT id FROM letters WHERE pool = 'COUNSELOR');
