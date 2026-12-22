//! `FfmpegSource`: every audio source (plan C5) is decoded by one ffmpeg process that writes
//! Ogg/Opus to stdout, wrapped as a songbird [`ChildContainer`]. Seeking, URL expiry and
//! reconnects all restart ffmpeg with `-ss`.
//!
//! Request headers and the user agent are passed to ffmpeg but never logged; logged URLs keep
//! only scheme, host and path ([`redact_url`]).

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use songbird::input::{ChildContainer, Input};

/// Opus bitrate when re-encoding (plan §1 audio data flow).
pub const OPUS_BITRATE: &str = "128k";
/// ffmpeg reconnects when a network read or write makes no progress for this long (µs).
const STALL_TIMEOUT_US: &str = "15000000";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceInput {
    /// A local file (library, upload).
    File(PathBuf),
    /// A remote URL (stream, radio). May carry a signed query, so it is redacted in logs.
    Url(String),
}

/// What to play and how. Build the argv with [`ffmpeg_args`].
#[derive(Clone, Debug, PartialEq)]
pub struct SourceSpec {
    pub input: SourceInput,
    /// Input seek (`-ss` before `-i`). Zero means from the start.
    pub start: Duration,
    /// Extra HTTP request headers for URL inputs, as (name, value) pairs.
    pub headers: Vec<(String, String)>,
    pub user_agent: Option<String>,
    /// The input's audio is already Opus, so it can be remuxed without re-encoding.
    pub input_is_opus: bool,
    /// Loudness gain in dB (DC4 normalisation). `None` or 0 means no filter.
    pub gain_db: Option<f32>,
}

impl SourceSpec {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let input_is_opus = has_opus_extension(&path);
        Self {
            input: SourceInput::File(path),
            start: Duration::ZERO,
            headers: Vec::new(),
            user_agent: None,
            input_is_opus,
            gain_db: None,
        }
    }

    /// Restart point for seek or recovery.
    #[must_use]
    pub fn starting_at(mut self, start: Duration) -> Self {
        self.start = start;
        self
    }

    fn has_gain(&self) -> bool {
        self.gain_db.is_some_and(|g| g.abs() >= 0.01)
    }

    /// `-c:a copy` only when the input is Opus and no filter runs (plan C5).
    pub fn copies_audio(&self) -> bool {
        self.input_is_opus && !self.has_gain()
    }

    /// A log-safe one-line description: redacted URL, header count only.
    pub fn describe(&self) -> String {
        let input = match &self.input {
            SourceInput::File(path) => path.display().to_string(),
            SourceInput::Url(url) => redact_url(url),
        };
        format!(
            "{input} start={:.3}s headers={} ua={} codec={}",
            self.start.as_secs_f64(),
            self.headers.len(),
            if self.user_agent.is_some() {
                "set"
            } else {
                "default"
            },
            if self.copies_audio() {
                "copy"
            } else {
                "libopus"
            }
        )
    }
}

/// Ogg Opus files and WebM/Matroska audio from YouTube carry Opus by extension convention;
/// anything else is re-encoded.
fn has_opus_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("opus"))
}

