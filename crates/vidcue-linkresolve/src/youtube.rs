//! YouTube and YouTube Music through the shared InnerTube adapter.
use crate::{
    Collection, CollectionKind, LinkError, Resolver, Source, TrackMeta, YoutubeLink,
    matcher::Candidate, normalize::clock_seconds,
};
use async_trait::async_trait;
use vidcue_core::{BrowseRequest, Media, MediaKind, Page};
use vidcue_providers::browse::{Browser, FeedRetry};

/// The YouTube operations the resolver needs. [`BrowserCatalog`] implements it on the
/// shared InnerTube `Browser`; tests substitute a fixture.
#[async_trait]
pub trait YoutubeCatalog: Send + Sync {
    /// Search YT Music songs (`music`) or plain YouTube videos.
    async fn search(&self, music: bool, query: &str) -> Result<Vec<Candidate>, LinkError>;
    /// One page of a playlist, album or channel; `continuation` continues it.
    async fn page(
        &self,
        music: bool,
        browse_id: &str,
        continuation: Option<&str>,
    ) -> Result<Page, LinkError>;
    /// One video's details.
    async fn video(&self, id: &str, music: bool) -> Result<Media, LinkError>;
}

pub struct BrowserCatalog {
    browser: Browser,
}
impl BrowserCatalog {
    pub fn new(browser: Browser) -> Self {
        Self { browser }
    }
    async fn fetch(&self, music: bool, request: &BrowseRequest) -> Result<Page, LinkError> {
        self.browser
            .fetch(music, request)
            .await
            .map_err(browser_error)
    }
}

fn browser_error(error: anyhow::Error) -> LinkError {
    match error.downcast_ref::<FeedRetry>() {
        Some(retry) if !retry.after.is_zero() => LinkError::RateLimited {
            retry_after: retry.after,
        },
        Some(retry) => LinkError::Unavailable(retry.to_string()),
        None => LinkError::Unavailable(format!("{error:#}")),
    }
}

#[async_trait]
impl YoutubeCatalog for BrowserCatalog {
    async fn search(&self, music: bool, query: &str) -> Result<Vec<Candidate>, LinkError> {
        let request = if music {
            BrowseRequest::MusicSearch {
                query: query.into(),
                category: "songs".into(),
            }
        } else {
            BrowseRequest::Search(query.into())
        };
        let page = self.fetch(music, &request).await?;
        Ok(page
            .items
            .iter()
            .filter_map(Candidate::from_media)
            .collect())
    }
    async fn page(
        &self,
        music: bool,
        browse_id: &str,
        continuation: Option<&str>,
    ) -> Result<Page, LinkError> {
        let request = match continuation {
            Some(token) => BrowseRequest::Continue(token.into()),
            None => BrowseRequest::Collection(browse_id.into()),
        };
        self.fetch(music, &request).await
    }
    async fn video(&self, id: &str, music: bool) -> Result<Media, LinkError> {
        let page = self
            .fetch(music, &BrowseRequest::Details(id.into()))
            .await?;
        page.items
            .into_iter()
            .next()
            .ok_or_else(|| LinkError::not_found("YouTube has no such video"))
    }
}

/// YouTube metadata as a source-neutral track; the video id is already the match.
pub fn track_from_media(media: &Media) -> Option<TrackMeta> {
    if !matches!(media.kind, MediaKind::Video | MediaKind::Song) || media.id.len() != 11 {
        return None;
    }
    let mut parts = media
        .creator
        .split('•')
        .map(str::trim)
        .filter(|p| !p.is_empty() && !matches!(*p, "Song" | "Video"));
    let artist = parts.next().unwrap_or_default().to_owned();
    let duration = media
        .duration
        .or_else(|| media.creator.rsplit('•').next().and_then(clock_seconds));
    Some(TrackMeta {
        source: Source::Youtube,
        source_id: media.id.clone(),
        title: media.title.clone(),
        artists: (!artist.is_empty()).then_some(artist).into_iter().collect(),
        album: None,
        duration_ms: duration.map(|s| s * 1000),
        isrc: None,
        artwork: (!media.thumbnail.is_empty()).then(|| media.thumbnail.clone()),
        url: format!("https://www.youtube.com/watch?v={}", media.id),
    })
}

impl Resolver {
    pub(crate) async fn youtube(&self, link: YoutubeLink) -> Result<Collection, LinkError> {
        match link {
            YoutubeLink::Video { id, music } => {
                let media = self.catalog.video(&id, music).await;
                // A link names its video even when details cannot be loaded.
                let track = match &media {
                    Ok(media) => track_from_media(media),
                    Err(LinkError::NotFound(_)) => None,
                    Err(_) => Some(TrackMeta {
                        source: Source::Youtube,
                        source_id: id.clone(),
                        title: "YouTube video".into(),
                        url: format!("https://www.youtube.com/watch?v={id}"),
                        ..TrackMeta::default()
                    }),
                };
                let track = track.ok_or_else(|| {
                    media
                        .err()
                        .unwrap_or_else(|| LinkError::not_found("YouTube has no such video"))
                })?;
                Ok(Collection::single(track))
            }
            YoutubeLink::Collection { id, music } => {
                let kind = if id.starts_with("MPREb_") || id.starts_with("VLOLAK5uy_") {
                    CollectionKind::Album
                } else if id.starts_with("VL") {
                    CollectionKind::Playlist
                } else {
                    CollectionKind::ArtistTop
                };
                let mut tracks = Vec::new();
                let mut seen = std::collections::HashSet::new();
                let mut title = String::new();
                let mut continuation: Option<String> = None;
                let mut truncated = false;
                for page_index in 0..64 {
                    let page = self
                        .catalog
                        .page(music, &id, continuation.as_deref())
                        .await?;
                    if page_index == 0 {
                        title = page.title.clone();
                    }
                    for media in &page.items {
                        if let Some(track) = track_from_media(media)
                            && seen.insert(track.source_id.clone())
                        {
                            tracks.push(track);
                        }
                    }
                    if tracks.len() >= self.cfg.max_tracks {
                        truncated =
                            page.continuation.is_some() || tracks.len() > self.cfg.max_tracks;
                        break;
                    }
                    match page.continuation {
                        Some(next) if Some(&next) != continuation.as_ref() => {
                            continuation = Some(next)
                        }
                        _ => break,
                    }
                }
                Ok(Collection {
                    kind,
                    title,
                    tracks,
                    truncated,
                    total: None,
                })
            }
        }
    }
}
