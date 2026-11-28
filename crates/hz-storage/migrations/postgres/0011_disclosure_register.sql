-- 46Hz schema v11 — requests from authorities (PostgreSQL engine).
-- Preservation requests, provisions on a court-involved paper (or a written
-- emergency request) and the disclosure register.
--
-- `staff_accounts.is_representative`: the one ADMIN account that may receive
-- requests (set from the server console only). The two new event actions
-- record setting and clearing it.
--
-- `preservation_holds` / `hold_items`: a preservation request opens nothing.
-- While it is active (`released_at IS NULL`) the purges skip what it names.
-- `sealed_items.hold_only` marks a sealed copy that exists only because a
-- request covered what its author deleted: it is shown to nobody and goes
-- when no active request names it any more.
--
-- `disclosure_cases` / `disclosure_items`: one row per bundle that left the
-- server and one per item in it. The bundle itself is not stored (only its
-- SHA-256), nor is the scan of the request (only its SHA-256). `ground`
-- lists every `DisclosureGround`; storage never writes 'PRESERVATION' here.
--
-- `disclosure_register`: append-only and hash-chained. `entry_hash` is the
-- SHA-256 of the entry's fields including `prev_hash`
-- (`hz_core::compliance::register_entry_hash`). The triggers refuse every
-- UPDATE, DELETE and TRUNCATE and every INSERT that is not the next `seq`.
-- These are the first triggers of this schema. No client address is stored in
-- any of these tables.

ALTER TABLE staff_accounts ADD COLUMN is_representative BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE staff_account_events DROP CONSTRAINT ck_staff_account_events_action;
ALTER TABLE staff_account_events ADD CONSTRAINT ck_staff_account_events_action CHECK (action IN ('CREATED',
    'PASSPHRASE_CHANGED', 'TOTP_ENABLED', 'TOTP_DISABLED', 'ROLE_CHANGED', 'RENAMED', 'DISABLED', 'ENABLED', 'RESET',
    'LOCKED', 'DEV_ACCOUNT_DISABLED', 'REPRESENTATIVE_SET', 'REPRESENTATIVE_CLEARED'));

ALTER TABLE sealed_items ADD COLUMN hold_only BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE preservation_holds (
    id TEXT NOT NULL PRIMARY KEY,
    agency TEXT NOT NULL,
    document_number TEXT NOT NULL,
    request_sha256 TEXT,
    note TEXT,
    received_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL,
    extended_at BIGINT,
    released_at BIGINT,
    end_kind TEXT,
    staff_id TEXT NOT NULL,
    staff_login TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    CONSTRAINT ck_preservation_holds_end_kind CHECK (end_kind IN ('RELEASED', 'EXPIRED')),
    CONSTRAINT ck_preservation_holds_ended CHECK ((released_at IS NULL) = (end_kind IS NULL))
);

CREATE INDEX preservation_holds_released_at_expires_at_idx ON preservation_holds (released_at, expires_at);

CREATE TABLE hold_items (
    hold_id TEXT NOT NULL REFERENCES preservation_holds (id),
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    CONSTRAINT hold_items_pkey PRIMARY KEY (hold_id, target_type, target_id),
    CONSTRAINT ck_hold_items_target_type CHECK (target_type IN ('LETTER', 'REPLY', 'COMMENT', 'USER', 'SEALED_COPY'))
);

CREATE INDEX hold_items_target_type_target_id_idx ON hold_items (target_type, target_id);

CREATE TABLE disclosure_cases (
    id TEXT NOT NULL PRIMARY KEY,
    ground TEXT NOT NULL,
    agency TEXT NOT NULL,
    document_number TEXT NOT NULL,
    request_sha256 TEXT,
    period_from BIGINT,
    period_to BIGINT,
    note TEXT,
    bundle_sha256 TEXT NOT NULL,
    bundle_bytes BIGINT NOT NULL,
    signer TEXT,
    recipients TEXT,
    item_count BIGINT NOT NULL,
    staff_id TEXT NOT NULL,
    staff_login TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    notice_from BIGINT,
    secrecy BOOLEAN NOT NULL DEFAULT FALSE,
    receipt_sha256 TEXT,
    receipt_at BIGINT,
    CONSTRAINT ck_disclosure_cases_ground CHECK (ground IN ('WARRANT', 'COURT_APPROVED_REQUEST', 'COURT_ORDER',
        'EMERGENCY', 'PRESERVATION'))
);

