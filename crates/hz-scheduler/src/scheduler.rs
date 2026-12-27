//! The three daemons and their shared tick loop.

use std::any::Any;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Months, Utc};
use futures::FutureExt;
use hz_core::events::{EventBus, HzEvent, LeaseUpdated, LetterAvailable, ReplyDelivered};
use hz_core::routing::is_peer_matchable;
use hz_core::settings::{SharedSettings, snapshot};
use hz_core::{LetterPool, LetterStatus, MatchStatus};
use hz_storage::{
    DynStorage, ExpiredMailboxDeletion, SealCopyFactory, StorageError, StorageResult,
};
use tokio::sync::watch;
use tokio::task::{JoinError, JoinHandle};
use tokio::time::MissedTickBehavior;
use tracing::Instrument;

use crate::clock::{Clock, SystemClock};
use crate::kept_time::{KeptTime, Reading, START_GAP};

/// Daemon 1: Schumann delayed-delivery dispatch.
pub const DISPATCH_DAEMON: &str = "schumann_dispatch_worker";
/// Daemon 2: reply lease expiry.
pub const LEASE_EXPIRY_DAEMON: &str = "lease_expiry_worker";
/// Daemon 3: origin record purge (with idle sessions and expired staff revocations).
pub const ORIGIN_PURGE_DAEMON: &str = "origin_purge_worker";

/// Rows requested from storage per dispatch batch.
pub const DEFAULT_DISPATCH_BATCH: u32 = 100;
/// Upper bound of a dispatch batch (the storage engine caps batches here too).
pub const MAX_DISPATCH_BATCH: u32 = 1000;
/// Full batches drained per dispatch run before yielding to the next tick.
const MAX_DRAIN_ROUNDS: usize = 100;
/// Letters of expired mailboxes deleted per daemon-3 pass (each in its own
/// transaction); a backlog drains over the next hourly passes.
pub const EXPIRED_MAILBOX_LETTERS_PER_PASS: u32 = 200;
/// Unused mailboxes deleted per daemon-3 pass, each in its own transaction too.
pub const UNUSED_MAILBOXES_PER_PASS: u32 = 200;
/// `tokio::time::interval` rejects a zero period.
const MIN_PERIOD: Duration = Duration::from_millis(1);

/// Tick cadence of each daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchedulerIntervals {
    pub dispatch: Duration,
    pub lease_expiry: Duration,
    pub origin_purge: Duration,
}

impl Default for SchedulerIntervals {
    /// Blueprint §3.3.3: dispatch 15 s, lease expiry 30 s, origin purge hourly.
    fn default() -> Self {
        Self {
            dispatch: Duration::from_secs(15),
            lease_expiry: Duration::from_secs(30),
            origin_purge: Duration::from_secs(60 * 60),
        }
    }
}

/// What one dispatch run handed out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DispatchCounts {
    /// `letter.available` events published.
    pub letters: usize,
    /// `reply.delivered` events published.
    pub replies: usize,
    /// Matured letters marked as dispatched without an event because they are
    /// not peer-visible: APPROVED at a risk other than `NORMAL`, as read in the
    /// same transaction that stamped them. Moderation re-arms such a letter if
    /// its risk returns to `NORMAL`, and a later run announces it then.
    pub letters_withheld: usize,
}

impl DispatchCounts {
    pub fn is_empty(&self) -> bool {
        self.letters == 0 && self.replies == 0 && self.letters_withheld == 0
    }
}

/// Join handles of the spawned daemons.
#[derive(Debug)]
pub struct SchedulerHandles {
    pub dispatch: JoinHandle<()>,
    pub lease_expiry: JoinHandle<()>,
    pub origin_purge: JoinHandle<()>,
}

impl SchedulerHandles {
    /// Waits until every daemon has stopped (after the shutdown signal). All
    /// three are awaited; the first join error, if any, is returned.
    pub async fn join(self) -> Result<(), JoinError> {
        let (dispatch, lease_expiry, origin_purge) =
            tokio::join!(self.dispatch, self.lease_expiry, self.origin_purge);
        dispatch.and(lease_expiry).and(origin_purge)
    }

    /// Hard stop (e.g. after a shutdown grace period ran out).
    pub fn abort(&self) {
        self.dispatch.abort();
        self.lease_expiry.abort();
        self.origin_purge.abort();
    }

    pub fn is_finished(&self) -> bool {
        self.dispatch.is_finished()
            && self.lease_expiry.is_finished()
            && self.origin_purge.is_finished()
    }
}

/// The background daemons over one storage engine, settings handle and event bus.
pub struct Scheduler {
    storage: DynStorage,
    settings: SharedSettings,
    bus: EventBus,
    clock: Arc<dyn Clock>,
    intervals: SchedulerIntervals,
    dispatch_batch: u32,
    /// The time daemon 3 deletes and expires by ([`crate::kept_time`]).
    kept: Mutex<KeptTime>,
    /// Seals the copy of a troubling or held letter that daemon 3 deletes from
    /// an expired mailbox (`None`: such letters are kept until it is set).
    seal_copy: Option<SealCopyFactory>,
}

