//! SoundCloud and Bandcamp metadata through external yt-dlp (`--flat-playlist -J`).
//! These tracks play from their own URL, so they need no YouTube match.
use crate::{
    Candidate, Collection, CollectionKind, LinkError, Matched, PlayableRef, Resolver, Source,
    TrackMeta,
    http::{str_at, string_at},
    limiter::Host,
};
use serde_json::Value;
use url::Url;

fn entry_track(entry: &Value, source: Source) -> Option<TrackMeta> {
    let url = str_at(entry, "/webpage_url")
        .or_else(|| str_at(entry, "/url"))
        .filter(|u| u.starts_with("https://"))?
        .to_owned();
    let title = string_at(entry, "/title");
    let artist = ["/artist", "/uploader", "/channel"]
        .iter()
        .map(|p| string_at(entry, p))
        .find(|a| !a.is_empty());
    Some(TrackMeta {
        source,
        source_id: Some(string_at(entry, "/id"))
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| url.clone()),
        title: if title.is_empty() { url.clone() } else { title },
        artists: artist.into_iter().collect(),
        album: Some(string_at(entry, "/album")).filter(|a| !a.is_empty()),
        duration_ms: entry
            .get("duration")
            .and_then(Value::as_f64)
            .map(|s| (s * 1000.0) as u64),
        isrc: None,
        artwork: str_at(entry, "/thumbnail").map(str::to_owned),
        url,
    })
}

/// Parse `yt-dlp -J` output for one link.
pub(crate) fn collection_from_json(body: &Value, source: Source) -> Option<Collection> {
    if str_at(body, "/_type") == Some("playlist") {
        let tracks: Vec<TrackMeta> = body
            .get("entries")?
            .as_array()?
            .iter()
            .filter_map(|e| entry_track(e, source))
            .collect();
        return Some(Collection {
            kind: CollectionKind::Playlist,
            title: string_at(body, "/title"),
            total: Some(tracks.len() as u32),
            tracks,
            truncated: false,
        });
    }
    entry_track(body, source).map(Collection::single)
}

