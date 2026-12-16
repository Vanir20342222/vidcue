//! Turns music-service links (Spotify, Apple Music, Deezer, Tidal, SoundCloud, Bandcamp,
//! YouTube) into source-neutral track metadata, and matches each track to YouTube lazily.
//! DC5 in docs/discord-bot/PLAN.md §5. Storage is the [`LinkCache`] trait, so this crate
//! has no database dependency.
mod apple;
pub mod cache;
pub mod classify;
mod deezer;
mod error;
mod http;
pub mod limiter;
pub mod matcher;
pub mod normalize;
mod spotify;
mod types;
mod youtube;
mod ytdlp;

pub use cache::{CachedMatch, CachedToken, LinkCache, MemoryCache};
pub use classify::{Kind, LinkTarget, YoutubeLink, classify, classify_url};
pub use error::LinkError;
pub use limiter::{Host, HostLimiter, HostPolicy, HostStatus};
pub use matcher::Candidate;
pub use types::*;
pub use youtube::{BrowserCatalog, YoutubeCatalog};

use std::{path::PathBuf, sync::Arc, time::Duration};
use url::Url;

/// Service origins. Production uses the real hosts; tests point them at a loopback server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub spotify_open: String,
    /// Spotify's web-player backend; reads full playlists with the embed page's anonymous token.
    pub spotify_client: String,
    pub apple_web: String,
    pub apple_api: String,
    pub itunes: String,
    pub deezer_api: String,
    /// Fetch short links (`spotify.link`, `link.deezer.com`, …) from this origin instead
    /// of their own host. Test hook; None in production.
    pub short_links: Option<String>,
}
impl Default for Endpoints {
    fn default() -> Self {
        Self {
            spotify_open: "https://open.spotify.com".into(),
            spotify_client: "https://spclient.wg.spotify.com".into(),
            apple_web: "https://music.apple.com".into(),
            apple_api: "https://amp-api.music.apple.com".into(),
            itunes: "https://itunes.apple.com".into(),
            deezer_api: "https://api.deezer.com".into(),
            short_links: None,
        }
    }
}
impl Endpoints {
    /// Every origin set to one base URL (loopback fixtures).
    pub fn all(base: &str) -> Self {
        Self {
            spotify_open: base.into(),
            spotify_client: base.into(),
            apple_web: base.into(),
            apple_api: base.into(),
            itunes: base.into(),
            deezer_api: base.into(),
            short_links: Some(base.into()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SourcesConfig {
    pub endpoints: Endpoints,
    /// External yt-dlp for SoundCloud and Bandcamp metadata. None makes those links unsupported.
    pub ytdlp: Option<PathBuf>,
    pub ytdlp_timeout: Duration,
    /// Imports are cut to this many tracks and flagged as truncated.
    pub max_tracks: usize,
    /// Look up a missing ISRC on Deezer (artist + title, duration within 3 s) before matching.
    pub deezer_isrc_backfill: bool,
}
impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            endpoints: Endpoints::default(),
            ytdlp: None,
            ytdlp_timeout: Duration::from_secs(90),
            max_tracks: 5000,
            deezer_isrc_backfill: true,
        }
    }
}

pub struct Resolver {
    pub(crate) catalog: Arc<dyn YoutubeCatalog>,
    pub(crate) http: reqwest::Client,
    pub(crate) cache: Arc<dyn LinkCache>,
    pub(crate) cfg: SourcesConfig,
    pub(crate) limiter: Arc<HostLimiter>,
}

pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

impl Resolver {
    /// `http` should come from `vidcue_providers::http_client`, which does not follow
    /// redirects and sends no cookies; short links are followed by hand.
    pub fn new(
        browser: vidcue_providers::browse::Browser,
        http: reqwest::Client,
        cache: Arc<dyn LinkCache>,
        cfg: SourcesConfig,
    ) -> Self {
        Self::with_catalog(Arc::new(BrowserCatalog::new(browser)), http, cache, cfg)
    }
    pub fn with_catalog(
        catalog: Arc<dyn YoutubeCatalog>,
        http: reqwest::Client,
        cache: Arc<dyn LinkCache>,
        cfg: SourcesConfig,
    ) -> Self {
        Self {
            catalog,
            http,
            cache,
            cfg,
            limiter: Arc::new(HostLimiter::default()),
        }
    }
    pub fn with_limiter(mut self, limiter: Arc<HostLimiter>) -> Self {
        self.limiter = limiter;
        self
    }
    /// Breaker and rate-limit state for the dashboard's sources card.
    pub fn sources_status(&self) -> Vec<HostStatus> {
        self.limiter.status()
    }

    pub async fn import_text(&self, raw: &str) -> Result<Collection, LinkError> {
        let target =
            classify(raw).ok_or_else(|| LinkError::unsupported("not a supported music link"))?;
        self.import_target(target).await
    }

    /// Load a link's metadata (the whole collection, up to `max_tracks`). Matching to
    /// YouTube happens later, per track, in [`Resolver::match_track`].
    pub async fn import(&self, url: &Url) -> Result<Collection, LinkError> {
        let target = classify_url(url)
            .ok_or_else(|| LinkError::unsupported("not a supported music link"))?;
        self.import_target(target).await
    }

