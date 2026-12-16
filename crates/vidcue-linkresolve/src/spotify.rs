//! Spotify without an account. The embed page (`/embed/{kind}/{id}`) carries the item's
//! metadata (at most 100 tracks) and an anonymous web-player token. Longer playlists
//! are read in full from the web-player backend with that token: the playlist service
//! lists every track URI, and the metadata service fills in the tracks the embed page
//! left out.
use crate::{
    Collection, CollectionKind, Kind, LinkError, Resolver, Source, TrackMeta,
    http::{self, str_at, string_at},
    limiter::Host,
};
use futures_util::{StreamExt, stream};
use regex::Regex;
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

/// The embed page lists at most this many tracks.
pub(crate) const EMBED_CAP: usize = 100;
const METADATA_CONCURRENCY: usize = 4;

static NEXT_DATA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<script id="__NEXT_DATA__"[^>]*>(.*?)</script>"#).unwrap());

/// The JSON state embedded in an embed page.
pub(crate) fn embed_data(html: &str) -> Result<Value, LinkError> {
    let raw = NEXT_DATA
        .captures(html)
        .and_then(|c| c.get(1))
        .ok_or_else(|| LinkError::unavailable("Spotify embed page has no data"))?;
    serde_json::from_str(raw.as_str())
        .map_err(|_| LinkError::unavailable("Spotify embed page data is malformed"))
}

/// Base62 track id to the 32-digit hex id the metadata service uses.
pub(crate) fn gid(id: &str) -> Option<String> {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    if id.len() != 22 {
        return None;
    }
    let mut value: u128 = 0;
    for byte in id.bytes() {
        let digit = ALPHABET.iter().position(|b| *b == byte)? as u128;
        value = value.checked_mul(62)?.checked_add(digit)?;
    }
    Some(format!("{value:032x}"))
}

fn track_url(id: &str) -> String {
    format!("https://open.spotify.com/track/{id}")
}

