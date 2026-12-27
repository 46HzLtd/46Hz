//! In-memory sliding-window-log rate limiter (v0.2.2 `lib/safety/rate-limit.ts`
//! parity, spec-domain §8): at most [`MAX_KEYS`] keys, blocked hits are not
//! recorded, limits are read from live settings at every call. A success
//! never clears a key, so a valid credential cannot be used to reset a guessing
//! budget: failed and successful attempts count alike, or a success takes back
//! nothing but its own hit ([`RateLimiter::give_back`]).
//!
//! # Key vocabulary (contract §4/§9/§11)
//!
//! | key | rule (live settings) | where |
//! |---|---|---|
//! | `admin_login:<ip>` | [`RateRule::AdminLogin`] | three-word sign-in `POST /admin/login` (right words do not count) and passphrase self-rotation `POST /admin/account/passphrase` (both verify the account's three words) |
//! | `admin_login:staff:<account>` | [`RateRule::AdminLogin`] | the same sign-in on a browser that account signed in on last and lately, instead of the address |
//! | `staff_words:<account>:<version>` | [`RateRule::AdminLogin`] | right words at `POST /admin/login`: whoever knows them but has no code cannot go on for ever |
//! | `staff_code:<account>:<version>` | [`RateRule::AdminLogin`] | every try at an authenticator code once the account is known (`POST /admin/login/code` with a ticket, `/admin/session/unlock`, `/admin/account/authenticator` and its `/confirm`) |
//! | `staff_code_alone:<ip>`, `staff_code_alone:staff:<account>` on a browser that account signed in on last and lately | sixty times [`RateRule::AdminLogin`]'s budget | `POST /admin/login/code` with the code alone: a flood ends here, guessing far earlier ([`crate::staff::code_alone`]) |
//! | `staff_code_wrong:<account>:<version>` | four times [`RateRule::AdminLogin`]'s budget in 24 hours | the wrong ones among them (`staff::authenticator`) |
//! | `restore_session:<ip>` | [`RateRule::AdminLogin`] | `POST /session/recover` |
//! | `onboard:<ip>` | [`RateRule::AdminLogin`] | `POST /session/onboard` |
//! | `rotate_code:<userId>` | [`RateRule::AdminLogin`] | `POST /session/rotate-code` |
//! | `diagnosis:<ip>` | [`RateRule::WriteLetter`] | `GET /diagnosis` |
//! | `my_records:<userId>` | [`RateRule::WriteLetter`] | `GET /session/records` |
//! | `mailbox:<userId>` | [`RateRule::WriteLetter`] | `GET /session/mailbox` (its deletion is never refused) |
//! | `write_letter:<userId>` | [`RateRule::WriteLetter`] | `POST /letters/preview` |
//! | `confirm_letter:<userId>` | [`RateRule::WriteLetter`] | `POST /letters` |
//! | `comment:<userId>` | [`RateRule::WriteLetter`] | `POST /letters/{id}/comments` |
//! | `writing_sparks:<userId>` | [`RateRule::WriteLetter`] | `POST /ai/writing-sparks` |
//! | `ai_anonymize:<userId>` | [`RateRule::WriteLetter`] | `POST /ai/anonymize` |
//! | `coach_reply:<userId>` | [`RateRule::CoachReply`] | `POST /replies/coach` |
//! | `submit_reply:<userId>` | [`RateRule::WriteLetter`] | `POST /replies` |
//! | `staff_push:<accountId>` | 20 in a minute | `POST /admin/account/push`, `POST /admin/account/push/test` |
//! | `ai_day:<userId>` | `aiMaxPerUserDaily` in 24 hours; beyond it the request goes on without the external AI | [`AppState::take_ai_allowance`](crate::state::AppState::take_ai_allowance): letters, replies, coach, sparks, translations |
//! | `ai_match_day:<userId>` | the same, counted apart | the ranking of `GET /reply-pool` |
//! | `claim:<userId>` | [`RateRule::Claim`] | `POST /letters/{id}/claim` |
//! | `claim_client:<ip>` | [`RateRule::ClaimClient`] | `POST /letters/{id}/claim` (after `claim:<userId>`) |
//!
//! `<ip>` is [`crate::client_ip::ClientIp::key`]: IPv4 addresses (also those
//! mapped into or embedded in IPv6: 6to4, NAT64, Teredo, ...) as is, other
//! IPv6 addresses grouped by their /64 prefix. The IP-keyed rules
//! (`admin_login`, `staff_code_alone`, `restore_session`, `onboard`,
//! `claim_client`, `diagnosis`) additionally count the client's IPv6 /48 (`admin_login:2001:db8:1::/48`,
//! see [`RateLimiter::enforce_client`]) against [`AGGREGATE_FACTOR`] times
//! the per-key budget, because one /48 holds 65,536 /64s.
//!
//! `claim_client` is what bounds the reply leases one address can hold: a
//! lease is active only while its last claim or refresh is younger than the
//! lease window, so the claim calls of an address inside one window are an
//! upper bound of the leases it holds, whatever the number of accounts.
//!
//! # Eviction
//!
//! Every entry remembers the window it was last checked with. When a new key
//! arrives while [`MAX_KEYS`] are stored, entries whose newest hit is outside
//! *their own* window are dropped first; only then the oldest keys (insertion
//! order) that are not blocked are dropped until there is room. A short-window
//! check can therefore never wipe a key that is still blocked under a longer
//! window, and a flood of fresh keys can never release a blocked one: when
//! every stored key is blocked the new key is refused (`429`) instead. The day
//! of wrong codes of a staff account (`staff_code_wrong`) is kept like a
//! blocked one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

