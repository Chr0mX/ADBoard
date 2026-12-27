//! Brute-force backoff for the sign-in routes.
//!
//! Failures are counted per client address and per username. Five failures within 15 minutes
//! block that key for 30 s; every further failure doubles the block up to 15 min. A good sign-in
//! clears the username's count (not the address's, so one stolen password cannot reset an
//! attacker's counter on another account). Checked before any password hashing, so a blocked
//! guesser costs nothing. A second, cheap counter limits how often ceremony options may be asked for.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const THRESHOLD: u32 = 5;
/// A key that stands for many unrelated visitors (every request through a proxy ADBoard does not trust carries the
/// proxy's address): five bad passwords from anybody must not lock everyone out, so it takes far more failures.
const SHARED_PREFIX: &str = "proxy:";
const SHARED_THRESHOLD: u32 = THRESHOLD * 20;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
const BASE_BLOCK: Duration = Duration::from_secs(30);
const MAX_BLOCK: Duration = Duration::from_secs(15 * 60);
const MAX_KEYS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    Blocked { retry_after: Duration },
}

impl Verdict {
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Verdict::Allowed => None,
            Verdict::Blocked { retry_after } => Some(retry_after.as_secs().max(1)),
        }
    }
}

struct Bucket {
    failures: u32,
    last_failure: Instant,
    blocked_until: Option<Instant>,
}

#[derive(Default)]
pub struct RateLimiter {
    failures: Mutex<HashMap<String, Bucket>>,
    bursts: Mutex<HashMap<String, (Instant, u32)>>,
}

impl RateLimiter {
    pub fn check(&self, key: &str) -> Verdict {
        self.check_at(key, Instant::now())
    }

    pub fn failure(&self, key: &str) -> Verdict {
        self.failure_at(key, Instant::now())
    }

    pub fn success(&self, key: &str) {
        self.failures.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }

    /// At most `max` calls per `window` for `key`.
    pub fn burst(&self, key: &str, max: u32, window: Duration) -> Verdict {
        self.burst_at(key, max, window, Instant::now())
    }

    /// Forget a `burst` count, after the thing it guards went well.
    pub fn forget_burst(&self, key: &str) {
        self.bursts.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }

    pub fn check_at(&self, key: &str, now: Instant) -> Verdict {
        let map = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(key).and_then(|b| b.blocked_until) {
            Some(until) if until > now => Verdict::Blocked { retry_after: until - now },
            _ => Verdict::Allowed,
        }
    }

    pub fn failure_at(&self, key: &str, now: Instant) -> Verdict {
        let mut map = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_KEYS {
            map.retain(|_, b| now.duration_since(b.last_failure) < FAILURE_WINDOW);
            if map.len() >= MAX_KEYS {
                // Drop the quietest quarter, never everything, and keep the keys that are blocked right now for last:
                // a flood of made-up names must not lift a real block.
                let mut by_age: Vec<(String, bool, Instant)> =
                    map.iter().map(|(k, b)| (k.clone(), b.blocked_until.is_some_and(|until| until > now), b.last_failure)).collect();
                by_age.sort_by_key(|(_, blocked, at)| (*blocked, *at));
                for (key, _, _) in by_age.into_iter().take(MAX_KEYS / 4) {
                    map.remove(&key);
                }
            }
        }
        let bucket = map.entry(key.to_string()).or_insert(Bucket { failures: 0, last_failure: now, blocked_until: None });
        if now.duration_since(bucket.last_failure) >= FAILURE_WINDOW {
            bucket.failures = 0;
            bucket.blocked_until = None;
        }
        bucket.failures = bucket.failures.saturating_add(1);
        bucket.last_failure = now;
        let threshold = if key.starts_with(SHARED_PREFIX) { SHARED_THRESHOLD } else { THRESHOLD };
        if bucket.failures >= threshold {
            let doublings = (bucket.failures - threshold).min(10);
            let block = (BASE_BLOCK * 2u32.pow(doublings)).min(MAX_BLOCK);
            bucket.blocked_until = Some(now + block);
            return Verdict::Blocked { retry_after: block };
        }
        Verdict::Allowed
    }

