//! Where queue items come from and how they become playable: the anonymous vidcue
//! `Browser` (search, details, collections, related/radio), the resolver, the local library,
//! SponsorBlock and lyrics. The actor sees only the [`Sources`] trait, so tests script it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use vidcue_core::{BrowseRequest, Media, MediaKind};
use vidcue_providers::browse::Browser;
use vidcue_providers::lyrics;
use vidcue_providers::sponsorblock::Segment;

use super::links::valid_video_id;
use super::queue::{AddedVia, Entry, SourceRef};
use super::resolve::{ResolveError, Resolver, transient};
use super::source::{SourceInput, SourceSpec};
use vidcue_linkresolve::{Matched, Resolver as LinkResolver};

/// Pages followed when expanding a playlist link.
const COLLECTION_PAGES: usize = 64;
/// How long a Spotify, Apple Music or Deezer import may take.
const IMPORT_TIMEOUT: Duration = Duration::from_secs(150);

#[derive(Clone, Debug, PartialEq)]
pub struct Playable {
    pub spec: SourceSpec,
    pub live: bool,
    pub duration: Option<Duration>,
    /// What an imported item turned out to be (its YouTube match), so the queue can keep it.
    pub resolved: Option<Box<SourceRef>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    RateLimited,
    /// User-safe reason.
    Failed(String),
}

#[async_trait]
pub trait Sources: Send + Sync + 'static {
    /// A ready ffmpeg spec (from the start). `fresh` forces a new stream URL. When the
    /// entry's own video cannot be played, another upload of the same song may be used;
    /// `Playable::resolved` then names it.
    async fn playable(&self, entry: &Entry, fresh: bool) -> Result<Playable, LoadError>;
    /// The entry's stream keeps failing after it started: avoid its video from now on.
    /// True when another upload of the song can be looked for.
    fn avoid(&self, _entry: &Entry) -> bool {
        false
    }
    /// Autoplay continuation: the YouTube Music radio (`RDAMVM<id>`) or YouTube related videos.
    async fn related(&self, video_id: &str, music: bool) -> Vec<Entry>;
    /// SponsorBlock skip segments for these categories; empty on any failure.
    async fn segments(&self, video_id: &str, categories: &[String]) -> Vec<Segment>;
}

