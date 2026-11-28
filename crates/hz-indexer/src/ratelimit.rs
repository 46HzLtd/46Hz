//! Light per-client-IP rate limiting (in memory, sliding-window counter).
//!
//! Each key keeps two counters (current and previous fixed window); the
//! estimate `previous * (1 - elapsed/window) + current` approximates a true
//! sliding window in O(1) memory per key. IPv6 clients are grouped by /64.
//! Addresses only live in this map; they are never logged or persisted.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

use crate::config::{ClientIpSource, IndexerConfig};

/// Upper bound of tracked keys; beyond it stale keys are pruned and, if the map
/// is still full, new keys are let through untracked (fail open).
pub const DEFAULT_MAX_KEYS: usize = 100_000;

/// Float slack of the `estimate + 1 <= limit` test, so a client that waits
/// exactly `Retry-After` is not rejected by rounding.
const EPSILON: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RateKey {
    V4([u8; 4]),
    /// First 64 bits of an IPv6 address.
    V6([u8; 8]),
}

impl RateKey {
    pub fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => RateKey::V4(v4.octets()),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => RateKey::V4(v4.octets()),
                None => {
                    let mut prefix = [0u8; 8];
                    prefix.copy_from_slice(&v6.octets()[..8]);
                    RateKey::V6(prefix)
                }
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    Limited { retry_after: Duration },
}

impl Decision {
    /// Whole seconds for `Retry-After` (at least 1).
    pub fn retry_after_seconds(retry_after: Duration) -> u64 {
        retry_after.as_secs_f64().ceil().max(1.0) as u64
    }
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    start: Instant,
    current: u32,
    previous: u32,
}

impl Bucket {
    fn roll(&mut self, now: Instant, window: Duration) {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= window * 2 {
            self.start = now;
            self.current = 0;
            self.previous = 0;
        } else if elapsed >= window {
            self.start += window;
            self.previous = self.current;
            self.current = 0;
        }
    }
}

#[derive(Debug)]
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    max_keys: usize,
    buckets: Mutex<HashMap<RateKey, Bucket>>,
}

impl RateLimiter {
    /// `limit` requests per `window` per key (`limit == 0` allows everything).
    pub fn new(limit: u32, window: Duration) -> Self {
        Self::with_max_keys(limit, window, DEFAULT_MAX_KEYS)
    }

