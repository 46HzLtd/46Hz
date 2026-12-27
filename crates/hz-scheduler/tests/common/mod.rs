//! Shared harness for the scheduler integration tests: dual-engine scenario
//! runner, a fault-injecting `StorageEngine` double and small helpers.
#![allow(dead_code, unused_macros)]

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use futures::future::BoxFuture;
use hz_core::compliance::{IncidentSource, IncidentTargetType};
use hz_core::events::{EventBus, HzEvent};
use hz_core::lease::ClaimGrant;
use hz_core::settings::{SharedSettings, shared};
use hz_core::{
    ContentTranslation, EditableSystemSettings, Letter, LetterComment, LetterPool,
    LetterRetentionInfo, Match, ModerationEvent, OriginTargetType, Reply, ReplyStatus, ReplyType,
    RiskLevel, StaffActor, StaffRole, SupportResource, TranslationTargetType, User,
};
use hz_scheduler::{Clock, ManualClock, Scheduler};
use hz_storage::testing;
use hz_storage::{
    AdminLetterDetail, AdminLetterPage, AdminLetterQuery, AdminReplyDetail, AdminReplyPage,
    AdminReplyQuery, AdminUserRow, AiUsageMonth, ApplySealedRawComment, ApplySealedRawLetter,
    ApplySealedRawReply, BuildBundleFn, CompletePendingComment, CompletePendingLetter,
    CompletePendingReply, ComplianceCandidate, ConfirmDraft, CounselLetterDetail, CounselLetterRow,
    CounselQuery, DashboardMetrics, DataContractReport, DeleteLetterOutcome, DeletedMailbox,
    DisclosureCase, DisclosureCaseDetail, DisclosureExport, DisclosureNotice, DisclosureReport,
    DynStorage, EngineKind, ExpandOutcome, ExpiredClaim, ExpiredMailboxDeletion, FeedbackOutcome,
    LetterDetail, LetterDispatch, LetterPreview, MailboxContents, MailboxDeletion, ModerateLetter,
    ModerateReply, ModerationLogQuery, NewComment, NewContentTranslation, NewDisclosure, NewDraft,
    NewPreservationHold, NewStaffAccessLog, NewStaffAccessLogReview, NewStaffAccount, NewUser,
    OperationsReportCounts, OriginRecord, OriginStats, OverrideLetterRisk, OwnRecordsRequest,
    PendingMaskingComment, PendingMaskingCounts, PendingMaskingItem, PendingMaskingLetter,
    PendingMaskingReply, PoolLetter, PreferencesPatch, PreservationHold, RawSealData,
    ReceivedReply, RegisterActor, RegisterEntry, RegisterVerification, ReplyContext, ReplyDispatch,
    ReportRow, SealCopyFactory, SealCopyFn, SealedItemRecord, SentReply, SessionClient,
    SettingsAudit, SqlStorage, StaffAccessLogEntry, StaffAccessLogPage, StaffAccessLogQuery,
    StaffAccessLogReview, StaffAccount, StaffAccountEvent, StaffAccountUpdate, StaffLoginSuccess,
    StaffPassphrase, StaffSessionState, StaffTokenRevocation, StorageEngine, StorageError,
    StorageResult, SubmitCounselorReply, SubmitFeedback, SubmitReply, SubmittedCounselorReply,
    SupportResourceInput, SupportResourceOrder, UnsealedRawComment, UnsealedRawCounts,
    UnsealedRawLetter, UnsealedRawReply, UserActivityCounts, UserDisclosure, UserRecords,
    UserSession,
};
use hz_storage::{
    NewStaffPushSubscription, StaffCodeBan, StaffCodeBanKind, StaffCodeBans, StaffCodeLimits,
    StaffCodeTry, StaffCodeTryBegun, StaffPushRecipient,
};
use tokio::sync::broadcast;

/// Lease window used when claiming (minutes).
pub const LEASE: u32 = 15;

pub struct Harness {
    pub storage: SqlStorage,
    _dir: Option<tempfile::TempDir>,
}

impl Harness {
    pub async fn embedded() -> Self {
        let (storage, dir) = testing::temp_storage().await;
        Self {
            storage,
            _dir: Some(dir),
        }
    }

    pub async fn postgres() -> Option<Self> {
        testing::postgres_storage().await.map(|storage| Self {
            storage,
            _dir: None,
        })
    }

    pub async fn close(self) {
        self.storage.close().await;
    }
}

/// Generates `<name>::embedded` and `<name>::postgres` tests for each scenario
/// `async fn <name>(SqlStorage)`; the Postgres one skips without `HZ_TEST_DATABASE_URL`.
macro_rules! dual {
    ($($name:ident),+ $(,)?) => {
        $(
            mod $name {
                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn embedded() {
                    let harness = crate::common::Harness::embedded().await;
                    super::$name(harness.storage.clone()).await;
                    harness.close().await;
                }

                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn postgres() {
                    match crate::common::Harness::postgres().await {
                        Some(harness) => {
                            super::$name(harness.storage.clone()).await;
                            harness.close().await;
                        }
                        None => eprintln!(
                            "skipped {}::postgres: HZ_TEST_DATABASE_URL is not set",
                            stringify!($name)
                        ),
                    }
                }
            }
        )+
    };
}

pub fn t0() -> DateTime<Utc> {
    testing::base_time()
}

pub fn secs(n: i64) -> DateTime<Utc> {
    t0() + Duration::seconds(n)
}

pub fn mins(n: i64) -> DateTime<Utc> {
    t0() + Duration::minutes(n)
}

pub fn settings() -> SharedSettings {
    shared(EditableSystemSettings::factory())
}

pub fn dyn_storage(storage: &SqlStorage) -> DynStorage {
    Arc::new(storage.clone())
}

/// A scheduler over `storage` driven by a manual clock starting at `start`.
pub fn scheduler_at(
    storage: DynStorage,
    settings: &SharedSettings,
    bus: &EventBus,
    start: DateTime<Utc>,
) -> (Scheduler, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(start));
    let scheduler = Scheduler::new(storage, settings.clone(), bus.clone())
        .with_clock(clock.clone() as Arc<dyn Clock>);
    (scheduler, clock)
}

/// Everything currently queued on a bus subscription.
pub fn drain(rx: &mut broadcast::Receiver<HzEvent>) -> Vec<HzEvent> {
    let mut events = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(event) => events.push(event),
            Err(broadcast::error::TryRecvError::Empty) => return events,
            Err(other) => panic!("event bus subscription broke: {other:?}"),
        }
    }
}