/// Turns a browse result into a queue entry; `None` for channels, playlists and bad ids.
pub fn entry_from_media(
    media: &Media,
    music: bool,
    requester: Option<u64>,
    added_via: AddedVia,
) -> Option<Entry> {
    if !matches!(media.kind, MediaKind::Video | MediaKind::Song) || !valid_video_id(&media.id) {
        return None;
    }
    let non_empty = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_owned());
    Some(Entry {
        source: SourceRef::Youtube {
            video_id: media.id.clone(),
            music: music || media.kind == MediaKind::Song,
        },
        title: non_empty(&media.title).unwrap_or_else(|| media.id.clone()),
        artist: non_empty(&media.creator),
        duration_ms: media.duration.map(|s| s.saturating_mul(1000)),
        artwork: non_empty(&media.thumbnail).filter(|t| t.starts_with("https://")),
        requester,
        added_via,
        live: media.live,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum SearchSource {
    #[name = "auto"]
    Auto,
    #[name = "youtube"]
    Youtube,
    #[name = "ytmusic"]
    Ytmusic,
    #[name = "library"]
    Library,
}

/// Anonymous YouTube / YouTube Music catalogue (no session, account 0), plus the
/// Spotify / Apple Music / Deezer / SoundCloud link importer when one is attached.
#[derive(Clone)]
pub struct Catalog {
    browser: Browser,
    links: Option<Arc<LinkResolver>>,
}

impl Catalog {
    pub fn new() -> anyhow::Result<Self> {
        let client = vidcue_providers::http_client(None)?;
        Ok(Self {
            browser: Browser::new(client, None, 0),
            links: None,
        })
    }

    /// Attach the link importer; its cache lives in the bot database.
    pub fn with_links(
        mut self,
        cache: Arc<dyn vidcue_linkresolve::LinkCache>,
        ytdlp: PathBuf,
    ) -> anyhow::Result<Self> {
        let http = vidcue_providers::http_client(None)?;
        let config = vidcue_linkresolve::SourcesConfig {
            ytdlp: Some(ytdlp),
            ..Default::default()
        };
        self.links = Some(Arc::new(LinkResolver::new(
            self.browser.clone(),
            http,
            cache,
            config,
        )));
        Ok(self)
    }

    pub fn links(&self) -> Option<&Arc<LinkResolver>> {
        self.links.as_ref()
    }

    /// Queue entries for a Spotify, Apple Music, Deezer, SoundCloud or Bandcamp link, with
    /// a notice when the import was cut short. `None` when the text is not such a link.
    pub async fn import(
        &self,
        text: &str,
        requester: Option<u64>,
    ) -> Option<Result<(Vec<Entry>, Option<String>), String>> {
        let target = vidcue_linkresolve::classify(text)?;
        if matches!(target, vidcue_linkresolve::LinkTarget::Youtube(_)) {
            return None;
        }
        let Some(links) = &self.links else {
            return Some(Err("Music links are not set up on this bot.".into()));
        };
        let collection =
            match tokio::time::timeout(IMPORT_TIMEOUT, links.import_target(target)).await {
                Err(_) => return Some(Err("That link took too long to load.".into())),
                Ok(Err(err)) => {
                    tracing::warn!("link import failed: {err}");
                    return Some(Err(import_error(&err)));
                }
                Ok(Ok(collection)) => collection,
            };
        let notice = collection.truncation_notice();
        let entries = collection
            .tracks
            .into_iter()
            .map(|meta| entry_from_track(meta, requester))
            .collect();
        Some(Ok((entries, notice)))
    }

    pub fn visitor(&self, music: bool) -> Option<String> {
        self.browser.playback_visitor(music)
    }

    async fn page(&self, music: bool, request: BrowseRequest) -> anyhow::Result<Vec<Media>> {
        Ok(self.browser.fetch(music, &request).await?.items)
    }

    /// Songs from YouTube Music, videos from YouTube; `Auto` tries Music first.
    pub async fn search(
        &self,
        query: &str,
        source: SearchSource,
        requester: Option<u64>,
        limit: usize,
    ) -> anyhow::Result<Vec<Entry>> {
        let music = || {
            self.page(
                true,
                BrowseRequest::MusicSearch {
                    query: query.to_owned(),
                    category: "songs".into(),
                },
            )
        };
        let video = || self.page(false, BrowseRequest::Search(query.to_owned()));
        let (items, is_music) = match source {
            SearchSource::Ytmusic => (music().await?, true),
            SearchSource::Youtube => (video().await?, false),
            SearchSource::Auto | SearchSource::Library => match music().await {
                Ok(items) if items.iter().any(|m| valid_video_id(&m.id)) => (items, true),
                _ => (video().await?, false),
            },
        };
        Ok(items
            .iter()
            .filter_map(|m| entry_from_media(m, is_music, requester, AddedVia::Slash))
            .take(limit)
            .collect())
    }

    /// One video's metadata.
    pub async fn details(&self, video_id: &str, music: bool) -> anyhow::Result<Option<Entry>> {
        let items = self
            .page(false, BrowseRequest::Details(video_id.to_owned()))
            .await?;
        Ok(items.iter().find_map(|m| {
            let mut media = m.clone();
            media.kind = MediaKind::Video;
            entry_from_media(&media, music, None, AddedVia::Slash)
        }))
    }

    /// A playlist or channel, following continuations up to `limit` items.
    pub async fn collection(
        &self,
        id: &str,
        music: bool,
        limit: usize,
    ) -> anyhow::Result<Vec<Entry>> {
        let mut page = self
            .browser
            .fetch(music, &BrowseRequest::Collection(id.to_owned()))
            .await?;
        let mut out: Vec<Entry> = Vec::new();
        for _ in 0..COLLECTION_PAGES {
            out.extend(
                page.items
                    .iter()
                    .filter_map(|m| entry_from_media(m, music, None, AddedVia::Slash)),
            );
            let Some(token) = page.continuation.take().filter(|_| out.len() < limit) else {
                break;
            };
            page = self
                .browser
                .fetch(music, &BrowseRequest::Continue(token))
                .await?;
        }
        out.truncate(limit);
        Ok(out)
    }

    /// YouTube Music lyrics for a video, else LRCLIB by title and artist (synced preferred).
    pub async fn lyrics(
        &self,
        video_id: Option<&str>,
        title: &str,
        artist: &str,
    ) -> Option<lyrics::Track> {
        if let Some(id) = video_id
            && let Ok(Some(track)) =
                vidcue_providers::music_lyrics::lookup(None, id, title, artist).await
            && !track.lines.is_empty()
        {
            return Some(track);
        }
        let mut found = lyrics::lookup(None, title, artist).await.ok()?;
        found.sort_by_key(|t| !t.synced());
        found.into_iter().find(|t| !t.lines.is_empty())
    }
}

/// User-facing text for a failed import.
fn import_error(err: &vidcue_linkresolve::LinkError) -> String {
    use vidcue_linkresolve::LinkError;
    match err {
        LinkError::NotFound(_) => "That link has no songs I can read (is it private?).".into(),
        LinkError::RateLimited { retry_after } => format!(
            "The music service is busy; try again in {} s.",
            retry_after.as_secs().max(1)
        ),
        LinkError::Unsupported(reason) => {
            let reason = reason.trim_end_matches('.');
            let mut chars = reason.chars();
            match chars.next() {
                Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
                None => "That link is not supported.".into(),
            }
        }
        LinkError::Unavailable(_) | LinkError::Unauthorized(_) => {
            "The music service did not answer; try again in a minute.".into()
        }
    }
}

/// A queue entry for an imported track: pages (SoundCloud, Bandcamp) play directly, the
/// rest are matched to YouTube when they come up.
pub fn entry_from_track(meta: vidcue_linkresolve::TrackMeta, requester: Option<u64>) -> Entry {
    use vidcue_linkresolve::Source;
    let artist = (!meta.artists.is_empty()).then(|| meta.artists.join(", "));
    let source = match meta.source {
        Source::SoundCloud | Source::Bandcamp | Source::Direct => SourceRef::Page {
            url: meta.url.clone(),
        },
        _ => SourceRef::Linked { meta: meta.clone() },
    };
    Entry {
        source,
        title: meta.title,
        artist,
        duration_ms: meta.duration_ms,
        artwork: meta.artwork.filter(|a| a.starts_with("https://")),
        requester,
        added_via: AddedVia::Slash,
        live: false,
    }
}

/// Production [`Sources`].
pub struct LiveSources {
    pub catalog: Catalog,
    pub resolver: Arc<Resolver>,
    pub library_root: PathBuf,
    /// Videos that failed to play here recently (blocked, removed, age-gated), so other
    /// uploads of the same song are chosen instead.
    pub bad_videos: BadVideos,
}

/// How many other uploads of a song are tried after one fails.
const MAX_ALTERNATIVES: usize = 5;
/// How long a failed video is avoided.
const BAD_VIDEO_TTL: Duration = Duration::from_secs(12 * 3600);

#[derive(Default)]
pub struct BadVideos(std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>);

impl BadVideos {
    pub fn mark(&self, id: &str) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, at| at.elapsed() < BAD_VIDEO_TTL);
        map.insert(id.to_owned(), std::time::Instant::now());
    }
    pub fn contains(&self, id: &str) -> bool {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(id).is_some_and(|at| at.elapsed() < BAD_VIDEO_TTL)
    }
    pub fn list(&self) -> Vec<String> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.iter()
            .filter(|(_, at)| at.elapsed() < BAD_VIDEO_TTL)
            .map(|(id, _)| id.clone())
            .collect()
    }
}

