//! In-memory limits on network lookups started from Discord (plan §6: 10 searches / 10 s).
//! `/play` autocomplete, `/play` searches, `/search` and lyrics all spend from one bucket per
//! user and from one shared bucket, so neither one member nor many can make the bot's IP hit
//! YouTube's rate limit (which would stop playback in every guild).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

/// Searches per user per window.
pub const PER_USER: u32 = 10;
/// Searches by everyone together per window.
pub const GLOBAL: u32 = 30;
pub const WINDOW: Duration = Duration::from_secs(10);
/// Users tracked before full buckets are forgotten.
const USERS: usize = 1024;

pub const SLOW_DOWN: &str = "Slow down; try again in a few seconds.";

#[derive(Clone, Copy, Debug)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn full(capacity: u32, now: Instant) -> Self {
        Self {
            tokens: f64::from(capacity),
            at: now,
        }
    }

    /// Tokens after refilling at `capacity` per [`WINDOW`].
    fn refill(&mut self, capacity: u32, now: Instant) {
        let rate = f64::from(capacity) / WINDOW.as_secs_f64();
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.tokens = (self.tokens + elapsed * rate).min(f64::from(capacity));
        self.at = now;
    }
}

struct Inner {
    users: HashMap<u64, Bucket>,
    global: Bucket,
}

/// A token bucket per user plus a global one.
pub struct SearchLimiter {
    per_user: u32,
    global: u32,
    inner: Mutex<Inner>,
}

impl Default for SearchLimiter {
    fn default() -> Self {
        Self::new(PER_USER, GLOBAL)
    }
}

impl SearchLimiter {
    pub fn new(per_user: u32, global: u32) -> Self {
        Self {
            per_user,
            global,
            inner: Mutex::new(Inner {
                users: HashMap::new(),
                global: Bucket::full(global, Instant::now()),
            }),
        }
    }

    /// Spends one search for `user`; `false` (and nothing spent) when over either limit.
    pub fn try_acquire(&self, user: u64) -> bool {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (per_user, global) = (self.per_user, self.global);
        if inner.users.len() >= USERS {
            inner.users.retain(|_, b| {
                b.refill(per_user, now);
                b.tokens < f64::from(per_user)
            });
        }
        inner.global.refill(global, now);
        let bucket = inner
            .users
            .entry(user)
            .or_insert_with(|| Bucket::full(per_user, now));
        bucket.refill(per_user, now);
        if bucket.tokens < 1.0 {
            return false;
        }
        if inner.global.tokens < 1.0 {
            return false;
        }
        inner.global.tokens -= 1.0;
        if let Some(bucket) = inner.users.get_mut(&user) {
            bucket.tokens -= 1.0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: u64 = 100000000000000021;
    const BOB: u64 = 100000000000000022;

    fn burst(limiter: &SearchLimiter, user: u64, n: usize) -> usize {
        (0..n).filter(|_| limiter.try_acquire(user)).count()
    }

    #[tokio::test(start_paused = true)]
    async fn ten_searches_per_user_per_ten_seconds() {
        let limiter = SearchLimiter::default();
        assert_eq!(burst(&limiter, ALICE, 15), 10);
        assert!(
            limiter.try_acquire(BOB),
            "other users keep their own budget"
        );
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(
            burst(&limiter, ALICE, 5),
            1,
            "one search per second refills"
        );
        tokio::time::advance(WINDOW).await;
        assert_eq!(burst(&limiter, ALICE, 15), 10);
    }

    #[tokio::test(start_paused = true)]
    async fn the_global_bucket_caps_everyone_together() {
        let limiter = SearchLimiter::new(10, 25);
        let users = [ALICE, BOB, 100000000000000023];
        let granted: usize = users.iter().map(|&u| burst(&limiter, u, 10)).sum();
        assert_eq!(granted, 25);
        // A refused global request spends nothing from the user's bucket.
        tokio::time::advance(Duration::from_millis(500)).await;
        assert!(limiter.try_acquire(100000000000000023));
    }

    #[tokio::test(start_paused = true)]
    async fn idle_users_are_forgotten_when_the_map_is_full() {
        let limiter = SearchLimiter::new(2, u32::MAX);
        for user in 0..USERS as u64 {
            assert!(limiter.try_acquire(user));
        }
        tokio::time::advance(WINDOW).await;
        assert!(limiter.try_acquire(u64::MAX));
        let inner = limiter.inner.lock().unwrap();
        assert_eq!(inner.users.len(), 1);
    }
}
