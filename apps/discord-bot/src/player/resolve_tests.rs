//! Resolver tests: a scripted native extractor, a fake `yt-dlp` script in a tempdir that
//! prints sanitised JSON, and a loopback HTTP fixture standing in for the media host.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::test_http;

const ID: &str = "abcdefghijk";

/// Native results in order; the last one repeats.
struct Scripted {
    results: Mutex<Vec<Result<Value, String>>>,
    calls: AtomicUsize,
    seen_runtime: Mutex<Option<PathBuf>>,
}

impl Scripted {
    fn new(results: Vec<Result<Value, String>>) -> Arc<Self> {
        Arc::new(Self {
            results: Mutex::new(results),
            calls: AtomicUsize::new(0),
            seen_runtime: Mutex::new(None),
        })
    }
}

impl NativeExtractor for Scripted {
    fn extract(
        &self,
        url: &str,
        selector: &str,
        _visitor: Option<String>,
        js_runtime: Option<PathBuf>,
    ) -> Result<Value, String> {
        assert_eq!(url, format!("https://www.youtube.com/watch?v={ID}"));
        assert_eq!(selector, AUDIO_SELECTOR);
        *self.seen_runtime.lock().unwrap() = js_runtime;
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut results = self.results.lock().unwrap();
        if results.len() > 1 {
            results.remove(0)
        } else {
            results[0].clone()
        }
    }
}

fn info(url: &str) -> Value {
    serde_json::json!({
        "id": ID,
        "title": "Synthetic song",
        "duration": 212.5,
        "url": url,
        "acodec": "opus",
        "protocol": "https",
        "http_headers": {
            "User-Agent": "fixture-agent/1",
            "Accept-Language": "en-us,en;q=0.5",
            "Cookie": "must-not-forward",
            "Authorization": "must-not-forward"
        }
    })
}

/// A fake yt-dlp that records its argv to `args.txt` and prints `json` (or fails).
fn fake_ytdlp(dir: &Path, json: Option<&Value>, stderr: &str) -> PathBuf {
    let path = dir.join("yt-dlp");
    let body = match json {
        Some(json) => {
            let file = dir.join("out.json");
            std::fs::write(&file, json.to_string()).unwrap();
            format!("cat '{}'", file.display())
        }
        None => format!("echo '{stderr}' >&2; exit 1"),
    };
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n{body}\n",
        dir.join("args.txt").display()
    );
    test_http::write_executable(&path, &script);
    path
}

fn resolver(native: Arc<Scripted>, ytdlp: PathBuf) -> Resolver {
    Resolver::new(
        native,
        ytdlp,
        PathBuf::from("node"),
        Box::new(|_| Some("synthetic-visitor".into())),
    )
    .unwrap()
    .with_node(Some(PathBuf::from("/opt/node-test/bin/node")))
}

