-- 46Hz schema v5 — the WinUI client kind (embedded SQLite engine).
-- The native Windows app (WinUI 3) says `X-Hz-Client: winui` instead of
-- `maui`, so device sessions and origin records may carry `winui`. SQLite
-- cannot change a CHECK constraint, so both tables are rebuilt with every row
-- kept: signed-in devices stay signed in and no origin record is lost. Existing
-- rows keep `maui`, and so does a session the Windows app opened before it said
-- `winui` (hz-server records that session's later submissions as `winui`).

CREATE TABLE user_sessions_v5 (
    token_hash TEXT NOT NULL PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    client TEXT NOT NULL DEFAULT 'other',
    CONSTRAINT ck_user_sessions_client CHECK (client IN ('web', 'maui', 'winui', 'other'))
) STRICT;

INSERT INTO user_sessions_v5 (token_hash, user_id, created_at, last_seen_at, client)
SELECT token_hash, user_id, created_at, last_seen_at, client FROM user_sessions;

DROP TABLE user_sessions;
ALTER TABLE user_sessions_v5 RENAME TO user_sessions;
CREATE INDEX user_sessions_user_id_created_at_idx ON user_sessions (user_id, created_at);

CREATE TABLE origin_records_v5 (
    id TEXT NOT NULL PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    collected_at INTEGER NOT NULL,
    client TEXT NOT NULL DEFAULT 'other',
    device_model TEXT,
    os TEXT,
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
    CONSTRAINT ck_origin_records_target_type CHECK (target_type IN ('LETTER', 'REPLY')),
    CONSTRAINT ck_origin_records_client CHECK (client IN ('web', 'maui', 'winui', 'other')),
    CONSTRAINT ck_origin_records_seal_state CHECK (seal_state IN ('SEALED', 'NO_KEY', 'NO_ADDRESS', 'FAILED')),
    CONSTRAINT ck_origin_records_tier CHECK (tier IN ('ORDINARY', 'TROUBLING')),
    CONSTRAINT ck_origin_records_sealed CHECK ((seal_state = 'SEALED') = (sealed IS NOT NULL))
) STRICT;

INSERT INTO origin_records_v5 (
    id, target_type, target_id, user_id, collected_at, client, device_model, os, asn, asn_name,
    seal_state, sealed, seal_signer, seal_recipients, content_sha256, tier, troubling_since, troubling_reason
)
SELECT
    id, target_type, target_id, user_id, collected_at, client, device_model, os, asn, asn_name,
    seal_state, sealed, seal_signer, seal_recipients, content_sha256, tier, troubling_since, troubling_reason
FROM origin_records;

DROP TABLE origin_records;
ALTER TABLE origin_records_v5 RENAME TO origin_records;
CREATE INDEX origin_records_tier_collected_at_idx ON origin_records (tier, collected_at);
CREATE INDEX origin_records_user_id_collected_at_idx ON origin_records (user_id, collected_at);
CREATE INDEX origin_records_target_type_target_id_idx ON origin_records (target_type, target_id);
