//! Server-Sent Events plumbing (contract §5, spec-api §7.19).
//!
//! One [`EventBus`] subscription per stream, filtered per audience with
//! [`HzEvent::is_visible_to`] (and per letter for `/events/letters/{id}`).
//! The stream starts with `: connected`, emits `event: heartbeat` every
//! heartbeat period, `event: resync` (`{}`) when the receiver lagged, and ends
//! when the server shuts down, the bus closes or the credential that opened
//! it ends (see [`StreamGuard`]). Payloads never carry user ids or letter
//! text (hz-core skips those fields); `lease.updated` gets the per-recipient
//! `mine` flag instead.
//!
//! Every stream holds a [`StreamSlot`] for its lifetime: at most
//! [`SSE_MAX_STREAMS_PER_CREDENTIAL`](crate::config::SSE_MAX_STREAMS_PER_CREDENTIAL)
//! per device session or staff token and, for user sessions, the live
//! `sseMaxStreamsPerIp` setting per client IP key; the slot is released when
//! the stream ends or the client goes away (the body, and with it the slot,
//! is dropped).

use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use chrono::{DateTime, Utc};
use futures::Stream;
use hz_core::events::{Audience, HzEvent};
use hz_scheduler::Clock;
use hz_storage::DynStorage;
use tokio::sync::{broadcast, watch};
use tokio::time::{Instant, Interval, MissedTickBehavior, Sleep};

use crate::api::diagnosis::DiagnosisStreamEvent;
use crate::api::events::{HeartbeatEvent, LeaseUpdatedFrame, names};
use crate::api::rfc3339;
use crate::auth::{StaffClaims, StaffTokens, TokenDigest, staff_account_for};

pub const CONNECTED_FRAME: &[u8] = b": connected\n\n";

/// Counters of open streams per slot key (`session:<digest>`,
/// `staff:<digest>`, `ip:<client key>`). `Debug` shows only how many keys
/// are tracked (keys carry digests and IP prefixes).
#[derive(Default)]
pub struct StreamSlots {
    counts: Mutex<HashMap<String, usize>>,
}

impl std::fmt::Debug for StreamSlots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamSlots")
            .field("keys", &self.lock().len())
            .finish()
    }
}

impl StreamSlots {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, usize>> {
        self.counts.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Takes one slot under every `(key, limit)` at once, or nothing when
    /// any of them is already at its limit.
    pub fn acquire(self: &Arc<Self>, limits: &[(String, usize)]) -> Option<StreamSlot> {
        let mut counts = self.lock();
        if limits
            .iter()
            .any(|(key, max)| counts.get(key).copied().unwrap_or(0) >= *max)
        {
            return None;
        }
        for (key, _) in limits {
            *counts.entry(key.clone()).or_insert(0) += 1;
        }
        Some(StreamSlot {
            slots: self.clone(),
            keys: limits.iter().map(|(key, _)| key.clone()).collect(),
        })
    }

    /// Open streams under `key`.
    pub fn count(&self, key: &str) -> usize {
        self.lock().get(key).copied().unwrap_or(0)
    }

    /// Keys with at least one open stream.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One open stream's claim on its slots (RAII: released on drop).
pub struct StreamSlot {
    slots: Arc<StreamSlots>,
    keys: Vec<String>,
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        let mut counts = self.slots.lock();
        for key in &self.keys {
            if let Some(n) = counts.get_mut(key) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    counts.remove(key);
                }
            }
        }
    }
}

/// Which events of the audience a stream carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamFilter {
    All,
    Letter(String),
}

impl StreamFilter {
    fn accepts(&self, event: &HzEvent) -> bool {
        match self {
            StreamFilter::All => true,
            StreamFilter::Letter(id) => event.letter_id() == Some(id.as_str()),
        }
    }
}

/// A credential that ended while streams opened with it may still be open.
/// `Debug` hides the digests.
#[derive(Clone, PartialEq, Eq)]
pub enum Revocation {
    /// One device session (logout): its `user_sessions.token_hash`.
    Session(String),
    /// Every session of a user ("log out everywhere", suspension).
    User(String),
    /// One staff token (`POST /admin/logout`): its SHA-256.
    Staff(TokenDigest),
    /// Every token of a staff account (disabled, reset, role change, or
    /// rotated sign-in words): its id.
    StaffAccount(String),
}

