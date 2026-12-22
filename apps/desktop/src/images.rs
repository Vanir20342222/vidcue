//! Artwork: thumbnails, channel avatars and posters, fetched through the shared disk cache
//! (`vidcue_providers::images`) and handed to Rune's image cache, which builds mips off the
//! UI thread. The view asks with [`Images::get`]; misses are queued and fetched on the next
//! poll. Decoded images are bounded by count and by decoded bytes; the longest unseen go first.
//! A picture that fails to load is asked for again after a growing pause.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Image, Waker};
use tokio::sync::Semaphore;

use crate::app::App;
use crate::backend::Backend;

const MAX_ENTRIES: usize = 420;
const MAX_BYTES: usize = 192 * 1024 * 1024;
const MAX_INFLIGHT: usize = 8;
/// Pause before a failed picture is fetched again; doubles per failure up to the maximum.
/// Starting without a network would otherwise leave gaps until Vidcue is restarted.
const RETRY_FIRST: Duration = Duration::from_secs(15);
const RETRY_MAX: Duration = Duration::from_secs(600);
/// Remembered failures; the oldest pauses are dropped first.
const MAX_FAILED: usize = 2000;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Size(pub u32, pub u32);

impl Size {
    pub const CARD: Size = Size(480, 270);
    pub const SQUARE: Size = Size(360, 360);
    pub const AVATAR: Size = Size(96, 96);
    pub const HERO: Size = Size(1280, 720);
    pub const POSTER: Size = Size(342, 513);
}

struct Entry {
    image: Image,
    bytes: usize,
    /// When the view last asked for it, on the cache's own counter.
    used: Cell<u64>,
}

/// Pictures that failed to load, with the time each may be tried again.
#[derive(Default)]
struct Failures(HashMap<String, (u32, Instant)>);

impl Failures {
    fn blocked(&self, url: &str, now: Instant) -> bool {
        self.0.get(url).is_some_and(|(_, until)| now < *until)
    }
    fn record(&mut self, url: String, now: Instant) {
        if self.0.len() >= MAX_FAILED
            && !self.0.contains_key(&url)
            && let Some(oldest) = self
                .0
                .iter()
                .min_by_key(|(_, (_, until))| *until)
                .map(|(url, _)| url.clone())
        {
            self.0.remove(&oldest);
        }
        let entry = self.0.entry(url).or_insert((0, now));
        let pause = RETRY_FIRST
            .saturating_mul(1 << entry.0.min(10))
            .min(RETRY_MAX);
        *entry = (entry.0.saturating_add(1), now + pause);
    }
    fn clear(&mut self, url: &str) {
        self.0.remove(url);
    }
}

/// The least recently used key.
fn oldest<K: Clone>(entries: impl Iterator<Item = (K, u64)>) -> Option<K> {
    entries.min_by_key(|(_, used)| *used).map(|(key, _)| key)
}

pub struct Images {
    rune: Option<rune::ImageCache>,
    fetch: Option<Arc<vidcue_providers::images::ImageCache>>,
    proxy: Option<String>,
    entries: HashMap<(String, Size), Entry>,
    /// Advances on every picture the view shows.
    clock: Cell<u64>,
    bytes: usize,
    wanted: RefCell<Vec<(String, Size)>>,
    inflight: HashSet<(String, Size)>,
    failed: Failures,
    permits: Arc<Semaphore>,
    waker: Option<Waker>,
    /// Synthetic pictures for headless scenes, by URL.
    pub fixtures: HashMap<String, Image>,
    /// Two colours sampled from a picture (its left and right halves), for page washes.
    swatches: HashMap<String, Swatch>,
    wanted_swatches: RefCell<Vec<String>>,
    swatches_inflight: HashSet<String>,
    /// Pictures whose colours could not be sampled (kept apart from `failed`, so the
    /// picture itself still loads).
    swatches_failed: Failures,
}

/// The colours of a picture's left and right halves, as sRGB.
pub type Swatch = ([u8; 3], [u8; 3]);

/// Averages the left and right halves of a small RGBA picture.
pub fn swatch_of(w: u32, h: u32, rgba: &[u8]) -> Option<Swatch> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let mut sums = [[0u64; 4]; 2];
    for y in 0..h {
        for x in 0..w {
            let p = &rgba[(y * w + x) * 4..][..4];
            let side = usize::from(x * 2 >= w);
            for c in 0..3 {
                sums[side][c] += p[c] as u64;
            }
            sums[side][3] += 1;
        }
    }
    let avg = |s: [u64; 4]| -> [u8; 3] {
        let n = s[3].max(1);
        [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8]
    };
    Some((avg(sums[0]), avg(sums[1])))
}

