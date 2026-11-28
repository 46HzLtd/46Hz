-- 46Hz schema v2 — one session per device (embedded SQLite engine).
-- Onboarding and recovery each add a session; logout revokes the current one;
-- "log out everywhere" revokes them all. Only SHA-256 digests of the opaque
-- session tokens are stored. The legacy single `users.session_token_hash` is
-- migrated into the table and cleared so `user_sessions` is the only source.

CREATE TABLE user_sessions (
    token_hash TEXT NOT NULL PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    client TEXT NOT NULL DEFAULT 'other',
    CONSTRAINT ck_user_sessions_client CHECK (client IN ('web', 'maui', 'other'))
) STRICT;

CREATE INDEX user_sessions_user_id_created_at_idx ON user_sessions (user_id, created_at);

INSERT INTO user_sessions (token_hash, user_id, created_at, last_seen_at, client)
SELECT session_token_hash, id, created_at, created_at, 'other'
FROM users
WHERE session_token_hash IS NOT NULL AND session_token_hash <> '';

UPDATE users SET session_token_hash = NULL WHERE session_token_hash IS NOT NULL;
