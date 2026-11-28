//! Time source for the daemons. Production uses [`SystemClock`]; tests drive
//! a [`ManualClock`] so lease windows and delivery delays are deterministic.

use std::sync::{Mutex, OnceLock};

use chrono::{DateTime, Duration, Utc};

/// "Now" as seen by the daemons. Only the scheduler's notion of business time
/// comes from here; tick cadence is driven by `tokio::time`.
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> DateTime<Utc>;

    /// Time elapsed on a clock that never jumps (a monotonic reading from an
    /// arbitrary start). The origin purge daemon checks [`Self::now`] against
    /// it, so a wall clock that jumps never makes it delete early. The default
    /// is the process's monotonic clock.
    fn monotonic(&self) -> std::time::Duration {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed()
    }
}

/// The wall clock (UTC).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// A clock that only moves when told to.
#[derive(Debug)]
pub struct ManualClock {
    /// The wall time and the monotonic reading.
    now: Mutex<(DateTime<Utc>, std::time::Duration)>,
}

impl ManualClock {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self {
            now: Mutex::new((start, std::time::Duration::ZERO)),
        }
    }

    /// The wall clock jumps to `at` (backwards jumps are allowed); the
    /// monotonic reading does not move, as on a real computer.
    pub fn set(&self, at: DateTime<Utc>) {
        self.guard().0 = at;
    }

    /// Time passes: moves the wall clock and the monotonic reading forward by
    /// `by`. A negative `by` moves the wall clock back (a jump) and leaves the
    /// monotonic reading alone.
    pub fn advance(&self, by: Duration) {
        let mut now = self.guard();
        now.0 += by;
        if let Ok(passed) = by.to_std() {
            now.1 += passed;
        }
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, (DateTime<Utc>, std::time::Duration)> {
        // A poisoned lock still holds a valid instant.
        self.now
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        self.guard().0
    }

    fn monotonic(&self) -> std::time::Duration {
        self.guard().1
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::TimeZone;

    use super::*;

    fn start() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 5, 9, 0, 0).single().unwrap()
    }

    #[test]
    fn manual_clock_moves_only_when_told() {
        let clock = ManualClock::new(start());
        assert_eq!(clock.now(), start());
        assert_eq!(clock.now(), start());
        clock.advance(Duration::seconds(61));
        assert_eq!(clock.now(), start() + Duration::seconds(61));
        clock.advance(Duration::seconds(-1));
        assert_eq!(clock.now(), start() + Duration::seconds(60));
        clock.set(start() - Duration::days(1));
        assert_eq!(clock.now(), start() - Duration::days(1));
    }

    #[test]
    fn manual_clock_jumps_leave_the_monotonic_reading_alone() {
        let clock = ManualClock::new(start());
        clock.advance(Duration::minutes(5));
        assert_eq!(clock.monotonic(), std::time::Duration::from_secs(300));
        clock.set(start() + Duration::days(400));
        clock.advance(Duration::seconds(-30));
        assert_eq!(clock.monotonic(), std::time::Duration::from_secs(300));
        clock.advance(Duration::seconds(1));
        assert_eq!(clock.monotonic(), std::time::Duration::from_secs(301));
    }

    #[test]
    fn system_clock_monotonic_reading_never_goes_back() {
        let first = SystemClock.monotonic();
        let second = SystemClock.monotonic();
        assert!(second >= first);
    }

    #[test]
    fn manual_clock_is_shareable_as_dyn_clock() {
        let manual = Arc::new(ManualClock::new(start()));
        let dyn_clock: Arc<dyn Clock> = manual.clone();
        manual.advance(Duration::minutes(15));
        assert_eq!(dyn_clock.now(), start() + Duration::minutes(15));
    }

    #[test]
    fn system_clock_tracks_wall_time() {
        let before = Utc::now();
        let now = SystemClock.now();
        assert!(now >= before);
        assert!(now - before < Duration::seconds(5));
    }
}