pub fn reply_input(letter_id: &str, responder_id: &str) -> SubmitReply {
    SubmitReply {
        reply_id: hz_core::new_id(),
        letter_id: letter_id.to_owned(),
        responder_id: responder_id.to_owned(),
        raw_text: "천천히 읽어 내려가며 그 마음이 얼마나 무거웠을지 느껴졌어요. 오늘 하루도 잘 버텨주셨어요.".into(),
        coached_text: "그 마음이 얼마나 무거웠을지 느껴졌어요. 오늘 하루도 정말 잘 버텨주셨어요.".into(),
        risk_level: hz_core::RiskLevel::Normal,
        origin: testing::origin_input(responder_id, t0()),
        raw_seal: RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    }
}

/// Claim at `claimed_at`, submit at `submitted_at`.
pub async fn reply_as(
    s: &SqlStorage,
    letter_id: &str,
    responder_id: &str,
    claimed_at: DateTime<Utc>,
    submitted_at: DateTime<Utc>,
) -> Reply {
    s.claim_letter_for_reply(letter_id, responder_id, claimed_at, LEASE)
        .await
        .expect("claim");
    s.submit_reply(reply_input(letter_id, responder_id), submitted_at, LEASE)
        .await
        .expect("submit reply")
}

pub async fn approve_reply(
    s: &SqlStorage,
    reply_id: &str,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> Reply {
    s.moderate_reply(
        ModerateReply {
            reply_id: reply_id.to_owned(),
            status: ReplyStatus::Approved,
            risk_level: None,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        now,
        delay_seconds,
    )
    .await
    .expect("approve reply")
}

/// Polls `condition` every few milliseconds (real time) until it holds.
pub async fn wait_until(what: &str, timeout: StdDuration, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(StdDuration::from_millis(5)).await;
    }
}

/// Lets spawned tasks on a (paused) current-thread runtime run to quiescence.
pub async fn settle() {
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
}

// ───────────────────────── fault-injecting storage double ─────────────────────────

/// Behaviour of the daemon-facing methods (`take_due_*`, `expire_stale_claims`,
/// `purge_origin_records`). Every other method always delegates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Delegate = 0,
    Fail = 1,
    Empty = 2,
    Panic = 3,
    /// Takes return a full batch (`limit` synthetic NORMAL rows) every time,
    /// so a dispatch run keeps draining; expiry / purge behave like `Empty`.
    Full = 4,
}

impl Mode {
    fn from_u8(value: u8) -> Self {
        match value {
            0 => Mode::Delegate,
            1 => Mode::Fail,
            2 => Mode::Empty,
            3 => Mode::Panic,
            _ => Mode::Full,
        }
    }
}

/// A daemon-facing call whose latency can be injected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    TakeLetters = 0,
    TakeReplies = 1,
    Expire = 2,
    Purge = 3,
}

/// Runs against the backing engine right after a letter take committed and
/// before the scheduler sees the batch.
pub type TakeHook = Box<dyn FnOnce(DynStorage) -> BoxFuture<'static, ()> + Send>;

/// Calls made to the daemon-facing methods.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Calls {
    pub take_letters: usize,
    pub take_replies: usize,
    pub expire: usize,
    pub purge: usize,
}

/// Wraps a real engine (or none) and counts / fails / empties / panics the
/// daemon-facing calls on demand.
pub struct TestStorage {
    inner: Option<DynStorage>,
    mode: AtomicU8,
    take_letters: AtomicUsize,
    take_replies: AtomicUsize,
    expire: AtomicUsize,
    purge: AtomicUsize,
    /// Injected latency per [`Op`], in milliseconds (Tokio time, so it honours a paused clock).
    latency_ms: [AtomicU64; 4],
    /// `get_letter` calls, and whether they fail.
    letter_reads: AtomicUsize,
    fail_letter_reads: AtomicBool,
    /// `load_kept_time` fails while set.
    fail_kept_time: AtomicBool,
    /// Letter takes panic regardless of `mode`.
    panic_letter_takes: AtomicBool,
    after_letter_take: Mutex<Option<TakeHook>>,
    synthetic: AtomicUsize,
}

impl TestStorage {
    pub fn wrapping(inner: DynStorage, mode: Mode) -> Arc<Self> {
        Arc::new(Self::build(Some(inner), mode))
    }

    /// No backing engine: only the daemon-facing methods may be called (and
    /// `Delegate` mode must not be used).
    pub fn detached(mode: Mode) -> Arc<Self> {
        Arc::new(Self::build(None, mode))
    }

    fn build(inner: Option<DynStorage>, mode: Mode) -> Self {
        Self {
            inner,
            mode: AtomicU8::new(mode as u8),
            take_letters: AtomicUsize::new(0),
            take_replies: AtomicUsize::new(0),
            expire: AtomicUsize::new(0),
            purge: AtomicUsize::new(0),
            latency_ms: Default::default(),
            letter_reads: AtomicUsize::new(0),
            fail_letter_reads: AtomicBool::new(false),
            fail_kept_time: AtomicBool::new(false),
            panic_letter_takes: AtomicBool::new(false),
            after_letter_take: Mutex::new(None),
            synthetic: AtomicUsize::new(0),
        }
    }

    pub fn set_mode(&self, mode: Mode) {
        self.mode.store(mode as u8, Ordering::SeqCst);
    }

    /// Every later `op` call sleeps `latency` (Tokio time) before answering.
    pub fn set_latency(&self, op: Op, latency: StdDuration) {
        let ms = u64::try_from(latency.as_millis()).unwrap_or(u64::MAX);
        self.latency_ms[op as usize].store(ms, Ordering::SeqCst);
    }

    /// `get_letter` fails with an injected database error while `fail` holds.
    pub fn fail_letter_reads(&self, fail: bool) {
        self.fail_letter_reads.store(fail, Ordering::SeqCst);
    }

    /// `load_kept_time` fails with an injected database error while `fail` holds.
    pub fn fail_kept_time_reads(&self, fail: bool) {
        self.fail_kept_time.store(fail, Ordering::SeqCst);
    }

    pub fn letter_reads(&self) -> usize {
        self.letter_reads.load(Ordering::SeqCst)
    }

    /// Letter takes panic (whatever the mode) while `panic` holds.
    pub fn panic_letter_takes(&self, panic: bool) {
        self.panic_letter_takes.store(panic, Ordering::SeqCst);
    }