/// Largest image from an embed `[{url, maxWidth}]` or `{sources: [{url, width}]}` list.
fn best_image(value: Option<&Value>) -> Option<String> {
    let list = match value? {
        Value::Array(list) => list,
        Value::Object(map) => map.get("sources")?.as_array()?,
        _ => return None,
    };
    list.iter()
        .max_by_key(|image| {
            image
                .get("maxWidth")
                .or_else(|| image.get("width"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        })
        .and_then(|image| str_at(image, "/url"))
        .map(str::to_owned)
}

/// A `trackList` row: `subtitle` holds the artists, separated by ",\u{a0}". Rows that
/// Spotify cannot play here are kept: YouTube may still have them.
fn track_from_row(row: &Value, album: Option<&str>, artwork: Option<&str>) -> Option<TrackMeta> {
    let id = str_at(row, "/uri")?
        .strip_prefix("spotify:track:")?
        .to_owned();
    let title = string_at(row, "/title");
    if title.is_empty() {
        return None;
    }
    let artists = string_at(row, "/subtitle")
        .split(',')
        .map(|a| a.trim_matches(|c: char| c.is_whitespace()).to_owned())
        .filter(|a| !a.is_empty())
        .collect();
    Some(TrackMeta {
        source: Source::Spotify,
        url: track_url(&id),
        source_id: id,
        title,
        artists,
        album: album.map(str::to_owned),
        duration_ms: row.get("duration").and_then(Value::as_u64),
        isrc: None,
        artwork: artwork.map(str::to_owned),
    })
}

/// The entity of a track embed page.
fn track_from_entity(entity: &Value) -> Option<TrackMeta> {
    let id = str_at(entity, "/id")?.to_owned();
    let title = Some(string_at(entity, "/name"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| string_at(entity, "/title"));
    if title.is_empty() {
        return None;
    }
    let artists = entity
        .get("artists")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| str_at(a, "/name"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(TrackMeta {
        source: Source::Spotify,
        url: track_url(&id),
        source_id: id,
        title,
        artists,
        album: None,
        duration_ms: entity.get("duration").and_then(Value::as_u64),
        isrc: None,
        artwork: best_image(entity.pointer("/visualIdentity/image")),
    })
}

/// A metadata-service track (`/metadata/4/track/{gid}`).
pub(crate) fn track_from_metadata(id: &str, value: &Value) -> Option<TrackMeta> {
    let title = string_at(value, "/name");
    if title.is_empty() {
        return None;
    }
    let artists = value
        .get("artist")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| str_at(a, "/name"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let isrc = value
        .get("external_id")
        .and_then(Value::as_array)
        .and_then(|ids| {
            ids.iter()
                .find(|e| str_at(e, "/type") == Some("isrc"))
                .and_then(|e| str_at(e, "/id"))
        })
        .map(str::to_owned);
    let artwork = value
        .pointer("/album/cover_group/image")
        .and_then(Value::as_array)
        .and_then(|images| {
            images
                .iter()
                .max_by_key(|i| i.get("width").and_then(Value::as_u64).unwrap_or(0))
        })
        .and_then(|i| str_at(i, "/file_id"))
        .map(|file| format!("https://i.scdn.co/image/{file}"));
    let album = Some(string_at(value, "/album/name")).filter(|a| !a.is_empty());
    Some(TrackMeta {
        source: Source::Spotify,
        source_id: id.to_owned(),
        url: track_url(id),
        title,
        artists,
        album,
        duration_ms: value.get("duration").and_then(Value::as_u64),
        isrc,
        artwork,
    })
}

impl Resolver {
    pub(crate) async fn spotify(&self, kind: Kind, id: &str) -> Result<Collection, LinkError> {
        let url = format!(
            "{}/embed/{}/{id}",
            self.cfg.endpoints.spotify_open,
            kind.as_str()
        );
        let html = self
            .limiter
            .run(Host::SpotifyEmbed, || {
                http::text("Spotify", self.http.get(&url))
            })
            .await?;
        let page = embed_data(&html)?;
        let entity = page
            .pointer("/props/pageProps/state/data/entity")
            .ok_or_else(|| LinkError::not_found("Spotify has no such item"))?;
        if kind == Kind::Track {
            let track = track_from_entity(entity)
                .ok_or_else(|| LinkError::not_found("Spotify returned no track"))?;
            return Ok(Collection::single(track));
        }
        let title = Some(string_at(entity, "/name"))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| string_at(entity, "/title"));
        let cover = best_image(entity.pointer("/visualIdentity/image"))
            .or_else(|| best_image(entity.get("coverArt")));
        let (collection_kind, album, row_art) = match kind {
            Kind::Album => (
                CollectionKind::Album,
                Some(title.as_str()),
                cover.as_deref(),
            ),
            Kind::Artist => (CollectionKind::ArtistTop, None, None),
            _ => (CollectionKind::Playlist, None, None),
        };
        let rows = entity
            .get("trackList")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut tracks: Vec<TrackMeta> = rows
            .iter()
            .filter_map(|row| track_from_row(row, album, row_art))
            .collect();
        let mut truncated = false;
        let mut total = None;
        if kind == Kind::Playlist && rows.len() >= EMBED_CAP {
            let token = str_at(&page, "/props/pageProps/state/settings/session/accessToken");
            match token {
                Some(token) => match self.spotify_full_playlist(id, token, &tracks).await {
                    Ok((full, count)) => {
                        tracks = full;
                        total = Some(count);
                        truncated = (count as usize) > tracks.len();
                    }
                    Err(_) => truncated = true,
                },
                None => truncated = true,
            }
        }
        Ok(Collection {
            kind: collection_kind,
            title,
            tracks,
            truncated,
            total,
        })
    }

    /// Every track of a playlist, in order: rows already read from the embed page are
    /// reused and the rest come from the metadata service. Returns the tracks and the
    /// playlist length the service reports.
    async fn spotify_full_playlist(
        &self,
        id: &str,
        token: &str,
        known: &[TrackMeta],
    ) -> Result<(Vec<TrackMeta>, u32), LinkError> {
        let base = &self.cfg.endpoints.spotify_client;
        let url = format!(
            "{base}/playlist/v2/playlist/{id}?from=0&length={}",
            self.cfg.max_tracks
        );
        let listing = self
            .limiter
            .run(Host::SpotifyClient, || {
                http::json(
                    "Spotify",
                    self.http
                        .get(&url)
                        .bearer_auth(token)
                        .header("accept", "application/json"),
                )
            })
            .await?;
        let ids: Vec<String> = listing
            .pointer("/contents/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| str_at(item, "/uri"))
                    .filter_map(|uri| uri.strip_prefix("spotify:track:"))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            return Err(LinkError::unavailable("Spotify returned an empty playlist"));
        }
        let count = listing
            .get("length")
            .and_then(Value::as_u64)
            .map(|n| n as u32)
            .unwrap_or(ids.len() as u32);
        let known: HashMap<&str, &TrackMeta> =
            known.iter().map(|t| (t.source_id.as_str(), t)).collect();
        // Owned ids: a closure over borrowed ones makes the future not `Send` for every lifetime.
        let missing: Vec<String> = ids
            .iter()
            .filter(|id| !known.contains_key(id.as_str()))
            .cloned()
            .collect();
        let fetched: HashMap<String, TrackMeta> = stream::iter(missing)
            .map(|id: String| async move {
                let gid = gid(&id)?;
                let url = format!("{base}/metadata/4/track/{gid}?market=from_token");
                let value = self
                    .limiter
                    .run(Host::SpotifyClient, || {
                        http::json(
                            "Spotify",
                            self.http
                                .get(&url)
                                .bearer_auth(token)
                                .header("accept", "application/json"),
                        )
                    })
                    .await
                    .ok()?;
                track_from_metadata(&id, &value).map(|t| (id, t))
            })
            .buffered(METADATA_CONCURRENCY)
            .filter_map(|found| async move { found })
            .collect()
            .await;
        let tracks = ids
            .iter()
            .filter_map(|id| {
                known
                    .get(id.as_str())
                    .map(|t| (*t).clone())
                    .or_else(|| fetched.get(id).cloned())
            })
            .collect();
        Ok((tracks, count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn base62_ids_convert_to_metadata_gids() {
        assert_eq!(
            gid("4cOdK2wGLETKBW3PvgPWqT").as_deref(),
            Some("8a37517ba69f47c3aeeee164eecee933")
        );
        assert!(gid("short").is_none());
        assert!(gid("4cOdK2wGLETKBW3PvgPWq!").is_none());
    }

    #[test]
    fn embed_rows_split_artists_and_skip_non_tracks() {
        let row = json!({"uri": "spotify:track:0000000000000000000001", "title": "Song",
            "subtitle": "Artist A,\u{a0}Artist B", "duration": 187906, "isPlayable": true});
        let track = track_from_row(&row, Some("Album"), None).unwrap();
        assert_eq!(track.artists, ["Artist A", "Artist B"]);
        assert_eq!(track.duration_ms, Some(187906));
        assert_eq!(track.album.as_deref(), Some("Album"));
        let episode = json!({"uri": "spotify:episode:0000000000000000000003", "title": "X"});
        assert!(track_from_row(&episode, None, None).is_none());
    }

    #[test]
    fn metadata_tracks_carry_isrc_and_cover() {
        let value = json!({"name": "Song", "artist": [{"name": "Artist"}], "duration": 213573,
            "external_id": [{"type": "isrc", "id": "XX0000000001"}],
            "album": {"name": "Album", "cover_group": {"image": [
                {"file_id": "small", "width": 64}, {"file_id": "big", "width": 640}]}}});
        let track = track_from_metadata("0000000000000000000001", &value).unwrap();
        assert_eq!(track.isrc.as_deref(), Some("XX0000000001"));
        assert_eq!(
            track.artwork.as_deref(),
            Some("https://i.scdn.co/image/big")
        );
        assert_eq!(track.album.as_deref(), Some("Album"));
    }
}
