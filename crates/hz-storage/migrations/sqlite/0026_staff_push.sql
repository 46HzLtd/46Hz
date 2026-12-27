-- 46Hz schema v26 — alerts to staff whose console is closed (embedded SQLite
-- engine).
--
-- `staff_push_subscriptions` has one row per browser in which a staff member
-- switched the alerts on. `subscription` is what its push service gave that
-- browser (the secret address messages go to and the keys they are encrypted
-- with), sealed with a key derived from HZ_SESSION_SECRET (`enc:v1:...`); `id`
-- is the SHA-256 digest of the address, `locale` the language of the alerts.
-- A row goes when its browser no longer takes messages, when the account is
-- reset or disabled, and when the person switches the alerts off.
--
-- `staff_push_key` (one row) is the key pair this server names itself with to
-- the push services (VAPID, RFC 8292), sealed the same way. A subscription
-- belongs to it: with another key the browsers have to subscribe again.

CREATE TABLE staff_push_subscriptions (
    id TEXT NOT NULL PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    subscription TEXT NOT NULL,
    locale TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_sent_at INTEGER
) STRICT;

CREATE INDEX staff_push_subscriptions_account_id_idx ON staff_push_subscriptions (account_id);

CREATE TABLE staff_push_key (
    id INTEGER NOT NULL PRIMARY KEY CONSTRAINT ck_staff_push_key_id CHECK (id = 1),
    sealed TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
