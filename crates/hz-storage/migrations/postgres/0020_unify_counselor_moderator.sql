-- 46Hz schema v20 — unify COUNSELOR into MODERATOR (PostgreSQL engine).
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
WHERE dev_seeded = TRUE AND login_id = 'counselor';

UPDATE staff_accounts
SET role = 'MODERATOR',
    credential_version = credential_version + 1
WHERE role = 'COUNSELOR';

ALTER TABLE staff_accounts DROP CONSTRAINT ck_staff_accounts_role;
ALTER TABLE staff_accounts
    ADD CONSTRAINT ck_staff_accounts_role CHECK (role IN ('ADMIN', 'MODERATOR'));
