//! # hz-scheduler
//!
//! The Tokio background daemons of the 46Hz server (blueprint §3.3.3):
//!
//! | daemon | default cadence | work |
//! |---|---|---|
//! | `schumann_dispatch_worker` | 15 s | hands out matured Schumann-buffered letters and replies exactly once and publishes `letter.available` / `reply.delivered` |
//! | `lease_expiry_worker` | 30 s | `OFFERED` reply leases older than the live `leaseDurationMinutes` → `EXPIRED` + `lease.updated` |
//! | `origin_purge_worker` | 1 h | deletes `ORDINARY` origin records older than the live `originRetentionMonths` (calendar months; `TROUBLING` records stay), then idle device sessions, letters never sent within the live `draftRetentionDays`, the letters of mailboxes without a session for the live `expiredMailboxLetterDays` (troubling or held letters only with their sealed copy), mailboxes left empty and without a session for the live `mailboxRetentionMonths`, the review history older than the live `moderationLogRetentionMonths` (what is still needed stays), expired staff revocations, and the wrong codes and known browsers of the staff sign-in older than the live `staffCodeBanDays` |
//!
//! Guarantees:
//! - daemons never read the wall clock directly ([`Clock`]; [`ManualClock`] in tests);
//! - the origin purge daemon deletes and expires by a time it keeps honest
//!   against the monotonic clock and the database ([`kept_time`]), so a wall
//!   clock that jumps forward never makes it delete or end anything early;
//! - every tick re-reads the live settings, so an admin change applies at the next tick;
//! - the first tick runs immediately (dispatch catch-up after downtime), later
//!   ticks follow `tokio::time::interval` with [`MissedTickBehavior::Delay`](tokio::time::MissedTickBehavior::Delay);
//! - storage errors and panics are logged (counts only, never letter text or
//!   ids) and never stop a loop; the letters and replies dispatch stages fail
//!   and panic independently, so one can never starve the other;
//! - peer visibility of a matured letter is decided from the risk level read in
//!   the same transaction that marks it dispatched (no separate read that could
//!   fail or race with moderation);
//! - on shutdown a dispatch run stops after the batch in flight has been
//!   committed and published, so rows marked as dispatched always have their
//!   event published; lease expiry finishes its single transaction and an
//!   origin purge in flight is abandoned (idempotent, publishes nothing).
//!
//! ```no_run
//! # async fn demo(storage: hz_storage::DynStorage, settings: hz_core::settings::SharedSettings) {
//! use hz_core::events::EventBus;
//! use hz_scheduler::Scheduler;
//!
//! let (stop, shutdown) = tokio::sync::watch::channel(false);
//! let handles = Scheduler::new(storage, settings, EventBus::default()).spawn(shutdown);
//! // ... serve ...
//! stop.send(true).ok();
//! handles.join().await.ok();
//! # }
//! ```

mod clock;
pub mod kept_time;
mod scheduler;

pub use clock::{Clock, ManualClock, SystemClock};
pub use scheduler::{
    DEFAULT_DISPATCH_BATCH, DISPATCH_DAEMON, DispatchCounts, LEASE_EXPIRY_DAEMON,
    MAX_DISPATCH_BATCH, ORIGIN_PURGE_DAEMON, Scheduler, SchedulerHandles, SchedulerIntervals,
};
