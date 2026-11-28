-- 46Hz schema v12 — the purge daemon's kept time (embedded SQLite engine).
-- The origin purge daemon deletes origin records, sealed copies, idle device
-- sessions and staff access logs, and ends preservation requests, by a time it
-- keeps against the monotonic clock (hz_scheduler::kept_time), so a wall clock
-- that jumps ahead never makes it delete or end anything early. Kept here, that
-- time survives a restart: the next start allows the wall clock at most a few
-- days past it, instead of believing whatever the clock says (rows written
-- after a jump carry the jumped time, so they prove nothing). One row; the
-- time is in milliseconds, like every timestamp of this schema.

CREATE TABLE scheduler_clock (
    id INTEGER NOT NULL PRIMARY KEY CONSTRAINT ck_scheduler_clock_id CHECK (id = 1),
    kept_at INTEGER NOT NULL
) STRICT;