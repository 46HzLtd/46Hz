-- 46Hz canonical schema v1 — embedded SQLite (WAL) engine.
-- Timestamps are epoch milliseconds (UTC). String arrays and IP traces are JSON
-- text. Enums are TEXT wire values guarded by named CHECK constraints that
-- `verify_data_contract` compares with the hz-core enum lists.

CREATE TABLE users (
    id TEXT NOT NULL PRIMARY KEY,
    anonymous_handle TEXT NOT NULL,
    migration_code_hash TEXT,
    session_token_hash TEXT,
    language TEXT NOT NULL,
    theme_preference TEXT NOT NULL DEFAULT 'system',
    age_range TEXT NOT NULL,
    preferred_reply_type TEXT NOT NULL,
    trust_score INTEGER NOT NULL DEFAULT 50,
    suspended_at INTEGER,
    created_at INTEGER NOT NULL,
    recent_ips TEXT NOT NULL DEFAULT '[]',
    CONSTRAINT users_anonymous_handle_key UNIQUE (anonymous_handle),
    CONSTRAINT users_migration_code_hash_key UNIQUE (migration_code_hash),
    CONSTRAINT users_session_token_hash_key UNIQUE (session_token_hash),
    CONSTRAINT ck_users_age_range CHECK (age_range IN ('UNDER_18', 'ADULT')),
    CONSTRAINT ck_users_preferred_reply_type CHECK (preferred_reply_type IN ('COMFORT', 'ADVICE', 'SIMILAR_EXPERIENCES', 'JUST_BEING_HEARD')),
    CONSTRAINT ck_users_trust_score CHECK (trust_score BETWEEN 0 AND 100)
) STRICT;

CREATE TABLE letters (
    id TEXT NOT NULL PRIMARY KEY,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    raw_text TEXT NOT NULL,
    processed_text TEXT NOT NULL,
    emotion_tags TEXT NOT NULL DEFAULT '[]',
    situation_tags TEXT NOT NULL DEFAULT '[]',
    desired_reply_type TEXT NOT NULL,
    risk_level TEXT NOT NULL,
    language TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'DRAFT',
    max_replies INTEGER NOT NULL DEFAULT 7,
    available_at INTEGER NOT NULL,
    dispatched_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CONSTRAINT ck_letters_desired_reply_type CHECK (desired_reply_type IN ('COMFORT', 'ADVICE', 'SIMILAR_EXPERIENCES', 'JUST_BEING_HEARD')),
    CONSTRAINT ck_letters_risk_level CHECK (risk_level IN ('NORMAL', 'SENSITIVE', 'HIGH', 'BLOCKED')),
    CONSTRAINT ck_letters_status CHECK (status IN ('DRAFT', 'PENDING', 'APPROVED', 'REJECTED', 'ROUTED_TO_SUPPORT')),
    CONSTRAINT ck_letters_max_replies CHECK (max_replies >= 1)
) STRICT;

CREATE INDEX letters_status_risk_available_max_created_idx ON letters (status, risk_level, available_at, max_replies, created_at);
CREATE INDEX letters_author_id_created_at_idx ON letters (author_id, created_at);
CREATE INDEX letters_created_at_idx ON letters (created_at);
CREATE INDEX letters_dispatch_due_idx ON letters (available_at) WHERE status = 'APPROVED' AND dispatched_at IS NULL;

CREATE TABLE replies (
    id TEXT NOT NULL PRIMARY KEY,
    letter_id TEXT NOT NULL REFERENCES letters (id) ON DELETE CASCADE ON UPDATE CASCADE,
    responder_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    raw_text TEXT NOT NULL,
    coached_text TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'PENDING',
    delivered_at INTEGER,
    dispatched_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CONSTRAINT replies_letter_id_responder_id_key UNIQUE (letter_id, responder_id),
    CONSTRAINT ck_replies_status CHECK (status IN ('PENDING', 'APPROVED', 'REJECTED'))
) STRICT;

CREATE INDEX replies_letter_id_status_delivered_at_idx ON replies (letter_id, status, delivered_at);
CREATE INDEX replies_responder_id_created_at_idx ON replies (responder_id, created_at);
CREATE INDEX replies_status_created_at_idx ON replies (status, created_at);
CREATE INDEX replies_dispatch_due_idx ON replies (delivered_at) WHERE status = 'APPROVED' AND dispatched_at IS NULL;