    /// Runs `hook` once, right after the next letter take committed.
    pub fn after_next_letter_take(
        &self,
        hook: impl FnOnce(DynStorage) -> BoxFuture<'static, ()> + Send + 'static,
    ) {
        *self.after_letter_take.lock().unwrap() = Some(Box::new(hook));
    }

    async fn pause(&self, op: Op) {
        let ms = self.latency_ms[op as usize].load(Ordering::SeqCst);
        if ms > 0 {
            tokio::time::sleep(StdDuration::from_millis(ms)).await;
        }
    }

    fn synthetic_id(&self, kind: &str) -> String {
        format!(
            "synthetic-{kind}-{}",
            self.synthetic.fetch_add(1, Ordering::SeqCst)
        )
    }

    fn full_letters(&self, limit: u32) -> Vec<LetterDispatch> {
        (0..limit)
            .map(|_| LetterDispatch {
                letter_id: self.synthetic_id("letter"),
                author_id: "synthetic-author".into(),
                available_at: t0(),
                risk_level: RiskLevel::Normal,
                pool: LetterPool::Peer,
            })
            .collect()
    }

    fn full_replies(&self, limit: u32) -> Vec<ReplyDispatch> {
        (0..limit)
            .map(|_| ReplyDispatch {
                reply_id: self.synthetic_id("reply"),
                letter_id: "synthetic-letter".into(),
                letter_author_id: "synthetic-author".into(),
                delivered_at: t0(),
            })
            .collect()
    }

    pub fn calls(&self) -> Calls {
        Calls {
            take_letters: self.take_letters.load(Ordering::SeqCst),
            take_replies: self.take_replies.load(Ordering::SeqCst),
            expire: self.expire.load(Ordering::SeqCst),
            purge: self.purge.load(Ordering::SeqCst),
        }
    }

    fn mode(&self) -> Mode {
        Mode::from_u8(self.mode.load(Ordering::SeqCst))
    }

    fn inner(&self) -> &DynStorage {
        self.inner
            .as_ref()
            .expect("detached TestStorage has no backing engine")
    }
}

pub fn injected_error() -> StorageError {
    StorageError::Database("injected test failure".into())
}

macro_rules! intercept {
    ($self:ident, $op:expr, $counter:ident, $empty:expr, $full:expr, $call:expr) => {{
        $self.$counter.fetch_add(1, Ordering::SeqCst);
        $self.pause($op).await;
        match $self.mode() {
            Mode::Delegate => $call,
            Mode::Fail => Err(injected_error()),
            Mode::Empty => Ok($empty),
            Mode::Full => Ok($full),
            Mode::Panic => panic!("injected test panic"),
        }
    }};
}

#[async_trait]
impl StorageEngine for TestStorage {
    fn kind(&self) -> EngineKind {
        self.inner
            .as_ref()
            .map_or(EngineKind::Embedded, |inner| inner.kind())
    }
    async fn ping(&self) -> StorageResult<()> {
        self.inner().ping().await
    }
    async fn schema_version(&self) -> StorageResult<i64> {
        self.inner().schema_version().await
    }
    async fn verify_data_contract(&self) -> StorageResult<DataContractReport> {
        self.inner().verify_data_contract().await
    }

    async fn load_settings_json(&self) -> StorageResult<Option<serde_json::Value>> {
        self.inner().load_settings_json().await
    }
    async fn save_settings_json(
        &self,
        json: &serde_json::Value,
        audit: SettingsAudit,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner().save_settings_json(json, audit, now).await
    }