    pub async fn import_target(&self, target: LinkTarget) -> Result<Collection, LinkError> {
        let target = match target {
            LinkTarget::SpotifyShort(url) => {
                self.expand_short(&url, &["open.spotify.com"], Host::SpotifyEmbed)
                    .await?
            }
            LinkTarget::DeezerShort(url) => {
                self.expand_short(&url, &["www.deezer.com", "deezer.com"], Host::Deezer)
                    .await?
            }
            target => target,
        };
        let key = target.cache_key();
        if let Some(key) = &key
            && let Some(hit) = self.cache.get_collection(key).await
        {
            return Ok(hit);
        }
        let mut collection = match target.clone() {
            LinkTarget::Youtube(link) => self.youtube(link).await?,
            LinkTarget::Spotify { kind, id } => self.spotify(kind, &id).await?,
            LinkTarget::Apple {
                kind,
                storefront,
                id,
            } => self.apple(kind, &storefront, &id).await?,
            LinkTarget::Deezer { kind, id } => self.deezer(kind, &id).await?,
            LinkTarget::Tidal { .. } => {
                return Err(LinkError::unsupported(
                    "Tidal links are not supported yet; share the song from Spotify, Apple Music, Deezer or YouTube",
                ));
            }
            LinkTarget::SoundCloud(url) => self.ytdlp(&url, Source::SoundCloud).await?,
            LinkTarget::Bandcamp(url) => self.ytdlp(&url, Source::Bandcamp).await?,
            LinkTarget::Amazon(_) => {
                return Err(LinkError::unsupported(
                    "Amazon Music links are not supported; share the song from another service",
                ));
            }
            LinkTarget::SpotifyShort(_) | LinkTarget::DeezerShort(_) => {
                return Err(LinkError::unsupported("short link did not expand"));
            }
        };
        if collection.tracks.is_empty() {
            return Err(LinkError::not_found("the link has no playable tracks"));
        }
        if collection.tracks.len() > self.cfg.max_tracks {
            let total = collection.total.unwrap_or(collection.tracks.len() as u32);
            collection.tracks.truncate(self.cfg.max_tracks);
            collection.truncated = true;
            collection.total = Some(total);
        }
        if let Some(key) = key {
            self.cache
                .put_collection(&key, &collection, cache::collection_ttl(collection.kind))
                .await;
        }
        Ok(collection)
    }

    /// Follow a short link one hop at a time until it reaches one of `targets`. Only
    /// HTTPS hops between known short-link hosts are followed; the target page itself
    /// is never fetched.
    async fn expand_short(
        &self,
        start: &Url,
        targets: &[&str],
        host: Host,
    ) -> Result<LinkTarget, LinkError> {
        const SHORT_HOSTS: [&str; 5] = [
            "spotify.link",
            "spotify.app.link",
            "spoti.fi",
            "link.deezer.com",
            "deezer.page.link",
        ];
        let accept = |url: &Url| -> Option<LinkTarget> {
            let host = url.host_str()?.to_ascii_lowercase();
            if !targets.contains(&host.as_str()) {
                return None;
            }
            classify_url(url)
                .filter(|t| !matches!(t, LinkTarget::SpotifyShort(_) | LinkTarget::DeezerShort(_)))
        };
        let mut current = start.clone();
        for _ in 0..5 {
            let fetch = match &self.cfg.endpoints.short_links {
                Some(base) => format!(
                    "{base}{}{}",
                    current.path(),
                    current.query().map(|q| format!("?{q}")).unwrap_or_default()
                ),
                None => current.to_string(),
            };
            let response = self
                .limiter
                .run(host, || async {
                    let response = self
                        .http
                        .get(&fetch)
                        .send()
                        .await
                        .map_err(|e| http::transport("short link", e))?;
                    if response.status().is_redirection() {
                        let location = response
                            .headers()
                            .get("location")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned)
                            .ok_or_else(|| LinkError::unavailable("short link has no target"))?;
                        return Ok(Err(location));
                    }
                    let response = http::status("short link", response)?;
                    let body = vidcue_providers::browse::limited_text(response, 512 * 1024)
                        .await
                        .map_err(|e| LinkError::Unavailable(e.to_string()))?;
                    Ok(Ok(body))
                })
                .await?;
            match response {
                Err(location) => {
                    let next = current
                        .join(&location)
                        .map_err(|_| LinkError::unavailable("short link has an invalid target"))?;
                    if next.scheme() != "https" {
                        return Err(LinkError::unsupported("short link leaves HTTPS"));
                    }
                    if let Some(target) = accept(&next) {
                        return Ok(target);
                    }
                    let host = next.host_str().unwrap_or_default().to_ascii_lowercase();
                    if !SHORT_HOSTS.contains(&host.as_str()) {
                        return Err(LinkError::Unsupported(format!(
                            "short link leads to {host}, which is not a supported music page"
                        )));
                    }
                    current = next;
                }
                Ok(body) => {
                    // Some short-link pages answer 200 with the target in the page.
                    let found = body
                        .split(['"', '\'', '<', '>', ' ', '\n'])
                        .filter(|part| part.starts_with("https://"))
                        .filter_map(|part| Url::parse(&part.replace("&amp;", "&")).ok())
                        .find_map(|url| accept(&url));
                    return found.ok_or_else(|| {
                        LinkError::not_found("short link does not name a track, album or playlist")
                    });
                }
            }
        }
        Err(LinkError::unavailable(
            "short link redirects too many times",
        ))
    }
}
