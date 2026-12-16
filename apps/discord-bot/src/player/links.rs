//! What a pasted YouTube / YouTube Music link means. The logic is copied from
//! `apps/desktop/src/links.rs` (the bot must not depend on the desktop app): watch links play
//! one video even with a `list=` parameter, playlist links and channels open a collection.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Linked {
    /// An 11-character video id; `music` when the link was on music.youtube.com.
    Video { id: String, music: bool },
    /// A browse id for `BrowseRequest::Collection`: `VL<list>`, `@handle` or `UC…`.
    Collection { id: String, music: bool },
}

pub fn classify(raw: &str) -> Option<Linked> {
    let text = raw.trim();
    if text.contains(char::is_whitespace) {
        return None;
    }
    let candidate = if text.starts_with("http://") || text.starts_with("https://") {
        text.to_owned()
    } else if text.starts_with("youtu.be/")
        || text.starts_with("www.youtube.com/")
        || text.starts_with("youtube.com/")
        || text.starts_with("music.youtube.com/")
    {
        format!("https://{text}")
    } else {
        return None;
    };
    let url = vidcue_core::http_url(&candidate).ok()?;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if !vidcue_core::youtube_host(&host) {
        return None;
    }
    let music = host.starts_with("music.");
    let path = url.path();
    let video = url
        .query_pairs()
        .find(|(k, _)| k == "v")
        .map(|(_, v)| v.into_owned())
        .or_else(|| {
            if host.ends_with("youtu.be") {
                Some(path.trim_matches('/').to_owned())
            } else {
                ["/shorts/", "/live/", "/embed/"]
                    .iter()
                    .find_map(|p| path.strip_prefix(p).map(|v| v.trim_matches('/').to_owned()))
            }
        });
    if let Some(id) = video.filter(|v| valid_video_id(v)) {
        return Some(Linked::Video { id, music });
    }
    if vidcue_core::is_playlist_url(&candidate)
        && let Some(list) = url
            .query_pairs()
            .find(|(k, _)| k == "list")
            .map(|(_, v)| v.into_owned())
    {
        let id = if list.starts_with("VL") {
            list
        } else {
            format!("VL{list}")
        };
        return Some(Linked::Collection { id, music });
    }
    if let Some(handle) = path.strip_prefix('/').filter(|p| p.starts_with('@')) {
        let id = handle.split('/').next().unwrap_or(handle).to_owned();
        return Some(Linked::Collection { id, music });
    }
    if let Some(channel) = path.strip_prefix("/channel/") {
        let id = channel.trim_matches('/').to_owned();
        return Some(Linked::Collection { id, music });
    }
    None
}

/// YouTube video ids: 11 characters of `[A-Za-z0-9_-]`.
pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The canonical watch URL for a video id.
pub fn watch_url(id: &str, music: bool) -> String {
    if music {
        format!("https://music.youtube.com/watch?v={id}")
    } else {
        format!("https://www.youtube.com/watch?v={id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(raw: &str) -> Option<(String, bool)> {
        match classify(raw)? {
            Linked::Video { id, music } => Some((id, music)),
            Linked::Collection { .. } => None,
        }
    }

    fn collection(raw: &str) -> Option<String> {
        match classify(raw)? {
            Linked::Collection { id, .. } => Some(id),
            Linked::Video { .. } => None,
        }
    }

    #[test]
    fn watch_short_and_shorts_links_play_one_video() {
        let id = "abcdefghijk".to_owned();
        assert_eq!(
            video("https://www.youtube.com/watch?v=abcdefghijk&list=PLsynthetic"),
            Some((id.clone(), false))
        );
        assert_eq!(video("youtu.be/abcdefghijk"), Some((id.clone(), false)));
        assert_eq!(
            video("https://www.youtube.com/shorts/abcdefghijk"),
            Some((id.clone(), false))
        );
        assert_eq!(
            video("https://www.youtube.com/live/abcdefghijk"),
            Some((id.clone(), false))
        );
        assert_eq!(
            video("https://music.youtube.com/watch?v=abcdefghijk"),
            Some((id, true))
        );
    }

    #[test]
    fn playlists_channels_and_words_are_told_apart() {
        assert_eq!(
            collection("https://www.youtube.com/playlist?list=PLsynthetic").as_deref(),
            Some("VLPLsynthetic")
        );
        assert_eq!(
            collection("https://music.youtube.com/playlist?list=VLPLsynthetic").as_deref(),
            Some("VLPLsynthetic")
        );
        assert_eq!(
            collection("https://www.youtube.com/@creator/videos").as_deref(),
            Some("@creator")
        );
        assert_eq!(
            collection("https://www.youtube.com/channel/UCsynthetic000000000000/").as_deref(),
            Some("UCsynthetic000000000000")
        );
        assert!(classify("lofi hip hop").is_none());
        assert!(classify("https://example.org/watch?v=abcdefghijk").is_none());
        assert!(classify("https://user:pw@www.youtube.com/watch?v=abcdefghijk").is_none());
        assert!(classify("https://www.youtube.com/watch?v=short").is_none());
        assert!(classify("https://www.youtube.com/watch?v=abc%22efghijk").is_none());
    }

    #[test]
    fn watch_urls() {
        assert_eq!(
            watch_url("abcdefghijk", true),
            "https://music.youtube.com/watch?v=abcdefghijk"
        );
        assert_eq!(
            watch_url("abcdefghijk", false),
            "https://www.youtube.com/watch?v=abcdefghijk"
        );
    }
}
