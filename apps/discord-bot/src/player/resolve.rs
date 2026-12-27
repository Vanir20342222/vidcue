//! YouTube / YouTube Music stream resolution (plan C4, Path B): yt-dlp-rs in-process on a
//! blocking thread, with the external `yt-dlp` binary as the fallback for extractor
//! limitations. Rate limits never fall back. Resolved URLs live in memory only, for
//! `min(expire - 30 s, 300 s)`.
//!
//! A URL that fails in playback is replaced by the other extractor's, and an extractor whose
//! URLs keep failing goes second for a while (see [`STRIKES`]).
//!
//! `fallback_eligible`, `rate_limited`, the yt-dlp argv and JSON parsing, the TTL rule and
//! Node detection mirror `vidcue-services` (`native.rs`, `failure.rs`, `playback_extract.rs`,
//! `playback_cache.rs`, `native_runtime.rs`); the bot does not depend on that crate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::sync::{OnceCell, Semaphore};
use tokio::time::Instant;

use super::links::valid_video_id;
use super::source::redact_url;

/// Opus audio is remuxed without re-encoding; `/best` lets live streams (muxed HLS only) play.
pub const AUDIO_SELECTOR: &str = "bestaudio[acodec^=opus]/bestaudio/best";
/// Concurrent extractions (each may spawn Node for challenges).
const SLOTS: usize = 3;
const NATIVE_TIMEOUT: Duration = Duration::from_secs(30);
const EXTERNAL_TIMEOUT: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// External yt-dlp may fall back to format 18 (360p MP4 with AAC): with a PO token it is
/// the one web-client format YouTube still serves outside SABR.
pub(crate) const EXTERNAL_SELECTOR: &str = "bestaudio[acodec^=opus]/bestaudio/18/best";
/// Minimum gap between two YouTube extractions: bursts get the server IP flagged
/// ("Sign in to confirm you're not a bot", HTTP 403 on every stream).
const EXTRACT_GAP: Duration = Duration::from_millis(1500);
/// Bytes the probe requests; a one-byte range can pass while real reads get 403.
const PROBE_RANGE: &str = "bytes=0-16383";
const MAX_TTL: Duration = Duration::from_secs(300);
/// YouTube refuses a fresh stream URL (HTTP 403) until a pre-roll ad could have been skipped;
/// yt-dlp reports that moment as `available_at` (unix seconds). Measured 2026-12-27: it lies
/// 3–4 s after extraction and URLs work ~2 s before it. Waits longer than this are not made.
const MAX_AVAILABLE_WAIT: Duration = Duration::from_secs(20);
/// A probe that gets 403 is repeated this many times, [`PROBE_RETRY_GAP`] apart: the native
/// extractor does not always report `available_at`.
const PROBE_RETRIES: usize = 2;
const PROBE_RETRY_GAP: Duration = Duration::from_millis(1500);
/// A `fresh` re-resolve means the previous URL failed in playback (403, expiry). This many
/// within [`STRIKE_WINDOW`] for URLs from one extractor demote it for [`DEMOTED_FOR`]: the other
/// extractor goes first. YouTube sometimes refuses every stream from one extractor while the
/// one-byte-range probe still passes (2026-12-18: every native URL got 403 in ffmpeg).
const STRIKES: usize = 3;
const STRIKE_WINDOW: Duration = Duration::from_secs(600);
const DEMOTED_FOR: Duration = Duration::from_secs(1800);
/// Bound on remembered "which extractor served this song" entries.
const SERVED_CAP: usize = 4096;
const FORWARDED_HEADERS: [&str; 5] = [
    "user-agent",
    "referer",
    "origin",
    "accept",
    "accept-language",
];

/// A playable audio stream. The URL is signed: never log or persist it.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub url: String,
    /// Only the extractor's User-Agent, Referer, Origin, Accept and Accept-Language.
    pub headers: Vec<(String, String)>,
    pub opus: bool,
    pub live: bool,
    pub duration: Option<Duration>,
}

/// Which extractor produced a stream URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Via {
    /// yt-dlp-rs in-process.
    Native,
    /// The external `yt-dlp` binary (PO tokens, account cookies).
    External,
}

impl Via {
    pub fn other(self) -> Self {
        match self {
            Self::Native => Self::External,
            Self::External => Self::Native,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "native extractor",
            Self::External => "yt-dlp",
        }
    }
}