impl std::fmt::Debug for Scheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scheduler")
            .field("engine", &self.storage.kind())
            .field("intervals", &self.intervals)
            .field("dispatch_batch", &self.dispatch_batch)
            .finish_non_exhaustive()
    }
}

/// The shutdown request as seen from inside a tick: the watch value turned
/// `true`, or its sender is gone (no stop signal can ever arrive then).
#[derive(Debug, Clone)]
struct StopSignal(Option<watch::Receiver<bool>>);

impl StopSignal {
    /// For the `run_*_once` entry points: never requested.
    const NEVER: Self = Self(None);

    fn is_requested(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|rx| *rx.borrow() || rx.has_changed().is_err())
    }

    /// Resolves once shutdown is requested.
    async fn requested(&self) {
        match &self.0 {
            Some(rx) => {
                let mut rx = rx.clone();
                // `Err` means the sender is gone, which also counts as a stop.
                let _ = rx.wait_for(|stop| *stop).await;
            }
            None => std::future::pending().await,
        }
    }
}

/// How one dispatch stage (letters or replies) ended.
enum Stage {
    /// Drained, stopped at the drain cap, or stopped after the batch in
    /// flight because shutdown was requested.
    Done,
    /// Not started: shutdown was requested before it.
    Skipped,
    Failed(StorageError),
    Panicked(Box<dyn Any + Send>),
}

impl Stage {
    /// Runs one stage with its own panic boundary, so a panic in the letters
    /// stage never keeps the replies stage from running (and vice versa).
    async fn run(stage: impl Future<Output = StorageResult<()>>) -> Self {
        match AssertUnwindSafe(stage).catch_unwind().await {
            Ok(Ok(())) => Stage::Done,
            Ok(Err(error)) => Stage::Failed(error),
            Err(panic) => Stage::Panicked(panic),
        }
    }

    fn log(&self, stage: &'static str) {
        match self {
            Stage::Failed(error) => {
                tracing::warn!(daemon = DISPATCH_DAEMON, stage, %error, "dispatch failed; retrying at the next tick")
            }
            Stage::Panicked(_) => {
                tracing::error!(
                    daemon = DISPATCH_DAEMON,
                    stage,
                    "dispatch panicked; retrying at the next tick"
                )
            }
            Stage::Done | Stage::Skipped => {}
        }
    }
}

/// Outcome of one dispatch pass; letters and replies fail (and panic) independently.
struct DispatchPass {
    counts: DispatchCounts,
    letters: Stage,
    replies: Stage,
}

impl DispatchPass {
    /// Re-raises the first panic, else returns the first error, else the counts.
    fn into_result(self) -> StorageResult<DispatchCounts> {
        let mut first_error = None;
        for stage in [self.letters, self.replies] {
            match stage {
                Stage::Panicked(panic) => std::panic::resume_unwind(panic),
                Stage::Failed(error) => {
                    first_error.get_or_insert(error);
                }
                Stage::Done | Stage::Skipped => {}
            }
        }
        first_error.map_or(Ok(self.counts), Err)
    }
}

impl Scheduler {
    /// Wall clock, default intervals and batch size.
    pub fn new(storage: DynStorage, settings: SharedSettings, bus: EventBus) -> Self {
        Self {
            storage,
            settings,
            bus,
            clock: Arc::new(SystemClock),
            intervals: SchedulerIntervals::default(),
            dispatch_batch: DEFAULT_DISPATCH_BATCH,
            kept: Mutex::new(KeptTime::default()),
            seal_copy: None,
        }
    }