/// Source metadata for a YouTube entry, to search for other uploads of the same song.
pub fn track_of_entry(entry: &Entry, video_id: &str) -> vidcue_linkresolve::TrackMeta {
    let artist = entry
        .artist
        .as_deref()
        .and_then(|a| a.split('•').map(str::trim).find(|p| !p.is_empty()))
        .map(vidcue_linkresolve::normalize::strip_channel)
        .filter(|a| !a.is_empty());
    vidcue_linkresolve::TrackMeta {
        source: vidcue_linkresolve::Source::Youtube,
        source_id: video_id.to_owned(),
        title: entry.title.clone(),
        artists: artist.into_iter().collect(),
        duration_ms: entry.duration_ms,
        url: super::links::watch_url(video_id, false),
        ..Default::default()
    }
}

/// Wait before a source is tried again after a network failure.
const TRANSIENT_RETRY: Duration = Duration::from_secs(3);

impl LiveSources {
    /// [`Self::direct`], tried a second time when the network failed rather than the video.
    async fn direct_retrying(
        &self,
        source: &SourceRef,
        fresh: bool,
    ) -> Result<Playable, LoadError> {
        match self.direct(source, fresh).await {
            Err(LoadError::Failed(reason)) if transient(&reason) => {
                tracing::info!("network failure, trying once more: {reason}");
                tokio::time::sleep(TRANSIENT_RETRY).await;
                self.direct(source, fresh).await
            }
            result => result,
        }
    }

