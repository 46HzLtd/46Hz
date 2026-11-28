-- 46Hz schema v13 — when a mailbox's last device session ended (embedded SQLite engine).
-- A mailbox whose device sessions have all ended (expired after
-- cookieMaxAgeDays without use, or signed out) gets the time the purge daemon
-- first saw it without a session. When it stays without a session for
-- expiredMailboxLetterDays more, the daemon deletes its letters the way the
-- author would (troubling or held letters keep their sealed copy). Opening the
-- mailbox again with its migration code makes a new session and clears the
-- time. Mailboxes that already have no session when this runs start counting
-- now, so nothing is deleted earlier than the setting allows. Milliseconds,
-- like every timestamp of this schema.

ALTER TABLE users ADD COLUMN sessions_expired_at INTEGER;

UPDATE users
SET sessions_expired_at = CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
WHERE NOT EXISTS (SELECT 1 FROM user_sessions s WHERE s.user_id = users.id);

CREATE INDEX idx_users_sessions_expired_at ON users (sessions_expired_at)
WHERE sessions_expired_at IS NOT NULL;
