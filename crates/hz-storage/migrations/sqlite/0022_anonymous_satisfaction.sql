-- 46Hz schema v22 — anonymous satisfaction KPI buckets and duplicate-vote receipts (embedded SQLite engine).
-- `anonymous_satisfaction_buckets` stores only UTC day buckets (YYYY-MM-DD), 1..5 score, and aggregate count,
-- with zero user, letter, reply, or free-text columns so satisfaction scores can never be joined back to a person.
-- `satisfaction_receipts` stores only `reply_id` (no score, no timestamp, no user_id) to enforce one rating per
-- delivered reply and cascade away when the reply or parent letter is deleted.

CREATE TABLE anonymous_satisfaction_buckets (
    bucket_date TEXT NOT NULL,
    score INTEGER NOT NULL,
    response_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (bucket_date, score),
    CONSTRAINT ck_anonymous_satisfaction_score CHECK (score BETWEEN 1 AND 5),
    CONSTRAINT ck_anonymous_satisfaction_count CHECK (response_count >= 0)
) STRICT;

CREATE TABLE satisfaction_receipts (
    reply_id TEXT NOT NULL PRIMARY KEY REFERENCES replies (id) ON DELETE CASCADE ON UPDATE CASCADE
) STRICT;
