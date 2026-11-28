-- 46Hz schema v4 — sealed origin records (PostgreSQL cloud engine).
-- One row per confirmed letter and per submitted reply, written in the same
-- transaction. The network origin (address, source port, User-Agent) is only
-- inside `sealed`: signed by the server's key and encrypted to the
-- representative's OpenPGP key (crate hz-seal), so the server cannot read it.
-- The clear columns are coarse. No foreign keys: a record outlives the letter,
-- reply or user it names, until the scheduler deletes it (ordinary records
-- after `originRetentionMonths`). The per-user IP trace `users.recent_ips` is
-- removed.

CREATE TABLE origin_records (
    id TEXT NOT NULL PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    collected_at BIGINT NOT NULL,
    client TEXT NOT NULL DEFAULT 'other',
    device_model TEXT,
    os TEXT,
    asn BIGINT,
    asn_name TEXT,
    seal_state TEXT NOT NULL,
    sealed TEXT,
    seal_signer TEXT,
    seal_recipients TEXT,
    content_sha256 TEXT NOT NULL,
    tier TEXT NOT NULL DEFAULT 'ORDINARY',
    troubling_since BIGINT,
    troubling_reason TEXT,
    CONSTRAINT ck_origin_records_target_type CHECK (target_type IN ('LETTER', 'REPLY')),
    CONSTRAINT ck_origin_records_client CHECK (client IN ('web', 'maui', 'other')),
    CONSTRAINT ck_origin_records_seal_state CHECK (seal_state IN ('SEALED', 'NO_KEY', 'NO_ADDRESS', 'FAILED')),
    CONSTRAINT ck_origin_records_tier CHECK (tier IN ('ORDINARY', 'TROUBLING')),
    CONSTRAINT ck_origin_records_sealed CHECK ((seal_state = 'SEALED') = (sealed IS NOT NULL))
);

CREATE INDEX origin_records_tier_collected_at_idx ON origin_records (tier, collected_at);
CREATE INDEX origin_records_user_id_collected_at_idx ON origin_records (user_id, collected_at);
CREATE INDEX origin_records_target_type_target_id_idx ON origin_records (target_type, target_id);

-- Emptied before the drop: PostgreSQL's DROP COLUMN only hides a column, so
-- the old addresses and User-Agents would stay inside every live row. (The
-- dead row versions are reclaimed by VACUUM; run VACUUM FULL users once
-- after upgrading a deployment that had real traffic.)
UPDATE users SET recent_ips = '[]' WHERE recent_ips <> '[]';
ALTER TABLE users DROP COLUMN recent_ips;
