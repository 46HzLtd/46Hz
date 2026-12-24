-- 46Hz schema v23 — a person's own sealed records (embedded SQLite engine).
--
-- `disclosure_cases.ground` takes `SUBJECT_REQUEST`: the sealed records of the
-- person who asked for them, answered to that person and to no authority.
--
-- `origin_records.hold_only` marks a record past its retention period that
-- only an active preservation request still keeps, as `sealed_items.hold_only`
-- (0011) marks a copy made for one. The purge sets it; everything but the
-- requests screen then treats the record as deleted, and it goes when the
-- last request ends.
--
-- Nothing stored changes. SQLite cannot change a CHECK, so the cases table is
-- made again under its own name with its rows; `disclosure_items` keeps
-- pointing at it (the foreign key is checked at the end of the transaction).

ALTER TABLE origin_records ADD COLUMN hold_only INTEGER NOT NULL DEFAULT 0
    CONSTRAINT ck_origin_records_hold_only CHECK (hold_only IN (0, 1));

PRAGMA defer_foreign_keys = ON;

CREATE TABLE disclosure_cases_v23_rows AS SELECT * FROM disclosure_cases;

DROP TABLE disclosure_cases;

CREATE TABLE disclosure_cases (
    id TEXT NOT NULL PRIMARY KEY,
    ground TEXT NOT NULL,
    agency TEXT NOT NULL,
    document_number TEXT NOT NULL,
    request_sha256 TEXT,
    period_from INTEGER,
    period_to INTEGER,
    note TEXT,
    bundle_sha256 TEXT NOT NULL,
    bundle_bytes INTEGER NOT NULL,
    signer TEXT,
    recipients TEXT,
    item_count INTEGER NOT NULL,
    staff_id TEXT NOT NULL,
    staff_login TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    notice_from INTEGER,
    secrecy INTEGER NOT NULL DEFAULT 0,
    receipt_sha256 TEXT,
    receipt_at INTEGER,
    CONSTRAINT ck_disclosure_cases_ground CHECK (ground IN ('WARRANT', 'COURT_APPROVED_REQUEST', 'COURT_ORDER',
        'EMERGENCY', 'PRESERVATION', 'SUBJECT_REQUEST')),
    CONSTRAINT ck_disclosure_cases_secrecy CHECK (secrecy IN (0, 1))
) STRICT;

INSERT INTO disclosure_cases (id, ground, agency, document_number, request_sha256, period_from, period_to,
    note, bundle_sha256, bundle_bytes, signer, recipients, item_count, staff_id, staff_login, created_at,
    notice_from, secrecy, receipt_sha256, receipt_at)
SELECT id, ground, agency, document_number, request_sha256, period_from, period_to, note, bundle_sha256,
    bundle_bytes, signer, recipients, item_count, staff_id, staff_login, created_at, notice_from, secrecy,
    receipt_sha256, receipt_at
FROM disclosure_cases_v23_rows ORDER BY rowid;

DROP TABLE disclosure_cases_v23_rows;

CREATE INDEX disclosure_cases_created_at_idx ON disclosure_cases (created_at);