    pub fn with_max_keys(limit: u32, window: Duration, max_keys: usize) -> Self {
        Self {
            limit,
            window: window.max(Duration::from_millis(1)),
            max_keys: max_keys.max(1),
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// `None` when the config disables rate limiting.
    pub fn from_config(config: &IndexerConfig) -> Option<Self> {
        (config.rate_limit_requests > 0)
            .then(|| Self::new(config.rate_limit_requests, config.rate_limit_window()))
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    /// Counts one request from `ip` at `now`; rejected requests are not counted.
    pub fn check(&self, ip: IpAddr, now: Instant) -> Decision {
        if self.limit == 0 {
            return Decision::Allowed;
        }
        let key = RateKey::from_ip(ip);
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if !buckets.contains_key(&key) && buckets.len() >= self.max_keys {
            Self::prune_locked(&mut buckets, now, self.window);
            if buckets.len() >= self.max_keys {
                return Decision::Allowed;
            }
        }
        let bucket = buckets.entry(key).or_insert(Bucket {
            start: now,
            current: 0,
            previous: 0,
        });
        bucket.roll(now, self.window);
        let elapsed = now.saturating_duration_since(bucket.start);
        let weight = (1.0 - elapsed.as_secs_f64() / self.window.as_secs_f64()).clamp(0.0, 1.0);
        let estimate = f64::from(bucket.previous) * weight + f64::from(bucket.current);
        if estimate + 1.0 > f64::from(self.limit) + EPSILON {
            Decision::Limited {
                retry_after: self.retry_after(bucket, elapsed),
            }
        } else {
            bucket.current += 1;
            Decision::Allowed
        }
    }

    /// Time until the estimate first lets one more request through (assuming
    /// no further accepted requests), rounded up to the millisecond.
    ///
    /// With `p` = previous, `c` = current, `L` = limit, window `W` and `t` the
    /// offset from the bucket start, a request fits when
    /// `p * (1 - t/W) + c + 1 <= L`:
    /// - `c + 1 <= L`: the decaying previous window must shrink to `L - 1 - c`,
    ///   reached at `t = W * (1 - (L - 1 - c) / p)` (before the window ends);
    /// - `c >= L`: not before the next window, where `c` becomes the decaying
    ///   previous count: `t = W + W * (1 - (L - 1) / c)` (at most `2W`, where
    ///   the bucket resets).
    fn retry_after(&self, bucket: &Bucket, elapsed: Duration) -> Duration {
        let window = self.window.as_secs_f64();
        let limit = f64::from(self.limit);
        let previous = f64::from(bucket.previous);
        let current = f64::from(bucket.current);
        let elapsed = elapsed.as_secs_f64();
        let at = if current + 1.0 <= limit {
            if previous > 0.0 {
                window * (1.0 - (limit - 1.0 - current) / previous)
            } else {
                elapsed
            }
        } else {
            window * (2.0 - (limit - 1.0) / current)
        };
        let wait = (at - elapsed).clamp(0.0, 2.0 * window);
        Duration::from_millis((wait * 1000.0).ceil() as u64)
    }

    /// Drops keys idle for two windows (called periodically).
    pub fn prune(&self, now: Instant) {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        Self::prune_locked(&mut buckets, now, self.window);
    }

    pub fn tracked_keys(&self) -> usize {
        self.buckets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn prune_locked(buckets: &mut HashMap<RateKey, Bucket>, now: Instant, window: Duration) {
        buckets.retain(|_, bucket| now.saturating_duration_since(bucket.start) < window * 2);
    }
}

/// The client IP used as the rate-limit key: the configured header, else the
/// socket peer.
///
/// For `X-Forwarded-For` this is the **right-most** entry of the last header
/// line: the address the nearest (trusted) proxy appended. Everything left of
/// it was sent by the client and is never used, so a client cannot pick its
/// own bucket. A malformed right-most entry falls back to the socket peer.
pub fn client_ip(
    headers: &HeaderMap,
    peer: Option<IpAddr>,
    source: ClientIpSource,
) -> Option<IpAddr> {
    let Some(name) = source.header_name() else {
        return peer;
    };
    let value = match source {
        ClientIpSource::XForwardedFor => headers
            .get_all(name)
            .iter()
            .next_back()
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.rsplit(',').next()),
        _ => headers.get(name).and_then(|value| value.to_str().ok()),
    };
    value.and_then(parse_forwarded_ip).or(peer)
}

fn parse_forwarded_ip(value: &str) -> Option<IpAddr> {
    let value = value.trim();
    value
        .parse::<IpAddr>()
        .ok()
        .or_else(|| value.parse::<SocketAddr>().ok().map(|addr| addr.ip()))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    const WINDOW: Duration = Duration::from_secs(60);

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    /// A rejection whose `retry_after` is `expected`, rounded up to the next
    /// millisecond at most.
    fn assert_wait(decision: Decision, expected: Duration) {
        match decision {
            Decision::Limited { retry_after } => assert!(
                retry_after >= expected && retry_after <= expected + Duration::from_millis(1),
                "retry_after {retry_after:?}, expected {expected:?}"
            ),
            Decision::Allowed => panic!("expected a rejection"),
        }
    }

    #[test]
    fn allows_up_to_the_limit_per_ip() {
        let limiter = RateLimiter::new(3, WINDOW);
        let t0 = Instant::now();
        for _ in 0..3 {
            assert_eq!(limiter.check(ip("192.0.2.1"), t0), Decision::Allowed);
        }
        // 3 in the current window: the next window starts with 3 * weight,
        // which drops to 2 one third into it (60s + 20s).
        assert_wait(limiter.check(ip("192.0.2.1"), t0), Duration::from_secs(80));
        assert_eq!(limiter.check(ip("192.0.2.2"), t0), Decision::Allowed);
        assert_eq!(limiter.tracked_keys(), 2);
        assert!(matches!(
            limiter.check(ip("192.0.2.1"), t0 + Duration::from_secs(79)),
            Decision::Limited { .. }
        ));
        assert_eq!(
            limiter.check(ip("192.0.2.1"), t0 + Duration::from_secs(80)),
            Decision::Allowed
        );
    }

    #[test]
    fn window_slides_instead_of_resetting() {
        let limiter = RateLimiter::new(3, WINDOW);
        let client = ip("192.0.2.1");
        let t0 = Instant::now();
        for _ in 0..3 {
            assert_eq!(limiter.check(client, t0), Decision::Allowed);
        }
        // Right after the fixed window rolls over the previous window still weighs fully.
        assert!(matches!(
            limiter.check(client, t0 + WINDOW),
            Decision::Limited { .. }
        ));
        // Halfway through: 3 * 0.5 + 0 = 1.5 → one more fits, a second does not.
        let half = t0 + WINDOW + WINDOW / 2;
        assert_eq!(limiter.check(client, half), Decision::Allowed);
        // Estimate 2.5 + 1 exceeds 3; 3 * (1 - t/60) + 1 + 1 <= 3 from t = 40s,
        // i.e. 10s later.
        assert_wait(limiter.check(client, half), WINDOW / 6);
        // Two idle windows later everything is forgotten.
        let later = t0 + WINDOW * 4;
        for _ in 0..3 {
            assert_eq!(limiter.check(client, later), Decision::Allowed);
        }
    }

    #[test]
    fn ipv6_is_grouped_by_64_prefix_and_mapped_v4_by_address() {
        let limiter = RateLimiter::new(1, WINDOW);
        let t0 = Instant::now();
        assert_eq!(limiter.check(ip("2001:db8:1:2::1"), t0), Decision::Allowed);
        assert!(matches!(
            limiter.check(ip("2001:db8:1:2:ffff::9"), t0),
            Decision::Limited { .. }
        ));
        assert_eq!(limiter.check(ip("2001:db8:1:3::1"), t0), Decision::Allowed);
        assert_eq!(limiter.check(ip("198.51.100.7"), t0), Decision::Allowed);
        assert!(matches!(
            limiter.check(ip("::ffff:198.51.100.7"), t0),
            Decision::Limited { .. }
        ));
    }

    #[test]
    fn zero_limit_disables() {
        let limiter = RateLimiter::new(0, WINDOW);
        let t0 = Instant::now();
        for _ in 0..1000 {
            assert_eq!(limiter.check(ip("192.0.2.1"), t0), Decision::Allowed);
        }
        let config = IndexerConfig {
            rate_limit_requests: 0,
            ..IndexerConfig::default()
        };
        assert!(RateLimiter::from_config(&config).is_none());
        assert!(RateLimiter::from_config(&IndexerConfig::default()).is_some());
    }

    #[test]
    fn key_table_is_bounded() {
        let limiter = RateLimiter::with_max_keys(1, WINDOW, 2);
        let t0 = Instant::now();
        assert_eq!(limiter.check(ip("192.0.2.1"), t0), Decision::Allowed);
        assert_eq!(limiter.check(ip("192.0.2.2"), t0), Decision::Allowed);
        // Full and nothing stale: new keys pass untracked.
        assert_eq!(limiter.check(ip("192.0.2.3"), t0), Decision::Allowed);
        assert_eq!(limiter.check(ip("192.0.2.3"), t0), Decision::Allowed);
        assert_eq!(limiter.tracked_keys(), 2);
        // Stale keys are pruned to make room.
        let later = t0 + WINDOW * 3;
        assert_eq!(limiter.check(ip("192.0.2.3"), later), Decision::Allowed);
        assert_eq!(limiter.tracked_keys(), 1);
        limiter.prune(later + WINDOW * 3);
        assert_eq!(limiter.tracked_keys(), 0);
    }

    /// Regression: `Retry-After` used to be "end of the fixed sub-window", so a
    /// client that waited exactly that long was rejected again.
    #[test]
    fn waiting_retry_after_is_enough_and_barely_so() {
        const SLACK: Duration = Duration::from_millis(5);
        for (limit, window_secs) in [(1, 60), (2, 2), (3, 60), (5, 10), (120, 60)] {
            let window = Duration::from_secs(window_secs);
            let limiter = RateLimiter::new(limit, window);
            let client = ip("192.0.2.1");
            let t0 = Instant::now();
            let mut now = t0;
            let mut limited = 0;
            // A client that bursts, honours Retry-After to the millisecond, and
            // sometimes idles: every Retry-After must be exact.
            let period = limit as usize + 2;
            for step in 0..(limit as usize * 12 + 24) {
                match limiter.check(client, now) {
                    Decision::Allowed => {
                        now += match step % period {
                            0 => window / 3,
                            p if p == period / 2 => window / 11,
                            _ => Duration::ZERO,
                        };
                    }
                    Decision::Limited { retry_after } => {
                        limited += 1;
                        assert!(retry_after > Duration::ZERO, "limit {limit} step {step}");
                        assert!(retry_after <= window * 2, "limit {limit} step {step}");
                        if retry_after > SLACK * 2 {
                            assert!(
                                matches!(
                                    limiter.check(client, now + retry_after - SLACK),
                                    Decision::Limited { .. }
                                ),
                                "limit {limit} step {step}: allowed before Retry-After ({retry_after:?})"
                            );
                        }
                        now += retry_after;
                        assert_eq!(
                            limiter.check(client, now),
                            Decision::Allowed,
                            "limit {limit} step {step}: still limited after Retry-After ({retry_after:?})"
                        );
                    }
                }
            }
            assert!(
                limited > 0,
                "limit {limit}: the scenario must hit the limit"
            );
        }
    }

    #[test]
    fn retry_after_in_the_decaying_phase_is_short() {
        // 120/min used up in the previous window; 6s into the next one the
        // previous count weighs 108 and a slot frees after 0.5s, not 54s.
        let window = Duration::from_secs(60);
        let limiter = RateLimiter::new(120, window);
        let client = ip("192.0.2.1");
        let t0 = Instant::now();
        for _ in 0..120 {
            assert_eq!(limiter.check(client, t0), Decision::Allowed);
        }
        let later = t0 + window + Duration::from_secs(6);
        for _ in 0..12 {
            assert_eq!(limiter.check(client, later), Decision::Allowed);
        }
        // 108 + 12 + 1 exceeds 120.
        assert_wait(limiter.check(client, later), Duration::from_millis(500));
    }

    #[test]
    fn retry_after_is_whole_seconds() {
        assert_eq!(Decision::retry_after_seconds(Duration::ZERO), 1);
        assert_eq!(
            Decision::retry_after_seconds(Duration::from_millis(1500)),
            2
        );
        assert_eq!(Decision::retry_after_seconds(Duration::from_secs(60)), 60);
    }

    #[test]
    fn client_ip_selection() {
        let peer = Some(ip("10.0.0.1"));
        let mut headers = HeaderMap::new();
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::XForwardedFor),
            peer
        );
        // The client wrote `203.0.113.9`; the proxy appended the real peer.
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("203.0.113.9, 10.0.0.2"),
        );
        headers.insert("cf-connecting-ip", HeaderValue::from_static("2001:db8::5"));
        headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.3:443"));
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::XForwardedFor),
            Some(ip("10.0.0.2"))
        );
        // A proxy that adds its own header line: the last line counts.
        headers.append("x-forwarded-for", HeaderValue::from_static("192.0.2.44"));
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::XForwardedFor),
            Some(ip("192.0.2.44"))
        );
        // A malformed right-most entry never falls back to client-chosen ones.
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("203.0.113.9, garbage"),
        );
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::XForwardedFor),
            peer
        );
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::CfConnectingIp),
            Some(ip("2001:db8::5"))
        );
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::XRealIp),
            Some(ip("198.51.100.3"))
        );
        assert_eq!(client_ip(&headers, peer, ClientIpSource::SocketPeer), peer);
        headers.insert("x-forwarded-for", HeaderValue::from_static("unknown"));
        assert_eq!(
            client_ip(&headers, peer, ClientIpSource::XForwardedFor),
            peer
        );
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("[2001:db8::7]:5000"),
        );
        assert_eq!(
            client_ip(&headers, None, ClientIpSource::XForwardedFor),
            Some(ip("2001:db8::7"))
        );
        assert_eq!(
            client_ip(&HeaderMap::new(), None, ClientIpSource::SocketPeer),
            None
        );
    }
}