    /// The server's origin seal, as a factory of per-letter sealing callbacks,
    /// for the letters daemon 3 deletes from expired mailboxes. Without it a
    /// letter that needs a sealed copy is never deleted by the daemon.
    pub fn with_seal_copy(mut self, seal_copy: Option<SealCopyFactory>) -> Self {
        self.seal_copy = seal_copy;
        self
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn with_intervals(mut self, intervals: SchedulerIntervals) -> Self {
        self.intervals = intervals;
        self
    }

    /// Rows per dispatch batch, clamped to `1..=MAX_DISPATCH_BATCH`.
    pub fn with_dispatch_batch(mut self, batch: u32) -> Self {
        self.dispatch_batch = batch.clamp(1, MAX_DISPATCH_BATCH);
        self
    }

    pub fn intervals(&self) -> SchedulerIntervals {
        self.intervals
    }

    pub fn dispatch_batch(&self) -> u32 {
        self.dispatch_batch
    }

    /// Spawns the three daemons on the current Tokio runtime. Each runs its
    /// first tick immediately and stops once `shutdown` becomes `true` (or its
    /// sender is dropped). A tick in flight at that moment ends early but
    /// safely: dispatch stops after the batch it is handling has been committed
    /// and published, lease expiry finishes its single transaction, and an
    /// origin purge is abandoned (it is idempotent and publishes nothing). If
    /// `shutdown` is already `true`, the daemons exit without ticking.
    pub fn spawn(self, shutdown: watch::Receiver<bool>) -> SchedulerHandles {
        let this = Arc::new(self);
        let intervals = this.intervals;
        let dispatch = {
            let this = Arc::clone(&this);
            spawn_daemon(
                DISPATCH_DAEMON,
                intervals.dispatch,
                shutdown.clone(),
                move |stop| {
                    let this = Arc::clone(&this);
                    async move { this.dispatch_tick(&stop).await }
                },
            )
        };
        let lease_expiry = {
            let this = Arc::clone(&this);
            spawn_daemon(
                LEASE_EXPIRY_DAEMON,
                intervals.lease_expiry,
                shutdown.clone(),
                move |_stop| {
                    let this = Arc::clone(&this);
                    async move { this.lease_expiry_tick().await }
                },
            )
        };
        let origin_purge = spawn_daemon(
            ORIGIN_PURGE_DAEMON,
            intervals.origin_purge,
            shutdown,
            move |stop| {
                let this = Arc::clone(&this);
                async move { this.origin_purge_tick(&stop).await }
            },
        );
        SchedulerHandles {
            dispatch,
            lease_expiry,
            origin_purge,
        }
    }

    // ───────────────────── Daemon 1: Schumann dispatch ─────────────────────

    /// Hands out every matured letter and reply (in batches, until a batch
    /// comes back short) and publishes `letter.available` for peer-visible
    /// letters and `reply.delivered` for replies. Each row is handed out once.
    /// Letters and replies are processed independently: after both were
    /// attempted, a panic of either stage is re-raised, else the first error
    /// is returned.
    pub async fn run_dispatch_once(&self) -> StorageResult<DispatchCounts> {
        self.dispatch_pass(&StopSignal::NEVER).await.into_result()
    }

    async fn dispatch_pass(&self, stop: &StopSignal) -> DispatchPass {
        let now = self.clock.now();
        let mut counts = DispatchCounts::default();
        let letters = Stage::run(self.dispatch_due_letters(now, &mut counts, stop)).await;
        let replies = if stop.is_requested() {
            Stage::Skipped
        } else {
            Stage::run(self.dispatch_due_replies(now, &mut counts, stop)).await
        };
        DispatchPass {
            counts,
            letters,
            replies,
        }
    }

    /// Peer visibility (`PEER`, `APPROVED` + `NORMAL`) is decided from the
    /// pool and risk level the take read under the same lock that stamped
    /// `dispatched_at`; the
    /// take only returns `APPROVED` letters. No separate read can fail or race
    /// with moderation between the stamp and the event.
    async fn dispatch_due_letters(
        &self,
        now: DateTime<Utc>,
        counts: &mut DispatchCounts,
        stop: &StopSignal,
    ) -> StorageResult<()> {
        let batch_size = self.dispatch_batch as usize;
        for _ in 0..MAX_DRAIN_ROUNDS {
            let batch = self
                .storage
                .take_due_letter_dispatches(now, self.dispatch_batch)
                .await?;
            let taken = batch.len();
            for dispatch in batch {
                // A counselor-pool letter is never announced to peers.
                if dispatch.pool == LetterPool::Peer
                    && is_peer_matchable(LetterStatus::Approved, dispatch.risk_level)
                {
                    self.bus.publish(HzEvent::LetterAvailable(LetterAvailable {
                        letter_id: dispatch.letter_id,
                        available_at: dispatch.available_at,
                        author_id: dispatch.author_id,
                    }));
                    counts.letters += 1;
                } else {
                    counts.letters_withheld += 1;
                }
            }
            if taken < batch_size || stopped_after_batch(stop, "letters") {
                return Ok(());
            }
        }
        tracing::warn!(
            daemon = DISPATCH_DAEMON,
            rounds = MAX_DRAIN_ROUNDS,
            "letter dispatch backlog not fully drained; continuing at the next tick"
        );
        Ok(())
    }

    async fn dispatch_due_replies(
        &self,
        now: DateTime<Utc>,
        counts: &mut DispatchCounts,
        stop: &StopSignal,
    ) -> StorageResult<()> {
        let batch_size = self.dispatch_batch as usize;
        for _ in 0..MAX_DRAIN_ROUNDS {
            let batch = self
                .storage
                .take_due_reply_dispatches(now, self.dispatch_batch)
                .await?;
            let taken = batch.len();
            for dispatch in batch {
                self.bus.publish(HzEvent::ReplyDelivered(ReplyDelivered {
                    letter_id: dispatch.letter_id,
                    reply_id: dispatch.reply_id,
                    delivered_at: dispatch.delivered_at,
                    letter_author_id: dispatch.letter_author_id,
                }));
                counts.replies += 1;
            }
            if taken < batch_size || stopped_after_batch(stop, "replies") {
                return Ok(());
            }
        }
        tracing::warn!(
            daemon = DISPATCH_DAEMON,
            rounds = MAX_DRAIN_ROUNDS,
            "reply dispatch backlog not fully drained; continuing at the next tick"
        );
        Ok(())
    }

    async fn dispatch_tick(&self, stop: &StopSignal) {
        let pass = self.dispatch_pass(stop).await;
        let DispatchCounts {
            letters,
            replies,
            letters_withheld,
        } = pass.counts;
        if pass.counts.is_empty() {
            tracing::trace!(daemon = DISPATCH_DAEMON, "nothing matured");
        } else {
            tracing::info!(
                daemon = DISPATCH_DAEMON,
                letters,
                replies,
                letters_withheld,
                "schumann dispatch published"
            );
        }
        pass.letters.log("letters");
        pass.replies.log("replies");
    }

    // ───────────────────── Daemon 2: lease expiry ─────────────────────

    /// Expires `OFFERED` leases older than the LIVE `leaseDurationMinutes` and
    /// publishes one `lease.updated` (`EXPIRED`) per lease. Returns the count.
    pub async fn run_lease_expiry_once(&self) -> StorageResult<usize> {
        let lease_minutes = snapshot(&self.settings).lease_duration_minutes;
        if lease_minutes == 0 {
            tracing::warn!(
                daemon = LEASE_EXPIRY_DAEMON,
                "leaseDurationMinutes is 0; lease expiry skipped"
            );
            return Ok(0);
        }
        let expired = self
            .storage
            .expire_stale_claims(self.clock.now(), lease_minutes)
            .await?;
        let count = expired.len();
        for claim in expired {
            self.bus.publish(HzEvent::LeaseUpdated(LeaseUpdated {
                letter_id: claim.letter_id,
                status: MatchStatus::Expired,
                expires_at: None,
                responder_id: claim.responder_id,
            }));
        }
        Ok(count)
    }

    async fn lease_expiry_tick(&self) {
        match self.run_lease_expiry_once().await {
            Ok(0) => tracing::trace!(daemon = LEASE_EXPIRY_DAEMON, "no stale leases"),
            Ok(expired) => tracing::info!(
                daemon = LEASE_EXPIRY_DAEMON,
                expired,
                "stale reply leases expired"
            ),
            Err(error) => {
                tracing::warn!(daemon = LEASE_EXPIRY_DAEMON, %error, "lease expiry failed; retrying at the next tick")
            }
        }
    }

    // ───────────────────── Daemon 3: origin record purge ─────────────────────

    fn retention_cutoff(
        now: DateTime<Utc>,
        months: u32,
        min_months: u32,
        target: &'static str,
    ) -> Option<DateTime<Utc>> {
        let cutoff = (months >= min_months)
            .then(|| now.checked_sub_months(Months::new(months)))
            .flatten();
        if cutoff.is_none() {
            tracing::warn!(
                daemon = ORIGIN_PURGE_DAEMON,
                target,
                months,
                "no retention cutoff; purge skipped"
            );
        }
        cutoff
    }

    /// Deletes the `ORDINARY` origin records collected more than the LIVE
    /// `originRetentionMonths` calendar months ago (`TROUBLING` records stay).
    /// Returns the number of records deleted.
    pub async fn run_origin_purge_once(&self) -> StorageResult<u64> {
        self.origin_purge_at(self.clock.now()).await
    }

    async fn origin_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let months = snapshot(&self.settings).origin_retention_months;
        // The settings bounds keep `months` in 3..=12, so a cutoff always
        // exists; a value outside them deletes nothing rather than too much.
        let Some(cutoff) = Self::retention_cutoff(now, months, 1, "ordinary_origin") else {
            return Ok(0);
        };
        self.storage.purge_origin_records(cutoff).await
    }

