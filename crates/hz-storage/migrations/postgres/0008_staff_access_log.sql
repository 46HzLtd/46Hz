-- P6: Staff access log (24–60 month retention, append-only) and append-only review marks.

CREATE TABLE staff_access_log (
    id             TEXT   NOT NULL PRIMARY KEY,
    seq            BIGINT GENERATED ALWAYS AS IDENTITY NOT NULL,
    staff_id       TEXT   NOT NULL,
    login_id       TEXT   NOT NULL,
    accessed_at    BIGINT NOT NULL,
    client_ip      TEXT   NOT NULL,
    task           TEXT   NOT NULL,
    target_kind    TEXT,
    target_id      TEXT,
    target_user_id TEXT,
    outcome        TEXT   NOT NULL CONSTRAINT ck_staff_access_log_outcome CHECK (outcome IN ('ALLOWED', 'DENIED', 'NOT_FOUND', 'REJECTED', 'ERROR'))
);

CREATE INDEX staff_access_log_accessed_at_idx
    ON staff_access_log (accessed_at);
CREATE INDEX staff_access_log_staff_id_accessed_at_idx
    ON staff_access_log (staff_id, accessed_at);

CREATE TABLE staff_access_log_reviews (
    id          TEXT   NOT NULL PRIMARY KEY,
    seq         BIGINT GENERATED ALWAYS AS IDENTITY NOT NULL,
    staff_id    TEXT   NOT NULL,
    login_id    TEXT   NOT NULL,
    reviewed_at BIGINT NOT NULL,
    note        TEXT
);

CREATE INDEX staff_access_log_reviews_reviewed_at_idx
    ON staff_access_log_reviews (reviewed_at);