#[tokio::test]
async fn native_success_is_probed_with_forwarded_headers_only_and_expired_urls_are_not_cached() {
    let (base, seen) = test_http::serve(|_| (206, b"x".to_vec())).await;
    let dir = tempfile::tempdir().unwrap();
    let native = Scripted::new(vec![Ok(info(&format!("{base}/audio?expire=1")))]);
    let resolver = resolver(native.clone(), fake_ytdlp(dir.path(), None, "unused"));
    let stream = resolver.resolve(ID, true, false).await.unwrap();
    assert!(stream.opus);
    assert!(!stream.live);
    assert_eq!(stream.duration, Some(Duration::from_secs_f64(212.5)));
    let mut names: Vec<&str> = stream.headers.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Accept-Language", "User-Agent"]);
    assert_eq!(
        native.seen_runtime.lock().unwrap().as_deref(),
        Some(Path::new("/opt/node-test/bin/node"))
    );
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let probe = requests[0].to_ascii_lowercase();
    assert!(probe.contains("range: bytes=0-16383"), "{probe}");
    assert!(probe.contains("user-agent: fixture-agent/1"), "{probe}");
    assert!(!probe.contains("authorization"), "{probe}");
    assert!(!dir.path().join("args.txt").exists(), "no fallback");

    // `expire=1` is long past, so the URL is not cached: the next call extracts again.
    resolver.resolve(ID, true, false).await.unwrap();
    assert_eq!(native.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn fresh_urls_are_cached_until_refresh_is_forced() {
    let (base, _) = test_http::serve(|_| (200, b"x".to_vec())).await;
    let dir = tempfile::tempdir().unwrap();
    let later = unix_now() + 6 * 3600;
    let native = Scripted::new(vec![Ok(info(&format!("{base}/a?expire={later}")))]);
    let resolver = resolver(native.clone(), fake_ytdlp(dir.path(), None, "unused"));
    resolver.resolve(ID, false, false).await.unwrap();
    resolver.resolve(ID, false, false).await.unwrap();
    assert_eq!(native.calls.load(Ordering::SeqCst), 1, "cache hit");
    resolver.resolve(ID, false, true).await.unwrap();
    assert_eq!(native.calls.load(Ordering::SeqCst), 2, "fresh bypasses");
}

#[tokio::test]
async fn a_forbidden_or_gone_native_url_falls_back_to_external_ytdlp() {
    for status in [403, 404, 410] {
        let (base, seen) = test_http::serve(move |request| {
            if request.starts_with("GET /native") {
                (status, Vec::new())
            } else {
                (206, b"x".to_vec())
            }
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let mut external = info(&format!("{base}/external"));
        external["acodec"] = "mp4a.40.2".into();
        let native = Scripted::new(vec![Ok(info(&format!("{base}/native")))]);
        let resolver = resolver(native, fake_ytdlp(dir.path(), Some(&external), ""));
        let stream = resolver.resolve(ID, false, false).await.unwrap();
        assert!(stream.url.ends_with("/external"), "{status}");
        assert!(!stream.opus);
        let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        // Spelled out, not built with ytdlp_args: it must match playback_extract.rs.
        let url = format!("https://www.youtube.com/watch?v={ID}");
        let expected = [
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
            "node:/opt/node-test/bin/node",
            "--format",
            EXTERNAL_SELECTOR,
            "--",
            url.as_str(),
        ];
        assert_eq!(args, expected, "{status}");
        assert_eq!(seen.lock().unwrap().len(), 2, "both URLs probed ({status})");
    }
}

#[tokio::test]
async fn ytdlp_first_uses_cookies_and_skips_the_native_extractor() {
    let (base, _seen) = test_http::serve(|_| (206, b"x".to_vec())).await;
    let dir = tempfile::tempdir().unwrap();
    let external = info(&format!("{base}/external"));
    // The native extractor would answer, but must not be asked.
    let native = Scripted::new(vec![Ok(info(&format!("{base}/native")))]);
    let cookies = dir.path().join("cookies.txt");
    let resolver = resolver(native, fake_ytdlp(dir.path(), Some(&external), ""))
        .with_youtube(Some(cookies.clone()), true);
    let stream = resolver.resolve(ID, false, false).await.unwrap();
    assert!(stream.url.ends_with("/external"));
    let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..2], ["--cookies", cookies.to_str().unwrap()]);
}

#[tokio::test]
async fn rate_limits_never_fall_back() {
    let dir = tempfile::tempdir().unwrap();
    let native = Scripted::new(vec![Err(
        "No eligible media formats. HTTP Error 429: Too Many Requests".into(),
    )]);
    let resolver = resolver(native, fake_ytdlp(dir.path(), None, "unused"));
    assert_eq!(
        resolver.resolve(ID, false, false).await,
        Err(ResolveError::RateLimited)
    );
    assert!(!dir.path().join("args.txt").exists(), "yt-dlp not called");
}

#[tokio::test]
async fn ineligible_errors_and_failed_fallbacks_are_reported_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let native = Scripted::new(vec![Err("Private video. Sign in".into())]);
    let r = resolver(native, fake_ytdlp(dir.path(), None, "unused"));
    let err = r.resolve(ID, false, false).await.unwrap_err();
    assert!(matches!(&err, ResolveError::Failed(m) if m.contains("Private video")));
    assert!(!dir.path().join("args.txt").exists());

    let native = Scripted::new(vec![Err("signature extraction failed".into())]);
    let r = resolver(
        native,
        fake_ytdlp(
            dir.path(),
            None,
            "ERROR: unable to download https://media.test/v?sig=secret-sig",
        ),
    );
    let ResolveError::Failed(message) = r.resolve(ID, false, false).await.unwrap_err() else {
        panic!("not a failure");
    };
    assert!(message.contains("yt-dlp failed"), "{message}");
    assert!(!message.contains("secret-sig"), "{message}");
    assert!(dir.path().join("args.txt").exists(), "fallback ran");
}

#[tokio::test]
async fn invalid_ids_are_refused_before_any_work() {
    let dir = tempfile::tempdir().unwrap();
    let native = Scripted::new(vec![Err("unused".into())]);
    let r = resolver(native.clone(), fake_ytdlp(dir.path(), None, "unused"));
    assert!(r.resolve("../etc", false, false).await.is_err());
    assert_eq!(native.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn fallback_eligible_table_mirrors_vidcue_services() {
    for message in [
        "HTTP error 429",
        "HTTP 429",
        "Server returned 429",
        "Too Many Requests",
        "YouTube rate limit",
        "HTTP status client error (429)",
        "status code 429",
    ] {
        assert!(rate_limited(message), "{message}");
        assert!(
            !fallback_eligible(&format!("No eligible media formats. {message}")),
            "{message}"
        );
    }
    for message in [
        "No eligible media formats; signature URL challenges",
        "Unsupported YouTube URL",
        "HTTP status client error (403 Forbidden)",
        "HTTP Error 404: Not Found",
        "HTTP Error 410 from the stream host",
        "Native YouTube solving requires Node.js 22+",
        "Configured native JavaScript runtime was not found",
        "native extractor returned no media",
        "native extractor did not supply a stream in time",
        "YouTube requires sign-in to play this video. Connect or reconnect your YouTube account",
        "Sign in to confirm you're not a bot",
        "Sign in to confirm your age",
    ] {
        assert!(fallback_eligible(message), "{message}");
    }
    for message in ["Private video", "Video unavailable", "connection reset"] {
        assert!(!fallback_eligible(message), "{message}");
    }
}

#[test]
fn ttl_reads_query_and_path_expiry() {
    let now = 1_000_000;
    assert_eq!(ttl_at("https://media.test/a", now), MAX_TTL);
    assert_eq!(
        ttl_at("https://media.test/a?expire=1000100", now),
        Duration::from_secs(70)
    );
    assert_eq!(
        ttl_at("https://media.test/a?expires=9999999", now),
        MAX_TTL,
        "capped at 300 s"
    );
    assert_eq!(
        ttl_at("https://media.test/videoplayback/expire/1000040/id/x", now),
        Duration::from_secs(10)
    );
    assert_eq!(ttl_at("https://media.test/a?expire=5", now), Duration::ZERO);
    assert_eq!(ttl_at("not a url", now), MAX_TTL);
}

#[test]
fn parse_prefers_the_audio_entry_of_requested_formats() {
    let data = serde_json::json!({
        "is_live": true,
        "http_headers": {"Referer": "https://www.example.org/"},
        "requested_formats": [
            {"url": "https://media.test/v", "acodec": "none", "vcodec": "vp9"},
            {"url": "https://media.test/a", "acodec": "opus", "protocol": "https",
             "http_headers": {"Origin": "https://www.example.org"}}
        ]
    });
    let stream = parse_stream(&data).unwrap();
    assert_eq!(stream.url, "https://media.test/a");
    assert!(stream.live && stream.opus);
    assert_eq!(stream.headers.len(), 2);
    assert!(parse_stream(&serde_json::json!({"url": "file:///etc/passwd"})).is_err());
    assert!(
        parse_stream(&serde_json::json!({
            "url": "https://media.test/a", "http_headers": {"Referer": "a\r\nX: 1"}
        }))
        .is_err()
    );
    let hls = serde_json::json!({"url": "https://media.test/m.m3u8", "acodec": "opus", "protocol": "m3u8_native"});
    assert!(!parse_stream(&hls).unwrap().opus, "HLS is re-encoded");
}

#[test]
fn node_versions() {
    for ok in ["v22.0.0", "v24.24.0\n", "v30.1.2"] {
        assert!(node_supported(ok), "{ok}");
    }
    for bad in ["v20.19.0", "deno 2.9.7 (stable, release)", "", "22.1.0"] {
        assert!(!node_supported(bad), "{bad}");
    }
}

#[tokio::test]
async fn node_detection_runs_version_then_exec_path() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str, version: &str| {
        let path = dir.path().join(name);
        test_http::write_executable(
            &path,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = -p ]; then printf '%s\\n' \"$0\"; exit 0; fi\necho {version}\n"
            ),
        );
        path
    };
    let good = make("node24", "v24.24.0");
    assert_eq!(detect_node(&good).await, Some(good.clone()));
    assert_eq!(detect_node(&make("node20", "v20.19.0")).await, None);
    assert_eq!(detect_node(&dir.path().join("missing")).await, None);
}