impl std::fmt::Debug for Revocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Revocation::Session(_) => f.write_str("Session(<redacted>)"),
            Revocation::User(id) => f.debug_tuple("User").field(id).finish(),
            Revocation::Staff(_) => f.write_str("Staff(<redacted>)"),
            Revocation::StaffAccount(id) => f.debug_tuple("StaffAccount").field(id).finish(),
        }
    }
}

/// Server-local fan-out of [`Revocation`]s to open streams. Streams also
/// re-validate their session on every heartbeat, which covers revocations
/// made by other server instances sharing the database.
#[derive(Debug, Clone)]
pub struct Revocations {
    sender: broadcast::Sender<Revocation>,
}

impl Default for Revocations {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(256);
        Self { sender }
    }
}

impl Revocations {
    pub fn publish(&self, revocation: Revocation) {
        // No receiver (no open stream) is fine.
        let _ = self.sender.send(revocation);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Revocation> {
        self.sender.subscribe()
    }
}

/// The user session a stream was opened with.
#[derive(Clone)]
pub struct SessionGuard {
    pub storage: DynStorage,
    pub user_id: String,
    pub token_hash: String,
}

impl SessionGuard {
    fn is_revoked_by(&self, revocation: &Revocation) -> bool {
        match revocation {
            Revocation::Session(hash) => *hash == self.token_hash,
            Revocation::User(id) => *id == self.user_id,
            Revocation::Staff(_) | Revocation::StaffAccount(_) => false,
        }
    }

    /// Still the same active (not suspended) user? Storage errors keep the
    /// stream (a database hiccup must not drop every subscriber).
    async fn is_valid(&self, now: DateTime<Utc>) -> bool {
        match self.storage.resolve_session(&self.token_hash, now).await {
            Ok(Some((user, _))) => user.id == self.user_id && user.suspended_at.is_none(),
            Ok(None) => false,
            Err(_) => {
                tracing::debug!("stream session re-check failed; keeping the stream");
                true
            }
        }
    }
}

/// The staff token a stream was opened with, and where to re-check its
/// account. The idle lock of the console does not end it: staff events say
/// that something came in (its kind, id, risk level and time), never a word
/// of it or anything about a person, and a crisis has to reach a moderator
/// who stepped away. What an alert is about is read through the REST routes,
/// which a locked console is refused.
#[derive(Clone)]
pub struct StaffGuard {
    pub tokens: Arc<StaffTokens>,
    pub storage: DynStorage,
    pub claims: StaffClaims,
    /// The server runs as production: a development account ends the stream.
    pub production: bool,
}

impl StaffGuard {
    /// Not logged out, and the account is still ACTIVE with the same role
    /// and credential version ([`staff_account_for`]; in production also not
    /// a development account): this also catches a change made by another
    /// server instance. Storage errors keep the stream (a database hiccup
    /// must not drop every staff subscriber; the next heartbeat asks again).
    async fn is_valid(&self) -> bool {
        if self.tokens.is_revoked(&self.claims.token_digest) {
            return false;
        }
        match staff_account_for(self.storage.as_ref(), &self.claims, self.production).await {
            Ok(account) => account.is_some(),
            Err(_) => {
                tracing::debug!("stream staff account re-check failed; keeping the stream");
                true
            }
        }
    }
}

/// Ends a stream when the credential that opened it ends: a user stream on
/// logout / "log out everywhere" / suspension, a staff stream on logout of
/// its token, on a change of its account (disable, reset, role, rotated
/// sign-in words, another authenticator app) or when its 12-hour token expires. Revocations are pushed
/// through [`Revocations`]; every heartbeat re-checks the user session or
/// the staff account in the database. Also carries the stream's
/// [`StreamSlot`].
#[derive(Default)]
pub struct StreamGuard {
    pub session: Option<SessionGuard>,
    pub staff: Option<StaffGuard>,
    pub revocations: Option<broadcast::Receiver<Revocation>>,
    /// Staff token expiry (business clock).
    pub expires_at: Option<DateTime<Utc>>,
    /// Held for the stream's lifetime.
    pub slot: Option<StreamSlot>,
}

impl StreamGuard {
    /// No credential to watch (tests, internal streams).
    pub fn none() -> Self {
        Self::default()
    }

