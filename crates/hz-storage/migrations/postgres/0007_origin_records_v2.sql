-- 46Hz schema v7 — origin records v2 (PostgreSQL cloud engine).
-- The device model and operating system a client reports now live only inside
-- the seal (hz-seal format 46hz-origin-v2), like the address. Staff see the
-- OS family and nothing more exact: `device_model` is dropped and `os` becomes
-- `os_family`, one of a closed list (NULL when nothing was reported). Passage
-- comments get origin records too, so `target_type` gains 'COMMENT'.
-- An existing row keeps only the family its old `os` text starts with (the
-- rule of `hz_core::OsFamily::from_os_name`); its model and exact OS are
-- removed.

ALTER TABLE origin_records ADD COLUMN os_family TEXT;

UPDATE origin_records SET os_family = CASE
        WHEN lower(btrim(os)) LIKE 'android%' THEN 'android'
        WHEN lower(btrim(os)) LIKE 'ios%' OR lower(btrim(os)) LIKE 'ipados%' OR lower(btrim(os)) LIKE 'iphone%' THEN 'ios'
        WHEN lower(btrim(os)) LIKE 'windows%' THEN 'windows'
        WHEN lower(btrim(os)) LIKE 'macos%' OR lower(btrim(os)) LIKE 'mac os%' THEN 'macos'
        WHEN lower(btrim(os)) LIKE 'chrome os%' OR lower(btrim(os)) LIKE 'chromeos%' OR lower(btrim(os)) LIKE 'chromium os%' THEN 'chromeos'
        WHEN lower(btrim(os)) LIKE 'linux%' THEN 'linux'
        ELSE 'other'
    END
WHERE os IS NOT NULL AND btrim(os) <> '';

-- Emptied before the drop: PostgreSQL's DROP COLUMN only hides a column, so
-- the old model and OS text would stay inside every live row. (The dead row
-- versions are reclaimed by VACUUM; run VACUUM FULL origin_records once after
-- upgrading a deployment that had real traffic.)
UPDATE origin_records SET device_model = NULL, os = NULL
WHERE device_model IS NOT NULL OR os IS NOT NULL;
ALTER TABLE origin_records DROP COLUMN device_model;
ALTER TABLE origin_records DROP COLUMN os;

ALTER TABLE origin_records
    ADD CONSTRAINT ck_origin_records_os_family
    CHECK (os_family IN ('android', 'ios', 'windows', 'macos', 'linux', 'chromeos', 'other'));

ALTER TABLE origin_records DROP CONSTRAINT ck_origin_records_target_type;
ALTER TABLE origin_records
    ADD CONSTRAINT ck_origin_records_target_type CHECK (target_type IN ('LETTER', 'REPLY', 'COMMENT'));