use hz_core::EditableSystemSettings;

use crate::client_ip::ClientIp;
use crate::error::{ApiError, ApiResult};

pub const MAX_KEYS: usize = 100_000;
/// Budget of a client's IPv6 /48 aggregate as a multiple of the per-/64
/// budget of the same rule.
pub const AGGREGATE_FACTOR: u32 = 16;

/// Which live-settings limits a key uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateRule {
    AdminLogin,
    WriteLetter,
    CoachReply,
    /// Reply-pool claims (`claimMaxRequests` / `claimWindowSeconds`).
    Claim,
    /// Reply-pool claims and refreshes of one client address
    /// (`claimMaxPerClient` per lease window, `leaseDurationMinutes`).
    ClaimClient,
}

impl RateRule {
    /// `(max requests, window seconds)` from live settings.
    pub fn limits(self, settings: &EditableSystemSettings) -> (u32, u32) {
        match self {
            RateRule::AdminLogin => (
                settings.admin_login_max_requests,
                settings.admin_login_window_seconds,
            ),
            RateRule::WriteLetter => (
                settings.write_letter_max_requests,
                settings.write_letter_window_seconds,
            ),
            RateRule::CoachReply => (
                settings.coach_reply_max_requests,
                settings.coach_reply_window_seconds,
            ),
            RateRule::Claim => (settings.claim_max_requests, settings.claim_window_seconds),
            RateRule::ClaimClient => (
                settings.claim_max_per_client,
                settings.lease_duration_minutes.saturating_mul(60),
            ),
        }
    }
}

/// Key builders (the prefix vocabulary is part of the contract, see the
/// module docs).
pub mod keys {
    /// What the keys of [`staff_code_wrong`] begin with.
    pub const STAFF_CODE_WRONG: &str = "staff_code_wrong:";