    /// One source as it is, without looking for alternatives.
    async fn direct(&self, source: &SourceRef, fresh: bool) -> Result<Playable, LoadError> {
        match source {
            SourceRef::Youtube { video_id, music } => {
                let stream = self
                    .resolver
                    .resolve(video_id, *music, fresh)
                    .await
                    .map_err(|err| match err {
                        ResolveError::RateLimited => LoadError::RateLimited,
                        other => LoadError::Failed(other.to_string()),
                    })?;
                let (live, duration) = (stream.live, stream.duration);
                Ok(Playable {
                    spec: spec_from_stream(stream),
                    live,
                    duration,
                    resolved: None,
                })
            }
            SourceRef::Page { url } => {
                let stream =
                    self.resolver
                        .resolve_page(url, fresh)
                        .await
                        .map_err(|err| match err {
                            ResolveError::RateLimited => LoadError::RateLimited,
                            other => LoadError::Failed(other.to_string()),
                        })?;
                let (live, duration) = (stream.live, stream.duration);
                Ok(Playable {
                    spec: spec_from_stream(stream),
                    live,
                    duration,
                    resolved: None,
                })
            }
            SourceRef::Local { name } => {
                let root = self.library_root.clone();
                let name = name.clone();
                let path =
                    tokio::task::spawn_blocking(move || crate::library::resolve(&root, &name))
                        .await
                        .map_err(|_| LoadError::Failed("library lookup failed".into()))?
                        .map_err(|err| LoadError::Failed(err.to_string()))?;
                Ok(Playable {
                    spec: SourceSpec::file(path),
                    live: false,
                    duration: None,
                    resolved: None,
                })
            }
            SourceRef::Linked { .. } => Err(LoadError::Failed("not matched yet".into())),
        }
    }

