//! Matching source metadata to a YouTube video. Steps (PLAN §5): override → isrc_map →
//! `"<ISRC>"` YouTube search → YT Music songs search with scoring → plain YouTube search.
use crate::{
    Matched, PlayableRef, Resolver, Source, TrackMeta,
    cache::{CachedMatch, ISRC_TTL, QUERY_TTL, override_key},
    limiter::Host,
    normalize::{
        clock_seconds, fold, renditions, similarity, split_artists, strip_channel, title_core,
        tokens,
    },
};
use vidcue_core::{Media, MediaKind};

pub const ACCEPT: f32 = 0.80;
pub const LOW_CONFIDENCE: f32 = 0.65;
const RENDITION_PENALTY: f32 = 0.35;
const SONG_BONUS: f32 = 0.05;

/// One YouTube or YouTube Music search result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Candidate {
    pub video_id: String,
    pub title: String,
    /// Artist credit, when the result carries one (YT Music rows).
    pub artist: String,
    /// Uploading channel, for plain YouTube results.
    pub channel: String,
    pub duration_s: Option<u64>,
    /// A YT Music "song" row.
    pub is_song: bool,
}
impl Candidate {
    /// Build from a parsed search row; collections, channels and live streams are skipped.
    pub fn from_media(media: &Media) -> Option<Self> {
        if !matches!(media.kind, MediaKind::Video | MediaKind::Song)
            || media.live
            || media.id.len() != 11
        {
            return None;
        }
        let mut candidate = Self {
            video_id: media.id.clone(),
            title: media.title.clone(),
            duration_s: media.duration,
            is_song: media.kind == MediaKind::Song,
            ..Self::default()
        };
        if media.creator.contains('•') {
            // YT Music rows read "Artist • Album • 3:21", sometimes led by the row type.
            let parts: Vec<&str> = media
                .creator
                .split('•')
                .map(str::trim)
                .filter(|p| !p.is_empty() && !matches!(*p, "Song" | "Video"))
                .collect();
            candidate.artist = parts.first().copied().unwrap_or_default().to_owned();
            if candidate.duration_s.is_none() {
                candidate.duration_s = parts.last().and_then(|p| clock_seconds(p));
            }
        } else {
            candidate.channel = media.creator.clone();
        }
        Some(candidate)
    }
    fn topic_or_song(&self) -> bool {
        self.is_song || fold(&self.channel).ends_with(" topic")
    }
}

/// Weighted similarity from PLAN §5, or None when the duration disqualifies the result.
pub fn score(track: &TrackMeta, candidate: &Candidate) -> Option<f32> {
    let source_seconds = track.duration_ms.map(|ms| ms as f64 / 1000.0);
    let duration = match (source_seconds, candidate.duration_s) {
        (Some(source), Some(found)) => {
            let off = (source - found as f64).abs();
            if off > (0.15 * source).max(30.0) {
                return None;
            }
            if off <= 2.0 {
                1.0
            } else if off <= 5.0 {
                0.9
            } else if off <= 10.0 {
                0.6
            } else {
                (0.6 * (30.0 - off) / 20.0).max(0.0)
            }
        }
        _ => 0.5,
    };

    // "Artist - Title" uploads: the prefix is the artist credit, the rest the title.
    let mut title = candidate.title.as_str();
    let mut artist_in_title = false;
    for separator in [" - ", " – ", " — ", " | "] {
        if let Some((left, right)) = candidate.title.split_once(separator)
            && !track.artists.is_empty()
            && artist_similarity(&track.artists, left) >= 0.85
        {
            title = right;
            artist_in_title = true;
            break;
        }
    }
    let title_score = similarity(&title_core(&track.title), &title_core(title));

    let credit = if candidate.artist.is_empty() {
        strip_channel(&candidate.channel)
    } else {
        candidate.artist.clone()
    };
    let artist_score = if track.artists.is_empty() {
        0.5
    } else if artist_in_title {
        1.0
    } else {
        artist_similarity(&track.artists, &credit)
    };

    let mut total = 0.45 * title_score + 0.30 * artist_score + 0.25 * duration;
    if candidate.topic_or_song() {
        total += f64::from(SONG_BONUS);
    }
    let (ours, theirs) = (renditions(&track.title), renditions(&candidate.title));
    if ours != theirs {
        total -= f64::from(RENDITION_PENALTY);
    }
    Some(total as f32)
}

fn artist_similarity(artists: &[String], credit: &str) -> f64 {
    let credit_parts = split_artists(credit);
    let joined = artists.join(", ");
    let mut best = similarity(&joined, credit);
    let primary = artists.first().map(String::as_str).unwrap_or_default();
    for part in &credit_parts {
        best = best.max(similarity(primary, part));
    }
    // A credit can list the primary artist second ("Guest & Primary").
    for artist in artists.iter().flat_map(|a| split_artists(a)) {
        if credit_parts.contains(&artist) {
            best = best.max(if artist == fold(primary) { 1.0 } else { 0.8 });
        }
    }
    best
}