#[test]
fn sanitize_redacts_urls() {
    let text =
        sanitize("ERROR: 403 at https://media.test/v?sig=secret (url=https://x.invalid/?a=b)");
    assert!(!text.contains("secret") && !text.contains("a=b"), "{text}");
    assert!(text.contains("https://media.test/v?<redacted>"), "{text}");
}

/// DC3 live check: `DCBOT_LIVE_VIDEO_ID=<id> cargo test -p vidcue-discord-bot -- --ignored
/// live_resolves`. Needs Node 22+ on PATH (or DCBOT_NODE) and, for the fallback, yt-dlp.
#[tokio::test]
#[ignore = "live network"]
async fn live_resolves_a_public_video() {
    let id = std::env::var("DCBOT_LIVE_VIDEO_ID").expect("set DCBOT_LIVE_VIDEO_ID");
    let env_path = |key: &str, default: &str| {
        PathBuf::from(std::env::var(key).unwrap_or_else(|_| default.to_owned()))
    };
    let resolver = Resolver::new(
        Arc::new(YtDlpRs),
        env_path("DCBOT_YTDLP", "yt-dlp"),
        env_path("DCBOT_NODE", "node"),
        Box::new(|_| None),
    )
    .unwrap();
    let stream = resolver.resolve(&id, true, false).await.unwrap();
    assert!(stream.url.starts_with("https://"));
    assert!(stream.duration.is_some() || stream.live);
}