/// Per-extractor playback health: who served each song, recent playback failures, and which
/// extractor is demoted until when.
#[derive(Default)]
struct ExtractorHealth {
    served: HashMap<String, Via>,
    strikes: HashMap<Via, Vec<Instant>>,
    demoted: Option<(Via, Instant)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    /// YouTube is rate-limiting this host. Back off; never retry through another backend.
    RateLimited,
    /// Log-safe reason (URLs redacted).
    Failed(String),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited => f.write_str("YouTube is rate-limiting the bot; try again later"),
            Self::Failed(reason) => write!(f, "could not get the audio stream ({reason})"),
        }
    }
}

/// Mirrors `vidcue_services::failure::rate_limited`.
pub fn rate_limited(message: &str) -> bool {
    let text = message.to_ascii_lowercase();
    [
        "http error 429",
        "http 429",
        "http/1.1 429",
        "http/2 429",
        "server returned 429",
        "status client error (429",
        "status code 429",
        "status 429",
        "too many requests",
        "rate limit",
        "rate-limited",
    ]
    .iter()
    .any(|part| text.contains(part))
}

/// Mirrors `vidcue_services::native::fallback_eligible`: extractor limitations that the
/// external yt-dlp may handle. A rate limit outranks everything else.
///
/// One divergence: `http error 410` is eligible here. vidcue-services' native probe retries
/// other formats after a 403/404/410 inside the extractor; this resolver probes the chosen
/// URL itself and reports "HTTP Error 410 from the stream host", which yt-dlp may still fix.
///
/// A second divergence: sign-in and age walls are eligible, because the bot's yt-dlp may run
/// with account cookies and a PO token provider that get past them.
pub fn fallback_eligible(message: &str) -> bool {
    if rate_limited(message) {
        return false;
    }
    let message = message.to_lowercase();
    [
        "unsupported youtube",
        "native youtube playlists require yt-dlp fallback",
        "http status client error (403",
        "http status client error (404",
        "http 403",
        "http 404",
        "http error 403",
        "http error 404",
        "http error 410",
        "native youtube solving requires",
        "configured native javascript runtime was not found",
        "no eligible media",
        "signature",
        "url challenges",
        "native extractor returned no media",
        "native backend did not return",
        "native preview of fragmented",
        "needs explicit yt-dlp fallback",
        "native extractor did not supply",
        "requires sign-in",
        "sign in to confirm",
        "confirm your age",
        "age-restricted",
        "login required",
    ]
    .iter()
    .any(|s| message.contains(s))
}