/// An `"<ISRC>"` search hit is accepted only near the source length (max(5 s, 3 %), at most
/// 10 s) and when at least half of the title or artist words appear in it.
pub fn isrc_hit_accepted(track: &TrackMeta, candidate: &Candidate) -> bool {
    if let (Some(ms), Some(found)) = (track.duration_ms, candidate.duration_s) {
        let source = ms as f64 / 1000.0;
        let tolerance = (0.03 * source).clamp(5.0, 10.0);
        if (source - found as f64).abs() > tolerance {
            return false;
        }
    }
    let found = tokens(&format!(
        "{} {} {}",
        candidate.title, candidate.artist, candidate.channel
    ));
    let overlap = |words: std::collections::BTreeSet<String>| {
        if words.is_empty() {
            0.0
        } else {
            words.iter().filter(|w| found.contains(*w)).count() as f64 / words.len() as f64
        }
    };
    overlap(tokens(&title_core(&track.title))).max(overlap(tokens(track.primary_artist()))) >= 0.5
}

/// Key of the `query_map`: normalised primary artist, title core and a 5 s duration bucket.
pub fn query_key(track: &TrackMeta) -> String {
    format!(
        "{}|{}|{}",
        fold(track.primary_artist()),
        title_core(&track.title),
        track
            .duration_ms
            .map(|ms| (ms / 5000).to_string())
            .unwrap_or_default()
    )
}

/// Best-scoring candidate above the low-confidence threshold.
pub fn best_match(track: &TrackMeta, candidates: &[Candidate]) -> Option<CachedMatch> {
    candidates
        .iter()
        .take(5)
        .filter_map(|c| score(track, c).map(|s| (s, c)))
        .filter(|(s, _)| *s >= LOW_CONFIDENCE)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(score, c)| CachedMatch {
            video_id: c.video_id.clone(),
            score,
            low_confidence: score < ACCEPT,
        })
}

fn youtube(hit: CachedMatch) -> Matched {
    Matched::Youtube {
        video_id: hit.video_id,
        score: hit.score,
        low_confidence: hit.low_confidence,
    }
}

impl Resolver {
    /// Match one track to something playable. Call it for the current track and the next
    /// two queue entries only ([`crate::lazy_window`]); results are cached.
    pub async fn match_track(&self, guild: Option<u64>, track: &TrackMeta) -> Matched {
        match track.source {
            Source::Youtube => {
                return Matched::Youtube {
                    video_id: track.source_id.clone(),
                    score: 1.0,
                    low_confidence: false,
                };
            }
            Source::SoundCloud | Source::Bandcamp | Source::Direct => {
                return Matched::Direct(PlayableRef {
                    url: track.url.clone(),
                    source: track.source,
                });
            }
            _ => {}
        }
        // 0. Wrong-match fixes: this guild's first, then the global table.
        let key = override_key(track.source, &track.source_id);
        for scope in guild.map(Some).into_iter().chain([None]) {
            if let Some(video_id) = self.cache.get_override(scope, &key).await {
                return Matched::Youtube {
                    video_id,
                    score: 1.0,
                    low_confidence: false,
                };
            }
        }
        if track.title.trim().is_empty() {
            return Matched::Unresolved("the source gave no title".into());
        }
        let mut track = track.clone();
        if track.isrc.is_none() && !track.artists.is_empty() {
            track.isrc = self.deezer_isrc(&track).await;
        }
        // 1. isrc_map, then the query_map.
        if let Some(isrc) = &track.isrc
            && let Some(hit) = self.cache.get_isrc(isrc).await
        {
            return youtube(hit);
        }
        let query_key = query_key(&track);
        if let Some(hit) = self.cache.get_query(&query_key).await {
            return youtube(hit);
        }
        let mut errors = Vec::new();
        // 2. "<ISRC>" search on YouTube.
        if let Some(isrc) = track.isrc.clone() {
            match self.search(false, &format!("\"{isrc}\"")).await {
                Ok(found) => {
                    if let Some(hit) = found.iter().take(3).find(|c| isrc_hit_accepted(&track, c)) {
                        let hit = CachedMatch {
                            video_id: hit.video_id.clone(),
                            score: 1.0,
                            low_confidence: false,
                        };
                        self.cache.put_isrc(&isrc, &hit, ISRC_TTL).await;
                        return youtube(hit);
                    }
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        // 3. YT Music songs, then 4. plain YouTube search.
        let query = format!("{} {}", track.primary_artist(), title_core(&track.title))
            .trim()
            .to_owned();
        for music in [true, false] {
            match self.search(music, &query).await {
                Ok(found) => {
                    if let Some(hit) = best_match(&track, &found) {
                        if !hit.low_confidence {
                            self.cache.put_query(&query_key, &hit, QUERY_TTL).await;
                            if let Some(isrc) = &track.isrc {
                                self.cache.put_isrc(isrc, &hit, ISRC_TTL).await;
                            }
                        }
                        return youtube(hit);
                    }
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        let label = if track.artists.is_empty() {
            track.title.clone()
        } else {
            format!("{} – {}", track.artists.join(", "), track.title)
        };
        Matched::Unresolved(if errors.is_empty() {
            format!("no confident YouTube match for “{label}”")
        } else {
            format!(
                "could not search YouTube for “{label}”: {}",
                errors.join("; ")
            )
        })
    }

    /// Forget cached matches after a failed playback or an unavailable video.
    pub async fn evict_match(&self, track: &TrackMeta) {
        if let Some(isrc) = &track.isrc {
            self.cache.evict_isrc(isrc).await;
        }
        self.cache.evict_query(&query_key(track)).await;
    }

    async fn search(&self, music: bool, query: &str) -> Result<Vec<Candidate>, crate::LinkError> {
        self.limiter
            .run(Host::YoutubeSearch, || self.catalog.search(music, query))
            .await
    }
}
