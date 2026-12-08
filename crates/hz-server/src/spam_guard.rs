//! Bounded, zero-plaintext in-memory duplicate letter guard.
//!
//! Stores only per-process HMAC-SHA-256 digests (`[u8; 32]`) and timestamps so
//! no letter text or user identifier ever sits in memory. Only *confirmed*
//! letters are recorded: cancelling a draft or revising one never triggers a
//! false duplicate lock.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use chrono::{DateTime, Duration, Utc};
use ring::hmac::{self, Key};
use ring::rand::{SecureRandom, SystemRandom};

/// Same user confirming the identical normalized text again within 30 minutes.
const SAME_USER_WINDOW: Duration = Duration::minutes(30);
/// Identical normalized text confirmed across users 3+ times within 10 minutes.
const GLOBAL_WINDOW: Duration = Duration::minutes(10);
const GLOBAL_DUPLICATE_THRESHOLD: usize = 3;
/// Upper bound on cached digests to keep memory strictly bounded.
const MAX_ENTRIES: usize = 4_096;

#[derive(Default)]
struct GuardState {
    /// `HMAC(salt, "u:" + user_id + ":" + text_hash)` -> last confirmed time.
    by_user: HashMap<[u8; 32], DateTime<Utc>>,
    /// `HMAC(salt, "t:" + normalized_text)` -> recent confirmation timestamps.
    by_text: HashMap<[u8; 32], VecDeque<DateTime<Utc>>>,
}

impl GuardState {
    fn prune(&mut self, now: DateTime<Utc>) {
        let user_cutoff = now - SAME_USER_WINDOW;
        self.by_user.retain(|_, ts| *ts >= user_cutoff);
        let global_cutoff = now - GLOBAL_WINDOW;
        self.by_text.retain(|_, times| {
            while times.front().is_some_and(|t| *t < global_cutoff) {
                times.pop_front();
            }
            !times.is_empty()
        });
    }

    fn enforce_cap(&mut self) {
        if self.by_user.len() > MAX_ENTRIES {
            // Drop oldest entries so memory stays bounded under flood.
            let mut entries: Vec<([u8; 32], DateTime<Utc>)> =
                self.by_user.iter().map(|(k, v)| (*k, *v)).collect();
            entries.sort_by_key(|(_, ts)| *ts);
            let drop_n = entries.len().saturating_sub(MAX_ENTRIES / 2);
            for (k, _) in entries.into_iter().take(drop_n) {
                self.by_user.remove(&k);
            }
        }
        if self.by_text.len() > MAX_ENTRIES {
            let mut entries: Vec<([u8; 32], DateTime<Utc>)> = self
                .by_text
                .iter()
                .filter_map(|(k, q)| q.back().map(|ts| (*k, *ts)))
                .collect();
            entries.sort_by_key(|(_, ts)| *ts);
            let drop_n = entries.len().saturating_sub(MAX_ENTRIES / 2);
            for (k, _) in entries.into_iter().take(drop_n) {
                self.by_text.remove(&k);
            }
        }
    }
}

/// Process-local salted digest cache for recent duplicate-letter spam checks.
pub struct SpamGuard {
    key: Key,
    state: Mutex<GuardState>,
}

impl Default for SpamGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl SpamGuard {
    pub fn new() -> Self {
        let mut salt = [0u8; 32];
        let rng = SystemRandom::new();
        let _ = rng.fill(&mut salt);
        Self {
            key: Key::new(hmac::HMAC_SHA256, &salt),
            state: Mutex::new(GuardState::default()),
        }
    }

    fn normalize(text: &str) -> String {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    fn text_digest(&self, text: &str) -> [u8; 32] {
        let normalized = Self::normalize(text);
        let mut ctx = hmac::Context::with_key(&self.key);
        ctx.update(b"t:");
        ctx.update(normalized.as_bytes());
        let tag = ctx.sign();
        let mut out = [0u8; 32];
        out.copy_from_slice(tag.as_ref());
        out
    }

    fn user_text_digest(&self, user_id: &str, text_digest: &[u8; 32]) -> [u8; 32] {
        let mut ctx = hmac::Context::with_key(&self.key);
        ctx.update(b"u:");
        ctx.update(user_id.as_bytes());
        ctx.update(b":");
        ctx.update(text_digest);
        let tag = ctx.sign();
        let mut out = [0u8; 32];
        out.copy_from_slice(tag.as_ref());
        out
    }

    /// True when `text` matches a letter the same user confirmed in the last
    /// 30 minutes, OR was confirmed 3+ times globally in the last 10 minutes.
    pub fn check_duplicate(&self, user_id: &str, text: &str, now: DateTime<Utc>) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let text_hash = self.text_digest(text);
        let user_hash = self.user_text_digest(user_id, &text_hash);
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let user_cutoff = now - SAME_USER_WINDOW;
        if guard
            .by_user
            .get(&user_hash)
            .is_some_and(|ts| *ts >= user_cutoff)
        {
            return true;
        }
        let global_cutoff = now - GLOBAL_WINDOW;
        if let Some(times) = guard.by_text.get(&text_hash) {
            let recent = times.iter().filter(|ts| **ts >= global_cutoff).count();
            if recent >= GLOBAL_DUPLICATE_THRESHOLD {
                return true;
            }
        }
        false
    }

    /// Records a *confirmed* letter's salted digest. Never called on drafts.
    pub fn record_confirmed(&self, user_id: &str, text: &str, now: DateTime<Utc>) {
        if text.trim().is_empty() {
            return;
        }
        let text_hash = self.text_digest(text);
        let user_hash = self.user_text_digest(user_id, &text_hash);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.prune(now);
        guard.by_user.insert(user_hash, now);
        guard.by_text.entry(text_hash).or_default().push_back(now);
        guard.enforce_cap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_same_user_duplicate_within_window_and_expires() {
        let guard = SpamGuard::new();
        let t0 = Utc::now();
        let text = "오늘 회사에서 너무 지치고 힘들어서 이야기할 곳이 필요해요.";
        assert!(!guard.check_duplicate("u1", text, t0));
        guard.record_confirmed("u1", text, t0);
        // Same user with different spacing within 30m -> flagged.
        assert!(guard.check_duplicate(
            "u1",
            "  오늘  회사에서 너무 지치고 힘들어서   이야기할 곳이 필요해요. ",
            t0 + Duration::minutes(5)
        ));
        // Different user once -> not flagged.
        assert!(!guard.check_duplicate("u2", text, t0 + Duration::minutes(5)));
        // Same user after 31m -> expired, allowed again.
        assert!(!guard.check_duplicate("u1", text, t0 + Duration::minutes(31)));
    }

    #[test]
    fn detects_global_copy_paste_flood_across_accounts() {
        let guard = SpamGuard::new();
        let t0 = Utc::now();
        let spam = "무료 이벤트 참여하시고 특별 혜택을 받아가세요 오늘 한정입니다.";
        for (i, uid) in ["u1", "u2", "u3"].into_iter().enumerate() {
            assert!(!guard.check_duplicate(uid, spam, t0 + Duration::seconds(i as i64)));
            guard.record_confirmed(uid, spam, t0 + Duration::seconds(i as i64));
        }
        // 4th distinct account within 10m -> caught!
        assert!(guard.check_duplicate("u4", spam, t0 + Duration::minutes(2)));
        // After 11m -> expired!
        assert!(!guard.check_duplicate("u4", spam, t0 + Duration::minutes(11)));
    }
}