    async fn create_user(&self, new: NewUser, now: DateTime<Utc>) -> StorageResult<User> {
        self.inner().create_user(new, now).await
    }
    async fn get_user(&self, user_id: &str) -> StorageResult<Option<User>> {
        self.inner().get_user(user_id).await
    }
    async fn find_user_by_session_hash(&self, token_hash: &str) -> StorageResult<Option<User>> {
        self.inner().find_user_by_session_hash(token_hash).await
    }
    async fn find_user_by_migration_hash(&self, code_hash: &str) -> StorageResult<Option<User>> {
        self.inner().find_user_by_migration_hash(code_hash).await
    }
    async fn set_session_token_hash(
        &self,
        user_id: &str,
        token_hash: Option<&str>,
    ) -> StorageResult<()> {
        self.inner()
            .set_session_token_hash(user_id, token_hash)
            .await
    }
    async fn create_user_with_session(
        &self,
        new: NewUser,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.inner()
            .create_user_with_session(new, client, now)
            .await
    }
    async fn create_session(
        &self,
        user_id: &str,
        token_hash: &str,
        client: SessionClient,
        now: DateTime<Utc>,
    ) -> StorageResult<UserSession> {
        self.inner()
            .create_session(user_id, token_hash, client, now)
            .await
    }
    async fn resolve_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<(User, UserSession)>> {
        self.inner().resolve_session(token_hash, now).await
    }
    async fn resolve_active_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
        max_idle: chrono::Duration,
    ) -> StorageResult<Option<(User, UserSession)>> {
        self.inner()
            .resolve_active_session(token_hash, now, max_idle)
            .await
    }
    async fn purge_idle_sessions(&self, idle_before: DateTime<Utc>) -> StorageResult<u64> {
        self.inner().purge_idle_sessions(idle_before).await
    }
    async fn revoke_session(&self, token_hash: &str) -> StorageResult<bool> {
        self.inner().revoke_session(token_hash).await
    }
    async fn revoke_all_sessions(&self, user_id: &str) -> StorageResult<u64> {
        self.inner().revoke_all_sessions(user_id).await
    }
    async fn list_sessions(&self, user_id: &str) -> StorageResult<Vec<UserSession>> {
        self.inner().list_sessions(user_id).await
    }
    async fn user_activity_counts(&self, user_id: &str) -> StorageResult<UserActivityCounts> {
        self.inner().user_activity_counts(user_id).await
    }
    async fn revoke_staff_token(
        &self,
        token_digest: &str,
        expires_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner()
            .revoke_staff_token(token_digest, expires_at)
            .await
    }
    async fn staff_push_key(&self) -> StorageResult<Option<String>> {
        self.inner().staff_push_key().await
    }
    async fn put_staff_push_key(
        &self,
        sealed: &str,
        replaces: Option<&str>,
        now: DateTime<Utc>,
    ) -> StorageResult<String> {
        self.inner().put_staff_push_key(sealed, replaces, now).await
    }
    async fn put_staff_push_subscription(
        &self,
        new: NewStaffPushSubscription,
        keep: u32,
        now: DateTime<Utc>,
    ) -> StorageResult<i64> {
        self.inner()
            .put_staff_push_subscription(new, keep, now)
            .await
    }
    async fn count_staff_push_subscriptions(&self, account_id: &str) -> StorageResult<i64> {
        self.inner()
            .count_staff_push_subscriptions(account_id)
            .await
    }
    async fn list_staff_push_recipients(&self) -> StorageResult<Vec<StaffPushRecipient>> {
        self.inner().list_staff_push_recipients().await
    }
    async fn delete_staff_push_subscription(&self, id: &str) -> StorageResult<()> {
        self.inner().delete_staff_push_subscription(id).await
    }
    async fn delete_staff_push_subscriptions_of(&self, account_id: &str) -> StorageResult<()> {
        self.inner()
            .delete_staff_push_subscriptions_of(account_id)
            .await
    }
    async fn mark_staff_push_sent(&self, id: &str, now: DateTime<Utc>) -> StorageResult<()> {
        self.inner().mark_staff_push_sent(id, now).await
    }
    async fn staff_code_ban(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
    ) -> StorageResult<Option<StaffCodeBan>> {
        self.inner().staff_code_ban(who, limits).await
    }
    async fn begin_staff_code_try(
        &self,
        who: &StaffCodeTry,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<Result<StaffCodeTryBegun, StaffCodeBan>> {
        self.inner().begin_staff_code_try(who, limits, now).await
    }
    async fn take_back_staff_code_try(&self, id: &str) -> StorageResult<()> {
        self.inner().take_back_staff_code_try(id).await
    }
    async fn staff_signed_in_on(
        &self,
        device_id: &str,
        next_device_id: &str,
        account_id: &str,
        limits: StaffCodeLimits,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner()
            .staff_signed_in_on(device_id, next_device_id, account_id, limits, now)
            .await
    }
    async fn is_staff_browser_known(
        &self,
        device_id: &str,
        since: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner().is_staff_browser_known(device_id, since).await
    }
    async fn list_staff_code_bans(&self, limits: StaffCodeLimits) -> StorageResult<StaffCodeBans> {
        self.inner().list_staff_code_bans(limits).await
    }
    async fn lift_staff_code_ban(
        &self,
        ban: Option<(StaffCodeBanKind, &str)>,
    ) -> StorageResult<u64> {
        self.inner().lift_staff_code_ban(ban).await
    }
    async fn purge_staff_wrong_codes(&self, before: DateTime<Utc>) -> StorageResult<u64> {
        self.inner().purge_staff_wrong_codes(before).await
    }
    async fn add_ai_usage(
        &self,
        used: AiUsageMonth,
        now: DateTime<Utc>,
    ) -> StorageResult<AiUsageMonth> {
        self.inner().add_ai_usage(used, now).await
    }
    async fn list_ai_usage(&self, months: u32) -> StorageResult<Vec<AiUsageMonth>> {
        self.inner().list_ai_usage(months).await
    }
    async fn list_staff_token_revocations(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffTokenRevocation>> {
        self.inner().list_staff_token_revocations(now).await
    }
    async fn purge_staff_token_revocations(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        self.inner().purge_staff_token_revocations(now).await
    }
    async fn start_staff_session(
        &self,
        token_digest: &str,
        account_id: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner()
            .start_staff_session(token_digest, account_id, expires_at, now)
            .await
    }
    async fn get_staff_session(
        &self,
        token_digest: &str,
    ) -> StorageResult<Option<StaffSessionState>> {
        self.inner().get_staff_session(token_digest).await
    }
    async fn touch_staff_session(
        &self,
        token_digest: &str,
        idle_since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner()
            .touch_staff_session(token_digest, idle_since, now)
            .await
    }
    async fn lock_staff_session(
        &self,
        token_digest: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner().lock_staff_session(token_digest, now).await
    }
    async fn unlock_staff_session(
        &self,
        token_digest: &str,
        account_id: &str,
        credential_version: i64,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner()
            .unlock_staff_session(token_digest, account_id, credential_version, step, now)
            .await
    }
    async fn rotate_migration_code(
        &self,
        user_id: &str,
        new_code_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner()
            .rotate_migration_code(user_id, new_code_hash, now)
            .await
    }
    async fn update_preferences(
        &self,
        user_id: &str,
        patch: PreferencesPatch,
    ) -> StorageResult<User> {
        self.inner().update_preferences(user_id, patch).await
    }
    async fn renew_consent(
        &self,
        user_id: &str,
        version: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.inner().renew_consent(user_id, version, now).await
    }
    async fn suspend_user(
        &self,
        user_id: &str,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.inner().suspend_user(user_id, reason, actor, now).await
    }
    async fn unsuspend_user(
        &self,
        user_id: &str,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        self.inner()
            .unsuspend_user(user_id, reason, actor, now)
            .await
    }
    async fn list_users(&self, limit: u32) -> StorageResult<Vec<AdminUserRow>> {
        self.inner().list_users(limit).await
    }
    async fn find_users_by_handle(
        &self,
        handle: &str,
        limit: u32,
    ) -> StorageResult<Vec<AdminUserRow>> {
        self.inner().find_users_by_handle(handle, limit).await
    }
    async fn mailbox_contents(
        &self,
        user_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<MailboxContents> {
        self.inner()
            .mailbox_contents(user_id, troubling_retention_months)
            .await
    }
    async fn delete_mailbox(
        &self,
        user_id: &str,
        by: MailboxDeletion<'_>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
    ) -> StorageResult<DeletedMailbox> {
        self.inner()
            .delete_mailbox(user_id, by, now, seal_copy)
            .await
    }
    async fn purge_origin_records(&self, collected_before: DateTime<Utc>) -> StorageResult<u64> {
        intercept!(
            self,
            Op::Purge,
            purge,
            0,
            0,
            self.inner().purge_origin_records(collected_before).await
        )
    }
    async fn load_kept_time(&self) -> StorageResult<Option<DateTime<Utc>>> {
        if self.fail_kept_time.load(Ordering::SeqCst) {
            return Err(injected_error());
        }
        match self.mode() {
            Mode::Delegate => self.inner().load_kept_time().await,
            Mode::Fail | Mode::Empty | Mode::Full | Mode::Panic => Ok(None),
        }
    }
    async fn save_kept_time(&self, kept_at: DateTime<Utc>) -> StorageResult<()> {
        match self.mode() {
            Mode::Delegate => self.inner().save_kept_time(kept_at).await,
            Mode::Fail | Mode::Empty | Mode::Full | Mode::Panic => Ok(()),
        }
    }
    async fn newest_activity_at(&self) -> StorageResult<Option<DateTime<Utc>>> {
        // Read once at start, ahead of the purges: outside the injected faults.
        match self.mode() {
            Mode::Delegate => self.inner().newest_activity_at().await,
            Mode::Fail | Mode::Empty | Mode::Full | Mode::Panic => Ok(None),
        }
    }
    async fn list_origin_records(
        &self,
        target_type: OriginTargetType,
        target_id: &str,
    ) -> StorageResult<Vec<OriginRecord>> {
        self.inner()
            .list_origin_records(target_type, target_id)
            .await
    }
    async fn origin_stats(&self, now: DateTime<Utc>) -> StorageResult<OriginStats> {
        self.inner().origin_stats(now).await
    }

    async fn create_draft(&self, draft: NewDraft, now: DateTime<Utc>) -> StorageResult<Letter> {
        self.inner().create_draft(draft, now).await
    }
    async fn get_letter(&self, letter_id: &str) -> StorageResult<Option<Letter>> {
        self.letter_reads.fetch_add(1, Ordering::SeqCst);
        if self.fail_letter_reads.load(Ordering::SeqCst) {
            return Err(injected_error());
        }
        self.inner().get_letter(letter_id).await
    }
    async fn get_draft(&self, author_id: &str, letter_id: &str) -> StorageResult<Option<Letter>> {
        self.inner().get_draft(author_id, letter_id).await
    }
    async fn confirm_draft(
        &self,
        input: ConfirmDraft,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        self.inner().confirm_draft(input, now).await
    }
    async fn purge_unsent_drafts(&self, created_before: DateTime<Utc>) -> StorageResult<u64> {
        match self.mode() {
            Mode::Delegate => self.inner().purge_unsent_drafts(created_before).await,
            Mode::Fail => Err(injected_error()),
            Mode::Empty | Mode::Full => Ok(0),
            Mode::Panic => panic!("injected test panic"),
        }
    }
    async fn cancel_draft(&self, author_id: &str, letter_id: &str) -> StorageResult<bool> {
        self.inner().cancel_draft(author_id, letter_id).await
    }
    async fn delete_letter(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner().delete_letter(author_id, letter_id, now).await
    }
    async fn expand_resonance(
        &self,
        author_id: &str,
        letter_id: &str,
        expanded_max_replies: i32,
        now: DateTime<Utc>,
    ) -> StorageResult<ExpandOutcome> {
        self.inner()
            .expand_resonance(author_id, letter_id, expanded_max_replies, now)
            .await
    }
    async fn update_desired_reply_type(
        &self,
        author_id: &str,
        letter_id: &str,
        reply_type: ReplyType,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        self.inner()
            .update_desired_reply_type(author_id, letter_id, reply_type, now)
            .await
    }
    async fn list_author_letters(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<LetterPreview>> {
        self.inner().list_author_letters(author_id, now).await
    }
    async fn list_sent_replies(
        &self,
        responder_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<SentReply>> {
        self.inner().list_sent_replies(responder_id, limit).await
    }
    async fn list_received_replies(
        &self,
        author_id: &str,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReceivedReply>> {
        self.inner()
            .list_received_replies(author_id, now, limit)
            .await
    }
    async fn letter_detail(
        &self,
        letter_id: &str,
        viewer_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<LetterDetail>> {
        self.inner().letter_detail(letter_id, viewer_id, now).await
    }

    async fn find_available_reply_letters(
        &self,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        limit: u32,
    ) -> StorageResult<Vec<PoolLetter>> {
        self.inner()
            .find_available_reply_letters(responder_id, now, lease_minutes, limit)
            .await
    }
    async fn claim_letter_for_reply(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ClaimGrant> {
        self.inner()
            .claim_letter_for_reply(letter_id, responder_id, now, lease_minutes)
            .await
    }
    async fn claim_letter_capped(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
        max_active: u32,
    ) -> StorageResult<hz_storage::ClaimOutcome> {
        self.inner()
            .claim_letter_capped(letter_id, responder_id, now, lease_minutes, max_active)
            .await
    }
    async fn release_letter_claim(
        &self,
        letter_id: &str,
        responder_id: &str,
    ) -> StorageResult<bool> {
        self.inner()
            .release_letter_claim(letter_id, responder_id)
            .await
    }
    async fn reply_context(
        &self,
        letter_id: &str,
        responder_id: &str,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<ReplyContext> {
        self.inner()
            .reply_context(letter_id, responder_id, now, lease_minutes)
            .await
    }
    async fn submit_reply(
        &self,
        input: SubmitReply,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Reply> {
        self.inner().submit_reply(input, now, lease_minutes).await
    }
    async fn get_reply(&self, reply_id: &str) -> StorageResult<Option<Reply>> {
        self.inner().get_reply(reply_id).await
    }
    async fn get_match(&self, letter_id: &str, responder_id: &str) -> StorageResult<Option<Match>> {
        self.inner().get_match(letter_id, responder_id).await
    }
    async fn expire_stale_claims(
        &self,
        now: DateTime<Utc>,
        lease_minutes: u32,
    ) -> StorageResult<Vec<ExpiredClaim>> {
        intercept!(
            self,
            Op::Expire,
            expire,
            Vec::new(),
            Vec::new(),
            self.inner().expire_stale_claims(now, lease_minutes).await
        )
    }

    async fn counselor_user_id(&self, account_id: &str) -> StorageResult<Option<String>> {
        self.inner().counselor_user_id(account_id).await
    }
    async fn list_counsel_letters(
        &self,
        query: CounselQuery,
    ) -> StorageResult<Vec<CounselLetterRow>> {
        self.inner().list_counsel_letters(query).await
    }
    async fn counsel_letter_detail(
        &self,
        letter_id: &str,
        account_id: &str,
    ) -> StorageResult<Option<CounselLetterDetail>> {
        self.inner()
            .counsel_letter_detail(letter_id, account_id)
            .await
    }
    async fn submit_counselor_reply(
        &self,
        input: SubmitCounselorReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<SubmittedCounselorReply> {
        self.inner()
            .submit_counselor_reply(input, now, delivery_delay_seconds)
            .await
    }

    async fn submit_feedback(
        &self,
        input: SubmitFeedback,
        now: DateTime<Utc>,
    ) -> StorageResult<FeedbackOutcome> {
        self.inner().submit_feedback(input, now).await
    }
    async fn submit_satisfaction(
        &self,
        reply_id: &str,
        from_user_id: &str,
        score: u8,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        self.inner()
            .submit_satisfaction(reply_id, from_user_id, score, now)
            .await
    }
    async fn add_comment(
        &self,
        input: NewComment,
        now: DateTime<Utc>,
    ) -> StorageResult<LetterComment> {
        self.inner().add_comment(input, now).await
    }
    async fn delete_comment(&self, comment_id: &str, user_id: &str) -> StorageResult<()> {
        self.inner().delete_comment(comment_id, user_id).await
    }

    async fn moderate_letter(
        &self,
        input: ModerateLetter,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Letter> {
        self.inner()
            .moderate_letter(input, now, delivery_delay_seconds)
            .await
    }
    async fn override_letter_risk(
        &self,
        input: OverrideLetterRisk,
        now: DateTime<Utc>,
    ) -> StorageResult<Letter> {
        self.inner().override_letter_risk(input, now).await
    }
    async fn moderate_reply(
        &self,
        input: ModerateReply,
        now: DateTime<Utc>,
        delivery_delay_seconds: u32,
    ) -> StorageResult<Reply> {
        self.inner()
            .moderate_reply(input, now, delivery_delay_seconds)
            .await
    }
    async fn admin_list_letters(&self, query: AdminLetterQuery) -> StorageResult<AdminLetterPage> {
        self.inner().admin_list_letters(query).await
    }
    async fn admin_list_replies(&self, query: AdminReplyQuery) -> StorageResult<AdminReplyPage> {
        self.inner().admin_list_replies(query).await
    }
    async fn admin_letter_detail(
        &self,
        letter_id: &str,
    ) -> StorageResult<Option<AdminLetterDetail>> {
        self.inner().admin_letter_detail(letter_id).await
    }
    async fn admin_reply_detail(&self, reply_id: &str) -> StorageResult<Option<AdminReplyDetail>> {
        self.inner().admin_reply_detail(reply_id).await
    }
    async fn letter_created_times(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<Vec<DateTime<Utc>>> {
        self.inner().letter_created_times(from, to).await
    }
    async fn dashboard_metrics(
        &self,
        today_start: DateTime<Utc>,
    ) -> StorageResult<DashboardMetrics> {
        self.inner().dashboard_metrics(today_start).await
    }
    async fn operations_report(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        from_bucket_date: &str,
        to_bucket_date: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<OperationsReportCounts> {
        self.inner()
            .operations_report(from, to, from_bucket_date, to_bucket_date, now)
            .await
    }
    async fn list_reports(&self, limit: u32) -> StorageResult<Vec<ReportRow>> {
        self.inner().list_reports(limit).await
    }
    async fn list_moderation_events(
        &self,
        query: ModerationLogQuery,
    ) -> StorageResult<Vec<ModerationEvent>> {
        self.inner().list_moderation_events(query).await
    }
    async fn compliance_candidates(&self, limit: u32) -> StorageResult<Vec<ComplianceCandidate>> {
        self.inner().compliance_candidates(limit).await
    }
    async fn incident_source(
        &self,
        target_type: IncidentTargetType,
        target_id: &str,
    ) -> StorageResult<Option<IncidentSource>> {
        self.inner().incident_source(target_type, target_id).await
    }

    async fn list_support_resources(
        &self,
        order: SupportResourceOrder,
    ) -> StorageResult<Vec<SupportResource>> {
        self.inner().list_support_resources(order).await
    }
    async fn save_support_resource(
        &self,
        input: SupportResourceInput,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<SupportResource> {
        self.inner().save_support_resource(input, actor, now).await
    }
    async fn delete_support_resource(
        &self,
        resource_id: &str,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner()
            .delete_support_resource(resource_id, actor, now)
            .await
    }

    async fn create_staff_account(
        &self,
        new: NewStaffAccount,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.inner().create_staff_account(new, actor, now).await
    }
    async fn get_staff_account(&self, account_id: &str) -> StorageResult<Option<StaffAccount>> {
        self.inner().get_staff_account(account_id).await
    }
    async fn find_staff_account_by_login(
        &self,
        login_id: &str,
    ) -> StorageResult<Option<StaffAccount>> {
        self.inner().find_staff_account_by_login(login_id).await
    }
    async fn find_staff_account_by_passphrase(
        &self,
        digest: &str,
    ) -> StorageResult<Option<StaffAccount>> {
        self.inner().find_staff_account_by_passphrase(digest).await
    }
    async fn list_staff_passphrase_iterations(&self) -> StorageResult<Vec<i64>> {
        self.inner().list_staff_passphrase_iterations().await
    }
    async fn list_staff_accounts(&self) -> StorageResult<Vec<StaffAccount>> {
        self.inner().list_staff_accounts().await
    }
    async fn list_staff_account_events(
        &self,
        account_id: &str,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccountEvent>> {
        self.inner()
            .list_staff_account_events(account_id, limit)
            .await
    }
    async fn update_staff_account(
        &self,
        account_id: &str,
        update: StaffAccountUpdate,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.inner()
            .update_staff_account(account_id, update, actor, now)
            .await
    }
    async fn reset_staff_account(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        enrollment_expires_at: DateTime<Utc>,
        actor: Option<&StaffActor>,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.inner()
            .reset_staff_account(account_id, passphrase, enrollment_expires_at, actor, now)
            .await
    }
    async fn rotate_own_staff_passphrase(
        &self,
        account_id: &str,
        expected_version: i64,
        current_digest: &str,
        next: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.inner()
            .rotate_own_staff_passphrase(account_id, expected_version, current_digest, next, now)
            .await
    }
    async fn record_staff_login_success(
        &self,
        account_id: &str,
        success: StaffLoginSuccess,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner()
            .record_staff_login_success(account_id, success, now)
            .await
    }
    async fn use_staff_code(
        &self,
        account_id: &str,
        credential_version: i64,
        step: i64,
    ) -> StorageResult<bool> {
        self.inner()
            .use_staff_code(account_id, credential_version, step)
            .await
    }
    async fn replace_staff_authenticator(
        &self,
        account_id: &str,
        expected_version: i64,
        secret: &str,
        step: i64,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.inner()
            .replace_staff_authenticator(account_id, expected_version, secret, step, now)
            .await
    }
    async fn refresh_dev_staff_passphrase(
        &self,
        account_id: &str,
        passphrase: StaffPassphrase,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner()
            .refresh_dev_staff_passphrase(account_id, passphrase, now)
            .await
    }
    async fn disable_dev_staff_accounts(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<StaffAccount>> {
        self.inner().disable_dev_staff_accounts(now).await
    }

    async fn take_due_letter_dispatches(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<LetterDispatch>> {
        if self.panic_letter_takes.load(Ordering::SeqCst) {
            self.take_letters.fetch_add(1, Ordering::SeqCst);
            panic!("injected letter take panic");
        }
        let taken = intercept!(
            self,
            Op::TakeLetters,
            take_letters,
            Vec::new(),
            self.full_letters(limit),
            self.inner().take_due_letter_dispatches(now, limit).await
        );
        let hook = self.after_letter_take.lock().unwrap().take();
        if let Some(hook) = hook {
            hook(Arc::clone(self.inner())).await;
        }
        taken
    }
    async fn take_due_reply_dispatches(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<Vec<ReplyDispatch>> {
        intercept!(
            self,
            Op::TakeReplies,
            take_replies,
            Vec::new(),
            self.full_replies(limit),
            self.inner().take_due_reply_dispatches(now, limit).await
        )
    }
    async fn record_staff_access(
        &self,
        new: NewStaffAccessLog,
    ) -> StorageResult<StaffAccessLogEntry> {
        self.inner().record_staff_access(new).await
    }
    async fn list_staff_access_logs(
        &self,
        query: StaffAccessLogQuery,
    ) -> StorageResult<StaffAccessLogPage> {
        self.inner().list_staff_access_logs(query).await
    }
    async fn create_staff_access_log_review(
        &self,
        new: NewStaffAccessLogReview,
    ) -> StorageResult<StaffAccessLogReview> {
        self.inner().create_staff_access_log_review(new).await
    }
    async fn list_staff_access_log_reviews(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<StaffAccessLogReview>> {
        self.inner().list_staff_access_log_reviews(limit).await
    }
    async fn purge_staff_access_logs(&self, accessed_before: DateTime<Utc>) -> StorageResult<u64> {
        self.inner().purge_staff_access_logs(accessed_before).await
    }
    async fn purge_troubling_origin_records(
        &self,
        troubling_before: DateTime<Utc>,
    ) -> StorageResult<u64> {
        match self.mode() {
            Mode::Delegate => {
                self.inner()
                    .purge_troubling_origin_records(troubling_before)
                    .await
            }
            Mode::Fail => Err(injected_error()),
            Mode::Empty | Mode::Full => Ok(0),
            Mode::Panic => panic!("injected test panic"),
        }
    }
    async fn purge_sealed_items(&self, troubling_before: DateTime<Utc>) -> StorageResult<u64> {
        match self.mode() {
            Mode::Delegate => self.inner().purge_sealed_items(troubling_before).await,
            Mode::Fail => Err(injected_error()),
            Mode::Empty | Mode::Full => Ok(0),
            Mode::Panic => panic!("injected test panic"),
        }
    }
    async fn delete_letter_with_seal(
        &self,
        author_id: &str,
        letter_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<DeleteLetterOutcome> {
        self.inner()
            .delete_letter_with_seal(author_id, letter_id, now, seal_copy)
            .await
    }
    async fn mark_sessionless_mailboxes(&self, now: DateTime<Utc>) -> StorageResult<u64> {
        match self.mode() {
            Mode::Delegate => self.inner().mark_sessionless_mailboxes(now).await,
            Mode::Fail => Err(injected_error()),
            Mode::Empty | Mode::Full => Ok(0),
            Mode::Panic => panic!("injected test panic"),
        }
    }
    async fn delete_expired_mailbox_letters(
        &self,
        expired_before: DateTime<Utc>,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFactory>,
        limit: u32,
    ) -> StorageResult<ExpiredMailboxDeletion> {
        match self.mode() {
            Mode::Delegate => {
                self.inner()
                    .delete_expired_mailbox_letters(expired_before, now, seal_copy, limit)
                    .await
            }
            Mode::Fail => Err(injected_error()),
            Mode::Empty | Mode::Full => Ok(ExpiredMailboxDeletion::default()),
            Mode::Panic => panic!("injected test panic"),
        }
    }
    async fn delete_unused_mailboxes(
        &self,
        unused_before: DateTime<Utc>,
        now: DateTime<Utc>,
        limit: u32,
    ) -> StorageResult<u64> {
        self.inner()
            .delete_unused_mailboxes(unused_before, now, limit)
            .await
    }
    async fn purge_moderation_events(&self, created_before: DateTime<Utc>) -> StorageResult<u64> {
        self.inner().purge_moderation_events(created_before).await
    }
    async fn letter_retention_info(
        &self,
        letter_id: &str,
        troubling_retention_months: u32,
    ) -> StorageResult<LetterRetentionInfo> {
        self.inner()
            .letter_retention_info(letter_id, troubling_retention_months)
            .await
    }
    async fn list_troubling_origin_records(&self, limit: u32) -> StorageResult<Vec<OriginRecord>> {
        self.inner().list_troubling_origin_records(limit).await
    }
    async fn list_sealed_items(&self, limit: u32) -> StorageResult<Vec<SealedItemRecord>> {
        self.inner().list_sealed_items(limit).await
    }
    async fn list_sealed_items_for_letter(
        &self,
        letter_id: &str,
    ) -> StorageResult<Vec<SealedItemRecord>> {
        self.inner().list_sealed_items_for_letter(letter_id).await
    }
    async fn user_records(&self, user_id: &str, limit: u32) -> StorageResult<UserRecords> {
        self.inner().user_records(user_id, limit).await
    }
    async fn user_disclosures(
        &self,
        user_id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<UserDisclosure>> {
        self.inner().user_disclosures(user_id, now).await
    }
    async fn set_staff_representative(
        &self,
        account_id: &str,
        representative: bool,
        now: DateTime<Utc>,
    ) -> StorageResult<StaffAccount> {
        self.inner()
            .set_staff_representative(account_id, representative, now)
            .await
    }
    async fn create_preservation_hold(
        &self,
        new: NewPreservationHold,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        self.inner().create_preservation_hold(new, now).await
    }
    async fn extend_preservation_hold(
        &self,
        hold_id: &str,
        extension_days: u32,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        self.inner()
            .extend_preservation_hold(hold_id, extension_days, actor, now)
            .await
    }
    async fn release_preservation_hold(
        &self,
        hold_id: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<PreservationHold> {
        self.inner()
            .release_preservation_hold(hold_id, actor, now)
            .await
    }
    async fn expire_preservation_holds(
        &self,
        now: DateTime<Utc>,
    ) -> StorageResult<Vec<PreservationHold>> {
        // Runs ahead of the purges in the same tick: it stays out of the
        // injected faults, so they hit the purge calls the tests count.
        match self.mode() {
            Mode::Delegate => self.inner().expire_preservation_holds(now).await,
            Mode::Fail | Mode::Empty | Mode::Full | Mode::Panic => Ok(Vec::new()),
        }
    }
    async fn get_preservation_hold(
        &self,
        hold_id: &str,
    ) -> StorageResult<Option<PreservationHold>> {
        self.inner().get_preservation_hold(hold_id).await
    }
    async fn list_preservation_holds(&self, limit: u32) -> StorageResult<Vec<PreservationHold>> {
        self.inner().list_preservation_holds(limit).await
    }
    async fn export_disclosure(
        &self,
        new: NewDisclosure,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport> {
        self.inner().export_disclosure(new, build, now).await
    }
    async fn export_own_records(
        &self,
        request: OwnRecordsRequest,
        build: BuildBundleFn,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureExport> {
        self.inner().export_own_records(request, build, now).await
    }
    async fn record_disclosure_receipt(
        &self,
        case_id: &str,
        receipt_sha256: &str,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase> {
        self.inner()
            .record_disclosure_receipt(case_id, receipt_sha256, actor, now)
            .await
    }
    async fn update_disclosure_notice(
        &self,
        case_id: &str,
        notice: DisclosureNotice,
        actor: &RegisterActor,
        now: DateTime<Utc>,
    ) -> StorageResult<DisclosureCase> {
        self.inner()
            .update_disclosure_notice(case_id, notice, actor, now)
            .await
    }
    async fn get_disclosure_case(
        &self,
        case_id: &str,
    ) -> StorageResult<Option<DisclosureCaseDetail>> {
        self.inner().get_disclosure_case(case_id).await
    }
    async fn list_disclosure_cases(&self, limit: u32) -> StorageResult<Vec<DisclosureCase>> {
        self.inner().list_disclosure_cases(limit).await
    }
    async fn list_register_entries(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> StorageResult<Vec<RegisterEntry>> {
        self.inner().list_register_entries(after_seq, limit).await
    }
    async fn verify_disclosure_register(&self) -> StorageResult<RegisterVerification> {
        self.inner().verify_disclosure_register().await
    }
    async fn disclosure_report(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> StorageResult<DisclosureReport> {
        self.inner().disclosure_report(from, to).await
    }
    async fn delete_reply_with_seal(
        &self,
        reply_id: &str,
        writer_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()> {
        self.inner()
            .delete_reply_with_seal(reply_id, writer_id, now, seal_copy)
            .await
    }
    async fn delete_comment_with_seal(
        &self,
        comment_id: &str,
        user_id: &str,
        now: DateTime<Utc>,
        seal_copy: Option<SealCopyFn>,
    ) -> StorageResult<()> {
        self.inner()
            .delete_comment_with_seal(comment_id, user_id, now, seal_copy)
            .await
    }
    async fn count_unsealed_raw(&self) -> StorageResult<UnsealedRawCounts> {
        self.inner().count_unsealed_raw().await
    }
    async fn list_unsealed_raw_letters(&self, limit: u32) -> StorageResult<Vec<UnsealedRawLetter>> {
        self.inner().list_unsealed_raw_letters(limit).await
    }
    async fn list_unsealed_raw_replies(&self, limit: u32) -> StorageResult<Vec<UnsealedRawReply>> {
        self.inner().list_unsealed_raw_replies(limit).await
    }
    async fn list_unsealed_raw_comments(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<UnsealedRawComment>> {
        self.inner().list_unsealed_raw_comments(limit).await
    }
    async fn apply_sealed_raw_letter(&self, update: ApplySealedRawLetter) -> StorageResult<bool> {
        self.inner().apply_sealed_raw_letter(update).await
    }
    async fn apply_sealed_raw_reply(&self, update: ApplySealedRawReply) -> StorageResult<bool> {
        self.inner().apply_sealed_raw_reply(update).await
    }
    async fn apply_sealed_raw_comment(&self, update: ApplySealedRawComment) -> StorageResult<bool> {
        self.inner().apply_sealed_raw_comment(update).await
    }
    async fn vacuum_raw_tables(&self) -> StorageResult<()> {
        self.inner().vacuum_raw_tables().await
    }
    async fn get_draft_pending_text(
        &self,
        author_id: &str,
        letter_id: &str,
    ) -> StorageResult<Option<String>> {
        self.inner()
            .get_draft_pending_text(author_id, letter_id)
            .await
    }
    async fn count_pending_masking(&self) -> StorageResult<PendingMaskingCounts> {
        self.inner().count_pending_masking().await
    }
    async fn pending_masking_queue(&self, limit: u32) -> StorageResult<Vec<PendingMaskingItem>> {
        self.inner().pending_masking_queue(limit).await
    }
    async fn pending_masking_letter(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingLetter>> {
        self.inner().pending_masking_letter(id).await
    }
    async fn pending_masking_reply(&self, id: &str) -> StorageResult<Option<PendingMaskingReply>> {
        self.inner().pending_masking_reply(id).await
    }
    async fn pending_masking_comment(
        &self,
        id: &str,
    ) -> StorageResult<Option<PendingMaskingComment>> {
        self.inner().pending_masking_comment(id).await
    }
    async fn complete_pending_letter_masking(
        &self,
        update: CompletePendingLetter,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Letter>> {
        self.inner()
            .complete_pending_letter_masking(update, now)
            .await
    }
    async fn complete_pending_reply_masking(
        &self,
        update: CompletePendingReply,
        now: DateTime<Utc>,
    ) -> StorageResult<Option<Reply>> {
        self.inner()
            .complete_pending_reply_masking(update, now)
            .await
    }
    async fn complete_pending_comment_masking(
        &self,
        update: CompletePendingComment,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        self.inner()
            .complete_pending_comment_masking(update, now)
            .await
    }
    async fn get_translation(
        &self,
        target_type: TranslationTargetType,
        target_id: &str,
        target_locale: &str,
    ) -> StorageResult<Option<ContentTranslation>> {
        self.inner()
            .get_translation(target_type, target_id, target_locale)
            .await
    }
    async fn list_translations(
        &self,
        target_type: TranslationTargetType,
        target_ids: &[String],
        target_locale: Option<&str>,
    ) -> StorageResult<Vec<ContentTranslation>> {
        self.inner()
            .list_translations(target_type, target_ids, target_locale)
            .await
    }
    async fn upsert_translation(
        &self,
        input: NewContentTranslation,
        now: DateTime<Utc>,
    ) -> StorageResult<ContentTranslation> {
        self.inner().upsert_translation(input, now).await
    }
}
