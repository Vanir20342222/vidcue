//! Source-neutral track and collection metadata.
use serde::{Deserialize, Serialize};

/// Where a track's metadata came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Youtube,
    Spotify,
    Apple,
    Deezer,
    Tidal,
    SoundCloud,
    Bandcamp,
    #[default]
    Direct,
}
impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Spotify => "spotify",
            Self::Apple => "apple",
            Self::Deezer => "deezer",
            Self::Tidal => "tidal",
            Self::SoundCloud => "soundcloud",
            Self::Bandcamp => "bandcamp",
            Self::Direct => "direct",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackMeta {
    pub source: Source,
    /// Source-specific id (Spotify base62, Apple numeric, Deezer numeric, YouTube video id, …).
    pub source_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub isrc: Option<String>,
    pub artwork: Option<String>,
    /// Canonical public URL of the track on its source.
    pub url: String,
}
impl TrackMeta {
    pub fn primary_artist(&self) -> &str {
        self.artists.first().map(String::as_str).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionKind {
    Track,
    Album,
    Playlist,
    ArtistTop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub kind: CollectionKind,
    pub title: String,
    pub tracks: Vec<TrackMeta>,
    /// The source returned fewer tracks than the collection holds (for example the
    /// Spotify embed's 100-track cap, or the configured import limit).
    pub truncated: bool,
    /// Total number of tracks the source reports, when it reports one.
    pub total: Option<u32>,
}
impl Collection {
    pub fn single(track: TrackMeta) -> Self {
        Self {
            kind: CollectionKind::Track,
            title: track.title.clone(),
            tracks: vec![track],
            truncated: false,
            total: Some(1),
        }
    }
    /// "first 100 of 250" style notice for a truncated import.
    pub fn truncation_notice(&self) -> Option<String> {
        self.truncated.then(|| match self.total {
            Some(total) if total as usize > self.tracks.len() => {
                format!(
                    "Imported the first {} of {total} tracks.",
                    self.tracks.len()
                )
            }
            _ => format!("Imported the first {} tracks.", self.tracks.len()),
        })
    }
}

/// A track that plays from its own URL through external yt-dlp (SoundCloud, Bandcamp).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayableRef {
    pub url: String,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Matched {
    Youtube {
        video_id: String,
        score: f32,
        low_confidence: bool,
    },
    Direct(PlayableRef),
    Unresolved(String),
}
impl Matched {
    pub fn video_id(&self) -> Option<&str> {
        match self {
            Self::Youtube { video_id, .. } => Some(video_id),
            _ => None,
        }
    }
}

/// A queue entry that keeps source metadata and is matched only when it nears playback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingTrack {
    pub meta: TrackMeta,
    pub matched: Option<Matched>,
}
impl PendingTrack {
    pub fn new(meta: TrackMeta) -> Self {
        Self {
            meta,
            matched: None,
        }
    }
}

/// Positions that must be matched now: the current track plus the next two.
pub fn lazy_window(current: usize, len: usize) -> std::ops::Range<usize> {
    current.min(len)..current.saturating_add(3).min(len)
}