    pub fn burst_at(&self, key: &str, max: u32, window: Duration, now: Instant) -> Verdict {
        let mut map = self.bursts.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_KEYS {
            map.retain(|_, (start, _)| now.duration_since(*start) < window);
            if map.len() >= MAX_KEYS {
                let mut by_age: Vec<(String, Instant)> = map.iter().map(|(k, (start, _))| (k.clone(), *start)).collect();
                by_age.sort_by_key(|(_, at)| *at);
                for (key, _) in by_age.into_iter().take(MAX_KEYS / 4) {
                    map.remove(&key);
                }
            }
        }
        let entry = map.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= max {
            return Verdict::Blocked { retry_after: window.saturating_sub(now.duration_since(entry.0)) };
        }
        entry.1 += 1;
        Verdict::Allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_failures_block_and_the_block_doubles() {
        let limiter = RateLimiter::default();
        let t0 = Instant::now();
        for i in 0..4 {
            assert_eq!(limiter.failure_at("ip:1.2.3.4", t0 + Duration::from_secs(i)), Verdict::Allowed);
        }
        assert_eq!(limiter.check_at("ip:1.2.3.4", t0 + Duration::from_secs(4)), Verdict::Allowed);
        let fifth = limiter.failure_at("ip:1.2.3.4", t0 + Duration::from_secs(4));
        assert_eq!(fifth, Verdict::Blocked { retry_after: Duration::from_secs(30) });
        assert!(matches!(limiter.check_at("ip:1.2.3.4", t0 + Duration::from_secs(10)), Verdict::Blocked { .. }));
        assert_eq!(limiter.check_at("ip:1.2.3.4", t0 + Duration::from_secs(40)), Verdict::Allowed);
        let sixth = limiter.failure_at("ip:1.2.3.4", t0 + Duration::from_secs(41));
        assert_eq!(sixth, Verdict::Blocked { retry_after: Duration::from_secs(60) });
        let mut last = sixth;
        for i in 0..20 {
            last = limiter.failure_at("ip:1.2.3.4", t0 + Duration::from_secs(42 + i));
        }
        assert_eq!(last, Verdict::Blocked { retry_after: MAX_BLOCK });
    }

    #[test]
    fn keys_are_independent_and_success_clears_one() {
        let limiter = RateLimiter::default();
        let t0 = Instant::now();
        for _ in 0..5 {
            limiter.failure_at("user:admin", t0);
        }
        assert!(matches!(limiter.check_at("user:admin", t0), Verdict::Blocked { .. }));
        assert_eq!(limiter.check_at("user:other", t0), Verdict::Allowed);
        limiter.success("user:admin");
        assert_eq!(limiter.check_at("user:admin", t0), Verdict::Allowed);
    }

    #[test]
    fn a_shared_proxy_key_needs_many_failures_and_a_flood_of_names_keeps_real_blocks() {
        let limiter = RateLimiter::default();
        let t0 = Instant::now();
        // Five bad passwords through an untrusted proxy must not block everybody behind it.
        for _ in 0..5 {
            limiter.failure_at("proxy:10.0.0.2", t0);
        }
        assert_eq!(limiter.check_at("proxy:10.0.0.2", t0), Verdict::Allowed);
        for _ in 0..100 {
            limiter.failure_at("proxy:10.0.0.2", t0);
        }
        assert!(matches!(limiter.check_at("proxy:10.0.0.2", t0), Verdict::Blocked { .. }));

        // A real block survives thousands of made-up names.
        for _ in 0..5 {
            limiter.failure_at("user:admin", t0);
        }
        for i in 0..(MAX_KEYS + 50) {
            limiter.failure_at(&format!("user:made-up-{i}"), t0 + Duration::from_millis(i as u64 + 1));
        }
        assert!(matches!(limiter.check_at("user:admin", t0 + Duration::from_secs(1)), Verdict::Blocked { .. }), "the block on a real account stayed");
    }

    #[test]
    fn old_failures_are_forgotten() {
        let limiter = RateLimiter::default();
        let t0 = Instant::now();
        for _ in 0..4 {
            limiter.failure_at("ip:x", t0);
        }
        // Sixteen quiet minutes later the count starts over.
        assert_eq!(limiter.failure_at("ip:x", t0 + Duration::from_secs(16 * 60)), Verdict::Allowed);
        assert_eq!(limiter.check_at("ip:x", t0 + Duration::from_secs(16 * 60)), Verdict::Allowed);
    }

    #[test]
    fn bursts_are_counted_per_window() {
        let limiter = RateLimiter::default();
        let t0 = Instant::now();
        let w = Duration::from_secs(60);
        for _ in 0..3 {
            assert_eq!(limiter.burst_at("opts:ip", 3, w, t0), Verdict::Allowed);
        }
        assert!(matches!(limiter.burst_at("opts:ip", 3, w, t0 + Duration::from_secs(5)), Verdict::Blocked { .. }));
        assert_eq!(limiter.burst_at("opts:ip", 3, w, t0 + Duration::from_secs(61)), Verdict::Allowed);
    }
}
