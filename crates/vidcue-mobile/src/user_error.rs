//! Short, coded user messages for engine errors shown on Android.
//! Matching mirrors `vidcue-services::failure` with Android wording. The cleaned raw
//! text stays available as `detail`; a panic's text never leaves the engine.

pub(crate) struct Classified {
    pub code: &'static str,
    /// `None` keeps the engine's own (already cleaned) text.
    pub message: Option<&'static str>,
    pub retryable: bool,
}

pub(crate) const NATIVE_FAILED: &str = "Native operation failed";

const fn fixed(code: &'static str, message: &'static str, retryable: bool) -> Classified {
    Classified {
        code,
        message: Some(message),
        retryable,
    }
}

/// tokio's `JoinError` reads "task N panicked with message …"; the panic hook
/// redacts that message, so it must not come back as a user error.
pub(crate) fn panicked(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<tokio::task::JoinError>()
            .is_some_and(tokio::task::JoinError::is_panic)
    })
}

/// The provider's consent/sign-in redirect and desktop account instructions.
/// Exact phrases only: a bare "F2" also appears in video IDs and tokens.
pub(crate) fn needs_account_route(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "requires browser consent",
        "consent.youtube.com",
        "consent.google.com",
        "f2 → account",
        "vidcue auth",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

pub(crate) fn classify(text: &str) -> Classified {
    let lower = text.to_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|p| lower.contains(p));
    if has(&["no anonymous home recommendations"]) {
        fixed(
            "anonymous_home_empty",
            "YouTube did not provide anonymous recommendations. Search for a video or sign in for a personalized feed.",
            false,
        )
    } else if has(&["sign in first", "session expired"]) {
        fixed(
            "auth_required",
            "Sign in to open this feed. Use Account → Sign in, or import a cookie document/header.",
            false,
        )
    } else if needs_account_route(text) {
        fixed(
            "consent_required",
            "YouTube requires consent or a refreshed account session. Use Account → Sign in or import cookies.",
            false,
        )
    } else if has(&[
        "http 429",
        "http error 429",
        "too many requests",
        "rate limit",
    ]) {
        // Keeps "rate limit": PlaybackService and PrepareWorker match it for cooldowns.
        fixed(
            "provider_rejected",
            "YouTube rate limit. Wait a few minutes, then try again.",
            false,
        )
    } else if has(&["likely being blocked", "not a bot"]) {
        fixed(
            "provider_rejected",
            "YouTube blocked this network. Try again later, or sign in.",
            false,
        )
    } else if has(&["solver ran out of time"]) {
        fixed(
            "extraction_solver",
            "Unlocking this video took too long on this device. Try again.",
            true,
        )
    } else if has(&["solver ran out of memory"]) {
        fixed(
            "extraction_solver",
            "Not enough free memory to unlock this video. Close other apps and try again.",
            true,
        )
    } else if has(&[
        "javascript solver",
        "javascript runtime",
        "js challenge",
        "n challenge",
        "nsig",
        "signature/n",
        "player script could not be located",
    ]) {
        fixed(
            "extraction_solver",
            "This video couldn't be unlocked. Try again, or update Android System WebView.",
            true,
        )
    } else if has(&[
        "no eligible media formats",
        "requested format is not available",
        "no video formats",
    ]) {
        fixed(
            "extraction_formats",
            "YouTube didn't offer a playable stream. Try again later.",
            true,
        )
    } else if has(&[
        "video unavailable",
        "video is unavailable",
        "video has been removed",
        "no longer available",
        "not available in your country",
        "not made this video available in your country",
    ]) {
        fixed("unavailable", "This video isn't available.", false)
    } else if has(&[
        "timed out",
        "timeout",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "no route to host",
        "dns error",
        "failed to lookup address",
        "unable to resolve host",
        "error sending request",
    ]) {
        fixed(
            "network",
            "Network problem. Check your connection and try again.",
            true,
        )
    } else {
        Classified {
            code: "provider_error",
            message: None,
            retryable: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::mobile_error;

    fn reply(text: &str) -> serde_json::Value {
        mobile_error(&anyhow::anyhow!(text.to_owned()))
    }

    #[test]
    fn the_beta17_solver_failure_is_short_coded_and_retryable() {
        let raw = "unsupported YouTube behavior: no eligible media formats; Android's isolated JavaScript solver could not solve this player; retry and check for app or Android System WebView updates";
        let value = reply(raw);
        assert_eq!(value["code"], "extraction_solver");
        assert_eq!(value["retryable"], true);
        let message = value["error"].as_str().unwrap();
        assert!(message.len() < 100, "{message}");
        assert!(!message.contains("unsupported") && !message.contains("eligible"));
        assert!(message.contains("Android System WebView"));
        // Diagnostics keep the cleaned original.
        assert_eq!(value["detail"], raw);
    }

    #[test]
    fn a_solver_that_hit_a_limit_says_which_one() {
        for (limit, word) in [("time", "too long"), ("memory", "memory")] {
            let value = reply(&format!(
                "unsupported YouTube behavior: no eligible media formats; Android's isolated JavaScript solver ran out of {limit} for this player"
            ));
            assert_eq!(value["code"], "extraction_solver");
            assert_eq!(value["retryable"], true);
            let message = value["error"].as_str().unwrap();
            assert!(message.contains(word), "{message}");
            // Updating WebView does not help with either.
            assert!(!message.contains("WebView"), "{message}");
        }
    }

    #[test]
    fn missing_formats_without_solver_wording_are_a_formats_error() {
        let value = reply(
            "unsupported YouTube behavior: no eligible media formats; YouTube did not return a supported playable stream; retry later or try another video",
        );
        assert_eq!(value["code"], "extraction_formats");
        assert_eq!(value["retryable"], true);
        assert!(!value["error"].as_str().unwrap().contains("eligible"));
    }

    #[test]
    fn timeouts_and_connection_failures_are_retryable_network_errors() {
        for raw in [
            "error sending request for url (https://www.youtube.com/youtubei/v1/player): operation timed out",
            "Connection reset by peer (os error 104)",
            "dns error: failed to lookup address information",
        ] {
            let value = reply(raw);
            assert_eq!(value["code"], "network", "{raw}");
            assert_eq!(value["retryable"], true);
            assert_eq!(value["retry_after_ms"], 0);
            assert!(!value["error"].as_str().unwrap().contains("os error"));
        }
    }

    #[test]
    fn removed_videos_are_unavailable_and_not_retried() {
        let value = reply("Video unavailable. This video has been removed by the uploader");
        assert_eq!(value["code"], "unavailable");
        assert_eq!(value["retryable"], false);
    }

    #[tokio::test]
    async fn a_panicking_extractor_task_reports_a_fixed_message() {
        let joined = tokio::task::spawn_blocking(|| -> anyhow::Result<()> {
            panic!("player response for user@example.test");
        })
        .await;
        let error = anyhow::Error::from(joined.unwrap_err());
        assert!(format!("{error:#}").contains("panicked"));
        // Context added on the way up must not hide the panic.
        let value = mobile_error(&error.context("Playback preparation"));
        assert_eq!(value["code"], "native_failed");
        assert_eq!(value["error"], "Native operation failed");
        assert_eq!(value["retryable"], false);
        assert!(value.get("detail").is_none());
        assert!(!value.to_string().contains("example.test"));
    }

    #[test]
    fn f2_inside_an_id_is_not_a_consent_error() {
        let value = reply("Playlist PLF2xYz9 could not be loaded");
        assert_eq!(value["code"], "provider_error");
        assert_eq!(value["error"], "Playlist PLF2xYz9 could not be loaded");
        assert_eq!(
            crate::mobile_notice("Showing results for F2F2 remix".into()),
            "Showing results for F2F2 remix"
        );
    }

    #[test]
    fn the_real_consent_redirect_still_routes_to_account() {
        for raw in [
            "YouTube requires browser consent or sign-in at consent.youtube.com. Open YouTube and YouTube Music in your browser, then use F2 → Account → Connect browser to import that profile.",
            "YouTube redirected to another origin (www.google.com); credentials were not forwarded. Check service availability in your VPN region or refresh your browser session with F2 → Account → Connect browser.",
        ] {
            assert_eq!(reply(raw)["code"], "consent_required", "{raw}");
        }
    }

    #[test]
    fn rate_limits_get_a_short_message() {
        let error = anyhow::anyhow!("HTTP 429 Too Many Requests").context("Home feed");
        let value = mobile_error(&error);
        assert_eq!(value["code"], "provider_rejected");
        let message = value["error"].as_str().unwrap();
        assert!(!message.contains("429") && !message.contains("Home feed"));
        // Android's cooldown handling matches this phrase in the message.
        assert!(message.to_lowercase().contains("rate limit"));
        let blocked = reply("Sign in to confirm you're not a bot");
        assert_eq!(blocked["code"], "provider_rejected");
        assert!(!blocked["error"].as_str().unwrap().contains("rate limit"));
    }
}
