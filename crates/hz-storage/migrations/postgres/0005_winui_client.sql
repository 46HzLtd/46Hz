-- 46Hz schema v5 — the WinUI client kind (PostgreSQL cloud engine).
-- The native Windows app (WinUI 3) says `X-Hz-Client: winui` instead of
-- `maui`, so device sessions and origin records may carry `winui`. Only the
-- two CHECK constraints change; every row is kept. Existing rows keep `maui`,
-- and so does a session the Windows app opened before it said `winui`
-- (hz-server records that session's later submissions as `winui`).

ALTER TABLE user_sessions DROP CONSTRAINT ck_user_sessions_client;
ALTER TABLE user_sessions
    ADD CONSTRAINT ck_user_sessions_client CHECK (client IN ('web', 'maui', 'winui', 'other'));

ALTER TABLE origin_records DROP CONSTRAINT ck_origin_records_client;
ALTER TABLE origin_records
    ADD CONSTRAINT ck_origin_records_client CHECK (client IN ('web', 'maui', 'winui', 'other'));
