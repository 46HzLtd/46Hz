-- 46Hz schema v23 — a person's own sealed records (PostgreSQL engine).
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
-- Nothing stored changes.

ALTER TABLE origin_records ADD COLUMN hold_only BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE disclosure_cases DROP CONSTRAINT ck_disclosure_cases_ground;
ALTER TABLE disclosure_cases
    ADD CONSTRAINT ck_disclosure_cases_ground CHECK (ground IN ('WARRANT', 'COURT_APPROVED_REQUEST', 'COURT_ORDER',
        'EMERGENCY', 'PRESERVATION', 'SUBJECT_REQUEST'));