/// The ffmpeg argument vector (without the program name). Pure, golden-tested.
pub fn ffmpeg_args(spec: &SourceSpec) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let mut push = |items: &[&str]| args.extend(items.iter().map(OsString::from));
    push(&["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if let SourceInput::Url(url) = &spec.input
        && (url.starts_with("http://") || url.starts_with("https://"))
    {
        push(&[
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "5",
            // Without it a connection that goes silent blocks ffmpeg, and the song, forever.
            "-rw_timeout",
            STALL_TIMEOUT_US,
        ]);
        if let Some(ua) = spec.user_agent.as_deref().filter(|ua| single_line(ua)) {
            push(&["-user_agent", ua]);
        }
        // A CR or LF would let a value inject further headers, so such pairs are dropped.
        let joined: String = spec
            .headers
            .iter()
            .filter(|(k, v)| single_line(k) && single_line(v) && !k.contains(':'))
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        if !joined.is_empty() {
            push(&["-headers", &joined]);
        }
    }
    if !spec.start.is_zero() {
        push(&["-ss", &format_seconds(spec.start)]);
    }
    args.push("-i".into());
    match &spec.input {
        SourceInput::File(path) => args.push(path.as_os_str().to_owned()),
        SourceInput::Url(url) => args.push(url.into()),
    }
    let mut push = |items: &[&str]| args.extend(items.iter().map(OsString::from));
    push(&["-map", "0:a:0", "-vn", "-sn", "-dn"]);
    if spec.copies_audio() {
        push(&["-c:a", "copy"]);
    } else {
        if let Some(gain) = spec.gain_db.filter(|_| spec.has_gain()) {
            push(&["-af", &format!("volume={gain:.2}dB")]);
        }
        push(&[
            "-c:a",
            "libopus",
            "-b:a",
            OPUS_BITRATE,
            "-ar",
            "48000",
            "-ac",
            "2",
        ]);
    }
    push(&["-f", "ogg", "pipe:1"]);
    args
}

fn single_line(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\r', '\n'])
}

/// Seconds with millisecond precision, as ffmpeg's `-ss` accepts.
fn format_seconds(d: Duration) -> String {
    format!("{}.{:03}", d.as_secs(), d.subsec_millis())
}

/// Keeps scheme, host, port and path; drops credentials, query and fragment (signed stream
/// URLs keep their signature in the query).
pub fn redact_url(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(url) => {
            let mut out = format!("{}://", url.scheme());
            if let Some(host) = url.host_str() {
                out.push_str(host);
            }
            if let Some(port) = url.port() {
                out.push_str(&format!(":{port}"));
            }
            out.push_str(url.path());
            if url.query().is_some() || url.fragment().is_some() {
                out.push_str("?<redacted>");
            }
            out
        }
        Err(_) => "<unparseable url>".to_owned(),
    }
}

/// A running ffmpeg whose stdout is Ogg/Opus.
pub struct FfmpegSource {
    container: ChildContainer,
}

impl FfmpegSource {
    /// Spawns ffmpeg. stderr is read on a thread and logged with the input URL redacted.
    pub fn spawn(ffmpeg: &Path, spec: &SourceSpec) -> std::io::Result<Self> {
        let mut child = Command::new(ffmpeg)
            .args(ffmpeg_args(spec))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        tracing::debug!(source = %spec.describe(), "ffmpeg started");
        if let Some(stderr) = child.stderr.take() {
            let secret = match &spec.input {
                SourceInput::Url(url) => Some((url.clone(), redact_url(url))),
                SourceInput::File(_) => None,
            };
            std::thread::Builder::new()
                .name("ffmpeg-stderr".into())
                .spawn(move || {
                    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                        let line = match &secret {
                            Some((url, redacted)) => line.replace(url.as_str(), redacted),
                            None => line,
                        };
                        let line: String = line.chars().take(300).collect();
                        tracing::warn!("ffmpeg: {line}");
                    }
                })?;
        }
        Ok(Self {
            container: ChildContainer::from(child),
        })
    }

    /// The raw Ogg/Opus byte stream (tests read it directly).
    pub fn into_container(self) -> ChildContainer {
        self.container
    }
}

