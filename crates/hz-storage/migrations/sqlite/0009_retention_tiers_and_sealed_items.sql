-- Build B (P7 & P8): troubling retention index and sealed copies of deleted
-- troubling letters.

CREATE INDEX origin_records_tier_troubling_since_idx
    ON origin_records (tier, troubling_since);

-- Sealed backup copy of a deleted troubling letter's body and attached reply
-- report reasons (46hz-copy-v1 OpenPGP payload). Rows are inserted ONLY when
-- sealing with configured recipient keys actually succeeded; plaintext is never
-- stored here. No foreign keys to letters/users so rows survive cascade deletion
-- until P7 troubling retention expiry.
CREATE TABLE sealed_items (
    id TEXT PRIMARY KEY,
    target_type TEXT NOT NULL,
    letter_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    troubling_since INTEGER NOT NULL,
    troubling_reason TEXT NOT NULL,
    sealed TEXT NOT NULL,
    seal_signer TEXT,
    seal_recipients TEXT,
    content_sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CONSTRAINT ck_sealed_items_target_type CHECK (target_type IN ('LETTER'))
) STRICT;

CREATE INDEX sealed_items_troubling_since_idx
    ON sealed_items (troubling_since);

CREATE INDEX sealed_items_letter_idx
    ON sealed_items (letter_id, created_at);
