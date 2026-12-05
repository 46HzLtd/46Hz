-- 46Hz schema v19 — staff sign in with their three words (PostgreSQL engine).
-- WebAuthn passkeys are retired: staff sign in directly with the three English
-- words the server generates (`passphrase_digest`, keyed PBKDF2-HMAC-SHA256).
-- `staff_passkeys` and `staff_accounts.webauthn_user_handle` are dropped;
-- `webauthn_user_handle` is emptied before `DROP COLUMN` because PostgreSQL
-- only hides a dropped column inside live tuples.
-- Unused words issued before the upgrade keep their `enrollment_expires_at`
-- deadline and become permanent once they sign the holder in; accounts whose
-- words were consumed by passkey enrollment hold no digest and wait for a
-- reset (`hz-server staff reset` or an admin on `/admin/staff`).
-- `credential_version + 1` ends every session that signed in with a passkey.
-- `staff_account_events` keeps ENROLLED, PASSKEY_ADDED, PASSKEY_REMOVED and
-- PASSKEY_RENAMED in its CHECK constraint so older audit rows still read.

DROP TABLE staff_passkeys;

DROP INDEX staff_accounts_webauthn_user_handle_key;

UPDATE staff_accounts SET webauthn_user_handle = NULL,
    credential_version = credential_version + 1;

ALTER TABLE staff_accounts DROP COLUMN webauthn_user_handle;