    pub fn user(session: SessionGuard, revocations: &Revocations) -> Self {
        Self {
            session: Some(session),
            revocations: Some(revocations.subscribe()),
            ..Self::default()
        }
    }

    /// Expiry only (no revocation watch).
    pub fn staff(expires_at: DateTime<Utc>) -> Self {
        Self {
            expires_at: Some(expires_at),
            ..Self::default()
        }
    }

    /// A staff token: ends on its expiry and on its revocation.
    pub fn staff_token(staff: StaffGuard, revocations: &Revocations) -> Self {
        Self {
            expires_at: Some(staff.claims.expires_at),
            staff: Some(staff),
            revocations: Some(revocations.subscribe()),
            ..Self::default()
        }
    }

    pub fn with_slot(mut self, slot: StreamSlot) -> Self {
        self.slot = Some(slot);
        self
    }

    pub(crate) fn is_revoked_by(&self, revocation: &Revocation) -> bool {
        let session = self
            .session
            .as_ref()
            .is_some_and(|s| s.is_revoked_by(revocation));
        let staff = match (&self.staff, revocation) {
            (Some(staff), Revocation::Staff(digest)) => *digest == staff.claims.token_digest,
            (Some(staff), Revocation::StaffAccount(id)) => *id == staff.claims.account_id,
            _ => false,
        };
        session || staff
    }

    /// The staff token has expired (business `clock`) or was revoked in this
    /// process. Its account is checked against the database by
    /// [`Self::staff_valid`].
    pub(crate) fn staff_lapsed(&self, clock: &dyn Clock) -> bool {
        self.expires_at.is_some_and(|at| clock.now() >= at)
            || self
                .staff
                .as_ref()
                .is_some_and(|staff| staff.tokens.is_revoked(&staff.claims.token_digest))
    }

    /// [`Self::staff_lapsed`] negated, plus the staff account check in the
    /// database (true without a staff token).
    pub(crate) async fn staff_valid(&self, clock: &dyn Clock) -> bool {
        if self.staff_lapsed(clock) {
            return false;
        }
        match &self.staff {
            Some(staff) => staff.is_valid().await,
            None => true,
        }
    }

    /// A timer for the staff token's expiry (never fires without one).
    pub(crate) fn expiry_timer(&self, clock: &dyn Clock) -> Option<Pin<Box<Sleep>>> {
        self.expires_at.map(|at| {
            let left = (at - clock.now()).to_std().unwrap_or(Duration::ZERO);
            Box::pin(tokio::time::sleep(left))
        })
    }
}

/// `event: <name>\ndata: <json>\n\n`.
pub fn frame(name: &str, data: &str) -> Bytes {
    Bytes::from(format!("event: {name}\ndata: {data}\n\n"))
}

/// The frame of `event` as `audience` receives it.
pub fn event_frame(event: &HzEvent, audience: &Audience) -> Bytes {
    match event {
        HzEvent::LeaseUpdated(lease) => {
            let data = serde_json::to_string(&LeaseUpdatedFrame::for_audience(lease, audience))
                .unwrap_or_else(|_| "{}".to_owned());
            frame(event.name(), &data)
        }
        _ => frame(event.name(), &event.data_json()),
    }
}

struct StreamState {
    rx: broadcast::Receiver<HzEvent>,
    audience: Audience,
    filter: StreamFilter,
    heartbeat: Interval,
    shutdown: watch::Receiver<bool>,
    clock: Arc<dyn Clock>,
    guard: StreamGuard,
    expiry: Option<Pin<Box<Sleep>>>,
    connected: bool,
}

impl StreamState {
    async fn credential_valid(&self) -> bool {
        if !self.guard.staff_valid(self.clock.as_ref()).await {
            return false;
        }
        match &self.guard.session {
            Some(session) => session.is_valid(self.clock.now()).await,
            None => true,
        }
    }
}

enum Step {
    Event(Result<HzEvent, broadcast::error::RecvError>),
    Revoked(Result<Revocation, broadcast::error::RecvError>),
    Heartbeat,
    Stop,
}

pub(crate) async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    // A dropped sender also means the server is going away.
    let _ = rx.wait_for(|stop| *stop).await;
}