    /// Match a track to YouTube (or SoundCloud) and play the first version that works,
    /// skipping uploads that fail here.
    async fn play_track(
        &self,
        meta: &vidcue_linkresolve::TrackMeta,
        fresh: bool,
        mut exclude: Vec<String>,
    ) -> Result<Playable, LoadError> {
        let Some(links) = self.catalog.links() else {
            return Err(LoadError::Failed("music links are not set up".into()));
        };
        exclude.extend(self.bad_videos.list());
        for _ in 0..=MAX_ALTERNATIVES {
            let source = match links.match_track_excluding(None, meta, &exclude).await {
                Matched::Youtube { video_id, .. } => SourceRef::Youtube {
                    video_id,
                    music: true,
                },
                Matched::Direct(page) => SourceRef::Page { url: page.url },
                Matched::Unresolved(reason) => return Err(LoadError::Failed(reason)),
            };
            match self.direct_retrying(&source, fresh).await {
                Ok(playable) => {
                    return Ok(Playable {
                        resolved: Some(Box::new(source)),
                        ..playable
                    });
                }
                Err(LoadError::RateLimited) => return Err(LoadError::RateLimited),
                // Says nothing about this upload: other uploads would fail the same way.
                Err(LoadError::Failed(reason)) if transient(&reason) => {
                    return Err(LoadError::Failed(reason));
                }
                Err(LoadError::Failed(reason)) => {
                    let id = match &source {
                        SourceRef::Youtube { video_id, .. } => video_id.clone(),
                        // A SoundCloud page that cannot play (DRM, removed): try the next.
                        SourceRef::Page { url } => url.clone(),
                        _ => return Err(LoadError::Failed(reason)),
                    };
                    tracing::info!(video_id = %id, "match failed to play, trying another: {reason}");
                    self.bad_videos.mark(&id);
                    links.evict_match(meta).await;
                    exclude.push(id);
                }
            }
        }
        Err(LoadError::Failed(
            "none of the versions found can be played here".into(),
        ))
    }
}

/// A resolved stream as an ffmpeg input: the User-Agent travels as `-user_agent`.
pub fn spec_from_stream(stream: super::resolve::Stream) -> SourceSpec {
    let mut user_agent = None;
    let headers = stream
        .headers
        .into_iter()
        .filter(|(k, v)| {
            if k.eq_ignore_ascii_case("user-agent") {
                user_agent = Some(v.clone());
                false
            } else {
                true
            }
        })
        .collect();
    SourceSpec {
        input: SourceInput::Url(stream.url),
        start: Duration::ZERO,
        headers,
        user_agent,
        input_is_opus: stream.opus,
        gain_db: None,
    }
}

#[async_trait]
impl Sources for LiveSources {
    async fn playable(&self, entry: &Entry, fresh: bool) -> Result<Playable, LoadError> {
        match &entry.source {
            SourceRef::Linked { meta } => self.play_track(meta, fresh, Vec::new()).await,
            SourceRef::Youtube { video_id, .. }
                if !entry.live && self.bad_videos.contains(video_id) =>
            {
                let meta = track_of_entry(entry, video_id);
                self.play_track(&meta, fresh, vec![video_id.clone()]).await
            }
            SourceRef::Youtube { video_id, .. } if !entry.live => {
                match self.direct_retrying(&entry.source, fresh).await {
                    // Avoiding the video for hours would replace songs with other uploads
                    // long after an outage.
                    Err(LoadError::Failed(reason)) if transient(&reason) => {
                        Err(LoadError::Failed(reason))
                    }
                    Err(LoadError::Failed(reason)) => {
                        // Blocked here (sign-in, age gate, region) or removed: another
                        // upload of the same song usually plays.
                        tracing::info!(%video_id, "video failed, looking for another upload: {reason}");
                        self.bad_videos.mark(video_id);
                        let meta = track_of_entry(entry, video_id);
                        self.play_track(&meta, fresh, vec![video_id.clone()])
                            .await
                            .map_err(|err| match err {
                                LoadError::Failed(_) => LoadError::Failed(format!(
                                    "{reason}; no other version of the song plays here either"
                                )),
                                other => other,
                            })
                    }
                    other => other,
                }
            }
            other => self.direct_retrying(other, fresh).await,
        }
    }

