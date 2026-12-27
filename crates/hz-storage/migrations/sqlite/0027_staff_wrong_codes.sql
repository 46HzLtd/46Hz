-- 46Hz schema v27 — wrong codes at the staff sign-in that takes the code of
-- an authenticator app alone (embedded SQLite engine).
--
-- One row per wrong code. `device_id` and `address_id` are keyed digests
-- (HMAC-SHA-256, the key derived from HZ_SESSION_SECRET) of the random id a
-- browser keeps and of the network address it came from: enough to recognise
-- both again, never the address itself. Both are empty once an admin lifted
-- the ban, and `device_id` once somebody signed in on that browser: the row is
-- then no longer held against it. `account_id` is the staff
-- member on whose browser it happened, and NULL while nobody is known to be
-- behind it. The rows of the last days say which connection has to give the
-- three words first; older ones are deleted.
--
-- `staff_known_browsers` holds the digests of the browsers staff signed in on
-- lately, one row for each person who did, so that wrong codes from elsewhere
-- do not make it harder for them. Its rows are deleted after the same time,
-- and with a reset or a disabled account.

CREATE TABLE staff_wrong_codes (
    id TEXT NOT NULL PRIMARY KEY,
    device_id TEXT NOT NULL,
    address_id TEXT NOT NULL,
    account_id TEXT REFERENCES staff_accounts (id) ON DELETE CASCADE,
    at INTEGER NOT NULL
) STRICT;

CREATE INDEX staff_wrong_codes_at_idx ON staff_wrong_codes (at);
CREATE INDEX staff_wrong_codes_account_id_idx ON staff_wrong_codes (account_id);

CREATE TABLE staff_known_browsers (
    device_id TEXT NOT NULL,
    account_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    last_at INTEGER NOT NULL,
    PRIMARY KEY (device_id, account_id)
) STRICT;

CREATE INDEX staff_known_browsers_account_id_idx ON staff_known_browsers (account_id);
