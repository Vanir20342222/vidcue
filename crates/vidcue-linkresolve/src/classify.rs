//! What a pasted link points at. Pure: no network access.
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Track,
    Album,
    Playlist,
    Artist,
}
impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Playlist => "playlist",
            Self::Artist => "artist",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YoutubeLink {
    Video {
        id: String,
        music: bool,
    },
    /// Browse id: `VL…` playlists, `MPREb_…` albums, `UC…` channels or an `@handle`.
    Collection {
        id: String,
        music: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Youtube(YoutubeLink),
    Spotify {
        kind: Kind,
        id: String,
    },
    /// `spotify.link`, `spoti.fi`, `spotify.app.link`: expanded with a limited redirect policy.
    SpotifyShort(Url),
    Apple {
        kind: Kind,
        storefront: String,
        id: String,
    },
    Deezer {
        kind: Kind,
        id: String,
    },
    /// `link.deezer.com`, `deezer.page.link`.
    DeezerShort(Url),
    Tidal {
        kind: Kind,
        id: String,
    },
    SoundCloud(Url),
    Bandcamp(Url),
    Amazon(Url),
}
impl LinkTarget {
    /// Stable cache key for the collection this link names.
    pub fn cache_key(&self) -> Option<String> {
        Some(match self {
            Self::Youtube(YoutubeLink::Video { id, .. }) => format!("youtube:video:{id}"),
            Self::Youtube(YoutubeLink::Collection { id, music }) => {
                format!("youtube:collection:{music}:{id}")
            }
            Self::Spotify { kind, id } => format!("spotify:{}:{id}", kind.as_str()),
            Self::Apple {
                kind,
                storefront,
                id,
            } => format!("apple:{storefront}:{}:{id}", kind.as_str()),
            Self::Deezer { kind, id } => format!("deezer:{}:{id}", kind.as_str()),
            Self::Tidal { kind, id } => format!("tidal:{}:{id}", kind.as_str()),
            Self::SoundCloud(url) => format!("soundcloud:{url}"),
            Self::Bandcamp(url) => format!("bandcamp:{url}"),
            Self::SpotifyShort(_) | Self::DeezerShort(_) | Self::Amazon(_) => return None,
        })
    }
}

const BARE_HOSTS: [&str; 16] = [
    "youtu.be/",
    "youtube.com/",
    "www.youtube.com/",
    "m.youtube.com/",
    "music.youtube.com/",
    "open.spotify.com/",
    "spotify.link/",
    "music.apple.com/",
    "deezer.com/",
    "www.deezer.com/",
    "link.deezer.com/",
    "tidal.com/",
    "listen.tidal.com/",
    "soundcloud.com/",
    "on.soundcloud.com/",
    "m.soundcloud.com/",
];

/// Classify pasted text. Returns None for search words and unsupported sites.
pub fn classify(raw: &str) -> Option<LinkTarget> {
    let text = raw.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    if let Some(rest) = text.strip_prefix("spotify:") {
        return spotify_uri(rest);
    }
    let candidate = if text.starts_with("http://") || text.starts_with("https://") {
        text.to_owned()
    } else if BARE_HOSTS.iter().any(|host| text.starts_with(host)) {
        format!("https://{text}")
    } else {
        return None;
    };
    classify_url(&vidcue_core::http_url(&candidate).ok()?)
}

pub fn classify_url(url: &Url) -> Option<LinkTarget> {
    if url.scheme() == "spotify" {
        return spotify_uri(url.path());
    }
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    match host {
        h if vidcue_core::youtube_host(h) => youtube(url, h).map(LinkTarget::Youtube),
        "open.spotify.com" | "play.spotify.com" => spotify_path(&segments),
        "spotify.link" | "spoti.fi" | "spotify.app.link" => {
            Some(LinkTarget::SpotifyShort(url.clone()))
        }
        "music.apple.com" | "geo.music.apple.com" | "itunes.apple.com" => apple(url, &segments),
        "deezer.com" | "www.deezer.com" => deezer_path(&segments),
        "link.deezer.com" | "deezer.page.link" => Some(LinkTarget::DeezerShort(url.clone())),
        "tidal.com" | "www.tidal.com" | "listen.tidal.com" => tidal_path(&segments),
        "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com" | "on.soundcloud.com" => {
            (!segments.is_empty()).then(|| LinkTarget::SoundCloud(url.clone()))
        }
        h if h.ends_with(".bandcamp.com") && h != "www.bandcamp.com" => {
            Some(LinkTarget::Bandcamp(url.clone()))
        }
        h if h.starts_with("music.amazon.")
            || ((h.starts_with("amazon.") || h.starts_with("www.amazon."))
                && segments.first() == Some(&"music")) =>
        {
            Some(LinkTarget::Amazon(url.clone()))
        }
        _ => None,
    }
}

fn base62(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn spotify_kind(kind: &str) -> Option<Kind> {
    Some(match kind {
        "track" => Kind::Track,
        "album" => Kind::Album,
        "playlist" => Kind::Playlist,
        "artist" => Kind::Artist,
        _ => return None,
    })
}

fn spotify_uri(rest: &str) -> Option<LinkTarget> {
    let parts: Vec<&str> = rest.split(':').collect();
    // spotify:track:ID, or the legacy spotify:user:NAME:playlist:ID.
    let (kind, id) = match parts.as_slice() {
        [kind, id] => (*kind, *id),
        ["user", _, kind, id] => (*kind, *id),
        _ => return None,
    };
    let kind = spotify_kind(kind)?;
    base62(id).then(|| LinkTarget::Spotify {
        kind,
        id: id.into(),
    })
}

fn spotify_path(segments: &[&str]) -> Option<LinkTarget> {
    let mut rest = segments;
    // /intl-de/track/ID and /embed/track/ID
    while let Some(first) = rest.first()
        && (first.starts_with("intl-") || *first == "embed")
    {
        rest = &rest[1..];
    }
    if let ["user", _, more @ ..] = rest {
        rest = more;
    }
    match rest {
        [kind, id, ..] => {
            let kind = spotify_kind(kind)?;
            base62(id).then(|| LinkTarget::Spotify {
                kind,
                id: (*id).into(),
            })
        }
        _ => None,
    }
}

fn apple(url: &Url, segments: &[&str]) -> Option<LinkTarget> {
    // /{storefront}/{kind}/{slug?}/{id}; an album link with ?i= names one song in it.
    let (storefront, rest) = match segments {
        [sf, rest @ ..] if sf.len() == 2 && sf.bytes().all(|b| b.is_ascii_alphabetic()) => {
            (sf.to_ascii_lowercase(), rest)
        }
        rest => ("us".to_owned(), rest),
    };
    let [kind, .., id] = rest else { return None };
    let numeric = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    let (kind, id) = match *kind {
        "album" => {
            if let Some(song) = url
                .query_pairs()
                .find(|(k, _)| k == "i")
                .map(|(_, v)| v.into_owned())
                .filter(|v| numeric(v))
            {
                (Kind::Track, song)
            } else {
                (Kind::Album, (*id).to_owned())
            }
        }
        "song" => (Kind::Track, (*id).to_owned()),
        "artist" => (Kind::Artist, (*id).to_owned()),
        "playlist" => {
            let ok = id.starts_with("pl.")
                && id.len() > 3
                && id[3..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            return ok.then(|| LinkTarget::Apple {
                kind: Kind::Playlist,
                storefront,
                id: (*id).to_owned(),
            });
        }
        _ => return None,
    };
    let id = id.strip_prefix("id").map(str::to_owned).unwrap_or(id);
    numeric(&id).then_some(LinkTarget::Apple {
        kind,
        storefront,
        id,
    })
}

fn deezer_kind(kind: &str) -> Option<Kind> {
    spotify_kind(kind)
}

fn deezer_path(segments: &[&str]) -> Option<LinkTarget> {
    let rest = match segments {
        [lang, rest @ ..] if lang.len() <= 5 && deezer_kind(lang).is_none() => rest,
        rest => rest,
    };
    let [kind, id, ..] = rest else { return None };
    let kind = deezer_kind(kind)?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| LinkTarget::Deezer {
        kind,
        id: (*id).into(),
    })
}

fn tidal_path(segments: &[&str]) -> Option<LinkTarget> {
    let mut rest = segments;
    if rest.first() == Some(&"browse") {
        rest = &rest[1..];
    }
    // /album/{id}/track/{id} names one track.
    if let ["album", _, "track", ..] = rest {
        rest = &rest[2..];
    }
    let [kind, id, ..] = rest else { return None };
    let kind = spotify_kind(kind)?;
    let valid = match kind {
        Kind::Playlist => id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
        _ => !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()),
    };
    valid.then(|| LinkTarget::Tidal {
        kind,
        id: (*id).into(),
    })
}

fn youtube(url: &Url, host: &str) -> Option<YoutubeLink> {
    let music = host.starts_with("music.");
    let path = url.path();
    let video = url
        .query_pairs()
        .find(|(k, _)| k == "v")
        .map(|(_, v)| v.into_owned())
        .or_else(|| {
            if host == "youtu.be" {
                Some(path.trim_matches('/').to_owned())
            } else {
                ["/shorts/", "/live/", "/embed/"]
                    .iter()
                    .find_map(|p| path.strip_prefix(p).map(|v| v.trim_matches('/').to_owned()))
            }
        });
    if let Some(id) = video.filter(|v| {
        v.len() == 11
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        return Some(YoutubeLink::Video { id, music });
    }
    let list = url
        .query_pairs()
        .find(|(k, _)| k == "list")
        .map(|(_, v)| v.into_owned());
    if path.trim_end_matches('/') == "/playlist"
        && let Some(list) = list.filter(|l| !l.is_empty())
    {
        let id = if list.starts_with("VL") {
            list
        } else {
            format!("VL{list}")
        };
        return Some(YoutubeLink::Collection { id, music });
    }
    if let Some(id) = path.strip_prefix("/browse/") {
        let id = id.trim_matches('/');
        return (!id.is_empty()).then(|| YoutubeLink::Collection {
            id: id.into(),
            music,
        });
    }
    if let Some(handle) = path.strip_prefix('/').filter(|p| p.starts_with('@')) {
        return Some(YoutubeLink::Collection {
            id: handle.split('/').next().unwrap_or(handle).to_owned(),
            music: false,
        });
    }
    if let Some(channel) = path.strip_prefix("/channel/") {
        return Some(YoutubeLink::Collection {
            id: channel.trim_matches('/').split('/').next()?.to_owned(),
            music,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use LinkTarget as T;

    const SP: &str = "0000000000000000000001";

    fn sp(kind: Kind) -> Option<LinkTarget> {
        Some(T::Spotify {
            kind,
            id: SP.into(),
        })
    }
    fn apple(kind: Kind, sf: &str, id: &str) -> Option<LinkTarget> {
        Some(T::Apple {
            kind,
            storefront: sf.into(),
            id: id.into(),
        })
    }

    #[test]
    fn classification_table() {
        let video = |id: &str, music| {
            Some(T::Youtube(YoutubeLink::Video {
                id: id.into(),
                music,
            }))
        };
        let coll = |id: &str, music| {
            Some(T::Youtube(YoutubeLink::Collection {
                id: id.into(),
                music,
            }))
        };
        let short = |raw: &str| Url::parse(raw).unwrap();
        let cases: Vec<(String, Option<LinkTarget>)> = vec![
            // Spotify
            (
                format!("https://open.spotify.com/track/{SP}?si=fixture"),
                sp(Kind::Track),
            ),
            (
                format!("https://open.spotify.com/intl-de/album/{SP}"),
                sp(Kind::Album),
            ),
            (
                format!("https://open.spotify.com/embed/playlist/{SP}"),
                sp(Kind::Playlist),
            ),
            (
                format!("https://open.spotify.com/artist/{SP}"),
                sp(Kind::Artist),
            ),
            (
                format!("https://open.spotify.com/user/fixture/playlist/{SP}"),
                sp(Kind::Playlist),
            ),
            (format!("open.spotify.com/track/{SP}"), sp(Kind::Track)),
            (format!("spotify:track:{SP}"), sp(Kind::Track)),
            (
                format!("spotify:user:fixture:playlist:{SP}"),
                sp(Kind::Playlist),
            ),
            ("spotify:track:short".to_owned(), None),
            (format!("https://open.spotify.com/episode/{SP}"), None),
            (format!("https://open.spotify.com/show/{SP}"), None),
            (
                "https://spotify.link/fixture1".to_owned(),
                Some(T::SpotifyShort(short("https://spotify.link/fixture1"))),
            ),
            (
                "https://spoti.fi/fixture1".to_owned(),
                Some(T::SpotifyShort(short("https://spoti.fi/fixture1"))),
            ),
            // Apple Music
            (
                "https://music.apple.com/us/album/fixture-album/100000001".to_owned(),
                apple(Kind::Album, "us", "100000001"),
            ),
            (
                "https://music.apple.com/gb/album/fixture-album/100000001?i=100000002".to_owned(),
                apple(Kind::Track, "gb", "100000002"),
            ),
            (
                "https://music.apple.com/de/song/fixture-song/100000003".to_owned(),
                apple(Kind::Track, "de", "100000003"),
            ),
            (
                "https://music.apple.com/us/playlist/fixture-mix/pl.u-fixture01".to_owned(),
                apple(Kind::Playlist, "us", "pl.u-fixture01"),
            ),
            (
                "https://music.apple.com/us/playlist/pl.0123456789abcdef".to_owned(),
                apple(Kind::Playlist, "us", "pl.0123456789abcdef"),
            ),
            (
                "https://music.apple.com/us/artist/fixture-artist/100000004".to_owned(),
                apple(Kind::Artist, "us", "100000004"),
            ),
            (
                "https://music.apple.com/album/100000001".to_owned(),
                apple(Kind::Album, "us", "100000001"),
            ),
            (
                "https://itunes.apple.com/us/album/fixture/id100000001".to_owned(),
                apple(Kind::Album, "us", "100000001"),
            ),
            (
                "https://music.apple.com/us/music-video/fixture/100000005".to_owned(),
                None,
            ),
            (
                "https://music.apple.com/us/station/fixture/ra.100000006".to_owned(),
                None,
            ),
            // Deezer
            (
                "https://www.deezer.com/track/100000001".to_owned(),
                Some(T::Deezer {
                    kind: Kind::Track,
                    id: "100000001".into(),
                }),
            ),
            (
                "https://www.deezer.com/en/album/100000002".to_owned(),
                Some(T::Deezer {
                    kind: Kind::Album,
                    id: "100000002".into(),
                }),
            ),
            (
                "https://deezer.com/de/playlist/100000003".to_owned(),
                Some(T::Deezer {
                    kind: Kind::Playlist,
                    id: "100000003".into(),
                }),
            ),
            (
                "https://www.deezer.com/fr/artist/100000004/top_track".to_owned(),
                Some(T::Deezer {
                    kind: Kind::Artist,
                    id: "100000004".into(),
                }),
            ),
            (
                "https://www.deezer.com/en/track/notanumber".to_owned(),
                None,
            ),
            (
                "https://link.deezer.com/s/fixture1".to_owned(),
                Some(T::DeezerShort(short("https://link.deezer.com/s/fixture1"))),
            ),
            (
                "https://deezer.page.link/fixture1".to_owned(),
                Some(T::DeezerShort(short("https://deezer.page.link/fixture1"))),
            ),
            // Tidal
            (
                "https://tidal.com/browse/track/100000001".to_owned(),
                Some(T::Tidal {
                    kind: Kind::Track,
                    id: "100000001".into(),
                }),
            ),
            (
                "https://tidal.com/track/100000001/u".to_owned(),
                Some(T::Tidal {
                    kind: Kind::Track,
                    id: "100000001".into(),
                }),
            ),
            (
                "https://listen.tidal.com/album/100000002".to_owned(),
                Some(T::Tidal {
                    kind: Kind::Album,
                    id: "100000002".into(),
                }),
            ),
            (
                "https://listen.tidal.com/album/100000002/track/100000005".to_owned(),
                Some(T::Tidal {
                    kind: Kind::Track,
                    id: "100000005".into(),
                }),
            ),
            (
                "https://tidal.com/browse/playlist/00000000-0000-4000-8000-000000000001".to_owned(),
                Some(T::Tidal {
                    kind: Kind::Playlist,
                    id: "00000000-0000-4000-8000-000000000001".into(),
                }),
            ),
            (
                "https://tidal.com/browse/artist/100000004".to_owned(),
                Some(T::Tidal {
                    kind: Kind::Artist,
                    id: "100000004".into(),
                }),
            ),
            ("https://tidal.com/browse/mix/fixture".to_owned(), None),
            // SoundCloud, Bandcamp, Amazon
            (
                "https://soundcloud.com/fixture-artist/fixture-track".to_owned(),
                Some(T::SoundCloud(short(
                    "https://soundcloud.com/fixture-artist/fixture-track",
                ))),
            ),
            (
                "https://soundcloud.com/fixture-artist/sets/fixture-set".to_owned(),
                Some(T::SoundCloud(short(
                    "https://soundcloud.com/fixture-artist/sets/fixture-set",
                ))),
            ),
            (
                "https://on.soundcloud.com/fixture1".to_owned(),
                Some(T::SoundCloud(short("https://on.soundcloud.com/fixture1"))),
            ),
            ("https://soundcloud.com/".to_owned(), None),
            (
                "https://fixture.bandcamp.com/track/fixture-track".to_owned(),
                Some(T::Bandcamp(short(
                    "https://fixture.bandcamp.com/track/fixture-track",
                ))),
            ),
            (
                "https://fixture.bandcamp.com/album/fixture-album".to_owned(),
                Some(T::Bandcamp(short(
                    "https://fixture.bandcamp.com/album/fixture-album",
                ))),
            ),
            (
                "https://music.amazon.com/albums/B000000001".to_owned(),
                Some(T::Amazon(short(
                    "https://music.amazon.com/albums/B000000001",
                ))),
            ),
            (
                "https://www.amazon.de/music/player/albums/B000000001".to_owned(),
                Some(T::Amazon(short(
                    "https://www.amazon.de/music/player/albums/B000000001",
                ))),
            ),
            // YouTube and YouTube Music
            (
                "https://www.youtube.com/watch?v=fixture0001&list=PLfixture".to_owned(),
                video("fixture0001", false),
            ),
            (
                "youtu.be/fixture0001".to_owned(),
                video("fixture0001", false),
            ),
            (
                "https://music.youtube.com/watch?v=fixture0001".to_owned(),
                video("fixture0001", true),
            ),
            (
                "https://www.youtube.com/shorts/fixture0001".to_owned(),
                video("fixture0001", false),
            ),
            (
                "https://www.youtube.com/playlist?list=PLfixture".to_owned(),
                coll("VLPLfixture", false),
            ),
            (
                "https://music.youtube.com/playlist?list=OLAK5uy_fixture".to_owned(),
                coll("VLOLAK5uy_fixture", true),
            ),
            (
                "https://music.youtube.com/browse/MPREb_fixture".to_owned(),
                coll("MPREb_fixture", true),
            ),
            (
                "https://www.youtube.com/@fixture/videos".to_owned(),
                coll("@fixture", false),
            ),
            (
                "https://www.youtube.com/channel/UCfixture".to_owned(),
                coll("UCfixture", false),
            ),
            // Not links
            ("lofi hip hop".to_owned(), None),
            ("https://example.org/watch?v=fixture0001".to_owned(), None),
            (
                "https://user:pw@open.spotify.com/track/0000000000000000000001".to_owned(),
                None,
            ),
            (
                "ftp://open.spotify.com/track/0000000000000000000001".to_owned(),
                None,
            ),
            ("".to_owned(), None),
        ];
        for (raw, expected) in cases {
            assert_eq!(classify(&raw), expected, "{raw}");
        }
    }

    #[test]
    fn cache_keys_are_stable_and_short_links_have_none() {
        assert_eq!(
            classify(&format!("https://open.spotify.com/intl-fr/track/{SP}?si=a"))
                .unwrap()
                .cache_key(),
            classify(&format!("spotify:track:{SP}"))
                .unwrap()
                .cache_key()
        );
        assert!(
            classify("https://link.deezer.com/s/fixture1")
                .unwrap()
                .cache_key()
                .is_none()
        );
    }
}
