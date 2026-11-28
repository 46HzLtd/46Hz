-- 46Hz schema v17 — the origin-seal reset (embedded SQLite engine).
--
-- 1. The seal takes post-quantum keys only (formats 46hz-origin-v3,
--    46hz-copy-v2, 46hz-text-v2), and the offline unsealer opens nothing
--    older. A schema-16 server could seal only to classical keys, so every
--    SEALED origin record and every sealed copy stored before this migration
--    is pre-reset. Those that no active preservation request covers are
--    deleted here (the predicates of `ORIGIN_HELD` and `SEALED_ITEM_HELD` in
--    `hz_storage::sql::disclosure`); held ones stay until their request ends.
--    NO_KEY, NO_ADDRESS and FAILED records hold nothing sealed and stay.
--    `secure_delete` zeroes the freed pages. `hz-server migrate --dry-run`
--    shows these counts before anything is changed.
-- 2. The monthly disc is gone: the register's CHECK no longer lists the
--    hand-written kinds MANIFEST and DISC_SHREDDED. SQLite cannot change a
--    CHECK constraint, so disclosure_register is rebuilt (the 0005 pattern)
--    with every entry copied unchanged in its order (seq, payload, hashes).
--    A stored entry of a retired kind fails the copy and the whole migration
--    rolls back. Dropping the old table drops its indexes and its append-only
--    triggers (no trigger fires on the drop); both are recreated below with
--    the text of 0011.

DELETE FROM origin_records WHERE seal_state = 'SEALED' AND NOT EXISTS (
    SELECT 1 FROM hold_items hi JOIN preservation_holds ph ON ph.id = hi.hold_id
    WHERE ph.released_at IS NULL
      AND ((hi.target_type = origin_records.target_type AND hi.target_id = origin_records.target_id)
        OR (hi.target_type = 'USER' AND hi.target_id = origin_records.user_id)));

DELETE FROM sealed_items WHERE NOT EXISTS (
    SELECT 1 FROM hold_items hi JOIN preservation_holds ph ON ph.id = hi.hold_id
    WHERE ph.released_at IS NULL
      AND ((hi.target_type = 'SEALED_COPY' AND hi.target_id = sealed_items.id)
        OR (hi.target_type = 'LETTER' AND hi.target_id = sealed_items.letter_id)
        OR (hi.target_type = 'USER' AND hi.target_id = sealed_items.user_id)));

CREATE TABLE disclosure_register_v17 (
    seq INTEGER NOT NULL PRIMARY KEY,
    id TEXT NOT NULL,
    kind TEXT NOT NULL,
    case_id TEXT,
    hold_id TEXT,
    created_at INTEGER NOT NULL,
    staff_id TEXT,
    staff_login TEXT,
    payload TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    CONSTRAINT disclosure_register_id_key UNIQUE (id),
    CONSTRAINT disclosure_register_entry_hash_key UNIQUE (entry_hash),
    CONSTRAINT ck_disclosure_register_kind CHECK (kind IN ('PRESERVATION', 'PRESERVATION_EXTENDED',
        'PRESERVATION_RELEASED', 'PRESERVATION_EXPIRED', 'PROVISION', 'RECEIPT', 'NOTICE_UPDATED')),
    CONSTRAINT ck_disclosure_register_seq CHECK (seq >= 1)
) STRICT;

INSERT INTO disclosure_register_v17 (seq, id, kind, case_id, hold_id, created_at, staff_id, staff_login, payload,
    prev_hash, entry_hash)
SELECT seq, id, kind, case_id, hold_id, created_at, staff_id, staff_login, payload, prev_hash, entry_hash
FROM disclosure_register ORDER BY seq;

DROP TABLE disclosure_register;
ALTER TABLE disclosure_register_v17 RENAME TO disclosure_register;

CREATE INDEX disclosure_register_case_id_idx ON disclosure_register (case_id);
CREATE INDEX disclosure_register_hold_id_idx ON disclosure_register (hold_id);

CREATE TRIGGER disclosure_register_no_update BEFORE UPDATE ON disclosure_register
BEGIN
    SELECT RAISE(ABORT, 'disclosure_register is append-only: an entry is never changed');
END;

CREATE TRIGGER disclosure_register_no_delete BEFORE DELETE ON disclosure_register
BEGIN
    SELECT RAISE(ABORT, 'disclosure_register is append-only: an entry is never deleted');
END;

CREATE TRIGGER disclosure_register_append_at_end BEFORE INSERT ON disclosure_register
WHEN NEW.seq <> (SELECT COALESCE(MAX(seq), 0) + 1 FROM disclosure_register)
BEGIN
    SELECT RAISE(ABORT, 'disclosure_register is append-only: an entry is added at the end only');
END;
