-- 46Hz schema v17 — the origin-seal reset (PostgreSQL engine).
--
-- 1. The seal takes post-quantum keys only (formats 46hz-origin-v3,
--    46hz-copy-v2, 46hz-text-v2), and the offline unsealer opens nothing
--    older. A schema-16 server could seal only to classical keys, so every
--    SEALED origin record and every sealed copy stored before this migration
--    is pre-reset. Those that no active preservation request covers are
--    deleted here (the predicates of `ORIGIN_HELD` and `SEALED_ITEM_HELD` in
--    `hz_storage::sql::disclosure`); held ones stay until their request ends.
--    NO_KEY, NO_ADDRESS and FAILED records hold nothing sealed and stay.
--    `hz-server migrate --dry-run` shows these counts before anything is
--    changed.
-- 2. The monthly disc is gone: the register's CHECK no longer lists the
--    hand-written kinds MANIFEST and DISC_SHREDDED. Adding the narrowed
--    constraint checks every stored entry (and fires no row trigger), so a
--    stored entry of a retired kind fails it and the whole migration rolls
--    back. The append-only triggers are untouched.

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

ALTER TABLE disclosure_register DROP CONSTRAINT ck_disclosure_register_kind;
ALTER TABLE disclosure_register ADD CONSTRAINT ck_disclosure_register_kind CHECK (kind IN ('PRESERVATION',
    'PRESERVATION_EXTENDED', 'PRESERVATION_RELEASED', 'PRESERVATION_EXPIRED', 'PROVISION', 'RECEIPT',
    'NOTICE_UPDATED'));
