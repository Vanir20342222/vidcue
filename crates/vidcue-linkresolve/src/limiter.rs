//! Per-host rate limiting: a token bucket, a concurrency cap and a circuit breaker.
//! Uses `tokio::time` throughout so tests can drive it with `tokio::time::pause`.
use crate::LinkError;
use std::{collections::HashMap, future::Future, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

/// A Retry-After longer than this is not waited for: the call fails and the host's
/// breaker stays open until the service said it may be called again.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Host {
    Deezer,
    SpotifyEmbed,
    /// Spotify's web-player backend (full playlists, per-track metadata).
    SpotifyClient,
    Apple,
    Tidal,
    YoutubeSearch,
    Ytdlp,
}
impl Host {
    pub const ALL: [Host; 7] = [
        Host::Deezer,
        Host::SpotifyEmbed,
        Host::SpotifyClient,
        Host::Apple,
        Host::Tidal,
        Host::YoutubeSearch,
        Host::Ytdlp,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Deezer => "deezer",
            Self::SpotifyEmbed => "spotify-embed",
            Self::SpotifyClient => "spotify-client",
            Self::Apple => "apple",
            Self::Tidal => "tidal",
            Self::YoutubeSearch => "youtube-search",
            Self::Ytdlp => "yt-dlp",
        }
    }
    /// The limits from the DC plan (§5).
    pub fn default_policy(self) -> HostPolicy {
        let rate = |permits, secs| HostPolicy {
            permits,
            per: Duration::from_secs(secs),
            concurrency: 4,
            ..HostPolicy::default()
        };
        match self {
            Self::Deezer => rate(40, 5),
            Self::SpotifyEmbed => rate(1, 1),
            Self::SpotifyClient => rate(10, 1),
            Self::Apple | Self::Tidal => rate(2, 1),
            Self::YoutubeSearch => HostPolicy {
                concurrency: 2,
                ..rate(2, 1)
            },
            Self::Ytdlp => HostPolicy {
                concurrency: 1,
                ..rate(10, 1)
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostPolicy {
    /// Bucket size and refill amount per `per`.
    pub permits: u32,
    pub per: Duration,
    pub concurrency: usize,
    /// Consecutive failures that open the breaker.
    pub breaker_threshold: u32,
    pub breaker_cooldown: Duration,
    /// Wait out a Retry-After of at most [`MAX_RETRY_AFTER`] and retry, up to twice.
    pub retry_rate_limits: bool,
}
impl Default for HostPolicy {
    fn default() -> Self {
        Self {
            permits: 1,
            per: Duration::from_secs(1),
            concurrency: 1,
            breaker_threshold: 5,
            breaker_cooldown: Duration::from_secs(60),
            retry_rate_limits: true,
        }
    }
}

struct Bucket {
    tokens: f64,
    refilled: Instant,
    /// A Retry-After pauses the whole host, not just the caller that saw it.
    paused_until: Option<Instant>,
}
struct Breaker {
    failures: u32,
    open_until: Option<Instant>,
    trips: u32,
}
struct HostState {
    policy: HostPolicy,
    bucket: Mutex<Bucket>,
    slots: Arc<Semaphore>,
    breaker: std::sync::Mutex<Breaker>,
}

/// Breaker state for the dashboard's sources card.
#[derive(Clone, Debug, PartialEq)]
pub struct HostStatus {
    pub host: Host,
    pub open_for: Option<Duration>,
    pub consecutive_failures: u32,
    pub trips: u32,
}

pub struct HostLimiter {
    hosts: HashMap<Host, HostState>,
}
impl Default for HostLimiter {
    fn default() -> Self {
        Self::new(Host::ALL.map(|h| (h, h.default_policy())))
    }
}
impl HostLimiter {
    pub fn new(policies: impl IntoIterator<Item = (Host, HostPolicy)>) -> Self {
        let now = Instant::now();
        let hosts = policies
            .into_iter()
            .map(|(host, policy)| {
                let state = HostState {
                    policy,
                    bucket: Mutex::new(Bucket {
                        tokens: f64::from(policy.permits),
                        refilled: now,
                        paused_until: None,
                    }),
                    slots: Arc::new(Semaphore::new(policy.concurrency.max(1))),
                    breaker: std::sync::Mutex::new(Breaker {
                        failures: 0,
                        open_until: None,
                        trips: 0,
                    }),
                };
                (host, state)
            })
            .collect();
        Self { hosts }
    }

    fn state(&self, host: Host) -> &HostState {
        self.hosts
            .get(&host)
            .expect("every host has a policy; construct the limiter from Host::ALL")
    }

    fn breaker(state: &HostState) -> std::sync::MutexGuard<'_, Breaker> {
        state
            .breaker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Fail fast while the breaker is open.
    fn check_breaker(state: &HostState) -> Result<(), LinkError> {
        let mut breaker = Self::breaker(state);
        match breaker.open_until {
            Some(until) if until > Instant::now() => Err(LinkError::RateLimited {
                retry_after: until - Instant::now(),
            }),
            Some(_) => {
                // Half-open: let the next call through; one more failure re-opens it.
                breaker.open_until = None;
                breaker.failures = state.policy.breaker_threshold.saturating_sub(1);
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Wait for a concurrency slot and a token. The permit holds the slot.
    pub async fn acquire(&self, host: Host) -> Result<OwnedSemaphorePermit, LinkError> {
        let state = self.state(host);
        Self::check_breaker(state)?;
        let permit = state
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| LinkError::unavailable("limiter closed"))?;
        let policy = state.policy;
        let rate = f64::from(policy.permits.max(1)) / policy.per.as_secs_f64().max(1e-3);
        loop {
            let wait = {
                let mut bucket = state.bucket.lock().await;
                let now = Instant::now();
                if let Some(until) = bucket.paused_until {
                    if until > now {
                        Some(until - now)
                    } else {
                        bucket.paused_until = None;
                        bucket.refilled = now;
                        continue;
                    }
                } else {
                    let elapsed = now.duration_since(bucket.refilled).as_secs_f64();
                    bucket.tokens =
                        (bucket.tokens + elapsed * rate).min(f64::from(policy.permits.max(1)));
                    bucket.refilled = now;
                    if bucket.tokens >= 1.0 {
                        bucket.tokens -= 1.0;
                        None
                    } else {
                        Some(Duration::from_secs_f64((1.0 - bucket.tokens) / rate))
                    }
                }
            };
            match wait {
                None => return Ok(permit),
                Some(wait) => tokio::time::sleep(wait).await,
            }
        }
    }

    fn record_success(&self, host: Host) {
        let mut breaker = Self::breaker(self.state(host));
        breaker.failures = 0;
    }

    fn record_failure(&self, host: Host) {
        let state = self.state(host);
        let mut breaker = Self::breaker(state);
        breaker.failures += 1;
        if breaker.failures >= state.policy.breaker_threshold {
            breaker.open_until = Some(Instant::now() + state.policy.breaker_cooldown);
            breaker.trips += 1;
            breaker.failures = 0;
        }
    }

    fn open_for(&self, host: Host, wait: Duration) {
        let mut breaker = Self::breaker(self.state(host));
        let until = Instant::now() + wait;
        if breaker.open_until.is_none_or(|current| current < until) {
            breaker.open_until = Some(until);
            breaker.trips += 1;
        }
    }

    async fn pause(&self, host: Host, wait: Duration) {
        let mut bucket = self.state(host).bucket.lock().await;
        let until = Instant::now() + wait;
        if bucket.paused_until.is_none_or(|current| current < until) {
            bucket.paused_until = Some(until);
        }
    }

    /// Run one request under the host's limits. A Retry-After of up to 30 s pauses
    /// the host and retries (at most twice, when the policy allows it); a longer one
    /// opens the breaker until then and fails. Unavailable answers count toward the
    /// breaker; NotFound and Unauthorized say nothing about the host's health.
    pub async fn run<T, F, Fut>(&self, host: Host, mut call: F) -> Result<T, LinkError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, LinkError>>,
    {
        let policy = self.state(host).policy;
        let mut retries = 0;
        loop {
            let permit = self.acquire(host).await?;
            let result = call().await;
            drop(permit);
            match result {
                Ok(value) => {
                    self.record_success(host);
                    return Ok(value);
                }
                Err(LinkError::RateLimited { retry_after }) => {
                    if retry_after > MAX_RETRY_AFTER || !policy.retry_rate_limits || retries >= 2 {
                        self.open_for(host, retry_after);
                        return Err(LinkError::RateLimited { retry_after });
                    }
                    retries += 1;
                    self.pause(host, retry_after).await;
                }
                Err(error @ LinkError::Unavailable(_)) => {
                    self.record_failure(host);
                    return Err(error);
                }
                Err(error) => {
                    self.record_success(host);
                    return Err(error);
                }
            }
        }
    }

    pub fn status(&self) -> Vec<HostStatus> {
        let now = Instant::now();
        Host::ALL
            .iter()
            .filter_map(|host| {
                let state = self.hosts.get(host)?;
                let breaker = Self::breaker(state);
                Some(HostStatus {
                    host: *host,
                    open_for: breaker
                        .open_until
                        .filter(|until| *until > now)
                        .map(|until| until - now),
                    consecutive_failures: breaker.failures,
                    trips: breaker.trips,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn limiter(policy: HostPolicy) -> HostLimiter {
        HostLimiter::new([(Host::Deezer, policy)])
    }

    #[tokio::test(start_paused = true)]
    async fn bucket_allows_a_burst_then_spaces_requests_at_the_rate() {
        let limiter = limiter(HostPolicy {
            permits: 2,
            per: Duration::from_secs(1),
            concurrency: 8,
            ..HostPolicy::default()
        });
        let start = Instant::now();
        let mut at = Vec::new();
        for _ in 0..6 {
            drop(limiter.acquire(Host::Deezer).await.unwrap());
            at.push((Instant::now() - start).as_millis());
        }
        assert_eq!(at, [0, 0, 500, 1000, 1500, 2000]);
    }

    #[tokio::test(start_paused = true)]
    async fn deezer_policy_is_forty_per_five_seconds() {
        let limiter = HostLimiter::default();
        let start = Instant::now();
        for _ in 0..40 {
            drop(limiter.acquire(Host::Deezer).await.unwrap());
        }
        assert_eq!(Instant::now(), start);
        drop(limiter.acquire(Host::Deezer).await.unwrap());
        assert_eq!((Instant::now() - start).as_millis(), 125);
    }

    #[tokio::test(start_paused = true)]
    async fn semaphore_caps_concurrency() {
        let limiter = Arc::new(limiter(HostPolicy {
            permits: 100,
            concurrency: 2,
            ..HostPolicy::default()
        }));
        let live = Arc::new(AtomicU32::new(0));
        let peak = Arc::new(AtomicU32::new(0));
        let tasks: Vec<_> = (0..6)
            .map(|_| {
                let (limiter, live, peak) = (limiter.clone(), live.clone(), peak.clone());
                tokio::spawn(async move {
                    limiter
                        .run(Host::Deezer, || async {
                            let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                            peak.fetch_max(now, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            live.fetch_sub(1, Ordering::SeqCst);
                            Ok::<_, LinkError>(())
                        })
                        .await
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap().unwrap();
        }
        assert_eq!(peak.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn short_retry_after_is_honoured_then_retried() {
        let limiter = limiter(HostPolicy {
            permits: 100,
            ..HostPolicy::default()
        });
        let calls = AtomicU32::new(0);
        let start = Instant::now();
        let value = limiter
            .run(Host::Deezer, || async {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(LinkError::RateLimited {
                        retry_after: Duration::from_secs(7),
                    })
                } else {
                    Ok(42)
                }
            })
            .await
            .unwrap();
        assert_eq!(value, 42);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!((Instant::now() - start).as_secs(), 7);
    }

    #[tokio::test(start_paused = true)]
    async fn retry_after_over_thirty_seconds_gives_up_and_opens_the_breaker() {
        let limiter = limiter(HostPolicy {
            permits: 100,
            ..HostPolicy::default()
        });
        let calls = AtomicU32::new(0);
        let start = Instant::now();
        let error = limiter
            .run(Host::Deezer, || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Err::<(), _>(LinkError::RateLimited {
                    retry_after: Duration::from_secs(3600),
                })
            })
            .await
            .unwrap_err();
        assert!(
            matches!(error, LinkError::RateLimited { retry_after } if retry_after.as_secs() == 3600)
        );
        assert_eq!(
            Instant::now(),
            start,
            "a long Retry-After is not waited for"
        );
        // The next call fails fast without reaching the service.
        let error = limiter
            .run(Host::Deezer, || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .await
            .unwrap_err();
        assert!(matches!(error, LinkError::RateLimited { .. }));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(limiter.status()[0].open_for.is_some());
        tokio::time::advance(Duration::from_secs(3601)).await;
        limiter
            .run(Host::Deezer, || async { Ok(()) })
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn no_retry_policy_returns_the_rate_limit_at_once() {
        let limiter = limiter(HostPolicy {
            retry_rate_limits: false,
            ..HostPolicy::default()
        });
        let calls = AtomicU32::new(0);
        let error = limiter
            .run(Host::Deezer, || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Err::<(), _>(LinkError::RateLimited {
                    retry_after: Duration::from_secs(5),
                })
            })
            .await
            .unwrap_err();
        assert!(matches!(error, LinkError::RateLimited { .. }));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let status = limiter.status();
        let deezer = status.iter().find(|s| s.host == Host::Deezer).unwrap();
        assert_eq!(deezer.open_for, Some(Duration::from_secs(5)));
    }

    #[tokio::test(start_paused = true)]
    async fn breaker_opens_after_consecutive_failures_and_half_opens_after_cooldown() {
        let limiter = limiter(HostPolicy {
            permits: 100,
            breaker_threshold: 3,
            breaker_cooldown: Duration::from_secs(60),
            ..HostPolicy::default()
        });
        let fail = || async { Err::<(), _>(LinkError::unavailable("HTTP 503")) };
        for _ in 0..3 {
            assert!(matches!(
                limiter.run(Host::Deezer, fail).await,
                Err(LinkError::Unavailable(_))
            ));
        }
        assert!(matches!(
            limiter.run(Host::Deezer, || async { Ok(()) }).await,
            Err(LinkError::RateLimited { .. })
        ));
        assert_eq!(limiter.status()[0].trips, 1);
        tokio::time::advance(Duration::from_secs(61)).await;
        // Half-open: one more failure re-opens at once.
        assert!(matches!(
            limiter.run(Host::Deezer, fail).await,
            Err(LinkError::Unavailable(_))
        ));
        assert!(limiter.status()[0].open_for.is_some());
        tokio::time::advance(Duration::from_secs(61)).await;
        limiter
            .run(Host::Deezer, || async { Ok(()) })
            .await
            .unwrap();
        assert_eq!(limiter.status()[0].consecutive_failures, 0);
        // NotFound does not count against the host.
        for _ in 0..5 {
            let _ = limiter
                .run(Host::Deezer, || async {
                    Err::<(), _>(LinkError::not_found("no data"))
                })
                .await;
        }
        assert!(limiter.status()[0].open_for.is_none());
    }
}
