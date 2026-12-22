//! Solving a challenge first parses and reduces the whole player script (3-4 MB): about 190 MB
//! of heap and seconds of CPU, more than a phone reliably has while it plays music. The result
//! depends on the player version only, and solving with it takes a fraction of both. EJS returns
//! it on request (`output_preprocessed`), as upstream yt-dlp stores it. It is kept in memory and
//! next to the stored player scripts; it is public code and holds no challenge or account data.
use super::{
    challenge::{Batch, Kind, Result, Solutions},
    player_disk,
};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{
        Arc, Mutex, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// A version's code never changes; only its use ends when YouTube moves on.
const LIFETIME: Duration = Duration::from_secs(14 * 24 * 3600);
const MAX_IN_MEMORY: usize = 2;
/// A failed preparation that took this long is not followed by an equally long plain attempt.
const RETRY_BUDGET: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct Store {
    ready: Mutex<VecDeque<(String, Arc<String>)>>,
    flights: Mutex<HashMap<String, Weak<Mutex<()>>>>,
    /// This runtime cannot return a result of that size (an old Android System WebView).
    refused: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    pub(super) fn shared() -> &'static Self {
        static STORE: OnceLock<Store> = OnceLock::new();
        STORE.get_or_init(Self::default)
    }

    fn lookup(&self, key: &str, dir: Option<&Path>) -> Option<Arc<String>> {
        if let Some((_, code)) = lock(&self.ready).iter().find(|(k, _)| k == key) {
            return Some(code.clone());
        }
        let (code, _) =
            player_disk::read_within(dir?, key, super::challenge::MAX_PREPARED, LIFETIME)?;
        let code = Arc::new(code);
        self.remember(key, code.clone());
        Some(code)
    }

    fn remember(&self, key: &str, code: Arc<String>) {
        let mut ready = lock(&self.ready);
        ready.retain(|(k, _)| k != key);
        ready.push_back((key.into(), code));
        while ready.len() > MAX_IN_MEMORY {
            ready.pop_front();
        }
    }

    fn forget(&self, key: &str, dir: Option<&Path>) {
        lock(&self.ready).retain(|(k, _)| k != key);
        if let Some(dir) = dir {
            player_disk::remove(dir, key);
        }
    }

    fn flight(&self, key: &str) -> Arc<Mutex<()>> {
        let mut flights = lock(&self.flights);
        flights.retain(|_, flight| flight.strong_count() > 0);
        if let Some(flight) = flights.get(key).and_then(Weak::upgrade) {
            return flight;
        }
        let flight = Arc::new(Mutex::new(()));
        flights.insert(key.into(), Arc::downgrade(&flight));
        flight
    }

    /// Solves `inputs`, preparing the player at most once per version. `run` executes a batch.
    pub(super) fn solve(
        &self,
        player_url: &str,
        player: &str,
        inputs: &[(Kind, &str)],
        dir: Option<&Path>,
        run: impl Fn(&Batch) -> Result<Solutions>,
    ) -> Result<Solutions> {
        // Prepared code belongs to one solver release as well.
        let key = format!("{player_url}#ejs-{}", super::challenge::EJS_VERSION);
        let dir = dir.map(|dir| dir.join("prepared"));
        let dir = dir.as_deref();
        let reuse = || {
            let batch = Batch::prepared(self.lookup(&key, dir)?, inputs).ok()?;
            match run(&batch) {
                Ok(solutions) => Some(solutions),
                Err(_) => {
                    // Damaged or no longer accepted: prepare it again from the player.
                    self.forget(&key, dir);
                    None
                }
            }
        };
        if let Some(solutions) = reuse() {
            return Ok(solutions);
        }
        if self.refused.load(Ordering::Relaxed) {
            return run(&Batch::new(player, inputs)?);
        }
        // Two songs resolved at once must not both parse the same player.
        let flight = self.flight(&key);
        let _turn = lock(&flight);
        if let Some(solutions) = reuse() {
            return Ok(solutions);
        }
        let started = Instant::now();
        match run(&Batch::preparing(player, inputs)?) {
            Ok(mut solutions) => {
                if let Some(code) = solutions.take_prepared() {
                    if let Some(dir) = dir {
                        player_disk::write_within(
                            dir,
                            &key,
                            &code,
                            super::challenge::MAX_PREPARED,
                            LIFETIME,
                        );
                    }
                    self.remember(&key, Arc::new(code));
                }
                Ok(solutions)
            }
            Err(error) if started.elapsed() > RETRY_BUDGET => Err(error),
            Err(_) => {
                let solutions = run(&Batch::new(player, inputs)?)?;
                self.refused.store(true, Ordering::Relaxed);
                Ok(solutions)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const URL: &str = "https://www.youtube.com/s/player/12345678/player_ias.vflset/en_US/base.js";
    const INPUTS: &[(Kind, &str)] = &[(Kind::N, "a")];

    /// Answers like EJS and counts how often the full player had to be parsed.
    #[derive(Default)]
    struct Fake {
        parsed: AtomicUsize,
        reused: AtomicUsize,
    }

    impl Fake {
        fn run(&self, batch: &Batch) -> Result<Solutions> {
            let extra = if batch.is_prepared() {
                self.reused.fetch_add(1, Ordering::SeqCst);
                String::new()
            } else {
                self.parsed.fetch_add(1, Ordering::SeqCst);
                r#","preprocessed_player":"ready""#.into()
            };
            batch.validate(
                format!(
                    r#"{{"type":"result","responses":[{{"type":"result","data":{{"a":"x"}}}}]{extra}}}"#
                )
                .as_bytes(),
            )
        }
        fn counts(&self) -> (usize, usize) {
            (
                self.parsed.load(Ordering::SeqCst),
                self.reused.load(Ordering::SeqCst),
            )
        }
    }

    #[test]
    fn a_player_is_parsed_once_per_version_even_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        let store = Store::default();
        for _ in 0..3 {
            let solved = store
                .solve(URL, "player", INPUTS, Some(dir.path()), |b| fake.run(b))
                .unwrap();
            assert_eq!(solved.get(Kind::N, "a"), Some("x"));
        }
        assert_eq!(fake.counts(), (1, 2));
        // A restarted app starts from the stored copy.
        Store::default()
            .solve(URL, "player", INPUTS, Some(dir.path()), |b| fake.run(b))
            .unwrap();
        assert_eq!(fake.counts(), (1, 3));
        // Another version is another player.
        let other = URL.replace("12345678", "87654321");
        store
            .solve(&other, "player", INPUTS, Some(dir.path()), |b| fake.run(b))
            .unwrap();
        assert_eq!(fake.counts(), (2, 3));
    }

    #[test]
    fn songs_resolved_at_the_same_time_share_one_preparation() {
        let fake = Fake::default();
        let store = Store::default();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    store
                        .solve(URL, "player", INPUTS, None, |batch| {
                            if !batch.is_prepared() {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            fake.run(batch)
                        })
                        .unwrap()
                });
            }
        });
        assert_eq!(fake.counts(), (1, 3));
    }

    #[test]
    fn a_damaged_copy_is_prepared_again() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        let store = Store::default();
        let solve = |broken: bool| {
            store.solve(URL, "player", INPUTS, Some(dir.path()), |batch| {
                if broken && batch.is_prepared() {
                    return Err("syntax error".into());
                }
                fake.run(batch)
            })
        };
        solve(false).unwrap();
        solve(true).unwrap();
        assert_eq!(fake.counts(), (2, 0));
        solve(false).unwrap();
        assert_eq!(fake.counts(), (2, 1));
    }

    #[test]
    fn a_runtime_that_cannot_return_the_prepared_player_still_solves() {
        let store = Store::default();
        let fake = Fake::default();
        let asked = AtomicUsize::new(0);
        for _ in 0..2 {
            store
                .solve(URL, "player", INPUTS, None, |batch| {
                    if batch.is_preparing() {
                        asked.fetch_add(1, Ordering::SeqCst);
                        return Err("result too large".into());
                    }
                    batch.validate(
                        br#"{"type":"result","responses":[{"type":"result","data":{"a":"x"}}]}"#,
                    )
                })
                .unwrap();
        }
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "asked once, then remembered"
        );
        assert_eq!(fake.counts(), (0, 0));
        // A solver that fails either way reports its failure and refuses nothing.
        let store = Store::default();
        assert!(
            store
                .solve(URL, "player", INPUTS, None, |_| Err("bad player".into()))
                .is_err()
        );
        assert!(!store.refused.load(Ordering::Relaxed));
    }
}
