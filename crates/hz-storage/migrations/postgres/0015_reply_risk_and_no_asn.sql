-- 46Hz schema v15 — replies are screened; no ASN is kept (PostgreSQL engine).
-- `replies.risk_level`: the risk the automatic screen gave a reply when it was
-- submitted (the offline lexicon and, when an AI provider is configured, its
-- classification; SENSITIVE when none is). NULL marks a reply submitted before
-- replies were screened. A HIGH reply waits for a moderator, who approves it
-- only with a lower risk; a BLOCKED reply is stored REJECTED.
-- `origin_records.asn` / `asn_name`: the network (autonomous system) of a
-- submission is no longer recorded in clear or shown to staff or to the person;
-- only the live /diagnosis self-echo looks it up, and stores nothing. Existing
-- values are emptied before the drop: PostgreSQL's DROP COLUMN only hides a
-- column, so the old values would stay inside every live row. (The dead row
-- versions are reclaimed by VACUUM; run VACUUM FULL origin_records once after
-- upgrading a deployment that had real traffic.)

ALTER TABLE replies ADD COLUMN risk_level TEXT;
ALTER TABLE replies
    ADD CONSTRAINT ck_replies_risk_level
    CHECK (risk_level IS NULL OR risk_level IN ('NORMAL', 'SENSITIVE', 'HIGH', 'BLOCKED'));

UPDATE origin_records SET asn = NULL, asn_name = NULL
WHERE asn IS NOT NULL OR asn_name IS NOT NULL;
ALTER TABLE origin_records DROP COLUMN asn;
ALTER TABLE origin_records DROP COLUMN asn_name;