    /// `source`: the address, or [`staff_browser`].
    pub fn admin_login(source: &str) -> String {
        format!("admin_login:{source}")
    }
    /// Requests to sign in with the code alone, whatever became of them.
    /// `source`: the address, or [`staff_browser`].
    pub fn staff_code_alone(source: &str) -> String {
        format!("staff_code_alone:{source}")
    }
    /// The source of requests from a browser this account signed in on last:
    /// nobody on the same network can use its budget up.
    pub fn staff_browser(account_id: &str) -> String {
        format!("staff:{account_id}")
    }
    /// One staff account's right words; a reset starts afresh.
    pub fn staff_words(account_id: &str, credential_version: i64) -> String {
        format!("staff_words:{account_id}:{credential_version}")
    }
    /// One staff account's authenticator codes; a reset (a new credential
    /// version) starts afresh.
    pub fn staff_code(account_id: &str, credential_version: i64) -> String {
        format!("staff_code:{account_id}:{credential_version}")
    }
    pub fn staff_code_wrong(account_id: &str, credential_version: i64) -> String {
        format!("{STAFF_CODE_WRONG}{account_id}:{credential_version}")
    }
    pub fn restore_session(ip: &str) -> String {
        format!("restore_session:{ip}")
    }
    pub fn onboard(ip: &str) -> String {
        format!("onboard:{ip}")
    }
    pub fn rotate_code(user_id: &str) -> String {
        format!("rotate_code:{user_id}")
    }
    pub fn diagnosis(ip: &str) -> String {
        format!("diagnosis:{ip}")
    }
    pub fn my_records(user_id: &str) -> String {
        format!("my_records:{user_id}")
    }
    pub fn mailbox(user_id: &str) -> String {
        format!("mailbox:{user_id}")
    }
    pub fn write_letter(user_id: &str) -> String {
        format!("write_letter:{user_id}")
    }
    pub fn confirm_letter(user_id: &str) -> String {
        format!("confirm_letter:{user_id}")
    }
    pub fn comment(user_id: &str) -> String {
        format!("comment:{user_id}")
    }
    pub fn coach_reply(user_id: &str) -> String {
        format!("coach_reply:{user_id}")
    }
    pub fn submit_reply(user_id: &str) -> String {
        format!("submit_reply:{user_id}")
    }
    pub fn writing_sparks(user_id: &str) -> String {
        format!("writing_sparks:{user_id}")
    }
    pub fn ai_anonymize(user_id: &str) -> String {
        format!("ai_anonymize:{user_id}")
    }
    pub fn translate(user_id: &str) -> String {
        format!("translate:{user_id}")
    }
    /// Calls about the alerts outside the console, by staff account.
    pub fn staff_push(account_id: &str) -> String {
        format!("staff_push:{account_id}")
    }
    /// What one person's writing and reading may ask of the external AI in a
    /// day.
    pub fn ai_day(user_id: &str) -> String {
        format!("ai_day:{user_id}")
    }
    /// The same for the ranking of the reply pool, which asks by itself
    /// whenever the pool is read: it must not use up what a person needs.
    pub fn ai_match_day(user_id: &str) -> String {
        format!("ai_match_day:{user_id}")
    }
    pub fn claim(user_id: &str) -> String {
        format!("claim:{user_id}")
    }
    pub fn claim_client(ip: &str) -> String {
        format!("claim_client:{ip}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateDecision {
    pub allowed: bool,
    pub remaining: u32,
    /// Blocked: ms until the oldest hit leaves the window. Allowed: the window.
    pub reset_ms: u64,
}

impl RateDecision {
    /// `ceil(reset_ms / 1000)`, at least 1.
    pub fn retry_after_secs(&self) -> u64 {
        self.reset_ms.div_ceil(1000).max(1)
    }
}

#[derive(Debug)]
struct Entry {
    hits: Vec<i64>,
    /// Insertion order (oldest-first eviction).
    seq: u64,
    /// Newest hit + this entry's own window: stale once `<= now`.
    expires_at: i64,
}

#[derive(Debug, Default)]
struct Inner {
    entries: HashMap<String, Entry>,
    /// Insertion order (`seq` → key) of every entry.
    order: BTreeMap<u64, String>,
    /// `seq` of the entries that are not blocked, for oldest-first eviction.
    /// An entry is blocked when its last check left it at its limit: the next
    /// hit is refused until the window moves on, so it is not evictable.
    evictable: BTreeSet<u64>,
    /// `(expires_at, seq)` of every entry, for stale-first eviction.
    expiry: BTreeSet<(i64, u64)>,
    next_seq: u64,
}

#[derive(Debug)]
pub struct RateLimiter {
    inner: Mutex<Inner>,
    origin: tokio::time::Instant,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            origin: tokio::time::Instant::now(),
        }
    }

