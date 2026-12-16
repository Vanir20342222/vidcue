//! `dcbot check-songs`: import links the way `/play` does and run every song through the
//! real playback path: match, stream resolution with the fallbacks, then ffmpeg producing
//! audio. One line per song; exits non-zero when any song fails. Matches that work are
//! cached in the bot database, so the bot plays them at once afterwards.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use tokio::io::AsyncReadExt;

use crate::config::Config;
use crate::db;
use crate::player::queue::{Entry, SourceRef};
use crate::player::source::ffmpeg_args;
use crate::player::sources::{Catalog, LoadError, Sources};

#[derive(clap::Args)]
pub struct CheckArgs {
    /// Spotify, Apple Music, Deezer, YouTube or SoundCloud links.
    #[arg(required = true)]
    links: Vec<String>,
    /// Check at most this many songs (across all links, duplicates removed).
    #[arg(long, default_value_t = 250)]
    limit: usize,
    /// Songs checked at the same time.
    #[arg(long, default_value_t = 1)]
    jobs: usize,
    /// Seconds to wait after each song, like real listening; bursts get the IP flagged.
    #[arg(long, default_value_t = 3)]
    pace: u64,
}

/// Opus bytes that prove ffmpeg is producing audio (about 2 s at the bot's bitrate).
const AUDIO_BYTES: usize = 24 * 1024;
const DECODE_TIMEOUT: Duration = Duration::from_secs(45);

fn label(e: &Entry) -> String {
    match &e.artist {
        Some(a) => format!("{a} – {}", e.title),
        None => e.title.clone(),
    }
}

fn identity(e: &Entry) -> String {
    match &e.source {
        SourceRef::Linked { meta } => meta
            .isrc
            .clone()
            .unwrap_or_else(|| format!("{}|{}", e.title.to_lowercase(), label(e).to_lowercase())),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Runs ffmpeg exactly as the player does and waits for the first audio.
async fn decodes(
    ffmpeg: &std::path::Path,
    spec: &crate::player::source::SourceSpec,
) -> Result<(), String> {
    let mut child = tokio::process::Command::new(ffmpeg)
        .args(ffmpeg_args(spec))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("ffmpeg did not start: {e}"))?;
    let mut out = child.stdout.take().ok_or("no ffmpeg output")?;
    let read = async {
        let mut buf = vec![0u8; 16 * 1024];
        let mut total = 0;
        while total < AUDIO_BYTES {
            let n = out.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total += n;
        }
        Ok::<usize, String>(total)
    };
    let total = tokio::time::timeout(DECODE_TIMEOUT, read)
        .await
        .map_err(|_| "ffmpeg produced no audio in time".to_owned())??;
    let _ = child.kill().await;
    if total < AUDIO_BYTES {
        let mut err = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr.read_to_string(&mut err).await;
        }
        return Err(format!(
            "ffmpeg stopped after {total} bytes: {}",
            err.lines().last().unwrap_or("no message")
        ));
    }
    Ok(())
}

/// What the player does: load, start ffmpeg; on a refused stream get a fresh URL twice, then
/// avoid the upload and load another one (the actor's recovery, `MAX_RETRIES` and `avoid`).
async fn play_like_the_bot(
    sources: &crate::player::sources::LiveSources,
    ffmpeg: &std::path::Path,
    mut entry: Entry,
) -> Result<String, String> {
    let mut switched = false;
    let mut last = String::new();
    loop {
        for attempt in 0..=crate::player::MAX_RETRIES {
            let playable = match sources.playable(&entry, attempt > 0).await {
                Ok(playable) => playable,
                Err(LoadError::RateLimited) => return Err("rate limited by YouTube".into()),
                Err(LoadError::Failed(reason)) => return Err(reason),
            };
            if let Some(source) = playable.resolved.clone() {
                entry.source = *source;
            }
            match decodes(ffmpeg, &playable.spec).await {
                Ok(()) => {
                    return Ok(match &entry.source {
                        SourceRef::Youtube { video_id, .. } => format!("youtube {video_id}"),
                        SourceRef::Page { url } => format!("page {url}"),
                        other => other.kind().to_owned(),
                    });
                }
                Err(why) => last = why,
            }
        }
        if switched || !sources.avoid(&entry) {
            return Err(last);
        }
        switched = true;
    }
}

pub async fn run(config: Config, args: CheckArgs) -> anyhow::Result<()> {
    let mut conn = db::open(&config.db_path)?;
    db::migrate(&mut conn)?;
    let store = db::Store::spawn(conn)?;
    let catalog = Catalog::new()?.with_links(
        Arc::new(db::links::DbLinkCache::new(store)),
        config.ytdlp.clone(),
    )?;
    let sources = crate::discord::live_sources(&config, &catalog)?;

    let mut entries: Vec<Entry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for link in &args.links {
        let Some(imported) = catalog.import(link, None).await else {
            anyhow::bail!("{link} is not a Spotify, Apple Music, Deezer or SoundCloud link");
        };
        let (found, notice) = imported.map_err(|e| anyhow::anyhow!("{link}: {e}"))?;
        eprintln!(
            "{link}: {} songs{}",
            found.len(),
            notice.map(|n| format!(" ({n})")).unwrap_or_default()
        );
        for e in found {
            if entries.len() < args.limit && seen.insert(identity(&e)) {
                entries.push(e);
            }
        }
    }
    let total = entries.len();
    eprintln!("checking {total} songs, {} at a time", args.jobs.max(1));
    let started = Instant::now();
    let ffmpeg = config.ffmpeg.clone();
    let pace = args.pace;
    let results: Vec<(usize, Entry, Result<String, String>, Duration)> =
        stream::iter(entries.into_iter().enumerate())
            .map(|(i, entry)| {
                let (sources, ffmpeg) = (sources.clone(), ffmpeg.clone());
                async move {
                    let t = Instant::now();
                    let result = play_like_the_bot(sources.as_ref(), &ffmpeg, entry.clone()).await;
                    let line = match &result {
                        Ok(via) => format!(
                            "OK   {:>3}/{total} {} [{via}] {:.1}s",
                            i + 1,
                            label(&entry),
                            t.elapsed().as_secs_f32()
                        ),
                        Err(why) => format!("FAIL {:>3}/{total} {} — {why}", i + 1, label(&entry)),
                    };
                    println!("{line}");
                    let elapsed = t.elapsed();
                    tokio::time::sleep(Duration::from_secs(pace)).await;
                    (i, entry, result, elapsed)
                }
            })
            .buffer_unordered(args.jobs.max(1))
            .collect()
            .await;
    let failed: Vec<_> = results.iter().filter(|r| r.2.is_err()).collect();
    println!(
        "\n{} of {total} songs play ({} failed) in {:.0}s",
        total - failed.len(),
        failed.len(),
        started.elapsed().as_secs_f32()
    );
    for (i, entry, result, _) in &failed {
        println!(
            "  failed {:>3}: {} — {}",
            i + 1,
            label(entry),
            result
                .as_ref()
                .err()
                .map(String::as_str)
                .unwrap_or_default()
        );
    }
    if !failed.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}
