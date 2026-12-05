-- 46Hz schema v18 — sealed original raw text (46hz-raw-v1) and pending-masking columns (PostgreSQL engine).
-- Every submitted letter, reply and passage comment seals its unmasked original
-- text (`46hz-raw-v1`) to the representative's pure post-quantum key(s) at
-- receipt time, while the readable columns (`raw_text`, `processed_text`,
-- `coached_text`, `content`) store only the masked text.
-- `letters.edit_sealed` holds the `46hz-raw-v1` seal of the edited text when an
-- author edits a draft at confirmation.
-- `mask_state` (`FULL` or `PENDING`) and `pending_text` prepare the encrypted
-- pending-masking queue for when the local PII model is temporarily offline.
-- `sealed_items.raw_sealed` preserves a deleted troubling or held letter's
-- receipt-time `46hz-raw-v1` seal verbatim so disclosure bundles (`46hz-bundle-v2`)
-- carry it without re-sealing.

ALTER TABLE letters ADD COLUMN raw_sealed TEXT;
ALTER TABLE letters ADD COLUMN raw_seal_state TEXT NOT NULL DEFAULT 'NO_KEY';
ALTER TABLE letters ADD CONSTRAINT ck_letters_raw_seal_state CHECK (raw_seal_state IN ('SEALED', 'NO_KEY', 'FAILED'));
ALTER TABLE letters ADD COLUMN raw_seal_signer TEXT;
ALTER TABLE letters ADD COLUMN raw_seal_recipients TEXT;
ALTER TABLE letters ADD COLUMN edit_sealed TEXT;
ALTER TABLE letters ADD COLUMN mask_state TEXT NOT NULL DEFAULT 'FULL';
ALTER TABLE letters ADD CONSTRAINT ck_letters_mask_state CHECK (mask_state IN ('FULL', 'PENDING'));
ALTER TABLE letters ADD COLUMN pending_text TEXT;
CREATE INDEX letters_mask_state_pending_idx ON letters (created_at) WHERE mask_state = 'PENDING';

ALTER TABLE replies ADD COLUMN raw_sealed TEXT;
ALTER TABLE replies ADD COLUMN raw_seal_state TEXT NOT NULL DEFAULT 'NO_KEY';
ALTER TABLE replies ADD CONSTRAINT ck_replies_raw_seal_state CHECK (raw_seal_state IN ('SEALED', 'NO_KEY', 'FAILED'));
ALTER TABLE replies ADD COLUMN raw_seal_signer TEXT;
ALTER TABLE replies ADD COLUMN raw_seal_recipients TEXT;
ALTER TABLE replies ADD COLUMN mask_state TEXT NOT NULL DEFAULT 'FULL';
ALTER TABLE replies ADD CONSTRAINT ck_replies_mask_state CHECK (mask_state IN ('FULL', 'PENDING'));
ALTER TABLE replies ADD COLUMN pending_text TEXT;
CREATE INDEX replies_mask_state_pending_idx ON replies (created_at) WHERE mask_state = 'PENDING';

ALTER TABLE letter_comments ADD COLUMN raw_sealed TEXT;
ALTER TABLE letter_comments ADD COLUMN raw_seal_state TEXT NOT NULL DEFAULT 'NO_KEY';
ALTER TABLE letter_comments ADD CONSTRAINT ck_letter_comments_raw_seal_state CHECK (raw_seal_state IN ('SEALED', 'NO_KEY', 'FAILED'));
ALTER TABLE letter_comments ADD COLUMN raw_seal_signer TEXT;
ALTER TABLE letter_comments ADD COLUMN raw_seal_recipients TEXT;
ALTER TABLE letter_comments ADD COLUMN mask_state TEXT NOT NULL DEFAULT 'FULL';
ALTER TABLE letter_comments ADD CONSTRAINT ck_letter_comments_mask_state CHECK (mask_state IN ('FULL', 'PENDING'));
ALTER TABLE letter_comments ADD COLUMN pending_text TEXT;
CREATE INDEX letter_comments_mask_state_pending_idx ON letter_comments (created_at) WHERE mask_state = 'PENDING';

ALTER TABLE sealed_items ADD COLUMN raw_sealed TEXT;