impl Images {
    pub fn new(be: &Backend) -> Self {
        let mut me = Self {
            rune: None,
            fetch: None,
            proxy: None,
            entries: HashMap::new(),
            clock: Cell::new(0),
            bytes: 0,
            wanted: RefCell::default(),
            inflight: HashSet::new(),
            failed: Failures::default(),
            permits: Arc::new(Semaphore::new(MAX_INFLIGHT)),
            waker: None,
            fixtures: HashMap::new(),
            swatches: HashMap::new(),
            wanted_swatches: RefCell::default(),
            swatches_inflight: HashSet::new(),
            swatches_failed: Failures::default(),
        };
        me.configure(be, None);
        me
    }

    pub fn set_waker(&mut self, waker: Waker) {
        if self.rune.is_none() {
            self.rune = Some(rune::ImageCache::new(waker.clone()));
        }
        self.waker = Some(waker);
    }

    pub fn configure(&mut self, be: &Backend, proxy: Option<&str>) {
        if self.fetch.is_some() && self.proxy.as_deref() == proxy {
            return;
        }
        self.proxy = proxy.map(str::to_owned);
        if let Ok(client) = vidcue_providers::http_client(proxy) {
            self.fetch = Some(Arc::new(vidcue_providers::images::ImageCache::new(
                client,
                be.paths.cache.join("images"),
            )));
        }
    }

    fn stamp(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }

    /// The picture at `url`, if it is decoded; otherwise asks for it and returns `None`.
    pub fn get(&self, url: &str, size: Size) -> Option<Image> {
        if url.is_empty() {
            return None;
        }
        if let Some(i) = self.fixtures.get(url) {
            return Some(i.clone());
        }
        let key = (url.to_owned(), size);
        if let Some(e) = self.entries.get(&key) {
            e.used.set(self.stamp());
            return Some(e.image.clone());
        }
        if !self.inflight.contains(&key) && !self.failed.blocked(url, Instant::now()) {
            let mut w = self.wanted.borrow_mut();
            if !w.contains(&key) {
                w.push(key);
                if w.len() == 1
                    && let Some(waker) = &self.waker
                {
                    waker();
                }
            }
        }
        None
    }

    /// A picture's two wash colours, once sampled; otherwise asks for them (an 8×8 decode).
    pub fn swatch(&self, url: &str) -> Option<Swatch> {
        if url.is_empty() {
            return None;
        }
        if let Some(s) = self.swatches.get(url) {
            return Some(*s);
        }
        if !self.swatches_failed.blocked(url, Instant::now())
            && !self.swatches_inflight.contains(url)
        {
            let mut w = self.wanted_swatches.borrow_mut();
            if !w.iter().any(|u| u == url) {
                w.push(url.to_owned());
                if let Some(waker) = &self.waker {
                    waker();
                }
            }
        }
        None
    }

    /// Starts fetches the last view asked for. Returns false: answers wake the app themselves.
    pub fn pump(&mut self, be: &Backend) -> bool {
        let swatches = std::mem::take(&mut *self.wanted_swatches.borrow_mut());
        if !be.offline
            && let Some(fetch) = self.fetch.clone()
        {
            for url in swatches {
                if self.swatches.contains_key(&url) || !self.swatches_inflight.insert(url.clone()) {
                    continue;
                }
                let fetch = fetch.clone();
                let permits = self.permits.clone();
                let key = url.clone();
                be.task(
                    async move {
                        let _permit = permits.acquire_owned().await.ok();
                        let img = fetch.load_sized(&url, 8, 8).await?.to_rgba8();
                        swatch_of(img.width(), img.height(), img.as_raw())
                            .ok_or_else(|| anyhow::anyhow!("empty picture"))
                    },
                    move |app: &mut App, out, _| {
                        app.images.swatches_inflight.remove(&key);
                        match out {
                            Ok(s) => {
                                app.images.swatches_failed.clear(&key);
                                app.images.swatches.insert(key, s);
                            }
                            Err(_) => {
                                app.images.swatches_failed.record(key, Instant::now());
                            }
                        }
                    },
                );
            }
        }
        let wanted = std::mem::take(&mut *self.wanted.borrow_mut());
        if be.offline {
            return false;
        }
        let Some(fetch) = self.fetch.clone() else {
            return false;
        };
        for key in wanted {
            if self.inflight.contains(&key) || self.entries.contains_key(&key) {
                continue;
            }
            self.inflight.insert(key.clone());
            let fetch = fetch.clone();
            let permits = self.permits.clone();
            let (url, Size(w, h)) = key.clone();
            be.task(
                async move {
                    let _permit = permits.acquire_owned().await.ok();
                    let img = fetch.load_sized(&url, w, h).await?;
                    let rgba = img.to_rgba8();
                    Ok::<_, anyhow::Error>((rgba.width(), rgba.height(), rgba.into_raw()))
                },
                move |app: &mut App, out, _| app.images.landed(key, out),
            );
        }
        false
    }

