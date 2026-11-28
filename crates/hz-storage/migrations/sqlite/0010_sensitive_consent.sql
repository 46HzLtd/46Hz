-- 46Hz schema v10 — consent to the processing of sensitive information
-- (embedded SQLite engine).
-- Onboarding asks for a separate consent before an account is created. The
-- user row keeps when it was given and which wording was agreed to
-- (`hz_core::SENSITIVE_CONSENT_VERSION` at that time), so the person can see
-- it in "my records". Both columns are NULL for accounts created before this
-- migration and are set together. Column additions only: `age_range` and its
-- CHECK stay as they are (choosing "under 14" creates no row at all).

ALTER TABLE users ADD COLUMN sensitive_consent_at INTEGER;
ALTER TABLE users ADD COLUMN consent_version TEXT;
