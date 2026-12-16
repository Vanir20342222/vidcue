//! Which YouTube catalog a playlist belongs to: YouTube Music (songs, played in the music
//! player) or YouTube (videos). Pure and deterministic, so feed parsers, the engine and tests
//! share one rule set.
//!
//! The result travels on [`crate::Media::url`]: Music collections point at
//! `music.youtube.com`, video collections at `www.youtube.com`. That keeps stored queue,
//! history and offline state compatible (no new [`MediaKind`] variant, no new field).
use crate::MediaKind;
use serde::{Deserialize, Serialize};

/// The service a playlist is opened and played with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Catalog {
    Music,
    Video,
}

impl Catalog {
    /// Host that carries this catalog in a media URL.
    pub fn host(self) -> &'static str {
        match self {
            Catalog::Music => "music.youtube.com",
            Catalog::Video => "www.youtube.com",
        }
    }
}

/// Classifies a playlist from its id alone (any `VL` browse prefix removed) and the
/// `browseEndpointContextMusicConfig.pageType` the provider attached, if any.
/// `None` means the id and page type do not decide it: an ordinary `PL…` user playlist
/// looks the same whether it was made in YouTube Music or on YouTube.
///
/// Rules, first match wins:
/// 1. Albums: page type `MUSIC_PAGE_TYPE_ALBUM`/`MUSIC_PAGE_TYPE_AUDIOBOOK`, an `MPRE…` album
///    browse id, or an `OLAK5uy_…` album audio playlist.
/// 2. Music-only list ids: `LM` (Liked music), `RDCLAK5uy_…` (YouTube Music curated
///    playlists), `RDAMPL…` (radio built from a playlist) and `RDAMVM…` (radio built from a
///    song, which this app already requests for song mixes).
/// 3. Video-only list ids: `LL` (Liked videos), `WL` (Watch later), `UU…` (a channel's uploads,
///    including the `UULF`/`UUSH` variants) and `FL…` (legacy favourites).
/// 4. Any other `MUSIC_PAGE_TYPE_*` page type: YouTube Music rendered it as its own page.
///
/// Deliberately not used: `RDTMAK5uy_…` and `RDAO…` are believed to be Music-generated mixes,
/// but no captured response in this repository confirms them, so they stay ambiguous until a
/// fixture does.
pub fn known_playlist_catalog(
    list_id: &str,
    page_type: Option<&str>,
) -> Option<(MediaKind, Catalog)> {
    let id = list_id.strip_prefix("VL").unwrap_or(list_id);
    if matches!(
        page_type,
        Some("MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK")
    ) || id.starts_with("MPRE")
        || id.starts_with("OLAK5uy_")
    {
        return Some((MediaKind::Album, Catalog::Music));
    }
    if id == "LM"
        || ["RDCLAK5uy_", "RDAMPL", "RDAMVM"]
            .iter()
            .any(|p| id.starts_with(p))
    {
        return Some((MediaKind::Playlist, Catalog::Music));
    }
    if id == "LL" || id == "WL" || id.starts_with("UU") || id.starts_with("FL") {
        return Some((MediaKind::Playlist, Catalog::Video));
    }
    if page_type.is_some_and(|t| t.starts_with("MUSIC_PAGE_TYPE_")) {
        return Some((MediaKind::Playlist, Catalog::Music));
    }
    None
}

/// [`known_playlist_catalog`], with an undecided playlist taking the catalog of the client
/// that listed it: a playlist YouTube Music returned is opened in Music, one from YouTube as
/// videos.
pub fn playlist_catalog(
    list_id: &str,
    page_type: Option<&str>,
    from_music_client: bool,
) -> (MediaKind, Catalog) {
    known_playlist_catalog(list_id, page_type).unwrap_or((
        MediaKind::Playlist,
        if from_music_client {
            Catalog::Music
        } else {
            Catalog::Video
        },
    ))
}

/// Public URL of a playlist in `catalog`. Album browse ids (`MPRE…`) are not list ids, so
/// they get a browse URL.
pub fn playlist_url(list_id: &str, catalog: Catalog) -> String {
    let id = list_id.strip_prefix("VL").unwrap_or(list_id);
    if id.starts_with("MPRE") {
        format!("https://{}/browse/{id}", catalog.host())
    } else {
        format!("https://{}/playlist?list={id}", catalog.host())
    }
}

