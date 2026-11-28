-- 46Hz schema v7 — origin records v2 (embedded SQLite engine).
-- The device model and operating system a client reports now live only inside
-- the seal (hz-seal format 46hz-origin-v2), like the address. Staff see the
-- OS family and nothing more exact: `device_model` is dropped and `os` becomes
-- `os_family`, one of a closed list (NULL when nothing was reported). Passage
-- comments get origin records too, so `target_type` gains 'COMMENT'.
-- SQLite cannot change a CHECK constraint, so the table is rebuilt with every
-- row kept. An existing row keeps only the family its old `os` text starts
-- with (the rule of `hz_core::OsFamily::from_os_name`); its model and exact
-- OS are not copied. (Freed pages may hold the old text until SQLite reuses
-- them; run VACUUM once after upgrading a deployment that had real traffic.)

CREATE TABLE origin_records_v7 (
    id TEXT NOT NULL PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    collected_at INTEGER NOT NULL,
    client TEXT NOT NULL DEFAULT 'other',
    os_family TEXT,
    asn INTEGER,
    asn_name TEXT,
    seal_state TEXT NOT NULL,
    sealed TEXT,
    seal_signer TEXT,
    seal_recipients TEXT,
    content_sha256 TEXT NOT NULL,
    tier TEXT NOT NULL DEFAULT 'ORDINARY',
    troubling_since INTEGER,
    troubling_reason TEXT,
    CONSTRAINT ck_origin_records_target_type CHECK (target_type IN ('LETTER', 'REPLY', 'COMMENT')),
    CONSTRAINT ck_origin_records_client CHECK (client IN ('web', 'maui', 'winui', 'other')),
    CONSTRAINT ck_origin_records_os_family CHECK (os_family IN ('android', 'ios', 'windows', 'macos', 'linux', 'chromeos', 'other')),
    CONSTRAINT ck_origin_records_seal_state CHECK (seal_state IN ('SEALED', 'NO_KEY', 'NO_ADDRESS', 'FAILED')),
    CONSTRAINT ck_origin_records_tier CHECK (tier IN ('ORDINARY', 'TROUBLING')),
    CONSTRAINT ck_origin_records_sealed CHECK ((seal_state = 'SEALED') = (sealed IS NOT NULL))
) STRICT;

INSERT INTO origin_records_v7 (
    id, target_type, target_id, user_id, collected_at, client, os_family, asn, asn_name,
    seal_state, sealed, seal_signer, seal_recipients, content_sha256, tier, troubling_since, troubling_reason
)
SELECT
    id, target_type, target_id, user_id, collected_at, client,
    CASE
        WHEN os IS NULL OR trim(os) = '' THEN NULL
        WHEN lower(trim(os)) LIKE 'android%' THEN 'android'
        WHEN lower(trim(os)) LIKE 'ios%' OR lower(trim(os)) LIKE 'ipados%' OR lower(trim(os)) LIKE 'iphone%' THEN 'ios'
        WHEN lower(trim(os)) LIKE 'windows%' THEN 'windows'
        WHEN lower(trim(os)) LIKE 'macos%' OR lower(trim(os)) LIKE 'mac os%' THEN 'macos'
        WHEN lower(trim(os)) LIKE 'chrome os%' OR lower(trim(os)) LIKE 'chromeos%' OR lower(trim(os)) LIKE 'chromium os%' THEN 'chromeos'
        WHEN lower(trim(os)) LIKE 'linux%' THEN 'linux'
        ELSE 'other'
    END,
    asn, asn_name,
    seal_state, sealed, seal_signer, seal_recipients, content_sha256, tier, troubling_since, troubling_reason
FROM origin_records;

DROP TABLE origin_records;
ALTER TABLE origin_records_v7 RENAME TO origin_records;
CREATE INDEX origin_records_tier_collected_at_idx ON origin_records (tier, collected_at);
CREATE INDEX origin_records_user_id_collected_at_idx ON origin_records (user_id, collected_at);
CREATE INDEX origin_records_target_type_target_id_idx ON origin_records (target_type, target_id);
