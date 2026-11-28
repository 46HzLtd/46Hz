-- 46Hz schema v15 — replies are screened; no ASN is kept (embedded SQLite engine).
-- `replies.risk_level`: the risk the automatic screen gave a reply when it was
-- submitted (the offline lexicon and, when an AI provider is configured, its
-- classification; SENSITIVE when none is). NULL marks a reply submitted before
-- replies were screened. A HIGH reply waits for a moderator, who approves it
-- only with a lower risk; a BLOCKED reply is stored REJECTED. The column is
-- added in place: `replies` is never rebuilt, because dropping it inside the
-- migration transaction (foreign keys stay on) would delete every feedback row.
-- `origin_records.asn` / `asn_name`: the network (autonomous system) of a
-- submission is no longer recorded in clear or shown to staff or to the person;
-- only the live /diagnosis self-echo looks it up, and stores nothing. Existing
-- values are emptied, then both columns are dropped (they are in no index,
-- CHECK or foreign key). SQLite rewrites the rows and `secure_delete` zeroes
-- the freed pages.

ALTER TABLE replies ADD COLUMN risk_level TEXT
    CONSTRAINT ck_replies_risk_level CHECK (risk_level IS NULL OR risk_level IN ('NORMAL', 'SENSITIVE', 'HIGH', 'BLOCKED'));

UPDATE origin_records SET asn = NULL, asn_name = NULL;
ALTER TABLE origin_records DROP COLUMN asn;
ALTER TABLE origin_records DROP COLUMN asn_name;