/// Catalog of an ambiguous playlist judged by its rows' `musicVideoType`, as YouTube Music
/// labels them: official audio tracks (`MUSIC_VIDEO_TYPE_ATV`) and official music videos
/// (`MUSIC_VIDEO_TYPE_OMV`) are songs; user uploads, podcasts and anything unlabelled are not.
/// Music needs a strict majority of song rows; an empty list decides nothing.
pub fn catalog_from_music_video_types<'a>(
    types: impl IntoIterator<Item = Option<&'a str>>,
) -> Option<Catalog> {
    let (mut songs, mut total) = (0usize, 0usize);
    for kind in types {
        total += 1;
        if matches!(kind, Some("MUSIC_VIDEO_TYPE_ATV" | "MUSIC_VIDEO_TYPE_OMV")) {
            songs += 1;
        }
    }
    (total > 0).then(|| {
        if songs * 2 > total {
            Catalog::Music
        } else {
            Catalog::Video
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use MediaKind::{Album, Playlist};
    /// List id, page type, listed by the music client, expected result.
    type Case<'a> = (&'a str, Option<&'a str>, bool, (MediaKind, Catalog));

    #[test]
    fn classifier_table() {
        let music = Some("MUSIC_PAGE_TYPE_PLAYLIST");
        let cases: &[Case] = &[
            // Ambiguous user playlists follow the client that listed them.
            ("PLsynthetic0001", None, false, (Playlist, Catalog::Video)),
            ("PLsynthetic0001", None, true, (Playlist, Catalog::Music)),
            ("VLPLsynthetic0001", None, false, (Playlist, Catalog::Video)),
            // A Music page type decides an otherwise ambiguous id.
            ("PLsynthetic0001", music, false, (Playlist, Catalog::Music)),
            ("LM", None, false, (Playlist, Catalog::Music)),
            ("VLLM", None, false, (Playlist, Catalog::Music)),
            (
                "RDCLAK5uy_synthetic",
                None,
                false,
                (Playlist, Catalog::Music),
            ),
            ("RDAMPLPLsynthetic", None, false, (Playlist, Catalog::Music)),
            ("RDAMVMsynthetic01", None, false, (Playlist, Catalog::Music)),
            ("OLAK5uy_synthetic", None, false, (Album, Catalog::Music)),
            ("VLOLAK5uy_synthetic", None, false, (Album, Catalog::Music)),
            ("MPREb_synthetic", None, false, (Album, Catalog::Music)),
            (
                "PLsynthetic0001",
                Some("MUSIC_PAGE_TYPE_ALBUM"),
                false,
                (Album, Catalog::Music),
            ),
            (
                "PLsynthetic0001",
                Some("MUSIC_PAGE_TYPE_AUDIOBOOK"),
                false,
                (Album, Catalog::Music),
            ),
            // Video-only lists stay videos even from the music client or with a page type.
            ("LL", None, true, (Playlist, Catalog::Video)),
            ("VLLL", music, true, (Playlist, Catalog::Video)),
            ("WL", None, true, (Playlist, Catalog::Video)),
            (
                "UUsyntheticchannel000ab",
                None,
                true,
                (Playlist, Catalog::Video),
            ),
            (
                "UULFsyntheticchannel0ab",
                None,
                true,
                (Playlist, Catalog::Video),
            ),
            (
                "FLsyntheticchannel000ab",
                None,
                true,
                (Playlist, Catalog::Video),
            ),
            // Unverified prefixes are not trusted yet.
            (
                "RDTMAK5uy_synthetic",
                None,
                false,
                (Playlist, Catalog::Video),
            ),
            ("RDAOsynthetic", None, false, (Playlist, Catalog::Video)),
        ];
        for (id, page_type, music, expected) in cases {
            assert_eq!(
                playlist_catalog(id, *page_type, *music),
                *expected,
                "{id} {page_type:?} music={music}"
            );
        }
        assert_eq!(known_playlist_catalog("PLsynthetic0001", None), None);
        assert_eq!(
            known_playlist_catalog("LL", None),
            Some((Playlist, Catalog::Video))
        );
    }

    #[test]
    fn urls_carry_the_catalog_host() {
        assert_eq!(
            playlist_url("VLPLx", Catalog::Music),
            "https://music.youtube.com/playlist?list=PLx"
        );
        assert_eq!(
            playlist_url("PLx", Catalog::Video),
            "https://www.youtube.com/playlist?list=PLx"
        );
        assert_eq!(
            playlist_url("MPREb_x", Catalog::Music),
            "https://music.youtube.com/browse/MPREb_x"
        );
        assert_eq!(
            serde_json::to_value(Catalog::Music).unwrap(),
            serde_json::json!("music")
        );
    }

    #[test]
    fn row_types_need_a_song_majority() {
        let atv = Some("MUSIC_VIDEO_TYPE_ATV");
        let omv = Some("MUSIC_VIDEO_TYPE_OMV");
        let ugc = Some("MUSIC_VIDEO_TYPE_UGC");
        assert_eq!(
            catalog_from_music_video_types([atv, omv, ugc]),
            Some(Catalog::Music)
        );
        assert_eq!(
            catalog_from_music_video_types([atv, ugc]),
            Some(Catalog::Video)
        );
        assert_eq!(
            catalog_from_music_video_types([atv, None, None]),
            Some(Catalog::Video)
        );
        assert_eq!(catalog_from_music_video_types([]), None);
    }
}