impl From<FfmpegSource> for Input {
    fn from(source: FfmpegSource) -> Self {
        source.container.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(spec: &SourceSpec) -> Vec<String> {
        ffmpeg_args(spec)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    const TAIL_ENCODE: [&str; 15] = [
        "-map", "0:a:0", "-vn", "-sn", "-dn", "-c:a", "libopus", "-b:a", "128k", "-ar", "48000",
        "-ac", "2", "-f", "ogg",
    ];

    #[test]
    fn golden_local_file_reencodes() {
        let spec = SourceSpec::file("/var/lib/dcbot/library/global/a song.flac");
        let mut expected = vec![
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "/var/lib/dcbot/library/global/a song.flac",
        ];
        expected.extend(TAIL_ENCODE);
        expected.push("pipe:1");
        assert_eq!(args(&spec), expected);
        assert!(!spec.copies_audio());
    }

    #[test]
    fn golden_opus_file_is_copied_and_seeks() {
        let spec =
            SourceSpec::file("/srv/music/track.opus").starting_at(Duration::from_millis(83_250));
        assert!(spec.copies_audio());
        assert_eq!(
            args(&spec),
            [
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "83.250",
                "-i",
                "/srv/music/track.opus",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "copy",
                "-f",
                "ogg",
                "pipe:1"
            ]
        );
    }

    #[test]
    fn golden_url_with_headers_gain_and_seek() {
        let spec = SourceSpec {
            input: SourceInput::Url("https://media.test/audio?sig=abc123&expire=1".into()),
            start: Duration::from_secs(5),
            headers: vec![
                ("Referer".into(), "https://www.example.org/".into()),
                ("X-Test".into(), "1".into()),
            ],
            user_agent: Some("dcbot-test/1".into()),
            input_is_opus: true,
            gain_db: Some(-3.5),
        };
        assert!(!spec.copies_audio(), "a gain filter forces a re-encode");
        let mut expected = vec![
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "5",
            "-rw_timeout",
            "15000000",
            "-user_agent",
            "dcbot-test/1",
            "-headers",
            "Referer: https://www.example.org/\r\nX-Test: 1\r\n",
            "-ss",
            "5.000",
            "-i",
            "https://media.test/audio?sig=abc123&expire=1",
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-af",
            "volume=-3.50dB",
        ];
        expected.extend(&TAIL_ENCODE[5..]);
        expected.push("pipe:1");
        assert_eq!(args(&spec), expected);
    }

    #[test]
    fn opus_url_without_gain_is_copied() {
        let spec = SourceSpec {
            input: SourceInput::Url("https://media.test/a.webm".into()),
            start: Duration::ZERO,
            headers: vec![],
            user_agent: None,
            input_is_opus: true,
            gain_db: Some(0.0),
        };
        let a = args(&spec);
        assert!(a.windows(2).any(|w| w == ["-c:a", "copy"]), "{a:?}");
        assert!(!a.contains(&"-af".to_owned()));
        assert!(!a.contains(&"-ss".to_owned()));
        assert!(!a.contains(&"-headers".to_owned()));
    }

    #[test]
    fn header_injection_is_dropped() {
        let spec = SourceSpec {
            input: SourceInput::Url("https://media.test/a".into()),
            start: Duration::ZERO,
            headers: vec![
                ("X-Ok".into(), "1".into()),
                ("X-Bad".into(), "1\r\nCookie: stolen".into()),
                ("Bad: name".into(), "1".into()),
            ],
            user_agent: Some("agent\nX-Injected: 1".into()),
            input_is_opus: false,
            gain_db: None,
        };
        let a = args(&spec);
        let at = a.iter().position(|x| x == "-headers").unwrap();
        assert_eq!(a[at + 1], "X-Ok: 1\r\n");
        assert!(!a.contains(&"-user_agent".to_owned()));
        let only_bad = SourceSpec {
            headers: vec![("X-Bad".into(), "\n".into())],
            user_agent: None,
            ..spec
        };
        assert!(!args(&only_bad).contains(&"-headers".to_owned()));
    }

    #[test]
    fn describe_never_shows_query_headers_or_agent() {
        let spec = SourceSpec {
            input: SourceInput::Url(
                "https://user:pw@media.test:8443/v/stream.m3u8?sig=secret-sig#frag".into(),
            ),
            start: Duration::from_millis(1500),
            headers: vec![("Cookie".into(), "session=secret-cookie".into())],
            user_agent: Some("secret-agent".into()),
            input_is_opus: false,
            gain_db: None,
        };
        let text = spec.describe();
        for leaked in [
            "secret-sig",
            "secret-cookie",
            "secret-agent",
            "pw",
            "user",
            "frag",
        ] {
            assert!(!text.contains(leaked), "{leaked} in {text}");
        }
        assert!(
            text.starts_with("https://media.test:8443/v/stream.m3u8?<redacted>"),
            "{text}"
        );
        assert!(
            text.contains("start=1.500s headers=1 ua=set codec=libopus"),
            "{text}"
        );
    }

    #[test]
    fn redact_url_cases() {
        assert_eq!(
            redact_url("https://media.test/a/b.opus"),
            "https://media.test/a/b.opus"
        );
        assert_eq!(
            redact_url("http://radio.invalid:8000/live?token=x"),
            "http://radio.invalid:8000/live?<redacted>"
        );
        assert_eq!(redact_url("not a url"), "<unparseable url>");
    }

    /// Reads the whole Ogg stream ffmpeg writes for `spec`.
    fn run_source(spec: &SourceSpec) -> Vec<u8> {
        use std::io::Read;
        let mut container = FfmpegSource::spawn(Path::new("ffmpeg"), spec)
            .expect("ffmpeg must be on PATH (CI installs it)")
            .into_container();
        let mut bytes = Vec::new();
        container.read_to_end(&mut bytes).unwrap();
        bytes
    }

    fn make_fixture(path: &Path, codec: &[&str]) {
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
            .args(codec)
            .arg(path)
            .status()
            .expect("ffmpeg must be on PATH (CI installs it)");
        assert!(
            status.success(),
            "ffmpeg could not create the synthetic input"
        );
    }

    fn assert_ogg_opus(bytes: &[u8]) {
        assert!(bytes.len() > 1000, "only {} bytes", bytes.len());
        assert_eq!(&bytes[..4], b"OggS", "Ogg capture pattern");
        let head = bytes.windows(8).position(|w| w == b"OpusHead");
        assert!(head.is_some(), "no OpusHead packet");
        // OpusHead: channel count at offset 9, input sample rate (LE u32) at offset 12.
        let head = head.unwrap();
        assert_eq!(bytes[head + 9], 2, "stereo");
    }

    #[test]
    fn ffmpeg_encodes_a_wav_to_ogg_opus() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("sine.wav");
        make_fixture(&wav, &["-ac", "2"]);
        let spec = SourceSpec::file(&wav);
        assert!(!spec.copies_audio());
        let bytes = run_source(&spec);
        assert_ogg_opus(&bytes);
        let head = bytes.windows(8).position(|w| w == b"OpusHead").unwrap();
        let rate = u32::from_le_bytes(bytes[head + 12..head + 16].try_into().unwrap());
        assert_eq!(rate, 48_000);
    }

    /// songbird must be able to probe and decode what ffmpeg writes: this fails if the Ogg
    /// demuxer (our `symphonia` "ogg" feature) is missing, which live would only show as silence.
    #[tokio::test]
    async fn songbird_parses_the_ogg_opus_stream() {
        use songbird::input::codecs::{get_codec_registry, get_probe};
        use songbird::input::{Input, LiveInput};
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("sine.wav");
        make_fixture(&wav, &["-ac", "2"]);
        let input: Input = FfmpegSource::spawn(Path::new("ffmpeg"), &SourceSpec::file(&wav))
            .unwrap()
            .into();
        let input = input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .expect("songbird probes the stream");
        let Input::Live(LiveInput::Parsed(parsed), _) = input else {
            panic!("not parsed");
        };
        let track = parsed.format.default_track().expect("an audio track");
        assert_eq!(
            track.codec_params.codec,
            symphonia::core::codecs::CODEC_TYPE_OPUS
        );
        assert_eq!(track.codec_params.sample_rate, Some(48_000));
    }

    #[test]
    fn ffmpeg_copies_an_opus_file_and_seeks() {
        let dir = tempfile::tempdir().unwrap();
        let opus = dir.path().join("sine.opus");
        make_fixture(&opus, &["-ac", "2", "-c:a", "libopus", "-b:a", "64k"]);
        let spec = SourceSpec::file(&opus).starting_at(Duration::from_millis(500));
        assert!(spec.copies_audio());
        assert_ogg_opus(&run_source(&spec));
    }

    /// The media host stops sending mid-file without closing. ffmpeg must give up on that
    /// connection and fetch the rest over a new one.
    #[test]
    fn a_silent_media_host_is_reconnected() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("sine.wav");
        make_fixture(&wav, &["-ac", "2"]);
        let body = std::fs::read(&wav).unwrap();
        let total = body.len();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.wav", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut silent = Vec::new();
            for (n, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    request.push(byte[0]);
                }
                let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
                let from: usize = request
                    .split("range: bytes=")
                    .nth(1)
                    .and_then(|r| r.split('-').next()?.parse().ok())
                    .unwrap_or(0);
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {from}-{}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    total - 1,
                    total - from
                );
                let _ = stream.write_all(head.as_bytes());
                if n == 0 {
                    let _ = stream.write_all(&body[..total / 2]);
                    silent.push(stream);
                } else {
                    let _ = stream.write_all(&body[from..]);
                }
            }
        });
        let spec = SourceSpec {
            input: SourceInput::Url(url),
            ..SourceSpec::file(&wav)
        };
        let mut argv = ffmpeg_args(&spec);
        let at = argv.iter().position(|a| a == "-rw_timeout").unwrap();
        argv[at + 1] = "1000000".into();
        let started = std::time::Instant::now();
        let out = Command::new("ffmpeg").args(argv).output().unwrap();
        assert_ogg_opus(&out.stdout);
        // The whole second of audio arrived, not only the half before the silence.
        let whole = run_source(&SourceSpec::file(&wav)).len();
        assert!(
            out.stdout.len() * 10 >= whole * 9,
            "{} of {whole} bytes",
            out.stdout.len()
        );
        assert!(
            started.elapsed() < Duration::from_secs(14),
            "waited for the stall"
        );
    }
}