CREATE TABLE matches (
    id TEXT NOT NULL PRIMARY KEY,
    letter_id TEXT NOT NULL REFERENCES letters (id) ON DELETE CASCADE ON UPDATE CASCADE,
    responder_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    status TEXT NOT NULL DEFAULT 'OFFERED',
    match_reason TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CONSTRAINT matches_letter_id_responder_id_key UNIQUE (letter_id, responder_id),
    CONSTRAINT ck_matches_status CHECK (status IN ('OFFERED', 'RESPONDED', 'SKIPPED', 'EXPIRED'))
) STRICT;

CREATE INDEX matches_letter_id_status_created_at_idx ON matches (letter_id, status, created_at);
CREATE INDEX matches_responder_id_status_idx ON matches (responder_id, status);
CREATE INDEX matches_status_created_at_idx ON matches (status, created_at);

CREATE TABLE feedback (
    id TEXT NOT NULL PRIMARY KEY,
    reply_id TEXT NOT NULL REFERENCES replies (id) ON DELETE CASCADE ON UPDATE CASCADE,
    from_user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    felt_understood INTEGER NOT NULL DEFAULT 0,
    helpful INTEGER NOT NULL DEFAULT 0,
    too_judgmental INTEGER NOT NULL DEFAULT 0,
    too_much_advice INTEGER NOT NULL DEFAULT 0,
    report_reason TEXT,
    created_at INTEGER NOT NULL,
    CONSTRAINT feedback_reply_id_from_user_id_key UNIQUE (reply_id, from_user_id),
    CONSTRAINT ck_feedback_flags CHECK (felt_understood IN (0, 1) AND helpful IN (0, 1) AND too_judgmental IN (0, 1) AND too_much_advice IN (0, 1))
) STRICT;

CREATE INDEX feedback_report_reason_idx ON feedback (report_reason);
CREATE INDEX feedback_from_user_id_idx ON feedback (from_user_id);

CREATE TABLE moderation_events (
    id TEXT NOT NULL PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    actor_role TEXT NOT NULL DEFAULT 'SYSTEM',
    action TEXT NOT NULL,
    reason TEXT,
    previous_status TEXT,
    new_status TEXT,
    created_at INTEGER NOT NULL,
    CONSTRAINT ck_moderation_events_target_type CHECK (target_type IN ('LETTER', 'REPLY', 'USER', 'SUPPORT_RESOURCE', 'SYSTEM_SETTINGS')),
    CONSTRAINT ck_moderation_events_actor_role CHECK (actor_role IN ('ADMIN', 'MODERATOR', 'SYSTEM'))
) STRICT;

CREATE INDEX moderation_events_target_type_target_id_created_at_idx ON moderation_events (target_type, target_id, created_at);
CREATE INDEX moderation_events_created_at_idx ON moderation_events (created_at);

CREATE TABLE support_resources (
    id TEXT NOT NULL PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    region TEXT NOT NULL,
    language TEXT NOT NULL,
    url TEXT,
    phone TEXT,
    active INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CONSTRAINT ck_support_resources_region CHECK (region IN ('KR', 'CN')),
    CONSTRAINT ck_support_resources_active CHECK (active IN (0, 1))
) STRICT;

CREATE INDEX support_resources_active_language_region_idx ON support_resources (active, language, region);

CREATE TABLE letter_comments (
    id TEXT NOT NULL PRIMARY KEY,
    letter_id TEXT NOT NULL REFERENCES letters (id) ON DELETE CASCADE ON UPDATE CASCADE,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE ON UPDATE CASCADE,
    selected_text TEXT NOT NULL DEFAULT '',
    content TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE INDEX letter_comments_letter_id_created_at_idx ON letter_comments (letter_id, created_at);
CREATE INDEX letter_comments_author_id_created_at_idx ON letter_comments (author_id, created_at);

CREATE TABLE system_settings (
    id TEXT NOT NULL PRIMARY KEY,
    "json" TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    CONSTRAINT ck_system_settings_singleton CHECK (id = 'singleton')
) STRICT;