    /// Deletes the `TROUBLING` origin records whose `troubling_since` is more
    /// than the LIVE `troublingRetentionMonths` calendar months ago (`12..=36`).
    /// Returns the number of records deleted.
    pub async fn run_troubling_origin_purge_once(&self) -> StorageResult<u64> {
        self.troubling_origin_purge_at(self.clock.now()).await
    }

    async fn troubling_origin_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let months = snapshot(&self.settings).troubling_retention_months;
        let Some(cutoff) = Self::retention_cutoff(now, months, 12, "troubling_origin") else {
            return Ok(0);
        };
        self.storage.purge_troubling_origin_records(cutoff).await
    }

    /// Deletes `sealed_items` copies whose `troubling_since` is more than the
    /// LIVE `troublingRetentionMonths` calendar months ago (`12..=36`).
    /// Returns the number of rows deleted.
    pub async fn run_sealed_items_purge_once(&self) -> StorageResult<u64> {
        self.sealed_items_purge_at(self.clock.now()).await
    }

    async fn sealed_items_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let months = snapshot(&self.settings).troubling_retention_months;
        let Some(cutoff) = Self::retention_cutoff(now, months, 12, "sealed_items") else {
            return Ok(0);
        };
        self.storage.purge_sealed_items(cutoff).await
    }

    /// Revokes device sessions unused for longer than the LIVE
    /// `cookieMaxAgeDays` (the same limit requests enforce on resolve).
    /// Returns the number of sessions removed.
    pub async fn run_session_purge_once(&self) -> StorageResult<u64> {
        self.session_purge_at(self.clock.now()).await
    }

    async fn session_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let settings = snapshot(&self.settings);
        let idle_before = now - chrono::Duration::seconds(settings.cookie_max_age_seconds());
        self.storage.purge_idle_sessions(idle_before).await
    }

    /// Deletes the letters their writers left on the review screen more than
    /// the LIVE `draftRetentionDays` ago without sending them. Returns how many
    /// went.
    pub async fn run_unsent_draft_purge_once(&self) -> StorageResult<u64> {
        self.unsent_draft_purge_at(self.clock.now()).await
    }

    async fn unsent_draft_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let days = snapshot(&self.settings).draft_retention_days;
        self.storage
            .purge_unsent_drafts(now - chrono::Duration::days(i64::from(days)))
            .await
    }

    /// Stamps the mailboxes left without any device session, then deletes the
    /// letters of those stamped more than the LIVE `expiredMailboxLetterDays`
    /// ago (at most [`EXPIRED_MAILBOX_LETTERS_PER_PASS`] per run), the way their
    /// author would: a troubling or held letter is deleted only with its sealed
    /// copy. Peers' views drop a deleted letter that was in the peer pool
    /// (never told of a counselor-pool letter).
    pub async fn run_expired_mailbox_purge_once(&self) -> StorageResult<ExpiredMailboxDeletion> {
        self.expired_mailbox_purge_at(self.clock.now()).await
    }

    async fn expired_mailbox_purge_at(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<ExpiredMailboxDeletion> {
        let stamped = self.storage.mark_sessionless_mailboxes(now).await?;
        if stamped > 0 {
            tracing::info!(
                daemon = ORIGIN_PURGE_DAEMON,
                mailboxes = stamped,
                "mailboxes left without a device session start their letter retention period"
            );
        }
        let days = snapshot(&self.settings).expired_mailbox_letter_days;
        let expired_before = now - chrono::Duration::days(i64::from(days));
        let run = self
            .storage
            .delete_expired_mailbox_letters(
                expired_before,
                now,
                self.seal_copy.clone(),
                EXPIRED_MAILBOX_LETTERS_PER_PASS,
            )
            .await?;
        // Only a letter that was in a peer's pool is announced (never a
        // counselor-pool letter: its id must not reach peers' streams).
        for letter in run.deleted.iter().filter(|l| l.was_in_peer_pool) {
            self.bus.publish(HzEvent::LeaseUpdated(LeaseUpdated {
                letter_id: letter.letter_id.clone(),
                status: MatchStatus::Expired,
                expires_at: None,
                responder_id: String::new(),
            }));
        }
        Ok(run)
    }

    /// Deletes the mailboxes left without any device session for more than the
    /// LIVE `mailboxRetentionMonths` calendar months in which nothing is left
    /// (at most [`UNUSED_MAILBOXES_PER_PASS`] per run). Returns how many went.
    pub async fn run_unused_mailbox_purge_once(&self) -> StorageResult<u64> {
        self.unused_mailbox_purge_at(self.clock.now()).await
    }

    async fn unused_mailbox_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let months = snapshot(&self.settings).mailbox_retention_months;
        let Some(cutoff) = Self::retention_cutoff(now, months, 6, "mailbox") else {
            return Ok(0);
        };
        self.storage
            .delete_unused_mailboxes(cutoff, now, UNUSED_MAILBOXES_PER_PASS)
            .await
    }

    /// Deletes the staff's review history (`moderation_events`) recorded more
    /// than the LIVE `moderationLogRetentionMonths` calendar months ago, except
    /// what is still needed (`StorageEngine::purge_moderation_events`).
    /// Returns the number of rows removed.
    pub async fn run_moderation_log_purge_once(&self) -> StorageResult<u64> {
        self.moderation_log_purge_at(self.clock.now()).await
    }

    async fn moderation_log_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let months = snapshot(&self.settings).moderation_log_retention_months;
        let Some(cutoff) = Self::retention_cutoff(now, months, 12, "moderation_events") else {
            return Ok(0);
        };
        self.storage.purge_moderation_events(cutoff).await
    }

    /// Forgets the logout revocations of staff tokens that have expired by
    /// now (such a token is rejected on its expiry anyway). Returns the number
    /// of rows removed.
    pub async fn run_staff_revocation_purge_once(&self) -> StorageResult<u64> {
        self.staff_revocation_purge_at(self.clock.now()).await
    }

    async fn staff_revocation_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        self.storage.purge_staff_token_revocations(now).await
    }

    /// Deletes the wrong codes of the staff sign-in, and the browsers and
    /// addresses staff signed in from, older than the live
    /// `staffCodeBanDays`. Returns how many went.
    async fn staff_wrong_code_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let days = snapshot(&self.settings).staff_code_ban_days;
        self.storage
            .purge_staff_wrong_codes(now - chrono::Duration::days(i64::from(days)))
            .await
    }

    /// Deletes `staff_access_log` entries recorded more than the live
    /// `staffAccessLogRetentionMonths` calendar months ago (bounded `24..=60`;
    /// review marks are never deleted). Returns the number of rows removed.
    pub async fn run_staff_access_log_purge_once(&self) -> StorageResult<u64> {
        self.staff_access_log_purge_at(self.clock.now()).await
    }

    async fn staff_access_log_purge_at(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        let months = snapshot(&self.settings).staff_access_log_retention_months;
        let Some(cutoff) = Self::retention_cutoff(now, months, 24, "staff_access_log") else {
            return Ok(0);
        };
        self.storage.purge_staff_access_logs(cutoff).await
    }

    /// Ends the preservation requests whose period has run out by now (each
    /// gets its register entry, written by storage in the same transaction).
    /// Until a request is ended here or released by the representative, the
    /// purges below skip everything it names. Returns how many ended.
    pub async fn run_preservation_expiry_once(&self) -> StorageResult<usize> {
        self.preservation_expiry_at(self.clock.now()).await
    }

    async fn preservation_expiry_at(&self, now: DateTime<Utc>) -> StorageResult<usize> {
        Ok(self.storage.expire_preservation_holds(now).await?.len())
    }

    fn kept(&self) -> MutexGuard<'_, KeptTime> {
        // A poisoned lock still holds a usable kept time.
        self.kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts the kept time from the stored time (or, without one, the newest
    /// activity) in the database: [`crate::kept_time`]. The server calls it
    /// before it takes requests, so the newest activity was written before
    /// now; otherwise the first pass of daemon 3 does. `false` when the
    /// database could not be read: nothing is believed yet, and the next pass
    /// tries again.
    pub async fn prime_kept_time(&self) -> bool {
        if self.kept().started() {
            return true;
        }
        let read = async {
            Ok::<_, StorageError>((
                self.storage.load_kept_time().await?,
                self.storage.newest_activity_at().await?,
            ))
        };
        let (stored, newest) = match read.await {
            Ok(times) => times,
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "cannot read the kept time from the database; nothing is purged or expired until it can be read");
                return false;
            }
        };
        let (kept, reading) =
            self.kept()
                .start(self.clock.now(), self.clock.monotonic(), stored, newest);
        log_reading(kept, reading);
        true
    }

    /// The time this pass of daemon 3 deletes and expires by (see
    /// [`crate::kept_time`]), stored for the next start; `None` while the
    /// kept time cannot be started.
    async fn purge_time(&self) -> Option<DateTime<Utc>> {
        if !self.kept().started() {
            if !self.prime_kept_time().await {
                return None;
            }
            let kept = self.kept().last_kept()?;
            self.store_kept_time(kept).await;
            return Some(kept);
        }
        let (kept, reading) = self.kept().next(self.clock.now(), self.clock.monotonic());
        log_reading(kept, reading);
        self.store_kept_time(kept).await;
        Some(kept)
    }

    async fn store_kept_time(&self, kept: DateTime<Utc>) {
        if let Err(error) = self.storage.save_kept_time(kept).await {
            tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "cannot store the kept time; the next start falls back to the newest activity");
        }
    }

    /// One pass of daemon 3 as the running daemon makes it (the clock checks
    /// of [`crate::kept_time`] included), without a shutdown signal. Returns
    /// the time it deleted and expired by, or `None` when it skipped the pass
    /// because the kept time could not be read.
    pub async fn run_origin_purge_pass_once(&self) -> Option<DateTime<Utc>> {
        self.origin_purge_pass(&StopSignal::NEVER).await
    }
    /// Abandoned when shutdown is requested mid-run: the purge deletes in
    /// short, independent batches that publish nothing, so dropping it loses
    /// no event and the next run deletes the rest. Preservation requests that
    /// ran out are ended first; the troubling-origin, sealed-item,
    /// idle-session, expired staff-token revocation and expired
    /// staff-access-log purges follow the ordinary origin purge.
    async fn origin_purge_tick(&self, stop: &StopSignal) {
        self.origin_purge_pass(stop).await;
    }

    async fn origin_purge_pass(&self, stop: &StopSignal) -> Option<DateTime<Utc>> {
        let now = self.purge_time().await?;
        match self.preservation_expiry_at(now).await {
            Ok(0) => tracing::trace!(
                daemon = ORIGIN_PURGE_DAEMON,
                "no preservation request ran out"
            ),
            Ok(requests) => tracing::info!(
                daemon = ORIGIN_PURGE_DAEMON,
                requests,
                "preservation requests ended at the end of their period"
            ),
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "preservation expiry failed; retrying at the next tick");
            }
        }
        tokio::select! {
            biased;
            () = stop.requested() => {
                tracing::info!(daemon = ORIGIN_PURGE_DAEMON, "origin purge interrupted by shutdown; the next run continues it");
                return Some(now);
            }
            result = self.origin_purge_at(now) => match result {
                Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no origin records to purge"),
                Ok(records) => tracing::info!(daemon = ORIGIN_PURGE_DAEMON, records, "origin records purged"),
                Err(error) => tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "origin purge failed; retrying at the next tick"),
            },
        }
        match self.troubling_origin_purge_at(now).await {
            Ok(0) => {
                tracing::trace!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    "no troubling origin records to purge"
                );
            }
            Ok(records) => tracing::info!(
                daemon = ORIGIN_PURGE_DAEMON,
                records,
                "troubling origin records purged"
            ),
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "troubling origin purge failed; retrying at the next tick");
            }
        }
        match self.sealed_items_purge_at(now).await {
            Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no sealed items to purge"),
            Ok(items) => {
                tracing::info!(daemon = ORIGIN_PURGE_DAEMON, items, "sealed items purged");
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "sealed items purge failed; retrying at the next tick");
            }
        }
        match self.session_purge_at(now).await {
            Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no idle sessions to purge"),
            Ok(sessions) => {
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    sessions,
                    "idle sessions purged"
                );
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "idle session purge failed; retrying at the next tick");
            }
        }
        match self.unsent_draft_purge_at(now).await {
            Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no unsent letters to delete"),
            Ok(drafts) => {
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    drafts,
                    "letters never sent deleted"
                );
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "unsent letter purge failed; retrying at the next tick");
            }
        }
        match self.expired_mailbox_purge_at(now).await {
            Ok(run) if run.deleted.is_empty() && run.kept_for_seal == 0 => tracing::trace!(
                daemon = ORIGIN_PURGE_DAEMON,
                "no letters of expired mailboxes to delete"
            ),
            Ok(run) => {
                let troubling_copies = run.deleted.iter().filter(|l| l.troubling_copy_kept).count();
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    letters = run.deleted.len(),
                    troubling_copies,
                    kept_for_seal = run.kept_for_seal,
                    "letters of expired mailboxes deleted"
                );
                if run.kept_for_seal > 0 {
                    tracing::warn!(
                        daemon = ORIGIN_PURGE_DAEMON,
                        letters = run.kept_for_seal,
                        "letters of expired mailboxes kept: each needs a sealed copy that could not be made (check the seal keys); retrying at the next tick"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "expired mailbox letter purge failed; retrying at the next tick");
            }
        }
        match self.unused_mailbox_purge_at(now).await {
            Ok(0) => tracing::trace!(
                daemon = ORIGIN_PURGE_DAEMON,
                "no unused mailboxes to delete"
            ),
            Ok(mailboxes) => {
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    mailboxes,
                    "mailboxes left empty and without a session deleted"
                );
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "unused mailbox purge failed; retrying at the next tick");
            }
        }
        match self.moderation_log_purge_at(now).await {
            Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no review history to purge"),
            Ok(events) => {
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    events,
                    "review history past its period purged"
                );
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "review history purge failed; retrying at the next tick");
            }
        }
        match self.staff_revocation_purge_at(now).await {
            Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no expired staff revocations"),
            Ok(revocations) => {
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    revocations,
                    "expired staff revocations purged"
                );
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "staff revocation purge failed; retrying at the next tick");
            }
        }
        match self.staff_wrong_code_purge_at(now).await {
            Ok(0) => tracing::trace!(daemon = ORIGIN_PURGE_DAEMON, "no old wrong codes"),
            Ok(rows) => {
                tracing::info!(daemon = ORIGIN_PURGE_DAEMON, rows, "old wrong codes purged");
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "wrong code purge failed; retrying at the next tick");
            }
        }
        match self.staff_access_log_purge_at(now).await {
            Ok(0) => tracing::trace!(
                daemon = ORIGIN_PURGE_DAEMON,
                "no staff access logs to purge"
            ),
            Ok(entries) => {
                tracing::info!(
                    daemon = ORIGIN_PURGE_DAEMON,
                    entries,
                    "expired staff access logs purged"
                );
            }
            Err(error) => {
                tracing::warn!(daemon = ORIGIN_PURGE_DAEMON, %error, "staff access log purge failed; retrying at the next tick");
            }
        }
        Some(now)
    }
}