/// Cache lifetime of a signed URL: `min(expire - now - 30 s, 300 s)`, reading `expire` /
/// `expires` from the query or a `/expire/<t>/` path pair (googlevideo uses both).
pub fn ttl_at(raw: &str, now_unix: u64) -> Duration {
    let Ok(url) = url::Url::parse(raw) else {
        return MAX_TTL;
    };
    let mut expiries: Vec<u64> = url
        .query_pairs()
        .filter(|(name, _)| matches!(name.as_ref(), "expire" | "expires"))
        .filter_map(|(_, value)| value.parse().ok())
        .collect();
    let segments: Vec<&str> = url
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    expiries.extend(
        segments
            .windows(2)
            .filter(|pair| matches!(pair[0], "expire" | "expires"))
            .filter_map(|pair| pair[1].parse::<u64>().ok()),
    );
    expiries.into_iter().fold(MAX_TTL, |ttl, expiry| {
        ttl.min(Duration::from_secs(
            expiry.saturating_sub(now_unix.saturating_add(30)),
        ))
    })
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The audio entry of `requested_formats` when present, else the top-level selected format.
fn primary_format(data: &Value) -> &Value {
    let has_audio = |f: &Value| {
        f.get("acodec").and_then(Value::as_str) != Some("none")
            && f.get("stream_kind").and_then(Value::as_str) != Some("video_only")
    };
    data.get("requested_formats")
        .and_then(Value::as_array)
        .and_then(|formats| formats.iter().find(|f| has_audio(f)))
        .unwrap_or(data)
}

/// How long to wait before the stream URL is served: until the selected format's
/// `available_at` (see [`MAX_AVAILABLE_WAIT`]), zero when it is missing or past.
pub fn available_wait(data: &Value, now_unix: u64) -> Duration {
    let at = [primary_format(data), data]
        .iter()
        .find_map(|f| f.get("available_at").and_then(Value::as_u64))
        .unwrap_or(0);
    Duration::from_secs(at.saturating_sub(now_unix)).min(MAX_AVAILABLE_WAIT)
}

/// Reads the audio stream from yt-dlp(-rs) info JSON: the audio entry of
/// `requested_formats` when present, else the top-level selected format.
pub fn parse_stream(data: &Value) -> Result<Stream, String> {
    let primary = primary_format(data);
    let url = primary
        .get("url")
        .and_then(Value::as_str)
        .ok_or("the extractor returned no playable stream URL")?;
    vidcue_core::http_url(url).map_err(|_| "the extractor returned an unsupported URL")?;
    let mut headers: Vec<(String, String)> = Vec::new();
    for source in [data, primary] {
        let Some(map) = source.get("http_headers").and_then(Value::as_object) else {
            continue;
        };
        for (name, value) in map {
            if !FORWARDED_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            let value = value
                .as_str()
                .filter(|v| !v.chars().any(char::is_control))
                .ok_or("the extractor returned an unsafe stream header")?;
            headers.retain(|(key, _)| !key.eq_ignore_ascii_case(name));
            headers.push((name.clone(), value.to_owned()));
        }
    }
    let codec = primary
        .get("acodec")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let protocol = primary
        .get("protocol")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(Stream {
        url: url.to_owned(),
        headers,
        opus: codec.starts_with("opus") && !protocol.starts_with("m3u8"),
        live: data.get("is_live").and_then(Value::as_bool) == Some(true)
            || data.get("live_status").and_then(Value::as_str) == Some("is_live"),
        duration: data
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(Duration::from_secs_f64),
    })
}

/// Node.js 22+ by its `--version` line (Deno is not used by the bot).
pub fn node_supported(version: &str) -> bool {
    version
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .strip_prefix('v')
        .and_then(|v| v.split('.').next())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|major| major >= 22)
}

/// Finds the configured Node (`DCBOT_NODE`, or `node` on PATH) if it is 22+, returning its
/// absolute engine path. Detection only: nothing is ever installed.
pub async fn detect_node(program: &Path) -> Option<PathBuf> {
    let run = |args: &'static [&'static str]| {
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        async move {
            let out = tokio::time::timeout(Duration::from_secs(4), cmd.output())
                .await
                .ok()?
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        }
    };
    let version = run(&["--version"]).await?;
    if !node_supported(&version) {
        tracing::warn!(%version, "Node.js 22+ is required for YouTube challenges");
        return None;
    }
    let engine = PathBuf::from(run(&["-p", "process.execPath"]).await?);
    (engine.is_absolute() && engine.is_file()).then_some(engine)
}

