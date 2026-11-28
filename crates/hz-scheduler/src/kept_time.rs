//! The time the origin purge daemon deletes and expires by.
//!
//! Everything daemon 3 does is irreversible: it deletes origin records,
//! sealed copies, idle device sessions, staff access logs and staff token
//! revocations, and it ends preservation requests with an append-only
//! register entry. A wall clock that jumps forward (a bad NTP peer, Windows
//! Secure Time Seeding, a mistyped date) would make all of that happen at
//! once, months early. So the daemon keeps its own time:
//!
//! - while the server runs, the kept time never runs ahead of the monotonic
//!   clock by more than [`JUMP_TOLERANCE`] between two passes, and never ahead
//!   of the wall clock. A forward jump is not followed (the kept time goes on
//!   from where it was); a backward jump is followed (an earlier time only
//!   ever deletes less), and a clock put right again by the next pass is
//!   followed back;
//! - the kept time is stored in the database at every pass
//!   (`scheduler_clock`). At start the wall clock is believed only up to
//!   [`START_GAP`] past it, so neither a clock that jumped while the server
//!   was down nor a restart after a jump moves the kept time far ahead (rows
//!   written after a jump carry the jumped time, so they prove nothing). On a
//!   database without a stored time (the first start after an upgrade) the
//!   newest activity in the database stands in for it.
//!
//! When the kept time is behind a wall clock that was right after all (a
//! slow clock corrected, a server that was really down for weeks), records
//! are only kept a little longer: each start catches up by at most
//! [`START_GAP`]. The daemon logs a warning at every pass while it does not
//! follow the wall clock. Not covered: a time source that creeps ahead by
//! less than [`JUMP_TOLERANCE`] at every pass is followed.

use chrono::{DateTime, Utc};

/// How far the wall clock may move ahead of the monotonic clock between two
/// passes (an hour apart) and still be followed. NTP steps are far smaller.
pub const JUMP_TOLERANCE: chrono::Duration = chrono::Duration::minutes(15);

/// At start: how far past the stored kept time (or, without one, the newest
/// activity in the database) the wall clock is believed. A server down for
/// longer catches up by this much at each start.
pub const START_GAP: chrono::Duration = chrono::Duration::days(7);

/// What the kept time made of the wall clock at one pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// The wall clock is believed: the kept time is the wall time.
    Steady,
    /// The wall clock jumped ahead of the monotonic clock while running, and
    /// is this much ahead of the kept time; it is not followed.
    Ahead(chrono::Duration),
    /// The wall clock has been this much ahead of the kept time since the
    /// start, which believed it only up to [`START_GAP`] past the stored time
    /// (or the newest activity).
    HeldBack(chrono::Duration),
    /// The wall clock went back by this much since the last pass; it is
    /// followed.
    WentBack(chrono::Duration),
}

/// A time and the monotonic reading it was taken at.
type Anchor = (std::time::Duration, DateTime<Utc>);

/// The kept time between passes.
#[derive(Debug, Default)]
pub struct KeptTime {
    /// The kept time of the last pass.
    last: Option<Anchor>,
    /// The last wall time that was believed; `None` after a start that only
    /// had an upper bound (see [`Self::start`]).
    trusted: Option<Anchor>,
}

fn expected(anchor: Anchor, monotonic: std::time::Duration) -> DateTime<Utc> {
    let elapsed = chrono::Duration::from_std(monotonic.saturating_sub(anchor.0))
        .unwrap_or(chrono::Duration::MAX);
    anchor.1.checked_add_signed(elapsed).unwrap_or(anchor.1)
}

impl KeptTime {
    /// Whether the kept time has started.
    pub fn started(&self) -> bool {
        self.last.is_some()
    }

    /// The kept time of the last pass (or the start).
    pub fn last_kept(&self) -> Option<DateTime<Utc>> {
        self.last.map(|(_, kept)| kept)
    }

    /// The first pass: the wall time, unless it is more than [`START_GAP`]
    /// past `stored` (the kept time of the last pass on this database) or,
    /// without one, past `newest_activity` (the database's newest timestamp).
    pub fn start(
        &mut self,
        wall: DateTime<Utc>,
        monotonic: std::time::Duration,
        stored: Option<DateTime<Utc>>,
        newest_activity: Option<DateTime<Utc>>,
    ) -> (DateTime<Utc>, Reading) {
        match stored.or(newest_activity).map(|at| at + START_GAP) {
            Some(bound) if wall > bound => {
                self.last = Some((monotonic, bound));
                self.trusted = None;
                (bound, Reading::HeldBack(wall - bound))
            }
            _ => {
                self.last = Some((monotonic, wall));
                self.trusted = self.last;
                (wall, Reading::Steady)
            }
        }
    }

    /// A later pass (before [`Self::start`], the same as a start without
    /// database evidence).
    pub fn next(
        &mut self,
        wall: DateTime<Utc>,
        monotonic: std::time::Duration,
    ) -> (DateTime<Utc>, Reading) {
        let Some(last) = self.last else {
            return self.start(wall, monotonic, None, None);
        };
        let near = |at: DateTime<Utc>| (wall - at).abs() <= JUMP_TOLERANCE;
        let from_last = expected(last, monotonic);
        let (kept, reading) = if self.trusted.is_some_and(|t| near(expected(t, monotonic))) {
            (wall, Reading::Steady)
        } else if wall > from_last + JUMP_TOLERANCE {
            self.last = Some((monotonic, from_last));
            let reading = if self.trusted.is_some() {
                Reading::Ahead(wall - from_last)
            } else {
                Reading::HeldBack(wall - from_last)
            };
            return (from_last, reading);
        } else if wall < from_last - JUMP_TOLERANCE {
            // Followed, but the time believed before is kept for one pass, so
            // a clock put right by then is followed back up.
            self.last = Some((monotonic, wall));
            return (wall, Reading::WentBack(from_last - wall));
        } else {
            // Consistent with the last pass: believed from now on.
            (wall, Reading::Steady)
        };
        self.last = Some((monotonic, kept));
        self.trusted = self.last;
        (kept, reading)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};