    fn landed(&mut self, key: (String, Size), out: anyhow::Result<(u32, u32, Vec<u8>)>) {
        self.inflight.remove(&key);
        let Some(cache) = &self.rune else { return };
        match out {
            Ok((w, h, rgba)) if w > 0 && h > 0 => {
                let bytes = rgba.len() * 4 / 3;
                let image = cache.rgba(w, h, rgba);
                self.failed.clear(&key.0);
                self.bytes += bytes;
                let used = Cell::new(self.stamp());
                if let Some(e) = self.entries.insert(key, Entry { image, bytes, used }) {
                    self.bytes -= e.bytes;
                }
                while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
                    let used = self.entries.iter().map(|(k, e)| (k, e.used.get()));
                    let Some(old) = oldest(used).cloned() else {
                        break;
                    };
                    if let Some(e) = self.entries.remove(&old) {
                        self.bytes -= e.bytes;
                    }
                }
            }
            _ => self.failed.record(key.0, Instant::now()),
        }
    }

    /// A synthetic RGBA picture registered under a URL, for headless scenes.
    pub fn fixture(&mut self, url: &str, w: u32, h: u32, rgba: Vec<u8>) {
        if self.rune.is_none() {
            self.rune = Some(rune::ImageCache::new(std::sync::Arc::new(|| {})));
        }
        if let Some(s) = swatch_of(w, h, &rgba) {
            self.swatches.insert(url.to_owned(), s);
        }
        if let Some(cache) = &self.rune {
            let image = cache.rgba(w, h, rgba);
            let _ = image.wait();
            self.fixtures.insert(url.to_owned(), image);
        }
    }
}

/// The best thumbnail URL for a card of `size`.
pub fn thumb_url(media: &vidcue_core::Media, size: Size) -> String {
    vidcue_providers::images::thumbnail_url(media, size.0, size.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_pictures_are_tried_again_after_a_growing_pause() {
        let mut f = Failures::default();
        let t0 = Instant::now();
        assert!(!f.blocked("a", t0));
        f.record("a".into(), t0);
        assert!(f.blocked("a", t0 + RETRY_FIRST / 2));
        assert!(!f.blocked("a", t0 + RETRY_FIRST));
        f.record("a".into(), t0);
        assert!(
            f.blocked("a", t0 + RETRY_FIRST),
            "the second pause is longer"
        );
        for _ in 0..40 {
            f.record("a".into(), t0);
        }
        assert!(!f.blocked("a", t0 + RETRY_MAX));
        f.clear("a");
        assert!(!f.blocked("a", t0));
        for n in 0..MAX_FAILED + 10 {
            f.record(format!("u{n}"), t0 + Duration::from_millis(n as u64));
        }
        assert_eq!(f.0.len(), MAX_FAILED);
        assert!(f.blocked(&format!("u{}", MAX_FAILED + 9), t0));
    }

    #[test]
    fn the_longest_unseen_picture_goes_first() {
        assert_eq!(
            oldest([("shown", 9), ("old", 2), ("new", 7)].into_iter()),
            Some("old")
        );
        assert_eq!(oldest(std::iter::empty::<(&str, u64)>()), None);
    }

    #[test]
    fn swatches_average_each_half() {
        // 2×1: a red pixel on the left, a blue one on the right.
        let rgba = [255, 0, 0, 255, 0, 0, 255, 255];
        assert_eq!(swatch_of(2, 1, &rgba), Some(([255, 0, 0], [0, 0, 255])));
        assert_eq!(swatch_of(0, 0, &[]), None);
        assert_eq!(swatch_of(2, 2, &rgba), None, "short buffers are refused");
    }
}