pub(crate) async fn wait_for_expiry(expiry: &mut Option<Pin<Box<Sleep>>>) {
    match expiry {
        Some(sleep) => sleep.as_mut().await,
        None => std::future::pending().await,
    }
}

pub(crate) async fn next_revocation(
    rx: &mut Option<broadcast::Receiver<Revocation>>,
) -> Result<Revocation, broadcast::error::RecvError> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// The frame stream of one subscriber. `rx` must be subscribed before the
/// response is returned so no event published after the handshake is lost.
pub fn event_stream(
    rx: broadcast::Receiver<HzEvent>,
    audience: Audience,
    filter: StreamFilter,
    heartbeat: Duration,
    shutdown: watch::Receiver<bool>,
    clock: Arc<dyn Clock>,
    guard: StreamGuard,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    let period = heartbeat.max(Duration::from_millis(1));
    let mut interval = tokio::time::interval_at(Instant::now() + period, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let expiry = guard.expiry_timer(clock.as_ref());
    let state = StreamState {
        rx,
        audience,
        filter,
        heartbeat: interval,
        shutdown,
        clock,
        guard,
        expiry,
        connected: false,
    };
    // The state (and with it the stream slot) is dropped when the stream
    // ends or the response body is dropped.
    futures::stream::unfold(state, |mut st| async move {
        if !st.connected {
            st.connected = true;
            return Some((Ok(Bytes::from_static(CONNECTED_FRAME)), st));
        }
        loop {
            let step = tokio::select! {
                biased;
                () = wait_for_shutdown(&mut st.shutdown) => Step::Stop,
                () = wait_for_expiry(&mut st.expiry) => Step::Stop,
                revoked = next_revocation(&mut st.guard.revocations) => Step::Revoked(revoked),
                received = st.rx.recv() => Step::Event(received),
                _ = st.heartbeat.tick() => Step::Heartbeat,
            };
            match step {
                Step::Stop | Step::Event(Err(broadcast::error::RecvError::Closed)) => return None,
                Step::Revoked(Ok(revocation)) => {
                    if st.guard.is_revoked_by(&revocation) {
                        return None;
                    }
                }
                Step::Revoked(Err(broadcast::error::RecvError::Lagged(_))) => {
                    // Missed revocations: ask the database instead.
                    if !st.credential_valid().await {
                        return None;
                    }
                }
                Step::Revoked(Err(broadcast::error::RecvError::Closed)) => {
                    st.guard.revocations = None;
                }
                Step::Event(Err(broadcast::error::RecvError::Lagged(_))) => {
                    return Some((Ok(frame(names::RESYNC, "{}")), st));
                }
                Step::Event(Ok(event)) => {
                    if event.is_visible_to(&st.audience) && st.filter.accepts(&event) {
                        return Some((Ok(event_frame(&event, &st.audience)), st));
                    }
                }
                Step::Heartbeat => {
                    if !st.credential_valid().await {
                        return None;
                    }
                    let data = serde_json::to_string(&HeartbeatEvent {
                        at: rfc3339(st.clock.now()),
                    })
                    .unwrap_or_else(|_| "{}".to_owned());
                    return Some((Ok(frame(names::HEARTBEAT, &data)), st));
                }
            }
        }
    })
}

const DIAGNOSIS_STREAM_INTERVAL: Duration = Duration::from_millis(500);
const DIAGNOSIS_STREAM_EVENTS: u32 = 3;

/// Public short-lived SSE stream for `GET /api/v1/diagnosis/stream`: emits
/// [`CONNECTED_FRAME`], then 3 `event: diagnosis` frames spaced 500 ms apart,
/// stopping cleanly after the 3rd event or on shutdown while holding `_slot`
/// until dropped.
pub fn diagnosis_stream(
    shutdown: watch::Receiver<bool>,
    clock: Arc<dyn Clock>,
    _slot: StreamSlot,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    struct DiagnosisStreamState {
        shutdown: watch::Receiver<bool>,
        clock: Arc<dyn Clock>,
        _slot: StreamSlot,
        connected: bool,
        sequence: u32,
    }
    let state = DiagnosisStreamState {
        shutdown,
        clock,
        _slot,
        connected: false,
        sequence: 0,
    };
    futures::stream::unfold(state, |mut st| async move {
        if !st.connected {
            st.connected = true;
            return Some((Ok(Bytes::from_static(CONNECTED_FRAME)), st));
        }
        if st.sequence >= DIAGNOSIS_STREAM_EVENTS {
            return None;
        }
        if st.sequence == 0 {
            if *st.shutdown.borrow() {
                return None;
            }
        } else {
            tokio::select! {
                biased;
                () = wait_for_shutdown(&mut st.shutdown) => return None,
                () = tokio::time::sleep(DIAGNOSIS_STREAM_INTERVAL) => {}
            }
        }
        st.sequence += 1;
        let data = serde_json::to_string(&DiagnosisStreamEvent {
            at: rfc3339(st.clock.now()),
            sequence: st.sequence,
        })
        .unwrap_or_else(|_| "{}".to_owned());
        Some((Ok(frame(names::DIAGNOSIS, &data)), st))
    })
}

/// `200 text/event-stream` with proxy-safe caching headers.
pub fn sse_response(
    stream: impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static,
) -> Response {
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use futures::StreamExt;
    use hz_core::events::{EventBus, LeaseUpdated, ModerationAlert, ReplyDelivered};
    use hz_core::{MatchStatus, RiskLevel};
    use hz_scheduler::ManualClock;

    use super::*;

    fn epoch() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 3, 1, 2, 3).unwrap()
    }

    fn clock() -> Arc<dyn Clock> {
        Arc::new(ManualClock::new(epoch()))
    }

    fn lease_by(letter: &str, responder: &str) -> HzEvent {
        HzEvent::LeaseUpdated(LeaseUpdated {
            letter_id: letter.into(),
            status: MatchStatus::Offered,
            expires_at: None,
            responder_id: responder.into(),
        })
    }

    fn lease(letter: &str) -> HzEvent {
        lease_by(letter, "secret-responder")
    }

    fn delivered(author: &str) -> HzEvent {
        HzEvent::ReplyDelivered(ReplyDelivered {
            letter_id: "l1".into(),
            reply_id: "r1".into(),
            delivered_at: Utc::now(),
            letter_author_id: author.into(),
        })
    }

    fn alert() -> HzEvent {
        HzEvent::ModerationAlert(ModerationAlert {
            target_type: "LETTER".into(),
            target_id: "l1".into(),
            risk_level: RiskLevel::High,
            action: "SAFETY_ROUTED".into(),
            at: Utc::now(),
            masking_pending: None,
        })
    }

    fn text(bytes: Bytes) -> String {
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    fn user(id: &str) -> Audience {
        Audience::User { user_id: id.into() }
    }

    #[tokio::test(start_paused = true)]
    async fn filters_per_audience_and_emits_heartbeats() {
        let bus = EventBus::new(16);
        let (_stop, shutdown) = watch::channel(false);
        let mut stream = Box::pin(event_stream(
            bus.subscribe(),
            user("u1"),
            StreamFilter::All,
            Duration::from_secs(15),
            shutdown,
            clock(),
            StreamGuard::none(),
        ));
        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            ": connected\n\n"
        );
        bus.publish(alert()); // staff only
        bus.publish(delivered("someone-else")); // not my letter
        bus.publish(lease("l9"));
        let frame = text(stream.next().await.unwrap().unwrap());
        assert!(
            frame.starts_with("event: lease.updated\ndata: {"),
            "{frame}"
        );
        assert!(!frame.contains("secret-responder"));
        bus.publish(delivered("u1"));
        assert!(
            text(stream.next().await.unwrap().unwrap()).starts_with("event: reply.delivered\n")
        );

        // Nothing else: the next frame is the heartbeat, 15 s after connect.
        let started = Instant::now();
        let beat = text(stream.next().await.unwrap().unwrap());
        assert_eq!(
            beat,
            "event: heartbeat\ndata: {\"at\":\"2026-11-03T01:02:03.000Z\"}\n\n"
        );
        assert!(
            started.elapsed() >= Duration::from_secs(14),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn lease_frames_tell_each_recipient_whether_the_lease_is_theirs() {
        let event = lease_by("l1", "u1");
        let data = |audience: &Audience| {
            let frame = text(event_frame(&event, audience));
            let json = frame
                .strip_prefix("event: lease.updated\ndata: ")
                .and_then(|f| f.strip_suffix("\n\n"))
                .unwrap()
                .to_owned();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        };
        assert_eq!(
            data(&user("u1")),
            serde_json::json!({"letterId": "l1", "status": "OFFERED", "expiresAt": null, "mine": true})
        );
        assert_eq!(data(&user("u2"))["mine"], false);
        assert_eq!(data(&Audience::Admin)["mine"], false);
        for audience in [user("u2"), Audience::Admin] {
            assert!(!text(event_frame(&event, &audience)).contains("u1"));
        }
        // Letter-wide changes (no holder) end every user's lease on the letter.
        let gone = lease_by("l1", "");
        assert!(text(event_frame(&gone, &user("u2"))).contains("\"mine\":true"));
        assert!(text(event_frame(&gone, &Audience::Admin)).contains("\"mine\":false"));
        // Other events keep the hz-core payload.
        let alert = alert();
        assert_eq!(
            text(event_frame(&alert, &Audience::Admin)),
            text(frame("moderation.alert", &alert.data_json()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn staff_see_alerts_and_letter_streams_filter() {
        let bus = EventBus::new(16);
        let (_stop, shutdown) = watch::channel(false);
        let mut stream = Box::pin(event_stream(
            bus.subscribe(),
            Audience::Admin,
            StreamFilter::Letter("l1".into()),
            Duration::from_secs(15),
            shutdown,
            clock(),
            StreamGuard::none(),
        ));
        stream.next().await.unwrap().unwrap();
        bus.publish(lease("other-letter"));
        bus.publish(alert());
        assert!(
            text(stream.next().await.unwrap().unwrap()).starts_with("event: moderation.alert\n")
        );
        bus.publish(lease("l1"));
        assert!(text(stream.next().await.unwrap().unwrap()).contains("\"letterId\":\"l1\""));
    }

    #[tokio::test(start_paused = true)]
    async fn staff_streams_end_when_the_token_expires() {
        let bus = EventBus::new(16);
        let (_stop, shutdown) = watch::channel(false);
        let mut stream = Box::pin(event_stream(
            bus.subscribe(),
            Audience::Admin,
            StreamFilter::All,
            Duration::from_secs(15),
            shutdown,
            clock(),
            StreamGuard::staff(epoch() + chrono::Duration::seconds(40)),
        ));
        stream.next().await.unwrap().unwrap();
        let started = Instant::now();
        assert!(text(stream.next().await.unwrap().unwrap()).starts_with("event: heartbeat"));
        assert!(text(stream.next().await.unwrap().unwrap()).starts_with("event: heartbeat"));
        assert!(stream.next().await.is_none(), "the token expired");
        let lived = started.elapsed();
        assert!(
            lived >= Duration::from_secs(40) && lived < Duration::from_secs(45),
            "{lived:?}"
        );
    }

    /// What every heartbeat of a staff stream (and every ping of an MCP idle
    /// stream) asks: the account behind the token, in the database. A
    /// production server refuses a development account here as well.
    #[tokio::test]
    async fn staff_guards_ask_the_database_and_refuse_development_accounts_in_production() {
        use hz_core::{StaffAccountStatus, StaffRole};
        use hz_storage::{NewStaffAccount, StaffAccountUpdate, StaffPassphrase};

        let (sql, _dir) = hz_storage::testing::temp_storage().await;
        let storage: DynStorage = Arc::new(sql.clone());
        let tokens = Arc::new(StaffTokens::new(hz_core::crypto::TokenSigner::new(
            b"46hz-test-only-session-secret-000000001",
        )));
        let now = epoch();
        let mut accounts = Vec::new();
        for (login_id, dev_seeded) in [("real.one", false), ("admin", true)] {
            let new = NewStaffAccount {
                login_id: login_id.into(),
                display_name: login_id.into(),
                role: StaffRole::Moderator,
                passphrase: StaffPassphrase {
                    digest: format!("digest-of-{login_id}"),
                    iterations: 1_000,
                },
                enrollment_expires_at: Some(now + chrono::Duration::days(7)),
                dev_seeded,
            };
            accounts.push(storage.create_staff_account(new, None, now).await.unwrap());
        }
        let guard = |account: &hz_storage::StaffAccount, production: bool| {
            let (token, _) = tokens.issue_for(account, now);
            StaffGuard {
                tokens: tokens.clone(),
                storage: storage.clone(),
                claims: tokens.verify(&token, now).expect("a fresh token"),
                production,
            }
        };
        let (real, dev) = (&accounts[0], &accounts[1]);
        assert!(guard(real, false).is_valid().await);
        assert!(guard(real, true).is_valid().await);
        assert!(guard(dev, false).is_valid().await, "development");
        assert!(!guard(dev, true).is_valid().await, "production");
        // A change made elsewhere (no broadcast): the next check sees it.
        let before = guard(real, true);
        storage
            .update_staff_account(
                &real.id,
                StaffAccountUpdate {
                    status: Some(StaffAccountStatus::Disabled),
                    ..StaffAccountUpdate::default()
                },
                None,
                now,
            )
            .await
            .unwrap();
        assert!(!before.is_valid().await);
        // A logged-out token is dead without asking.
        let live = guard(dev, false);
        tokens.revoke(live.claims.token_digest, live.claims.expires_at, now);
        assert!(!live.is_valid().await);
        sql.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn lag_triggers_resync_and_shutdown_ends_the_stream() {
        let bus = EventBus::new(16);
        let (stop, shutdown) = watch::channel(false);
        let mut stream = Box::pin(event_stream(
            bus.subscribe(),
            Audience::Admin,
            StreamFilter::All,
            Duration::from_secs(15),
            shutdown,
            clock(),
            StreamGuard::none(),
        ));
        stream.next().await.unwrap().unwrap();
        for i in 0..40 {
            bus.publish(lease(&format!("l{i}")));
        }
        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            "event: resync\ndata: {}\n\n"
        );
        assert!(text(stream.next().await.unwrap().unwrap()).starts_with("event: lease.updated"));
        stop.send(true).unwrap();
        assert!(stream.next().await.is_none(), "shutdown ends the stream");
    }

    #[test]
    fn stream_slots_cap_each_key_and_release_on_drop() {
        let slots = Arc::new(StreamSlots::default());
        let limits = |credential: &str| {
            vec![
                (format!("session:{credential}"), 2),
                ("ip:203.0.113.1".to_owned(), 3),
            ]
        };
        let a1 = slots.acquire(&limits("a")).unwrap();
        let a2 = slots.acquire(&limits("a")).unwrap();
        assert!(slots.acquire(&limits("a")).is_none(), "credential cap");
        assert_eq!(slots.count("ip:203.0.113.1"), 2, "a refusal takes nothing");
        let b1 = slots.acquire(&limits("b")).unwrap();
        assert!(slots.acquire(&limits("b")).is_none(), "IP cap");
        assert_eq!(slots.count("session:b"), 1);
        drop(a1);
        assert_eq!(slots.count("session:a"), 1);
        let b2 = slots.acquire(&limits("b")).unwrap();
        drop((a2, b1, b2));
        assert!(slots.is_empty(), "every key is forgotten at zero");
        assert!(!format!("{slots:?}").contains("203.0.113.1"));
    }

    #[tokio::test(start_paused = true)]
    async fn ending_or_dropping_a_stream_releases_its_slot() {
        let slots = Arc::new(StreamSlots::default());
        let limits = [("session:x".to_owned(), 1)];
        let bus = EventBus::new(16);
        let (stop, shutdown) = watch::channel(false);
        let open = |slot: StreamSlot| {
            Box::pin(event_stream(
                bus.subscribe(),
                Audience::Admin,
                StreamFilter::All,
                Duration::from_secs(15),
                shutdown.clone(),
                clock(),
                StreamGuard::none().with_slot(slot),
            ))
        };
        let mut stream = open(slots.acquire(&limits).unwrap());
        stream.next().await.unwrap().unwrap();
        assert!(slots.acquire(&limits).is_none());
        drop(stream); // the client went away
        assert_eq!(slots.count("session:x"), 0);
        let mut stream = open(slots.acquire(&limits).unwrap());
        stream.next().await.unwrap().unwrap();
        stop.send(true).unwrap();
        assert!(stream.next().await.is_none(), "ended by shutdown");
        assert_eq!(
            slots.count("session:x"),
            0,
            "released when the stream ended"
        );
    }

    #[test]
    fn revocations_debug_hides_digests() {
        let printed = format!(
            "{:?} {:?}",
            Revocation::Session("5e55".repeat(16)),
            Revocation::Staff([0xab; 32])
        );
        assert_eq!(
            format!("{:?}", Revocation::StaffAccount("acct-1".into())),
            "StaffAccount(\"acct-1\")"
        );
        assert!(
            !printed.contains("5e55") && !printed.contains("171"),
            "{printed}"
        );
    }

    #[tokio::test]
    async fn response_headers() {
        let response = sse_response(futures::stream::empty());
        let h = response.headers();
        assert_eq!(h[header::CONTENT_TYPE], "text/event-stream");
        assert_eq!(h[header::CACHE_CONTROL], "no-cache, no-transform");
        assert_eq!(h["x-accel-buffering"], "no");
    }

    #[tokio::test(start_paused = true)]
    async fn diagnosis_stream_emits_three_events_and_releases_slot() {
        let slots = Arc::new(StreamSlots::default());
        let limits = [("diagnosis:127.0.0.1".to_owned(), 1)];
        let (_stop, shutdown) = watch::channel(false);
        let slot = slots.acquire(&limits).unwrap();
        let mut stream = Box::pin(diagnosis_stream(shutdown, clock(), slot));

        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            ": connected\n\n"
        );
        assert_eq!(slots.count("diagnosis:127.0.0.1"), 1);

        let started = Instant::now();
        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            "event: diagnosis\ndata: {\"at\":\"2026-11-03T01:02:03.000Z\",\"sequence\":1}\n\n"
        );
        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            "event: diagnosis\ndata: {\"at\":\"2026-11-03T01:02:03.000Z\",\"sequence\":2}\n\n"
        );
        assert!(started.elapsed() >= Duration::from_millis(500));
        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            "event: diagnosis\ndata: {\"at\":\"2026-11-03T01:02:03.000Z\",\"sequence\":3}\n\n"
        );
        assert!(started.elapsed() >= Duration::from_secs(1));
        assert!(stream.next().await.is_none());
        drop(stream);
        assert_eq!(slots.count("diagnosis:127.0.0.1"), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn diagnosis_stream_ends_on_shutdown_and_releases_slot() {
        let slots = Arc::new(StreamSlots::default());
        let limits = [("diagnosis:127.0.0.1".to_owned(), 1)];
        let (stop, shutdown) = watch::channel(false);
        let slot = slots.acquire(&limits).unwrap();
        let mut stream = Box::pin(diagnosis_stream(shutdown, clock(), slot));

        assert_eq!(
            text(stream.next().await.unwrap().unwrap()),
            ": connected\n\n"
        );
        assert!(text(stream.next().await.unwrap().unwrap()).contains("\"sequence\":1"));
        stop.send(true).unwrap();
        assert!(stream.next().await.is_none());
        drop(stream);
        assert_eq!(slots.count("diagnosis:127.0.0.1"), 0);
    }
}
