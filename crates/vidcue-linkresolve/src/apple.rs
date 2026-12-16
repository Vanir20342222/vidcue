//! Apple Music without an account. The web player ships a public developer token in
//! its main script; with it the catalog API (`amp-api`) answers like it does for the
//! web player, ISRCs included. The token is cached until 7 days before it expires and
//! scraped again on 401/403. If the catalog API is unreachable, songs and albums fall
//! back to the iTunes Lookup API (no ISRCs, no playlists).
use crate::{
    Collection, CollectionKind, Kind, LinkError, Resolver, Source, TrackMeta,
    cache::CachedToken,
    http::{self, str_at, string_at},
    limiter::Host,
    unix_now,
};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const TOKEN_NAME: &str = "apple-web";
const REFRESH_BEFORE: u64 = 7 * 86_400;
const MAX_PAGES: usize = 100;

static SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/assets/index[~-][A-Za-z0-9_-]+\.js").unwrap());
static JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}").unwrap()
});

/// The first JWT in `script` whose payload has an expiry, with that expiry.
pub(crate) fn find_token(script: &str) -> Option<(String, u64)> {
    JWT.find_iter(script).find_map(|m| {
        let payload = m.as_str().split('.').nth(1)?;
        let bytes = data_encoding::BASE64URL_NOPAD
            .decode(payload.trim_end_matches('=').as_bytes())
            .ok()?;
        let claims: Value = serde_json::from_slice(&bytes).ok()?;
        let exp = claims.get("exp")?.as_u64()?;
        Some((m.as_str().to_owned(), exp))
    })
}

/// `{w}x{h}` artwork template at 600 px.
fn artwork(value: &Value) -> Option<String> {
    str_at(value, "/attributes/artwork/url").map(|url| {
        url.replace("{w}", "600")
            .replace("{h}", "600")
            .replace("{f}", "jpg")
    })
}

/// A catalog `songs` resource.
pub(crate) fn track_from_song(song: &Value) -> Option<TrackMeta> {
    if str_at(song, "/type").is_some_and(|t| t != "songs" && t != "library-songs") {
        return None;
    }
    let id = str_at(song, "/id")?.to_owned();
    let title = string_at(song, "/attributes/name");
    if title.is_empty() {
        return None;
    }
    let artist = string_at(song, "/attributes/artistName");
    let url = Some(string_at(song, "/attributes/url"))
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| format!("https://music.apple.com/song/{id}"));
    Some(TrackMeta {
        source: Source::Apple,
        source_id: id,
        title,
        artists: (!artist.is_empty()).then_some(artist).into_iter().collect(),
        album: Some(string_at(song, "/attributes/albumName")).filter(|a| !a.is_empty()),
        duration_ms: song
            .pointer("/attributes/durationInMillis")
            .and_then(Value::as_u64),
        isrc: Some(string_at(song, "/attributes/isrc")).filter(|i| !i.is_empty()),
        artwork: artwork(song),
        url,
    })
}

/// An iTunes Lookup `track` result.
fn track_from_itunes(result: &Value) -> Option<TrackMeta> {
    if str_at(result, "/wrapperType") != Some("track") {
        return None;
    }
    let id = result.get("trackId")?.as_u64()?.to_string();
    let title = string_at(result, "/trackName");
    let artist = string_at(result, "/artistName");
    Some(TrackMeta {
        source: Source::Apple,
        url: Some(string_at(result, "/trackViewUrl"))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| format!("https://music.apple.com/song/{id}")),
        source_id: id,
        title,
        artists: (!artist.is_empty()).then_some(artist).into_iter().collect(),
        album: Some(string_at(result, "/collectionName")).filter(|a| !a.is_empty()),
        duration_ms: result.get("trackTimeMillis").and_then(Value::as_u64),
        isrc: None,
        artwork: str_at(result, "/artworkUrl100").map(|u| u.replace("100x100", "600x600")),
    })
}

impl Resolver {
    pub(crate) async fn apple(
        &self,
        kind: Kind,
        storefront: &str,
        id: &str,
    ) -> Result<Collection, LinkError> {
        match self.apple_catalog(kind, storefront, id).await {
            Ok(collection) => Ok(collection),
            Err(error)
                if error.advances_chain() && kind != Kind::Playlist && kind != Kind::Artist =>
            {
                self.itunes(kind, storefront, id).await.map_err(|_| error)
            }
            Err(error) => Err(error),
        }
    }

    async fn apple_token(&self, fresh: bool) -> Result<String, LinkError> {
        if !fresh
            && let Some(token) = self.cache.get_token(TOKEN_NAME).await
            && token.expires_at > unix_now() + REFRESH_BEFORE
        {
            return Ok(token.value);
        }
        let web = &self.cfg.endpoints.apple_web;
        let page = self
            .limiter
            .run(Host::Apple, || {
                http::text("Apple Music", self.http.get(format!("{web}/us/new")))
            })
            .await?;
        let script = SCRIPT
            .find(&page)
            .ok_or_else(|| LinkError::unavailable("Apple Music page has no player script"))?;
        let body = self
            .limiter
            .run(Host::Apple, || {
                http::text(
                    "Apple Music",
                    self.http.get(format!("{web}{}", script.as_str())),
                )
            })
            .await?;
        let (value, expires_at) = find_token(&body)
            .ok_or_else(|| LinkError::unavailable("Apple Music player has no token"))?;
        self.cache
            .put_token(
                TOKEN_NAME,
                &CachedToken {
                    value: value.clone(),
                    expires_at,
                },
            )
            .await;
        Ok(value)
    }