/// SoundCloud search results as match candidates (the page URL stands in for the id).
pub(crate) fn soundcloud_candidates(body: &Value) -> Vec<Candidate> {
    body.get("entries")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| {
                    let url = str_at(e, "/webpage_url")
                        .filter(|u| u.starts_with("https://soundcloud.com/"))?;
                    Some(Candidate {
                        video_id: url.to_owned(),
                        title: string_at(e, "/title"),
                        channel: string_at(e, "/uploader"),
                        duration_s: e
                            .get("duration")
                            .and_then(Value::as_f64)
                            .map(|d| d.round() as u64),
                        ..Candidate::default()
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Resolver {
    /// A full-length SoundCloud upload of the track, for songs YouTube cannot play here.
    /// Label uploads there are often 30-second previews; the length check rejects them.
    pub(crate) async fn soundcloud_match(
        &self,
        track: &TrackMeta,
        query: &str,
        exclude: &[String],
    ) -> Option<Matched> {
        let program = self.cfg.ytdlp.clone()?;
        let timeout = self.cfg.ytdlp_timeout;
        let search = format!("scsearch8:{query}");
        let output = self
            .limiter
            .run(Host::Ytdlp, || async {
                let child = tokio::process::Command::new(&program)
                    .args([
                        "--ignore-config",
                        "--no-warnings",
                        "--flat-playlist",
                        "-J",
                        "--",
                        &search,
                    ])
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output();
                tokio::time::timeout(timeout, child)
                    .await
                    .map_err(|_| LinkError::unavailable("yt-dlp timed out"))?
                    .map_err(|e| LinkError::Unavailable(format!("could not run yt-dlp: {e}")))
            })
            .await
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let body: Value = serde_json::from_slice(&output.stdout).ok()?;
        let candidates = soundcloud_candidates(&body);
        let best = candidates
            .iter()
            .filter(|c| !exclude.contains(&c.video_id))
            .filter_map(|c| crate::matcher::score(track, c).map(|s| (s, c)))
            .filter(|(s, _)| *s >= crate::matcher::ACCEPT)
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(Matched::Direct(PlayableRef {
            url: best.1.video_id.clone(),
            source: Source::SoundCloud,
        }))
    }

    pub(crate) async fn ytdlp(&self, url: &Url, source: Source) -> Result<Collection, LinkError> {
        let Some(program) = self.cfg.ytdlp.clone() else {
            return Err(LinkError::unsupported(
                "SoundCloud and Bandcamp links need yt-dlp, which is not configured",
            ));
        };
        let timeout = self.cfg.ytdlp_timeout;
        let max = self.cfg.max_tracks.to_string();
        let output = self
            .limiter
            .run(Host::Ytdlp, || async {
                let child = tokio::process::Command::new(&program)
                    .args([
                        "--ignore-config",
                        "--no-warnings",
                        "--flat-playlist",
                        "--playlist-end",
                        &max,
                        "-J",
                        "--",
                        url.as_str(),
                    ])
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output();
                tokio::time::timeout(timeout, child)
                    .await
                    .map_err(|_| LinkError::unavailable("yt-dlp timed out"))?
                    .map_err(|e| LinkError::Unavailable(format!("could not run yt-dlp: {e}")))
            })
            .await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let line = stderr
                .lines()
                .rev()
                .find(|l| l.contains("ERROR"))
                .unwrap_or("yt-dlp failed")
                .chars()
                .take(200)
                .collect::<String>();
            return Err(
                if line.contains("404") || line.contains("Unable to download") {
                    LinkError::NotFound(line)
                } else {
                    LinkError::Unavailable(line)
                },
            );
        }
        let body: Value = serde_json::from_slice(&output.stdout)
            .map_err(|_| LinkError::unavailable("yt-dlp returned malformed JSON"))?;
        collection_from_json(&body, source)
            .ok_or_else(|| LinkError::not_found("the link has no playable tracks"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn soundcloud_previews_lose_to_full_uploads() {
        let body = json!({"entries": [
            {"title": "Song", "uploader": "artist", "duration": 30.0,
             "webpage_url": "https://soundcloud.com/artist/song"},
            {"title": "Artist - Song", "uploader": "fan", "duration": 240.4,
             "webpage_url": "https://soundcloud.com/fan/song"},
            {"title": "Song", "uploader": "x", "duration": 240.0, "webpage_url": "https://evil.invalid/x"}]});
        let found = soundcloud_candidates(&body);
        assert_eq!(found.len(), 2, "only soundcloud.com pages");
        let track = TrackMeta {
            title: "Song".into(),
            artists: vec!["Artist".into()],
            duration_ms: Some(240_000),
            ..TrackMeta::default()
        };
        let preview = crate::matcher::score(&track, &found[0]);
        assert!(preview.is_none() || preview.unwrap() < crate::matcher::ACCEPT);
        assert!(crate::matcher::score(&track, &found[1]).unwrap() >= crate::matcher::ACCEPT);
    }

    #[test]
    fn playlists_and_single_tracks_parse() {
        let playlist = json!({"_type": "playlist", "title": "Set", "entries": [
            {"id": "1", "url": "https://soundcloud.com/a/one", "title": "One", "duration": 61.5},
            {"id": "2", "url": "http://insecure.invalid/two", "title": "Two"}]});
        let c = collection_from_json(&playlist, Source::SoundCloud).unwrap();
        assert_eq!(c.tracks.len(), 1);
        assert_eq!(c.tracks[0].duration_ms, Some(61_500));
        let single = json!({"id": "9", "webpage_url": "https://artist.bandcamp.com/track/x",
            "title": "X", "artist": "Artist"});
        let c = collection_from_json(&single, Source::Bandcamp).unwrap();
        assert_eq!(c.kind, CollectionKind::Track);
        assert_eq!(c.tracks[0].artists, ["Artist"]);
    }
}
