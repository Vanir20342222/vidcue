//! Tells YouTube Music playlists from YouTube video playlists in the account library.
//!
//! Most list ids decide it ([`vidcue_core::known_playlist_catalog`]), but an ordinary `PL…`
//! user playlist has the same shape whether it was made in YouTube Music or on YouTube. For
//! those, the first page is fetched once through the Music client and judged by how YouTube
//! Music labels its rows ([`vidcue_core::playlist_catalog::catalog_from_music_video_types`]).
//! Verdicts are kept by list id in a small JSON file, so each playlist is probed once.
use crate::browse::Browser;
use anyhow::Result;
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};
use vidcue_core::{Catalog, Media, MediaKind, Page, known_playlist_catalog, playlist_url};

/// Playlists probed per request, and at once. A library page lists about 50 playlists; the
/// rest are probed on later visits.
const PROBES_PER_CALL: usize = 24;
const PROBES_AT_ONCE: usize = 3;
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// Verdicts kept on disk; far more playlists than one account normally saves.
const MAX_VERDICTS: usize = 4096;

impl Browser {
    /// Fetches the first page of `list_id` through YouTube Music and judges it by its rows.
    /// `None` when the page has no rows to judge (empty, or a changed response).
    pub async fn probe_playlist_catalog(&self, list_id: &str) -> Result<Option<Catalog>> {
        let id = list_id.strip_prefix("VL").unwrap_or(list_id);
        let data = self
            .post(true, "browse", json!({"browseId": format!("VL{id}")}))
            .await?;
        Ok(catalog_from_rows(&data))
    }
}

/// Judges a YouTube Music playlist response by the `musicVideoType` of its track rows.
fn catalog_from_rows(data: &Value) -> Option<Catalog> {
    fn find<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
        match value {
            Value::Object(map) => map.get(key).or_else(|| {
                map.iter()
                    .filter(|(name, _)| name.as_str() != "menu")
                    .find_map(|(_, v)| find(v, key))
            }),
            Value::Array(items) => items.iter().find_map(|v| find(v, key)),
            _ => None,
        }
    }
    fn rows<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
        match value {
            Value::Object(map) => {
                if let Some(row) = map.get("musicResponsiveListItemRenderer") {
                    out.push(row);
                    return;
                }
                map.values().for_each(|v| rows(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| rows(v, out)),
            _ => {}
        }
    }
    // Only the track list counts, not the recommendation shelves under it.
    let shelf = ["musicPlaylistShelfRenderer", "musicShelfRenderer"]
        .into_iter()
        .find_map(|key| find(data, key))?;
    let mut list = Vec::new();
    rows(shelf, &mut list);
    vidcue_core::playlist_catalog::catalog_from_music_video_types(list.into_iter().map(|row| {
        find(row, "watchEndpointMusicConfig")
            .and_then(|config| config.get("musicVideoType"))
            .and_then(Value::as_str)
    }))
}

/// List id of a library card whose catalog its id cannot decide, without any `VL` prefix.
fn ambiguous_id(media: &Media) -> Option<&str> {
    let id = media.id.strip_prefix("VL").unwrap_or(&media.id);
    (media.kind == MediaKind::Playlist
        && !id.is_empty()
        && !id.starts_with("MPSP")
        && known_playlist_catalog(id, None).is_none())
    .then_some(id)
}

/// Cached catalog verdicts for ambiguous library playlists.
pub struct PlaylistCatalogs {
    path: PathBuf,
    verdicts: Mutex<HashMap<String, Catalog>>,
    /// Probed this session without a verdict (failed or inconclusive): shown as videos and
    /// not probed again until the app restarts.
    attempted: Mutex<HashSet<String>>,
}

