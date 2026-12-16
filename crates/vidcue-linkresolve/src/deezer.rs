//! Deezer's public API: tracks, albums, playlists (paged) and an artist's top tracks.
//! It also backfills missing ISRCs for other sources before matching.
use crate::{
    Collection, CollectionKind, Kind, LinkError, Resolver, Source, TrackMeta,
    http::{self, str_at, string_at},
    limiter::Host,
    normalize::fold,
};
use serde_json::Value;

const MAX_PAGES: usize = 100;
const PAGE: usize = 100;

/// Deezer answers errors with HTTP 200 and an `error` object.
fn api_error(body: &Value) -> Option<LinkError> {
    let error = body.get("error")?;
    let code = error
        .get("code")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let message = string_at(error, "/message");
    Some(match code {
        4 => LinkError::RateLimited {
            retry_after: std::time::Duration::from_secs(5),
        },
        800 => LinkError::not_found("Deezer has no such item"),
        _ => LinkError::Unavailable(format!("Deezer error {code}: {message}")),
    })
}

/// Tracks Deezer cannot stream here are kept: YouTube may still have them.
pub(crate) fn track_from_deezer(value: &Value, album: Option<&Value>) -> Option<TrackMeta> {
    let id = value.get("id")?.as_i64().filter(|id| *id > 0)?.to_string();
    let title = string_at(value, "/title");
    if title.is_empty() {
        return None;
    }
    let album = value.get("album").or(album);
    let mut artists: Vec<String> = value
        .get("contributors")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| str_at(a, "/name"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if artists.is_empty() {
        let artist = string_at(value, "/artist/name");
        if !artist.is_empty() {
            artists.push(artist);
        }
    }
    Some(TrackMeta {
        source: Source::Deezer,
        url: format!("https://www.deezer.com/track/{id}"),
        source_id: id,
        title,
        artists,
        album: album
            .map(|a| string_at(a, "/title"))
            .filter(|t| !t.is_empty()),
        duration_ms: value
            .get("duration")
            .and_then(Value::as_u64)
            .map(|s| s * 1000),
        isrc: Some(string_at(value, "/isrc")).filter(|i| !i.is_empty()),
        artwork: album
            .and_then(|a| str_at(a, "/cover_xl").or_else(|| str_at(a, "/cover_big")))
            .map(str::to_owned),
    })
}

impl Resolver {
    async fn deezer_get(&self, url: &str) -> Result<Value, LinkError> {
        let body = self
            .limiter
            .run(Host::Deezer, || async {
                let body = http::json("Deezer", self.http.get(url)).await?;
                match api_error(&body) {
                    Some(error) => Err(error),
                    None => Ok(body),
                }
            })
            .await?;
        Ok(body)
    }

    pub(crate) async fn deezer(&self, kind: Kind, id: &str) -> Result<Collection, LinkError> {
        let api = &self.cfg.endpoints.deezer_api;
        match kind {
            Kind::Track => {
                let body = self.deezer_get(&format!("{api}/track/{id}")).await?;
                let track = track_from_deezer(&body, None)
                    .ok_or_else(|| LinkError::not_found("Deezer has no such track"))?;
                Ok(Collection::single(track))
            }
            Kind::Artist => {
                let body = self
                    .deezer_get(&format!("{api}/artist/{id}/top?limit=50"))
                    .await?;
                let tracks = body
                    .get("data")
                    .and_then(Value::as_array)
                    .map(|l| {
                        l.iter()
                            .filter_map(|t| track_from_deezer(t, None))
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(Collection {
                    kind: CollectionKind::ArtistTop,
                    title: String::new(),
                    tracks,
                    truncated: false,
                    total: None,
                })
            }
            Kind::Album | Kind::Playlist => {
                let (path, collection_kind) = if kind == Kind::Album {
                    ("album", CollectionKind::Album)
                } else {
                    ("playlist", CollectionKind::Playlist)
                };
                let body = self.deezer_get(&format!("{api}/{path}/{id}")).await?;
                let title = string_at(&body, "/title");
                let total = body
                    .get("nb_tracks")
                    .and_then(Value::as_u64)
                    .map(|n| n as u32);
                let album = (kind == Kind::Album).then_some(&body);
                let mut tracks: Vec<TrackMeta> = Vec::new();
                let mut page = body.get("tracks").cloned();
                for _ in 0..MAX_PAGES {
                    let Some(current) = page.take() else { break };
                    if let Some(list) = current.get("data").and_then(Value::as_array) {
                        tracks.extend(list.iter().filter_map(|t| track_from_deezer(t, album)));
                    }
                    if tracks.len() >= self.cfg.max_tracks
                        || total.is_some_and(|t| tracks.len() >= t as usize)
                    {
                        break;
                    }
                    let next = match str_at(&current, "/next") {
                        Some(next) => http::next_page(api, next, &format!("/{path}/")),
                        // The inline list has no "next" link; page the tracks endpoint.
                        None if total.is_some_and(|t| tracks.len() < t as usize) => Some(format!(
                            "{api}/{path}/{id}/tracks?index={}&limit={PAGE}",
                            tracks.len()
                        )),
                        None => None,
                    };
                    let Some(next) = next else { break };
                    let before = tracks.len();
                    page = Some(self.deezer_get(&next).await?);
                    if page
                        .as_ref()
                        .and_then(|p| p.get("data"))
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty)
                        && tracks.len() == before
                    {
                        break;
                    }
                }
                Ok(Collection {
                    kind: collection_kind,
                    title,
                    tracks,
                    truncated: false,
                    total,
                })
            }
        }
    }

    /// Look up a missing ISRC on Deezer by artist and title. Only a result within 3 s of
    /// the source length counts; without a source length, only an exact title match.
    pub(crate) async fn deezer_isrc(&self, track: &TrackMeta) -> Option<String> {
        if !self.cfg.deezer_isrc_backfill {
            return None;
        }
        let api = &self.cfg.endpoints.deezer_api;
        let query = format!(
            "artist:\"{}\" track:\"{}\"",
            track.primary_artist().replace('"', ""),
            track.title.replace('"', "")
        );
        let mut url = url::Url::parse(&format!("{api}/search")).ok()?;
        url.query_pairs_mut()
            .append_pair("q", &query)
            .append_pair("limit", "5");
        let body = self.deezer_get(url.as_str()).await.ok()?;
        let wanted_title = fold(&track.title);
        let hit = body.get("data")?.as_array()?.iter().find(|candidate| {
            match (
                track.duration_ms,
                candidate.get("duration").and_then(Value::as_u64),
            ) {
                (Some(ms), Some(s)) => (ms as i64 - (s * 1000) as i64).abs() <= 3000,
                _ => fold(&string_at(candidate, "/title")) == wanted_title,
            }
        })?;
        if let Some(isrc) = str_at(hit, "/isrc").filter(|i| !i.is_empty()) {
            return Some(isrc.to_owned());
        }
        let id = hit.get("id")?.as_i64()?;
        let full = self.deezer_get(&format!("{api}/track/{id}")).await.ok()?;
        str_at(&full, "/isrc")
            .filter(|i| !i.is_empty())
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn errors_in_a_200_body_map_to_link_errors() {
        assert!(matches!(
            api_error(&json!({"error": {"code": 800, "message": "no data"}})),
            Some(LinkError::NotFound(_))
        ));
        assert!(matches!(
            api_error(&json!({"error": {"code": 4, "message": "Quota limit exceeded"}})),
            Some(LinkError::RateLimited { .. })
        ));
        assert!(api_error(&json!({"id": 1})).is_none());
    }

    #[test]
    fn tracks_use_album_context_and_seconds() {
        let album = json!({"title": "Album", "cover_xl": "https://example.invalid/xl.jpg"});
        let track = json!({"id": 5, "title": "Song", "duration": 241, "isrc": "XX0000000003",
            "artist": {"name": "Artist"}});
        let meta = track_from_deezer(&track, Some(&album)).unwrap();
        assert_eq!(meta.duration_ms, Some(241_000));
        assert_eq!(meta.album.as_deref(), Some("Album"));
        assert_eq!(
            meta.artwork.as_deref(),
            Some("https://example.invalid/xl.jpg")
        );
        assert_eq!(meta.artists, ["Artist"]);
    }
}