    fn avoid(&self, entry: &Entry) -> bool {
        match &entry.source {
            SourceRef::Youtube { video_id, .. } if !entry.live => {
                self.bad_videos.mark(video_id);
                true
            }
            _ => false,
        }
    }

    async fn related(&self, video_id: &str, music: bool) -> Vec<Entry> {
        match self
            .catalog
            .page(music, BrowseRequest::Related(video_id.to_owned()))
            .await
        {
            Ok(items) => items
                .iter()
                .filter_map(|m| entry_from_media(m, music, None, AddedVia::Autoplay))
                .collect(),
            Err(err) => {
                tracing::warn!("autoplay lookup failed: {err:#}");
                Vec::new()
            }
        }
    }

    async fn segments(&self, video_id: &str, categories: &[String]) -> Vec<Segment> {
        let config = vidcue_core::Config {
            playback_sponsor_categories: categories.to_vec(),
            ..Default::default()
        };
        let media = Media {
            id: video_id.to_owned(),
            url: super::links::watch_url(video_id, false),
            ..Default::default()
        };
        vidcue_providers::sponsorblock::fetch(&config, &media)
            .await
            .unwrap_or_else(|err| {
                tracing::debug!("SponsorBlock lookup failed: {err:#}");
                Vec::new()
            })
    }
}

/// Used when no network sources are wired (DC2 actor tests, the soak tool).
pub struct NoSources;

#[async_trait]
impl Sources for NoSources {
    async fn playable(&self, _: &Entry, _: bool) -> Result<Playable, LoadError> {
        Err(LoadError::Failed("no sources configured".into()))
    }
    async fn related(&self, _: &str, _: bool) -> Vec<Entry> {
        Vec::new()
    }
    async fn segments(&self, _: &str, _: &[String]) -> Vec<Segment> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn imported_tracks_become_linked_or_page_entries() {
        use vidcue_linkresolve::{Source, TrackMeta};
        let meta = TrackMeta {
            source: Source::Spotify,
            source_id: "0000000000000000000001".into(),
            title: "Song".into(),
            artists: vec!["A".into(), "B".into()],
            duration_ms: Some(1000),
            artwork: Some("http://insecure.invalid/a.jpg".into()),
            url: "https://open.spotify.com/track/0000000000000000000001".into(),
            ..TrackMeta::default()
        };
        let entry = entry_from_track(meta.clone(), Some(5));
        assert_eq!(entry.artist.as_deref(), Some("A, B"));
        assert_eq!(entry.artwork, None, "only HTTPS artwork");
        assert_eq!(entry.source.kind(), "spotify");
        assert_eq!(entry.source.link().as_deref(), Some(meta.url.as_str()));
        let json = serde_json::to_string(&entry.source).unwrap();
        assert_eq!(
            serde_json::from_str::<SourceRef>(&json).unwrap(),
            entry.source
        );
        let page = entry_from_track(
            TrackMeta {
                source: Source::SoundCloud,
                url: "https://soundcloud.com/a/b".into(),
                ..TrackMeta::default()
            },
            None,
        );
        assert_eq!(page.source.kind(), "soundcloud");
        assert!(matches!(page.source, SourceRef::Page { .. }));
    }

    use super::*;

    fn media(id: &str, kind: MediaKind) -> Media {
        Media {
            id: id.into(),
            title: " Synthetic title ".into(),
            creator: "Synthetic artist".into(),
            thumbnail: "https://media.test/art.jpg".into(),
            duration: Some(212),
            kind,
            ..Default::default()
        }
    }

