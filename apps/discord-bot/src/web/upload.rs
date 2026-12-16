//! Audio uploads into the shared library (`<library>/global/uploads`). The file streams to a
//! hidden temporary name next to its destination, is checked with ffprobe (must hold an audio
//! stream of 1 s – 3 h), and only then gets its final, sanitised name.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::extract::{Multipart, Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde_json::json;
use tokio::io::AsyncWriteExt;

use super::WebState;
use super::api::{ApiResult, guard};
use crate::db::web as dbw;
use crate::library::AUDIO_EXTENSIONS;

pub const MAX_BYTES: u64 = 95 * 1024 * 1024;

fn fail(status: StatusCode, text: &str) -> axum::response::Response {
    (status, axum::Json(json!({ "error": text }))).into_response()
}

/// A safe file name: letters, digits and a few separators, no leading dot, at most 80 chars
/// and at most 200 UTF-8 bytes before the (allowlisted, lower-cased) extension.
pub fn safe_name(original: &str) -> Option<(String, String)> {
    let base = original.rsplit(['/', '\\']).next()?;
    let (stem, ext) = base.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    if !AUDIO_EXTENSIONS
        .iter()
        .any(|a| a.eq_ignore_ascii_case(&ext))
    {
        return None;
    }
    let mut clean: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')' | '&' | ',' | '\'') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches(|c: char| c == ' ' || c == '_' || c == '.')
        .chars()
        .take(80)
        .collect();
    if clean.len() > 200 {
        clean.truncate(clean.floor_char_boundary(200));
    }
    if clean.is_empty() {
        clean = "upload".into();
    }
    Some((clean, ext))
}

/// Publish a validated upload without replacing an earlier upload, even across requests.
fn publish(
    mut upload: tempfile::TempPath,
    dir: &Path,
    stem: &str,
    ext: &str,
) -> io::Result<PathBuf> {
    let names = std::iter::once(format!("{stem}.{ext}"))
        .chain((2..1000).map(|n| format!("{stem} ({n}).{ext}")))
        .chain(std::iter::once_with(|| {
            format!("{stem}-{}.{ext}", super::auth::random_token())
        }));
    for name in names {
        let dest = dir.join(name);
        match upload.persist_noclobber(&dest) {
            Ok(()) => return Ok(dest),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                upload = err.path;
            }
            Err(err) => return Err(err.error),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// ffprobe: an audio stream and a sane duration.
async fn probe(ffprobe: &Path, file: &Path) -> Result<f64, &'static str> {
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                "mp3,flac,ogg,mov,aac,wav,matroska,webm,asf",
                "-show_entries",
                "format=duration:stream=codec_type",
                "-of",
                "json",
                "--",
            ])
            .arg(file)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "Checking the file took too long.")?
    .map_err(|_| "The file could not be checked.")?;
    if !out.status.success() {
        return Err("That is not a playable audio file.");
    }
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|_| "That is not a playable audio file.")?;
    let has_audio = v["streams"]
        .as_array()
        .is_some_and(|s| s.iter().any(|s| s["codec_type"] == "audio"));
    let duration = v["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(0.0);
    if !has_audio {
        return Err("That file has no audio.");
    }
    if !(1.0..=3.0 * 3600.0).contains(&duration) {
        return Err("Songs must be between 1 second and 3 hours long.");
    }
    Ok(duration)
}

pub fn ffprobe_path(ffmpeg: &Path) -> PathBuf {
    ffmpeg.with_file_name("ffprobe")
}

/// Saves one file that is already in memory (a Discord attachment) through the same checks
/// as a dashboard upload. Returns its library name (`uploads/<file>`).
pub async fn ingest_bytes(
    config: &crate::config::Config,
    original_name: &str,
    bytes: Vec<u8>,
) -> Result<String, &'static str> {
    let Some((stem, ext)) = safe_name(original_name) else {
        return Err("Only audio files (mp3, flac, ogg, opus, m4a, wav…) can be uploaded.");
    };
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Files can be at most 95 MB.");
    }
    let root = config.global_library();
    let dir = root.join("uploads");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|_| "The library is not writable.")?;
    let temp = tempfile::Builder::new()
        .prefix(".upload-")
        .tempfile_in(&dir)
        .map_err(|_| "Saving failed.")?;
    let (file, path) = temp.into_parts();
    let mut file = tokio::fs::File::from_std(file);
    file.write_all(&bytes).await.map_err(|_| "Saving failed.")?;
    file.flush().await.map_err(|_| "Saving failed.")?;
    drop(file);
    probe(&ffprobe_path(&config.ffmpeg), &path).await?;
    let dest = publish(path, &dir, &stem, &ext).map_err(|_| "Saving failed.")?;
    Ok(dest
        .strip_prefix(&root)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default())
}