    /// One catalog request; a rejected token is scraped again once.
    async fn apple_get(&self, url: &str) -> Result<Value, LinkError> {
        let mut fresh = false;
        loop {
            let token = self.apple_token(fresh).await?;
            let result = self
                .limiter
                .run(Host::Apple, || {
                    http::json(
                        "Apple Music",
                        self.http
                            .get(url)
                            .bearer_auth(&token)
                            .header("origin", "https://music.apple.com"),
                    )
                })
                .await;
            match result {
                Err(LinkError::Unauthorized(_)) if !fresh => {
                    self.cache.evict_token(TOKEN_NAME).await;
                    fresh = true;
                }
                other => return other,
            }
        }
    }

    async fn apple_catalog(
        &self,
        kind: Kind,
        storefront: &str,
        id: &str,
    ) -> Result<Collection, LinkError> {
        let api = &self.cfg.endpoints.apple_api;
        let catalog = format!("{api}/v1/catalog/{storefront}");
        match kind {
            Kind::Track => {
                let body = self.apple_get(&format!("{catalog}/songs/{id}")).await?;
                let track = body
                    .pointer("/data/0")
                    .and_then(track_from_song)
                    .ok_or_else(|| LinkError::not_found("Apple Music has no such song"))?;
                Ok(Collection::single(track))
            }
            Kind::Artist => {
                let body = self
                    .apple_get(&format!("{catalog}/artists/{id}/view/top-songs?limit=20"))
                    .await?;
                let tracks = body
                    .get("data")
                    .and_then(Value::as_array)
                    .map(|list| list.iter().filter_map(track_from_song).collect())
                    .unwrap_or_default();
                Ok(Collection {
                    kind: CollectionKind::ArtistTop,
                    title: "Top songs".into(),
                    tracks,
                    truncated: false,
                    total: None,
                })
            }
            Kind::Album | Kind::Playlist => {
                let (path, collection_kind) = if kind == Kind::Album {
                    ("albums", CollectionKind::Album)
                } else {
                    ("playlists", CollectionKind::Playlist)
                };
                let body = self.apple_get(&format!("{catalog}/{path}/{id}")).await?;
                let item = body
                    .pointer("/data/0")
                    .ok_or_else(|| LinkError::not_found("Apple Music has no such item"))?;
                let title = string_at(item, "/attributes/name");
                let total = item
                    .pointer("/attributes/trackCount")
                    .and_then(Value::as_u64)
                    .map(|n| n as u32);
                let mut tracks: Vec<TrackMeta> = Vec::new();
                let mut page = item.pointer("/relationships/tracks").cloned();
                for _ in 0..MAX_PAGES {
                    let Some(current) = page.take() else { break };
                    if let Some(list) = current.get("data").and_then(Value::as_array) {
                        tracks.extend(list.iter().filter_map(track_from_song));
                    }
                    if tracks.len() >= self.cfg.max_tracks {
                        break;
                    }
                    let Some(next) = str_at(&current, "/next")
                        .and_then(|next| http::next_page(api, next, "/v1/catalog/"))
                    else {
                        break;
                    };
                    page = Some(self.apple_get(&next).await?);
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

    async fn itunes(
        &self,
        kind: Kind,
        storefront: &str,
        id: &str,
    ) -> Result<Collection, LinkError> {
        let base = &self.cfg.endpoints.itunes;
        let url = format!("{base}/lookup?id={id}&entity=song&limit=200&country={storefront}");
        let body = self
            .limiter
            .run(Host::Apple, || http::json("iTunes", self.http.get(&url)))
            .await?;
        let results = body
            .get("results")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let tracks: Vec<TrackMeta> = results.iter().filter_map(track_from_itunes).collect();
        if kind == Kind::Track {
            let track = tracks
                .into_iter()
                .next()
                .ok_or_else(|| LinkError::not_found("iTunes has no such song"))?;
            return Ok(Collection::single(track));
        }
        let title = results
            .iter()
            .find(|r| str_at(r, "/wrapperType") == Some("collection"))
            .map(|r| string_at(r, "/collectionName"))
            .unwrap_or_default();
        Ok(Collection {
            kind: CollectionKind::Album,
            title,
            tracks,
            truncated: false,
            total: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jwt(claims: &Value) -> String {
        let enc = |v: &Value| data_encoding::BASE64URL_NOPAD.encode(v.to_string().as_bytes());
        format!(
            "{}.{}.c2lnbmF0dXJlLWZpeHR1cmU",
            enc(&json!({"typ": "JWT", "alg": "ES256"})),
            enc(claims)
        )
    }

    #[test]
    fn token_is_the_first_jwt_with_an_expiry() {
        let script = format!(
            r#"x="{}",Ga="{}",y=1"#,
            jwt(&json!({"iss": "other"})),
            jwt(&json!({"iss": "AMPWebPlay", "exp": 1_900_000_000u64}))
        );
        let (token, exp) = find_token(&script).unwrap();
        assert_eq!(exp, 1_900_000_000);
        assert!(script.contains(&token));
        assert!(find_token("no token here").is_none());
    }

    #[test]
    fn songs_keep_isrc_and_sized_artwork() {
        let song = json!({"id": "100", "type": "songs", "attributes": {
            "name": "Song", "artistName": "Artist", "albumName": "Album",
            "durationInMillis": 187907, "isrc": "XX0000000002",
            "url": "https://music.apple.com/us/song/song/100",
            "artwork": {"url": "https://example.invalid/{w}x{h}bb.jpg"}}});
        let track = track_from_song(&song).unwrap();
        assert_eq!(track.isrc.as_deref(), Some("XX0000000002"));
        assert_eq!(
            track.artwork.as_deref(),
            Some("https://example.invalid/600x600bb.jpg")
        );
        assert_eq!(track.artists, ["Artist"]);
        assert!(track_from_song(&json!({"id": "1", "type": "music-videos"})).is_none());
    }
}