/// Logs what the kept time made of the wall clock at one pass.
fn log_reading(kept: DateTime<Utc>, reading: Reading) {
    match reading {
        Reading::Steady => {}
        Reading::HeldBack(by) => tracing::warn!(
            daemon = ORIGIN_PURGE_DAEMON,
            ahead_hours = by.num_hours(),
            kept = %kept,
            gap_days = START_GAP.num_days(),
            "the system clock is further past the last kept time than a start allows: purges and expiries follow the kept time instead, so a clock that jumped while the server was down deletes nothing early; if the clock is right (the server was down for long), records are kept longer and each restart catches up by the gap"
        ),
        Reading::Ahead(by) => tracing::warn!(
            daemon = ORIGIN_PURGE_DAEMON,
            ahead_minutes = by.num_minutes(),
            kept = %kept,
            "the system clock jumped ahead of the monotonic clock: purges and expiries do not follow it and go on from the time kept before; check the clock (w32tm /query /status)"
        ),
        Reading::WentBack(by) => tracing::warn!(
            daemon = ORIGIN_PURGE_DAEMON,
            back_minutes = by.num_minutes(),
            "the system clock went back: purges and expiries follow it (an earlier time deletes less); check the clock (w32tm /query /status)"
        ),
    }
}

/// Checked after each dispatch batch has been committed and published.
fn stopped_after_batch(stop: &StopSignal, stage: &'static str) -> bool {
    let stopped = stop.is_requested();
    if stopped {
        tracing::info!(
            daemon = DISPATCH_DAEMON,
            stage,
            "shutdown requested; dispatch stopped after the batch in flight (the rest is handed out at the next start)"
        );
    }
    stopped
}