impl PlaylistCatalogs {
    /// Opens the verdict file at `path`. A missing or unreadable file starts empty: every
    /// verdict can be probed again.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let verdicts = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            verdicts: Mutex::new(verdicts),
            attempted: Mutex::new(HashSet::new()),
        }
    }

    pub fn get(&self, list_id: &str) -> Option<Catalog> {
        let id = list_id.strip_prefix("VL").unwrap_or(list_id);
        self.verdicts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .copied()
    }

    /// Moves playlists with a cached Music verdict to YouTube Music and returns the ids
    /// that still need a probe.
    pub fn apply(&self, page: &mut Page) -> Vec<String> {
        let verdicts = self
            .verdicts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let attempted = self
            .attempted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pending = Vec::new();
        for media in &mut page.items {
            let Some(id) = ambiguous_id(media) else {
                continue;
            };
            match verdicts.get(id) {
                Some(Catalog::Music) => media.url = playlist_url(id, Catalog::Music),
                Some(Catalog::Video) => {}
                None if !attempted.contains(id) => pending.push(id.to_owned()),
                None => {}
            }
        }
        pending
    }

    /// Probes the ambiguous, not yet judged playlists among `ids` (bounded per call) and
    /// returns the verdict for every id that has one. A failed probe leaves the playlist a
    /// video playlist for this session.
    pub async fn resolve(&self, browser: &Browser, ids: &[String]) -> HashMap<String, Catalog> {
        let wanted: Vec<String> = {
            let verdicts = self
                .verdicts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut attempted = self
                .attempted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut seen = HashSet::new();
            ids.iter()
                .map(|id| id.strip_prefix("VL").unwrap_or(id))
                .filter(|id| known_playlist_catalog(id, None).is_none() && !id.starts_with("MPSP"))
                .filter(|id| !verdicts.contains_key(*id) && seen.insert(*id))
                .filter(|id| attempted.insert((*id).to_owned()))
                .take(PROBES_PER_CALL)
                .map(str::to_owned)
                .collect()
        };
        let found: Vec<(String, Catalog)> = stream::iter(wanted)
            .map(|id| async move {
                let verdict =
                    tokio::time::timeout(PROBE_TIMEOUT, browser.probe_playlist_catalog(&id))
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten();
                verdict.map(|catalog| (id, catalog))
            })
            .buffer_unordered(PROBES_AT_ONCE)
            .filter_map(|verdict| async move { verdict })
            .collect()
            .await;
        let mut verdicts = self
            .verdicts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !found.is_empty() {
            verdicts.extend(found);
            if verdicts.len() > MAX_VERDICTS {
                let keep: HashSet<&str> = ids
                    .iter()
                    .map(|id| id.strip_prefix("VL").unwrap_or(id))
                    .collect();
                let excess = verdicts.len() - MAX_VERDICTS;
                let drop: Vec<String> = verdicts
                    .keys()
                    .filter(|id| !keep.contains(id.as_str()))
                    .take(excess)
                    .cloned()
                    .collect();
                for id in drop {
                    verdicts.remove(&id);
                }
            }
            // Losing the file only means probing again later.
            if let Ok(bytes) = serde_json::to_vec(&*verdicts) {
                let _ = crate::paths::atomic_write(&self.path, &bytes);
            }
        }
        ids.iter()
            .filter_map(|id| {
                let key = id.strip_prefix("VL").unwrap_or(id);
                verdicts.get(key).map(|catalog| (id.clone(), *catalog))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn rows(types: &[&str]) -> Value {
        let rows: Vec<Value> = types
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                json!({"musicResponsiveListItemRenderer":{
                    "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{
                        "text":format!("Row {index}"),
                        "navigationEndpoint":{"watchEndpoint":{"videoId":format!("video{index:04}"),
                            "watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":kind}}}}
                    }]}}}],
                    // Menu actions must not count as rows' types.
                    "menu":{"menuRenderer":{"items":[{"menuNavigationItemRenderer":{"navigationEndpoint":{"watchEndpoint":{
                        "watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}}}}}}]}}
                }})
            })
            .collect();
        json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{"contents":[
            {"musicPlaylistShelfRenderer":{"contents":rows}},
            // Recommendations below the track list are not the playlist.
            {"musicCarouselShelfRenderer":{"contents":[
                {"musicResponsiveListItemRenderer":{"overlay":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}}}},
                {"musicResponsiveListItemRenderer":{"overlay":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}}}}
            ]}}
        ]}}}}})
    }

    #[test]
    fn rows_decide_by_song_majority_and_ignore_menus_and_recommendations() {
        let atv = "MUSIC_VIDEO_TYPE_ATV";
        let omv = "MUSIC_VIDEO_TYPE_OMV";
        let ugc = "MUSIC_VIDEO_TYPE_UGC";
        assert_eq!(
            catalog_from_rows(&rows(&[atv, omv, ugc])),
            Some(Catalog::Music)
        );
        assert_eq!(
            catalog_from_rows(&rows(&[ugc, ugc, atv])),
            Some(Catalog::Video)
        );
        assert_eq!(catalog_from_rows(&rows(&[])), None);
        assert_eq!(catalog_from_rows(&json!({})), None);
    }

    #[tokio::test]
    async fn ambiguous_library_playlists_are_probed_once_through_music_and_cached() {
        let posts = Arc::new(AtomicUsize::new(0));
        let counter = posts.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            if request.starts_with("GET") {
                return (
                    200,
                    String::new(),
                    br#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.to_vec(),
                );
            }
            counter.fetch_add(1, Ordering::SeqCst);
            assert!(
                request.contains("X-Youtube-Client-Name: 67")
                    || request.contains("x-youtube-client-name: 67"),
                "probes use the YouTube Music client"
            );
            let body: Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
            let atv = "MUSIC_VIDEO_TYPE_ATV";
            let ugc = "MUSIC_VIDEO_TYPE_UGC";
            match body["browseId"].as_str().unwrap() {
                "VLPLsyntheticmusic" => (
                    200,
                    String::new(),
                    rows(&[atv, atv, ugc]).to_string().into_bytes(),
                ),
                "VLPLsyntheticvideo" => (
                    200,
                    String::new(),
                    rows(&[ugc, ugc]).to_string().into_bytes(),
                ),
                _ => (404, String::new(), Vec::new()),
            }
        })
        .await;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let mut browser = Browser::new(client, None, 0);
        browser.set_test_origins(&base);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("playlist_catalogs.json");
        let catalogs = PlaylistCatalogs::open(&path);

        let card = |id: &str| Media {
            id: id.into(),
            kind: MediaKind::Playlist,
            url: format!("https://www.youtube.com/playlist?list={id}"),
            browse_id: Some(format!("VL{id}")),
            ..Default::default()
        };
        let mut page = Page {
            items: vec![
                card("PLsyntheticmusic"),
                card("PLsyntheticvideo"),
                card("PLsyntheticbroken"),
                // Decided by id; never probed.
                card("LL"),
                card("RDCLAK5uy_synthetic"),
            ],
            ..Default::default()
        };
        let pending = catalogs.apply(&mut page);
        assert_eq!(
            pending,
            ["PLsyntheticmusic", "PLsyntheticvideo", "PLsyntheticbroken"]
        );

        let mut asked = pending.clone();
        asked.push("LL".into());
        let found = catalogs.resolve(&browser, &asked).await;
        assert_eq!(posts.load(Ordering::SeqCst), 3);
        assert_eq!(found.get("PLsyntheticmusic"), Some(&Catalog::Music));
        assert_eq!(found.get("PLsyntheticvideo"), Some(&Catalog::Video));
        assert!(
            !found.contains_key("PLsyntheticbroken"),
            "a failed probe has no verdict"
        );
        assert!(!found.contains_key("LL"));

        // A second visit applies the verdicts without any request; the failed probe is not
        // retried this session.
        let found = catalogs.resolve(&browser, &asked).await;
        assert_eq!(posts.load(Ordering::SeqCst), 3);
        assert_eq!(found.len(), 2);
        assert!(catalogs.apply(&mut page).is_empty());
        assert_eq!(
            page.items[0].url,
            "https://music.youtube.com/playlist?list=PLsyntheticmusic"
        );
        assert_eq!(
            page.items[1].url,
            "https://www.youtube.com/playlist?list=PLsyntheticvideo"
        );
        assert_eq!(
            page.items[2].url,
            "https://www.youtube.com/playlist?list=PLsyntheticbroken"
        );

        // Verdicts survive a restart; the failed playlist is probed again then.
        let reopened = PlaylistCatalogs::open(&path);
        assert_eq!(reopened.get("VLPLsyntheticmusic"), Some(Catalog::Music));
        assert_eq!(reopened.get("PLsyntheticvideo"), Some(Catalog::Video));
        let mut page = Page {
            items: vec![card("PLsyntheticmusic"), card("PLsyntheticbroken")],
            ..Default::default()
        };
        assert_eq!(reopened.apply(&mut page), ["PLsyntheticbroken"]);
        assert!(page.items[0].url.starts_with("https://music.youtube.com/"));

        // A corrupt file starts empty instead of failing.
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(PlaylistCatalogs::open(&path).get("PLsyntheticmusic"), None);
        task.abort();
    }
}