CREATE INDEX disclosure_cases_created_at_idx ON disclosure_cases (created_at);

CREATE TABLE disclosure_items (
    id TEXT NOT NULL PRIMARY KEY,
    case_id TEXT NOT NULL REFERENCES disclosure_cases (id),
    ordinal BIGINT NOT NULL,
    kind TEXT NOT NULL,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    record_id TEXT NOT NULL,
    sealed_sha256 TEXT NOT NULL,
    CONSTRAINT ck_disclosure_items_kind CHECK (kind IN ('ORIGIN', 'TEXT', 'SEALED_COPY')),
    CONSTRAINT ck_disclosure_items_target_type CHECK (target_type IN ('LETTER', 'REPLY', 'COMMENT'))
);

CREATE INDEX disclosure_items_case_id_ordinal_idx ON disclosure_items (case_id, ordinal);
CREATE INDEX disclosure_items_user_id_idx ON disclosure_items (user_id);

CREATE TABLE disclosure_register (
    seq BIGINT NOT NULL PRIMARY KEY,
    id TEXT NOT NULL,
    kind TEXT NOT NULL,
    case_id TEXT,
    hold_id TEXT,
    created_at BIGINT NOT NULL,
    staff_id TEXT,
    staff_login TEXT,
    payload TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    CONSTRAINT disclosure_register_id_key UNIQUE (id),
    CONSTRAINT disclosure_register_entry_hash_key UNIQUE (entry_hash),
    CONSTRAINT ck_disclosure_register_kind CHECK (kind IN ('PRESERVATION', 'PRESERVATION_EXTENDED',
        'PRESERVATION_RELEASED', 'PRESERVATION_EXPIRED', 'PROVISION', 'RECEIPT', 'NOTICE_UPDATED', 'MANIFEST',
        'DISC_SHREDDED')),
    CONSTRAINT ck_disclosure_register_seq CHECK (seq >= 1)
);

CREATE INDEX disclosure_register_case_id_idx ON disclosure_register (case_id);
CREATE INDEX disclosure_register_hold_id_idx ON disclosure_register (hold_id);

CREATE OR REPLACE FUNCTION hz_disclosure_register_refuse_change() RETURNS trigger LANGUAGE plpgsql AS $hz$
BEGIN
    RAISE EXCEPTION 'disclosure_register is append-only: an entry is never changed or deleted';
END;
$hz$;

CREATE OR REPLACE FUNCTION hz_disclosure_register_append_at_end() RETURNS trigger LANGUAGE plpgsql AS $hz$
BEGIN
    IF NEW.seq <> (SELECT COALESCE(MAX(seq), 0) + 1 FROM disclosure_register) THEN
        RAISE EXCEPTION 'disclosure_register is append-only: an entry is added at the end only';
    END IF;
    RETURN NEW;
END;
$hz$;

CREATE TRIGGER disclosure_register_no_update BEFORE UPDATE ON disclosure_register
    FOR EACH ROW EXECUTE FUNCTION hz_disclosure_register_refuse_change();

CREATE TRIGGER disclosure_register_no_delete BEFORE DELETE ON disclosure_register
    FOR EACH ROW EXECUTE FUNCTION hz_disclosure_register_refuse_change();

CREATE TRIGGER disclosure_register_no_truncate BEFORE TRUNCATE ON disclosure_register
    FOR EACH STATEMENT EXECUTE FUNCTION hz_disclosure_register_refuse_change();

CREATE TRIGGER disclosure_register_append_at_end BEFORE INSERT ON disclosure_register
    FOR EACH ROW EXECUTE FUNCTION hz_disclosure_register_append_at_end();