pub async fn upload(
    State(state): State<WebState>,
    headers: HeaderMap,
    UrlPath(guild): UrlPath<u64>,
    mut multipart: Multipart,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    if !ctx.access.dj {
        return Err(fail(StatusCode::FORBIDDEN, "Only DJs can upload."));
    }
    let dir = state.config.global_library().join("uploads");
    tokio::fs::create_dir_all(&dir).await.map_err(|_| {
        fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The library is not writable.",
        )
    })?;
    let mut saved = Vec::new();
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "The upload was interrupted."))?
    {
        let Some((stem, ext)) = field.file_name().and_then(safe_name) else {
            return Err(fail(
                StatusCode::BAD_REQUEST,
                "Only audio files (mp3, flac, ogg, opus, m4a, wav…) can be uploaded.",
            ));
        };
        let temp = tempfile::Builder::new()
            .prefix(".upload-")
            .tempfile_in(&dir)
            .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "Saving failed."))?;
        let (file, path) = temp.into_parts();
        let mut file = tokio::fs::File::from_std(file);
        let mut size = 0u64;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|_| fail(StatusCode::BAD_REQUEST, "The upload was interrupted."))?
        {
            size += chunk.len() as u64;
            if size > MAX_BYTES {
                return Err(fail(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Files can be at most 95 MB.",
                ));
            }
            file.write_all(&chunk)
                .await
                .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "Saving failed."))?;
        }
        file.flush()
            .await
            .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "Saving failed."))?;
        drop(file);
        probe(&ffprobe_path(&state.config.ffmpeg), &path)
            .await
            .map_err(|t| fail(StatusCode::BAD_REQUEST, t))?;
        let dest = publish(path, &dir, &stem, &ext)
            .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "Saving failed."))?;
        let name = dest
            .strip_prefix(state.config.global_library())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let user = ctx.session.user.id;
        let detail = json!({ "file": name });
        let _ = state
            .store
            .call(move |conn| dbw::audit(conn, Some(guild), Some(user), "upload", &detail))
            .await;
        saved.push(name);
    }
    if saved.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "Choose a file to upload."));
    }
    Ok(axum::Json(json!({ "ok": true, "files": saved })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitised_and_extensions_allowlisted() {
        assert_eq!(
            safe_name("My Song.MP3"),
            Some(("My Song".into(), "mp3".into()))
        );
        assert_eq!(
            safe_name("../../etc/passwd.flac"),
            Some(("passwd".into(), "flac".into()))
        );
        assert_eq!(
            safe_name("C:\\x\\a;b|c.ogg"),
            Some(("a_b_c".into(), "ogg".into()))
        );
        assert_eq!(
            safe_name(".hidden.opus").map(|(s, _)| s),
            Some("hidden".into())
        );
        assert_eq!(safe_name("....mp3").map(|(s, _)| s), Some("upload".into()));
        assert_eq!(safe_name("evil.exe"), None);
        assert_eq!(safe_name("noext"), None);
    }

    #[test]
    fn publishing_preserves_an_existing_upload() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.mp3");
        std::fs::write(&first, b"existing").unwrap();
        let mut upload = tempfile::NamedTempFile::new_in(&dir).unwrap();
        std::io::Write::write_all(&mut upload, b"new upload").unwrap();

        let saved = publish(upload.into_temp_path(), dir.path(), "a", "mp3").unwrap();
        assert_eq!(saved, dir.path().join("a (2).mp3"));
        assert_eq!(std::fs::read(first).unwrap(), b"existing");
        assert_eq!(std::fs::read(saved).unwrap(), b"new upload");
    }

    #[tokio::test]
    async fn probe_accepts_audio_and_rejects_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("tone.ogg");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:a",
                "libopus",
            ])
            .arg(&good)
            .status()
            .unwrap();
        assert!(status.success());
        let ffprobe = PathBuf::from("ffprobe");
        let d = probe(&ffprobe, &good).await.unwrap();
        assert!((1.5..2.5).contains(&d), "{d}");
        let fake = dir.path().join("fake.mp3");
        std::fs::write(&fake, b"MZ this is not audio").unwrap();
        assert!(probe(&ffprobe, &fake).await.is_err());
        let short = dir.path().join("short.ogg");
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=0.3",
                "-c:a",
                "libopus",
            ])
            .arg(&short)
            .status()
            .unwrap();
        assert!(probe(&ffprobe, &short).await.is_err(), "too short");
    }
}