    use super::*;

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).single().unwrap()
    }

    fn hours(n: u64) -> std::time::Duration {
        std::time::Duration::from_secs(n * 3600)
    }

    #[test]
    fn a_steady_clock_is_followed_with_small_corrections() {
        let mut kept = KeptTime::default();
        assert!(!kept.started());
        assert_eq!(
            kept.start(t0(), hours(0), Some(t0() - Duration::hours(1)), None),
            (t0(), Reading::Steady)
        );
        assert!(kept.started());
        let wall = t0() + Duration::hours(1) + Duration::minutes(10);
        assert_eq!(kept.next(wall, hours(1)), (wall, Reading::Steady));
        // Ten minutes back from where the last pass left it.
        let wall = t0() + Duration::hours(2);
        assert_eq!(kept.next(wall, hours(2)), (wall, Reading::Steady));
    }

    #[test]
    fn a_forward_jump_while_running_is_not_followed() {
        let mut kept = KeptTime::default();
        kept.start(t0(), hours(0), None, None);
        let jumped = t0() + Duration::days(400);
        let (at, reading) = kept.next(jumped, hours(1));
        assert_eq!(at, t0() + Duration::hours(1));
        assert_eq!(reading, Reading::Ahead(jumped - at));
        // It goes on from where it was while the clock is wrong.
        let (at, reading) = kept.next(jumped + Duration::hours(1), hours(2));
        assert_eq!(at, t0() + Duration::hours(2));
        assert_eq!(
            reading,
            Reading::Ahead(Duration::days(400) - Duration::hours(1))
        );
        // The clock is put right: followed again.
        let fixed = t0() + Duration::hours(3);
        assert_eq!(kept.next(fixed, hours(3)), (fixed, Reading::Steady));
    }

    #[test]
    fn a_backward_jump_is_followed_and_so_is_its_correction() {
        let back = Utc.with_ymd_and_hms(2000, 1, 1, 0, 0, 0).single().unwrap();
        let mut kept = KeptTime::default();
        kept.start(t0(), hours(0), None, None);
        let (at, reading) = kept.next(back, hours(1));
        assert_eq!(at, back);
        assert_eq!(reading, Reading::WentBack(t0() + Duration::hours(1) - back));
        // Put right by the next pass: followed back up.
        let fixed = t0() + Duration::hours(2);
        assert_eq!(kept.next(fixed, hours(2)), (fixed, Reading::Steady));

        // A clock that stays back is believed after one pass; a later jump
        // forward is then not followed.
        let mut kept = KeptTime::default();
        kept.start(t0(), hours(0), None, None);
        kept.next(back, hours(1));
        let still_back = back + Duration::hours(1);
        assert_eq!(
            kept.next(still_back, hours(2)),
            (still_back, Reading::Steady)
        );
        let (at, reading) = kept.next(t0() + Duration::hours(3), hours(3));
        assert_eq!(at, back + Duration::hours(2));
        assert!(matches!(reading, Reading::Ahead(_)));
    }

    #[test]
    fn a_start_believes_the_clock_only_a_few_days_past_the_stored_time() {
        let stored = t0();
        // The stored time wins over newer activity (written by a jumped clock).
        let mut kept = KeptTime::default();
        let wall = t0() + Duration::days(400);
        let (at, reading) = kept.start(wall, hours(0), Some(stored), Some(wall));
        assert_eq!(at, stored + START_GAP);
        assert_eq!(reading, Reading::HeldBack(wall - at));
        let (at, reading) = kept.next(wall + Duration::hours(1), hours(1));
        assert_eq!(at, stored + START_GAP + Duration::hours(1));
        assert_eq!(reading, Reading::HeldBack(wall - stored - START_GAP));
        // NTP puts it right (back below the bound): believed from then on.
        let right = stored + Duration::days(2);
        let (at, reading) = kept.next(right, hours(2));
        assert_eq!(at, right);
        assert!(matches!(reading, Reading::WentBack(_)));
        let right = right + Duration::hours(1);
        assert_eq!(kept.next(right, hours(3)), (right, Reading::Steady));

        // Without a stored time the newest activity stands in for it.
        let mut kept = KeptTime::default();
        let (at, reading) = kept.start(wall, hours(0), None, Some(t0()));
        assert_eq!(at, t0() + START_GAP);
        assert!(matches!(reading, Reading::HeldBack(_)));

        // A gap shorter than START_GAP, or an empty database, is fine.
        let mut kept = KeptTime::default();
        let wall = t0() + Duration::days(6);
        assert_eq!(
            kept.start(wall, hours(0), Some(stored), None),
            (wall, Reading::Steady)
        );
        let mut kept = KeptTime::default();
        assert_eq!(
            kept.start(wall, hours(0), None, None),
            (wall, Reading::Steady)
        );
    }

    #[test]
    fn a_pass_before_the_start_starts_without_evidence() {
        let mut kept = KeptTime::default();
        assert_eq!(kept.next(t0(), hours(5)), (t0(), Reading::Steady));
        assert!(kept.started());
    }
}