    #[test]
    fn media_becomes_an_entry_only_for_playable_kinds() {
        let entry = entry_from_media(
            &media("abcdefghijk", MediaKind::Song),
            false,
            Some(7),
            AddedVia::Slash,
        )
        .unwrap();
        assert_eq!(
            entry.source,
            SourceRef::Youtube {
                video_id: "abcdefghijk".into(),
                music: true
            }
        );
        assert_eq!(entry.title, "Synthetic title");
        assert_eq!(entry.duration_ms, Some(212_000));
        assert_eq!(entry.artwork.as_deref(), Some("https://media.test/art.jpg"));
        assert!(
            entry_from_media(
                &media("abcdefghijk", MediaKind::Playlist),
                true,
                None,
                AddedVia::Slash
            )
            .is_none()
        );
        assert!(
            entry_from_media(
                &media("short", MediaKind::Video),
                true,
                None,
                AddedVia::Slash
            )
            .is_none()
        );
        let mut plain = media("abcdefghijk", MediaKind::Video);
        plain.thumbnail = "http://media.test/insecure.jpg".into();
        plain.title = " ".into();
        let entry = entry_from_media(&plain, false, None, AddedVia::Autoplay).unwrap();
        assert_eq!(entry.artwork, None);
        assert_eq!(entry.title, "abcdefghijk");
    }

    #[test]
    fn user_agent_moves_out_of_the_header_list() {
        let spec = spec_from_stream(super::super::resolve::Stream {
            url: "https://media.test/a".into(),
            headers: vec![
                ("User-Agent".into(), "fixture/1".into()),
                ("Referer".into(), "https://www.example.org/".into()),
            ],
            opus: true,
            live: false,
            duration: None,
        });
        assert_eq!(spec.user_agent.as_deref(), Some("fixture/1"));
        assert_eq!(spec.headers.len(), 1);
        assert!(spec.copies_audio());
    }

    /// Fails with each error in turn.
    struct Failing(std::sync::Mutex<Vec<&'static str>>);

    impl super::super::resolve::NativeExtractor for Failing {
        fn extract(
            &self,
            _: &str,
            _: &str,
            _: Option<String>,
            _: Option<PathBuf>,
        ) -> Result<serde_json::Value, String> {
            let mut errors = self.0.lock().unwrap();
            assert!(!errors.is_empty(), "asked more often than expected");
            Err(errors.remove(0).to_owned())
        }
    }

    fn failing_sources(errors: &[&'static str]) -> LiveSources {
        let native = Arc::new(Failing(std::sync::Mutex::new(errors.to_vec())));
        LiveSources {
            catalog: Catalog::new().unwrap(),
            resolver: Arc::new(
                Resolver::new(
                    native,
                    PathBuf::from("/nonexistent/yt-dlp"),
                    PathBuf::from("node"),
                    Box::new(|_| None),
                )
                .unwrap()
                .with_node(None),
            ),
            library_root: PathBuf::from("/nonexistent"),
            bad_videos: Default::default(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_outage_does_not_blacklist_the_video() {
        let entry = entry_from_media(
            &media("abcdefghijk", MediaKind::Song),
            true,
            None,
            AddedVia::Slash,
        )
        .unwrap();
        let down = "error sending request: dns error: failed to lookup address information";
        let sources = failing_sources(&[down, down]);
        let err = sources.playable(&entry, false).await.unwrap_err();
        assert!(
            matches!(&err, LoadError::Failed(r) if r.contains("dns error")),
            "{err:?}"
        );
        assert!(sources.bad_videos.list().is_empty());
        // A verdict about the video itself still avoids it.
        let sources = failing_sources(&["This video is private"]);
        assert!(sources.playable(&entry, false).await.is_err());
        assert_eq!(sources.bad_videos.list(), ["abcdefghijk"]);
    }

    #[test]
    fn network_failures_are_told_apart_from_verdicts() {
        for text in [
            "yt-dlp timed out",
            "yt-dlp failed: ERROR: Unable to download API page: <urlopen error [Errno -3] Temporary failure in name resolution>",
            "HTTP Error 503: Service Unavailable",
        ] {
            assert!(transient(text), "{text}");
        }
        for text in [
            "Video unavailable",
            "Sign in to confirm you're not a bot",
            "HTTP Error 403 from the stream host",
            "This video is not available in your country",
        ] {
            assert!(!transient(text), "{text}");
        }
    }
}
