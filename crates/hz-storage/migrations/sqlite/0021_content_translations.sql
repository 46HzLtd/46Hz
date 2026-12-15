-- 46Hz schema v21 — cached AI translations for masked letters and replies (embedded SQLite engine).
-- Every cached translation is keyed by (target_type, target_id, target_locale) and stores the
-- SHA-256 digest of the masked source text (`source_hash`) so edits invalidate stale rows cleanly.
-- Only masked (`mask_state = 'FULL'`) text is ever translated or cached; letter deletions and
-- draft cancellations remove both letter and child-reply translation rows in the same transaction.

CREATE TABLE content_translations (
    id TEXT NOT NULL PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    target_locale TEXT NOT NULL,
    source_locale TEXT,
    source_hash TEXT NOT NULL,
    translated_text TEXT NOT NULL,
    model TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CONSTRAINT uq_content_translations_target_locale UNIQUE (target_type, target_id, target_locale),
    CONSTRAINT ck_content_translations_target_type CHECK (target_type IN ('LETTER', 'REPLY')),
    CONSTRAINT ck_content_translations_target_locale CHECK (target_locale IN ('ko_KR', 'en_US', 'zh_CN'))
) STRICT;

CREATE INDEX idx_content_translations_target ON content_translations (target_type, target_id);