fn spawn_daemon<F, Fut>(
    name: &'static str,
    period: Duration,
    shutdown: watch::Receiver<bool>,
    tick: F,
) -> JoinHandle<()>
where
    F: FnMut(StopSignal) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let span = tracing::info_span!("hz_scheduler", daemon = name);
    tokio::spawn(run_daemon(name, period, shutdown, tick).instrument(span))
}

/// The shared loop: immediate first tick, then every `period` (delayed, never
/// bursting, after a slow tick). Between ticks shutdown is honoured at once;
/// a tick in flight gets the stop signal and ends at its next safe point.
async fn run_daemon<F, Fut>(
    name: &'static str,
    period: Duration,
    mut shutdown: watch::Receiver<bool>,
    mut tick: F,
) where
    F: FnMut(StopSignal) -> Fut,
    Fut: Future<Output = ()>,
{
    if *shutdown.borrow_and_update() {
        tracing::debug!(
            daemon = name,
            "shutdown already requested; daemon not started"
        );
        return;
    }
    let stop = StopSignal(Some(shutdown.clone()));
    let period = period.max(MIN_PERIOD);
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tracing::info!(
        daemon = name,
        period_ms = period.as_millis() as u64,
        "daemon started"
    );
    loop {
        tokio::select! {
            biased;
            changed = shutdown.changed() => match changed {
                Ok(()) if !*shutdown.borrow_and_update() => continue,
                // `true`, or the sender is gone and no stop signal can ever arrive.
                _ => break,
            },
            _ = ticker.tick() => {
                if AssertUnwindSafe(tick(stop.clone())).catch_unwind().await.is_err() {
                    tracing::error!(daemon = name, "daemon tick panicked; continuing at the next tick");
                }
            }
        }
    }
    tracing::info!(daemon = name, "daemon stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_intervals_follow_the_blueprint() {
        let intervals = SchedulerIntervals::default();
        assert_eq!(intervals.dispatch, Duration::from_secs(15));
        assert_eq!(intervals.lease_expiry, Duration::from_secs(30));
        assert_eq!(intervals.origin_purge, Duration::from_secs(3600));
    }

    #[test]
    fn dispatch_counts_emptiness() {
        assert!(DispatchCounts::default().is_empty());
        assert!(
            !DispatchCounts {
                letters_withheld: 1,
                ..Default::default()
            }
            .is_empty()
        );
    }

    #[tokio::test]
    async fn stop_signal_follows_the_watch_channel() {
        assert!(!StopSignal::NEVER.is_requested());

        let (stop, rx) = watch::channel(false);
        let signal = StopSignal(Some(rx));
        assert!(!signal.is_requested());
        stop.send(false).unwrap();
        assert!(!signal.is_requested(), "`false` is not a stop");
        stop.send(true).unwrap();
        assert!(signal.is_requested());
        signal.requested().await;

        let (stop, rx) = watch::channel(false);
        let signal = StopSignal(Some(rx));
        drop(stop);
        assert!(signal.is_requested(), "a dropped sender counts as a stop");
        signal.requested().await;
    }

    #[tokio::test(start_paused = true)]
    async fn never_stop_signal_never_resolves() {
        let waited =
            tokio::time::timeout(Duration::from_secs(3600), StopSignal::NEVER.requested()).await;
        assert!(waited.is_err());
    }

    #[test]
    fn dispatch_pass_re_raises_panics_before_reporting_errors() {
        let failed = |stage: &str| Stage::Failed(StorageError::Database(stage.into()));
        let pass = DispatchPass {
            counts: DispatchCounts::default(),
            letters: failed("letters"),
            replies: failed("replies"),
        };
        assert!(
            matches!(pass.into_result(), Err(StorageError::Database(stage)) if stage == "letters")
        );

        let pass = DispatchPass {
            counts: DispatchCounts {
                replies: 2,
                ..Default::default()
            },
            letters: Stage::Skipped,
            replies: Stage::Done,
        };
        assert_eq!(pass.into_result().unwrap().replies, 2);

        let pass = DispatchPass {
            counts: DispatchCounts::default(),
            letters: failed("letters"),
            replies: Stage::Panicked(Box::new("injected")),
        };
        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| pass.into_result())).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn zero_period_does_not_panic() {
        let (stop, shutdown) = watch::channel(false);
        let ticks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&ticks);
        let handle = tokio::spawn(run_daemon("test", Duration::ZERO, shutdown, move |_stop| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async {}
        }));
        for _ in 0..3 {
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            tokio::time::advance(Duration::from_millis(1)).await;
        }
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        stop.send(true).unwrap();
        handle.await.unwrap();
        assert!(ticks.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    }
}