/// The external yt-dlp argv (after the program), as `playback_extract.rs` builds it, plus the
/// Node runtime for its JS challenges.
pub fn ytdlp_args(url: &str, selector: &str, node: Option<&Path>) -> Vec<String> {
    let runtime = match node {
        Some(path) => format!("node:{}", path.display()),
        None => "node".to_owned(),
    };
    [
        "--ignore-config",
        "--no-colors",
        "--no-playlist",
        "--dump-single-json",
        "--skip-download",
        "--socket-timeout",
        "15",
        "--retries",
        "1",
        "--extractor-retries",
        "1",
        "--js-runtimes",
        &runtime,
        "--format",
        selector,
        "--",
        url,
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

/// Replaces every URL in an error text with its redacted form and keeps it short.
pub fn sanitize(message: &str) -> String {
    let text: Vec<String> = message
        .split_whitespace()
        .map(|word| {
            if let Some(at) = word.find("http") {
                format!("{}{}", &word[..at], redact_url(&word[at..]))
            } else {
                word.to_owned()
            }
        })
        .collect();
    text.join(" ").chars().take(300).collect()
}

/// The in-process extractor, behind a trait so tests can script it. Blocking.
pub trait NativeExtractor: Send + Sync + 'static {
    /// The extractor's info JSON, or its error text.
    fn extract(
        &self,
        url: &str,
        selector: &str,
        visitor: Option<String>,
        js_runtime: Option<PathBuf>,
    ) -> Result<Value, String>;
}

/// yt-dlp-rs (vendored, pinned).
pub struct YtDlpRs;

impl NativeExtractor for YtDlpRs {
    fn extract(
        &self,
        url: &str,
        selector: &str,
        visitor: Option<String>,
        js_runtime: Option<PathBuf>,
    ) -> Result<Value, String> {
        let client = yt_dlp_rs::YoutubeDl::with_options(
            yt_dlp_rs::YoutubeOptions {
                no_playlist: true,
                playback_format: Some(selector.to_owned()),
                playback_visitor_data: visitor,
                js_runtime,
                ..Default::default()
            },
            yt_dlp_rs::HttpOptions {
                socket_timeout: Some(12.0),
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let info = client
            .extract_info_with_format(url, Some(selector))
            .map_err(|e| e.to_string())?;
        serde_json::to_value(info).map_err(|e| e.to_string())
    }
}

pub type VisitorFn = Box<dyn Fn(bool) -> Option<String> + Send + Sync>;

pub struct Resolver {
    native: Arc<dyn NativeExtractor>,
    ytdlp: PathBuf,
    node_program: PathBuf,
    node: OnceCell<Option<PathBuf>>,
    visitor: VisitorFn,
    slots: Arc<Semaphore>,
    cache: Mutex<HashMap<String, (Stream, Instant)>>,
    probe: reqwest::Client,
    native_timeout: Duration,
    /// YouTube account cookies (Netscape format) for external yt-dlp.
    cookies: Option<PathBuf>,
    /// External yt-dlp (PO tokens, cookies) first, the native extractor as fallback.
    external_first: bool,
    last_extract: tokio::sync::Mutex<Option<Instant>>,
    health: Mutex<ExtractorHealth>,
}

impl Resolver {
    pub fn new(
        native: Arc<dyn NativeExtractor>,
        ytdlp: PathBuf,
        node_program: PathBuf,
        visitor: VisitorFn,
    ) -> anyhow::Result<Self> {
        let probe = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(3))
            .timeout(PROBE_TIMEOUT)
            .build()?;
        Ok(Self {
            native,
            ytdlp,
            node_program,
            node: OnceCell::new(),
            visitor,
            slots: Arc::new(Semaphore::new(SLOTS)),
            cache: Mutex::new(HashMap::new()),
            probe,
            native_timeout: NATIVE_TIMEOUT,
            cookies: None,
            external_first: false,
            last_extract: tokio::sync::Mutex::new(None),
            health: Mutex::new(ExtractorHealth::default()),
        })
    }

    /// Account cookies for external yt-dlp, and whether it goes first.
    pub fn with_youtube(mut self, cookies: Option<PathBuf>, external_first: bool) -> Self {
        self.cookies = cookies;
        self.external_first = external_first;
        self
    }

    /// Waits until [`EXTRACT_GAP`] has passed since the previous extraction.
    async fn pace(&self) {
        let mut last = self.last_extract.lock().await;
        if let Some(at) = *last {
            let wait = EXTRACT_GAP.saturating_sub(at.elapsed());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        *last = Some(Instant::now());
    }

    /// Skips Node detection (tests, or a host known to lack Node).
    #[cfg(test)]
    pub fn with_node(self, node: Option<PathBuf>) -> Self {
        let _ = self.node.set(node);
        self
    }

    async fn node(&self) -> Option<PathBuf> {
        self.node
            .get_or_init(|| detect_node(&self.node_program))
            .await
            .clone()
    }

    fn cached(&self, key: &str) -> Option<Stream> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        cache.retain(|_, (_, until)| *until > now);
        cache.get(key).map(|(stream, _)| stream.clone())
    }

    /// The audio stream for a video id. `fresh` drops the cached URL first (403, expiry).
    pub async fn resolve(
        &self,
        video_id: &str,
        music: bool,
        fresh: bool,
    ) -> Result<Stream, ResolveError> {
        if !valid_video_id(video_id) {
            return Err(ResolveError::Failed("not a YouTube video id".into()));
        }
        let key = format!("{video_id}:{music}");
        if fresh {
            self.cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
        } else if let Some(stream) = self.cached(&key) {
            return Ok(stream);
        }
        let _slot = self
            .slots
            .acquire()
            .await
            .map_err(|_| ResolveError::Failed("resolver closed".into()))?;
        let url = format!("https://www.youtube.com/watch?v={video_id}");
        let node = self.node().await;
        let configured = self.configured();
        let first = self.first_for(&key, fresh);
        self.pace().await;
        let (stream, via) = match self.extract(first, &url, music, node.clone()).await {
            Ok(stream) => (stream, first),
            Err(message) if rate_limited(&message) => return Err(ResolveError::RateLimited),
            // The configured native-first order keeps vidcue's rule: only extractor
            // limitations fall back. yt-dlp, or native taking over for it, always falls back.
            Err(message)
                if first == Via::External || first != configured || fallback_eligible(&message) =>
            {
                let second = first.other();
                tracing::info!(
                    video_id,
                    "{} failed, trying the {}: {}",
                    first.name(),
                    second.name(),
                    sanitize(&message)
                );
                self.pace().await;
                match self.extract(second, &url, music, node).await {
                    Ok(stream) => (stream, second),
                    Err(other) if rate_limited(&other) => return Err(ResolveError::RateLimited),
                    // yt-dlp's diagnostic is the more useful one.
                    Err(other) => {
                        let reason = if first == Via::External {
                            message
                        } else {
                            other
                        };
                        return Err(ResolveError::Failed(sanitize(&reason)));
                    }
                }
            }
            Err(message) => return Err(ResolveError::Failed(sanitize(&message))),
        };
        tracing::info!(video_id, via = via.name(), "stream resolved");
        self.served(key.clone(), via);
        self.remember(key, &stream);
        Ok(stream)
    }

    fn configured(&self) -> Via {
        if self.external_first {
            Via::External
        } else {
            Via::Native
        }
    }

    /// The extractor to try first. A `fresh` call for a song means its last URL failed in
    /// playback: that counts against the extractor that served it, and the other one goes
    /// first for this song. Repeated failures demote an extractor for every song.
    fn first_for(&self, key: &str, fresh: bool) -> Via {
        let configured = self.configured();
        let now = Instant::now();
        let mut health = self.health.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((via, until)) = health.demoted
            && until <= now
        {
            health.demoted = None;
            tracing::info!("the {} goes first again", via.name());
        }
        let mut first = match health.demoted {
            Some((via, _)) if via == configured => configured.other(),
            _ => configured,
        };
        if fresh && let Some(failed) = health.served.get(key).copied() {
            let strikes = health.strikes.entry(failed).or_default();
            strikes.retain(|at| now.duration_since(*at) < STRIKE_WINDOW);
            strikes.push(now);
            let demote = strikes.len() >= STRIKES;
            if demote {
                strikes.clear();
                if health.demoted.map(|(via, _)| via) != Some(failed) {
                    tracing::warn!(
                        "streams from the {} keep failing in playback; the {} goes first for {} min",
                        failed.name(),
                        failed.other().name(),
                        DEMOTED_FOR.as_secs() / 60
                    );
                }
                health.demoted = Some((failed, now + DEMOTED_FOR));
            }
            first = failed.other();
        }
        first
    }

    fn served(&self, key: String, via: Via) {
        let mut health = self.health.lock().unwrap_or_else(|e| e.into_inner());
        if health.served.len() >= SERVED_CAP && !health.served.contains_key(&key) {
            health.served.clear();
        }
        health.served.insert(key, via);
    }

    async fn extract(
        &self,
        via: Via,
        url: &str,
        music: bool,
        node: Option<PathBuf>,
    ) -> Result<Stream, String> {
        match via {
            Via::Native => self.native(url, music, node).await,
            Via::External => self.external(url, node.as_deref()).await,
        }
    }

    /// The audio stream of a SoundCloud or Bandcamp page, through external yt-dlp.
    pub async fn resolve_page(&self, url: &str, fresh: bool) -> Result<Stream, ResolveError> {
        if !url.starts_with("https://") {
            return Err(ResolveError::Failed("not an HTTPS page".into()));
        }
        let key = format!("page:{url}");
        if fresh {
            self.cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
        } else if let Some(stream) = self.cached(&key) {
            return Ok(stream);
        }
        let _slot = self
            .slots
            .acquire()
            .await
            .map_err(|_| ResolveError::Failed("resolver closed".into()))?;
        let node = self.node().await;
        let stream = match self.external(url, node.as_deref()).await {
            Ok(stream) => stream,
            Err(message) if rate_limited(&message) => return Err(ResolveError::RateLimited),
            Err(message) => return Err(ResolveError::Failed(sanitize(&message))),
        };
        self.remember(key, &stream);
        Ok(stream)
    }

    fn remember(&self, key: String, stream: &Stream) {
        let ttl = if stream.live {
            MAX_TTL
        } else {
            ttl_at(&stream.url, unix_now())
        };
        if !ttl.is_zero() {
            self.cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, (stream.clone(), Instant::now() + ttl));
        }
    }

    /// yt-dlp-rs, then a one-byte probe of the chosen URL (a 403 here is fallback-eligible).
    async fn native(
        &self,
        url: &str,
        music: bool,
        node: Option<PathBuf>,
    ) -> Result<Stream, String> {
        let native = self.native.clone();
        let visitor = (self.visitor)(music);
        let owned = url.to_owned();
        let task = tokio::task::spawn_blocking(move || {
            native.extract(&owned, AUDIO_SELECTOR, visitor, node)
        });
        // A hung extraction is reported in fallback_eligible's own words, so it falls back.
        let data = match tokio::time::timeout(self.native_timeout, task).await {
            Ok(Ok(result)) => result?,
            Ok(Err(join)) => return Err(format!("native extractor panicked: {join}")),
            Err(_) => return Err("native extractor did not supply a stream in time".into()),
        };
        let stream = parse_stream(&data)?;
        self.wait_available(&data).await;
        self.probe(&stream).await?;
        Ok(stream)
    }

    async fn wait_available(&self, data: &Value) {
        let wait = available_wait(data, unix_now());
        if !wait.is_zero() {
            tracing::debug!(
                wait_ms = wait.as_millis() as u64,
                "waiting until YouTube serves the stream"
            );
            tokio::time::sleep(wait).await;
        }
    }

    /// Probes the URL, repeating a 403 [`PROBE_RETRIES`] times (fresh URLs are refused for a
    /// few seconds, see [`MAX_AVAILABLE_WAIT`]).
    async fn probe(&self, stream: &Stream) -> Result<(), String> {
        let mut tries = 0;
        loop {
            match self.probe_once(stream).await {
                Err(message) if message.contains("403") && tries < PROBE_RETRIES => {
                    tries += 1;
                    tokio::time::sleep(PROBE_RETRY_GAP).await;
                }
                result => return result,
            }
        }
    }

    /// `Range: bytes=0-0` with the forwarded headers; mirrors vidcue's native playback probe.
    async fn probe_once(&self, stream: &Stream) -> Result<(), String> {
        if stream.live {
            return Ok(());
        }
        let mut request = self.probe.get(&stream.url).header("Range", PROBE_RANGE);
        for (name, value) in &stream.headers {
            request = request.header(name.as_str(), value.as_str());
        }
        match request.send().await {
            Ok(response) => match response.status().as_u16() {
                429 => Err("HTTP Error 429 from the stream host".into()),
                code @ (403 | 404 | 410) => Err(format!("HTTP Error {code} from the stream host")),
                _ => Ok(()),
            },
            // Unreachable now does not prove the URL bad; ffmpeg reconnects and the player
            // re-resolves on failure.
            Err(err) => {
                tracing::debug!("stream probe failed: {}", err.without_url());
                Ok(())
            }
        }
    }

    async fn external(&self, url: &str, node: Option<&Path>) -> Result<Stream, String> {
        let mut cmd = tokio::process::Command::new(&self.ytdlp);
        if let Some(cookies) = &self.cookies {
            cmd.arg("--cookies").arg(cookies);
        }
        cmd.args(ytdlp_args(url, EXTERNAL_SELECTOR, node))
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let output = match tokio::time::timeout(EXTERNAL_TIMEOUT, cmd.output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(err)) => return Err(format!("yt-dlp could not start: {err}")),
            Err(_) => return Err("yt-dlp timed out".into()),
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let last = stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("yt-dlp exited without a diagnostic");
            return Err(format!("yt-dlp failed: {last}"));
        }
        let data: Value = serde_json::from_slice(&output.stdout)
            .map_err(|_| "yt-dlp returned invalid metadata".to_owned())?;
        let stream = parse_stream(&data)?;
        self.wait_available(&data).await;
        self.probe(&stream).await?;
        Ok(stream)
    }
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