    fn now_ms(&self) -> i64 {
        i64::try_from(self.origin.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Checks (and on success records) one hit at the monotonic "now".
    pub fn check(&self, key: &str, max: u32, window_seconds: u32) -> RateDecision {
        self.check_at(key, max, u64::from(window_seconds) * 1000, self.now_ms())
    }

    /// [`RateLimiter::check`] at an explicit millisecond timestamp.
    pub fn check_at(&self, key: &str, max: u32, window_ms: u64, now_ms: i64) -> RateDecision {
        let window = i64::try_from(window_ms).unwrap_or(i64::MAX);
        let window_start = now_ms.saturating_sub(window);
        let mut inner = self.lock();
        if !inner.entries.contains_key(key)
            && inner.entries.len() >= MAX_KEYS
            && !inner.evict(now_ms)
        {
            // Every stored key is blocked right now: refuse the newcomer
            // rather than release anyone's block.
            return RateDecision {
                allowed: false,
                remaining: 0,
                reset_ms: inner.next_release(now_ms),
            };
        }
        let mut active: Vec<i64> = inner
            .entries
            .get(key)
            .map(|e| {
                e.hits
                    .iter()
                    .copied()
                    .filter(|t| *t > window_start)
                    .collect()
            })
            .unwrap_or_default();
        let max_hits = usize::try_from(max).unwrap_or(usize::MAX);
        if active.len() >= max_hits {
            let reset = active
                .first()
                .map(|first| (first + window - now_ms).max(0))
                .unwrap_or(0);
            inner.store(key, active, window, true);
            return RateDecision {
                allowed: false,
                remaining: 0,
                reset_ms: u64::try_from(reset).unwrap_or(0),
            };
        }
        active.push(now_ms);
        let remaining = max.saturating_sub(u32::try_from(active.len()).unwrap_or(u32::MAX));
        let blocked = active.len() >= max_hits;
        inner.store(key, active, window, blocked);
        RateDecision {
            allowed: true,
            remaining,
            reset_ms: window_ms,
        }
    }

    /// Whether [`Self::check`] would refuse `key` right now, without counting
    /// anything: for a budget that only failures use up. `None` while there
    /// is room.
    pub fn refusal(&self, key: &str, max: u32, window_seconds: u32) -> Option<RateDecision> {
        let (now, window) = (self.now_ms(), i64::from(window_seconds) * 1000);
        let inner = self.lock();
        let active: Vec<i64> = inner
            .entries
            .get(key)?
            .hits
            .iter()
            .copied()
            .filter(|t| *t > now.saturating_sub(window))
            .collect();
        if active.len() < usize::try_from(max).unwrap_or(usize::MAX) {
            return None;
        }
        let reset = active.first().map_or(0, |first| first + window - now);
        Some(RateDecision {
            allowed: false,
            remaining: 0,
            reset_ms: u64::try_from(reset).unwrap_or(0),
        })
    }

    /// Checks `key` against `rule`'s live limits: `429 RATE_LIMITED` with
    /// `Retry-After` when blocked.
    pub fn enforce(
        &self,
        key: &str,
        rule: RateRule,
        settings: &EditableSystemSettings,
    ) -> ApiResult<RateDecision> {
        let (max, window) = rule.limits(settings);
        let decision = self.check(key, max, window);
        if decision.allowed {
            Ok(decision)
        } else {
            Err(ApiError::rate_limited(decision.retry_after_secs()))
        }
    }

    /// [`RateLimiter::check`] for what a client's address may do: `key` builds
    /// the per-client key (`keys::admin_login` ...) from the client's
    /// [`ClientIp::key`]; an IPv6 client is then also counted under its /48
    /// ([`ClientIp::aggregate_key`]) with [`AGGREGATE_FACTOR`] times the
    /// budget, so rotating through the /64s of one allocation does not
    /// multiply the guessing budget. A request refused at its own key is not
    /// counted in the aggregate.
    pub fn check_client(
        &self,
        key: fn(&str) -> String,
        client: &ClientIp,
        max: u32,
        window_seconds: u32,
    ) -> RateDecision {
        let own = self.check(&key(&client.key()), max, window_seconds);
        let Some(prefix) = client.aggregate_key().filter(|_| own.allowed) else {
            return own;
        };
        let max = max.saturating_mul(AGGREGATE_FACTOR);
        let all = self.check(&key(&prefix), max, window_seconds);
        if all.allowed { own } else { all }
    }

    /// The same for an IP-keyed credential rule.
    pub fn enforce_client(
        &self,
        key: fn(&str) -> String,
        client: &ClientIp,
        rule: RateRule,
        settings: &EditableSystemSettings,
    ) -> ApiResult<RateDecision> {
        let (max, window) = rule.limits(settings);
        let decision = self.check_client(key, client, max, window);
        if decision.allowed {
            Ok(decision)
        } else {
            Err(ApiError::rate_limited(decision.retry_after_secs()))
        }
    }

    /// Takes back the newest hit of `key`: the request turned out not to be
    /// what its rule is there to limit.
    pub fn give_back(&self, key: &str) {
        let mut inner = self.lock();
        let Some(entry) = inner.entries.get(key) else {
            return;
        };
        let mut hits = entry.hits.clone();
        let window = hits
            .last()
            .map_or(0, |newest| entry.expires_at.saturating_sub(*newest));
        hits.pop();
        inner.store(key, hits, window, false);
    }

    /// The same for both keys of [`RateLimiter::enforce_client`].
    pub fn give_back_client(&self, key: fn(&str) -> String, client: &ClientIp) {
        self.give_back(&key(&client.key()));
        if let Some(prefix) = client.aggregate_key() {
            self.give_back(&key(&prefix));
        }
    }

    /// Forgets one key (test harness only).
    #[cfg(any(test, feature = "testing"))]
    pub fn forget(&self, key: &str) {
        let mut inner = self.lock();
        if let Some(entry) = inner.entries.remove(key) {
            inner.order.remove(&entry.seq);
            inner.evictable.remove(&entry.seq);
            inner.expiry.remove(&(entry.expires_at, entry.seq));
        }
    }

    /// Forgets every key (tests and tools; never called on a successful
    /// login or recovery).
    pub fn clear(&self) {
        *self.lock() = Inner::default();
    }

    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Inner {
    /// Re-setting an existing key keeps its insertion position (JS `Map`) and
    /// moves its expiry to `newest hit + window`.
    fn store(&mut self, key: &str, hits: Vec<i64>, window: i64, blocked: bool) {
        // A day of wrong codes must not be washed out by a flood of other keys.
        // There are only as many of these as staff accounts.
        let blocked = blocked || key.starts_with(keys::STAFF_CODE_WRONG);
        let expires_at = hits
            .last()
            .map_or(i64::MIN, |newest| newest.saturating_add(window));
        if let Some(entry) = self.entries.get_mut(key) {
            self.expiry.remove(&(entry.expires_at, entry.seq));
            self.expiry.insert((expires_at, entry.seq));
            if blocked {
                self.evictable.remove(&entry.seq);
            } else {
                self.evictable.insert(entry.seq);
            }
            entry.hits = hits;
            entry.expires_at = expires_at;
            return;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.order.insert(seq, key.to_owned());
        self.expiry.insert((expires_at, seq));
        if !blocked {
            self.evictable.insert(seq);
        }
        self.entries.insert(
            key.to_owned(),
            Entry {
                hits,
                seq,
                expires_at,
            },
        );
    }

    fn remove_seq(&mut self, seq: u64) {
        if let Some(key) = self.order.remove(&seq)
            && let Some(entry) = self.entries.remove(&key)
        {
            self.expiry.remove(&(entry.expires_at, entry.seq));
            self.evictable.remove(&entry.seq);
        }
    }

    /// Drops entries whose newest hit left *their own* window, then the
    /// oldest keys that are not blocked until there is room for one more.
    /// `false` when every remaining key is blocked (nothing was made room
    /// for).
    fn evict(&mut self, now_ms: i64) -> bool {
        while let Some(&(expires_at, seq)) = self.expiry.first() {
            if expires_at > now_ms {
                break;
            }
            self.remove_seq(seq);
        }
        while self.entries.len() >= MAX_KEYS {
            let Some(&seq) = self.evictable.first() else {
                return false;
            };
            self.remove_seq(seq);
        }
        true
    }

    /// Milliseconds until the first stored entry goes stale (the earliest a
    /// full limiter can take a new key again).
    fn next_release(&self, now_ms: i64) -> u64 {
        let left = self.expiry.first().map_or(0, |&(expires_at, _)| {
            expires_at.saturating_sub(now_ms).max(0)
        });
        u64::try_from(left).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_down_and_blocks() {
        let rl = RateLimiter::new();
        let r: Vec<_> = (0..3).map(|_| rl.check_at("k", 3, 10_000, 1_000)).collect();
        assert_eq!(
            r.iter().map(|d| d.remaining).collect::<Vec<_>>(),
            vec![2, 1, 0]
        );
        assert!(r.iter().all(|d| d.allowed && d.reset_ms == 10_000));
        let blocked = rl.check_at("k", 3, 10_000, 4_000);
        assert!(!blocked.allowed);
        assert_eq!(blocked.reset_ms, 7_000);
        assert_eq!(blocked.retry_after_secs(), 7);
    }

    #[test]
    fn window_slides_and_blocked_hits_are_not_recorded() {
        let rl = RateLimiter::new();
        assert!(rl.check_at("k", 1, 5_000, 0).allowed);
        assert!(!rl.check_at("k", 1, 5_000, 1_000).allowed);
        let again = rl.check_at("k", 1, 5_000, 6_000);
        assert!(again.allowed, "blocked hit at 1s did not extend the window");
        assert_eq!(again.remaining, 0);
        assert!(!rl.check_at("k", 1, 5_000, 6_001).allowed);
        rl.clear();
        assert!(rl.is_empty());
        assert!(rl.check_at("k", 1, 5_000, 6_002).allowed, "clear re-allows");
    }

    #[test]
    fn flooding_evicts_the_oldest_keys() {
        let rl = RateLimiter::new();
        for i in 0..(MAX_KEYS + 5) {
            // One hit of five: live, but not blocked.
            rl.check_at(&format!("flood:key:{i}"), 5, 60_000, 0);
        }
        assert!(rl.len() <= MAX_KEYS);
        assert!(
            rl.check_at("flood:key:0", 1, 60_000, 100).allowed,
            "oldest key was evicted"
        );
        assert!(
            !rl.check_at(&format!("flood:key:{}", MAX_KEYS + 4), 1, 60_000, 100)
                .allowed,
            "newest key is still limited"
        );
        let inner = rl.lock();
        assert_eq!(inner.entries.len(), inner.order.len());
        assert_eq!(inner.entries.len(), inner.expiry.len());
        assert!(
            inner
                .evictable
                .iter()
                .all(|seq| inner.order.contains_key(seq))
        );
    }

    #[test]
    fn a_key_flood_never_releases_a_blocked_key() {
        const WINDOW: u64 = 300_000;
        let rl = RateLimiter::new();
        for _ in 0..5 {
            assert!(rl.check_at("restore_session:x", 5, WINDOW, 0).allowed);
        }
        assert!(!rl.check_at("restore_session:x", 5, WINDOW, 1).allowed);
        // Every flood key carries the same timestamp, so nothing is stale
        // and the limiter must drop something live to take them all.
        for i in 0..(MAX_KEYS + 5) {
            rl.check_at(&format!("flood:{i}"), 5, WINDOW, 2);
        }
        assert!(rl.len() <= MAX_KEYS);
        assert!(
            !rl.check_at("restore_session:x", 5, WINDOW, 3).allowed,
            "the blocked key survived the flood"
        );
        assert!(
            rl.check_at("restore_session:x", 5, WINDOW, 300_001).allowed,
            "its window still ends the block"
        );
    }

    #[test]
    fn a_limiter_full_of_blocked_keys_refuses_new_ones() {
        const WINDOW: u64 = 60_000;
        let rl = RateLimiter::new();
        for i in 0..MAX_KEYS {
            // One hit of one: blocked until the window moves on.
            let at = i64::try_from(i).unwrap();
            assert!(rl.check_at(&format!("blocked:{i}"), 1, WINDOW, at).allowed);
        }
        assert_eq!(rl.len(), MAX_KEYS);
        let refused = rl.check_at("newcomer", 5, WINDOW, 1_000);
        assert!(!refused.allowed);
        assert_eq!(refused.remaining, 0);
        assert_eq!(refused.reset_ms, 59_000, "until the first block lapses");
        assert_eq!(rl.len(), MAX_KEYS, "nothing was evicted");
        assert!(!rl.lock().entries.contains_key("newcomer"));
        assert!(!rl.check_at("blocked:0", 1, WINDOW, 1_000).allowed);
        assert!(
            rl.check_at("newcomer", 5, WINDOW, 60_000).allowed,
            "room again once a block lapsed"
        );
    }

    #[test]
    fn ipv6_clients_share_a_48_aggregate_budget() {
        let mut s = EditableSystemSettings::factory();
        s.admin_login_max_requests = 2;
        let rl = RateLimiter::new();
        let client = |ip: &str| ClientIp {
            ip: Some(ip.parse().unwrap()),
            port: None,
            peer: None,
            forwarded: false,
            proxied: false,
            server: None,
        };
        let attempt = |ip: &str| {
            rl.enforce_client(keys::restore_session, &client(ip), RateRule::AdminLogin, &s)
        };
        // Sixteen /64s of one /48 spend their own budgets (2 each)...
        for n in 0..AGGREGATE_FACTOR {
            for _ in 0..2 {
                assert!(attempt(&format!("2001:db8:4848:{n:x}::1")).is_ok());
            }
            assert!(
                attempt(&format!("2001:db8:4848:{n:x}::2")).is_err(),
                "each /64 is still limited on its own"
            );
        }
        // ...and the next, fresh /64 meets the spent /48 aggregate.
        let err = attempt("2001:db8:4848:10::1").unwrap_err();
        assert_eq!(err.code, hz_core::ErrorCode::RateLimited);
        assert!(err.retry_after.unwrap() >= 1);
        // Other /48s and IPv4 addresses are unaffected.
        assert!(attempt("2001:db8:4849::1").is_ok());
        assert!(attempt("198.51.100.7").is_ok());
        assert!(attempt("::ffff:198.51.100.7").is_ok());
        // The aggregate is per rule.
        let onboarding = rl.enforce_client(
            keys::onboard,
            &client("2001:db8:4848:10::1"),
            RateRule::AdminLogin,
            &s,
        );
        assert!(onboarding.is_ok());
    }

    #[test]
    fn what_is_given_back_counts_for_neither_key_of_a_client() {
        let s = EditableSystemSettings::factory();
        let rl = RateLimiter::new();
        for ip in ["2001:db8:4848:1::1", "198.51.100.7"] {
            let client = ClientIp {
                ip: Some(ip.parse().unwrap()),
                port: None,
                peer: None,
                forwarded: false,
                proxied: false,
                server: None,
            };
            let attempt =
                || rl.enforce_client(keys::admin_login, &client, RateRule::AdminLogin, &s);
            // Far more than the address and its /48 may have.
            for _ in 0..s.admin_login_max_requests * (AGGREGATE_FACTOR + 2) {
                assert!(attempt().is_ok());
                rl.give_back_client(keys::admin_login, &client);
            }
            // What stays counts, whatever is given back in between.
            for _ in 0..s.admin_login_max_requests - 1 {
                assert!(attempt().is_ok());
                assert!(attempt().is_ok());
                rl.give_back_client(keys::admin_login, &client);
            }
            assert!(attempt().is_ok());
            assert!(attempt().is_err());
        }
    }

    #[test]
    fn a_short_window_check_never_evicts_a_blocked_long_window_key() {
        let rl = RateLimiter::new();
        const LONG: u64 = 300_000;
        // An older filler key is the first eviction candidate by age.
        rl.check_at("filler:oldest", 5, LONG, 0);
        // `admin_login:x` is blocked under a 5-minute window.
        for _ in 0..2 {
            rl.check_at("admin_login:x", 2, LONG, 0);
        }
        assert!(!rl.check_at("admin_login:x", 2, LONG, 1_000).allowed);
        for i in 0..(MAX_KEYS - 2) {
            rl.check_at(&format!("filler:{i}"), 5, LONG, 0);
        }
        assert_eq!(rl.len(), MAX_KEYS);
        // 20 s later a new key with a 10 s window arrives: under the old rule
        // every entry older than 10 s (the blocked key included) was stale.
        assert!(rl.check_at("write_letter:u", 10, 10_000, 20_000).allowed);
        assert_eq!(rl.len(), MAX_KEYS);
        assert!(
            !rl.check_at("admin_login:x", 2, LONG, 21_000).allowed,
            "the blocked key survived"
        );
        assert!(
            !rl.lock().entries.contains_key("filler:oldest"),
            "the oldest live key was the one evicted"
        );
    }

    #[test]
    fn stale_entries_go_before_older_live_ones() {
        let rl = RateLimiter::new();
        rl.check_at("live:oldest", 5, 600_000, 0);
        for i in 0..(MAX_KEYS - 1) {
            // Ten-second windows: all stale by t = 20 s.
            rl.check_at(&format!("short:{i}"), 5, 10_000, 0);
        }
        assert_eq!(rl.len(), MAX_KEYS);
        rl.check_at("new", 5, 10_000, 20_000);
        assert_eq!(rl.len(), 2, "every stale entry was dropped at once");
        assert!(
            !rl.check_at("live:oldest", 1, 600_000, 20_001).allowed,
            "the oldest live entry was kept"
        );
    }

    #[test]
    fn retry_after_rounds_up() {
        let d = |ms| RateDecision {
            allowed: false,
            remaining: 0,
            reset_ms: ms,
        };
        assert_eq!(d(0).retry_after_secs(), 1);
        assert_eq!(d(1).retry_after_secs(), 1);
        assert_eq!(d(1001).retry_after_secs(), 2);
    }

    #[test]
    fn rules_read_live_settings() {
        let mut s = EditableSystemSettings::factory();
        s.admin_login_max_requests = 2;
        let rl = RateLimiter::new();
        assert!(rl.enforce("a", RateRule::AdminLogin, &s).is_ok());
        assert!(rl.enforce("a", RateRule::AdminLogin, &s).is_ok());
        let err = rl.enforce("a", RateRule::AdminLogin, &s).unwrap_err();
        assert_eq!(err.code, hz_core::ErrorCode::RateLimited);
        assert!(err.retry_after.unwrap() >= 1);
        assert_eq!(RateRule::CoachReply.limits(&s), (10, 60));
        assert_eq!(RateRule::Claim.limits(&s), (20, 300));
        assert_eq!(keys::onboard("1.2.3.4"), "onboard:1.2.3.4");
        assert_eq!(keys::claim("u1"), "claim:u1");
        assert_eq!(keys::claim_client("1.2.3.4"), "claim_client:1.2.3.4");
        assert_eq!(keys::comment("u1"), "comment:u1");
        assert_eq!(keys::rotate_code("u1"), "rotate_code:u1");
        assert_eq!(keys::my_records("u1"), "my_records:u1");
        assert_eq!(keys::mailbox("u1"), "mailbox:u1");
        assert_eq!(keys::confirm_letter("u1"), "confirm_letter:u1");
    }
}
