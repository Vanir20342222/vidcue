//! Foreground playback-preparation deadline and engine step timings.
//! A slow network (for example a flagged VPN exit) must not leave a tap waiting
//! without bound; the detached extraction keeps running and fills the lease cache.
use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

/// Longest a foreground tap waits for stream resolution before a retryable error.
pub(crate) const FOREGROUND: Duration = Duration::from_secs(30);
const TOO_SLOW: &str = "Playback is taking too long on this network. Try again.";

/// Speculative warming has no deadline: it never blocks a visible request.
pub(crate) fn deadline(speculative: bool) -> Option<Duration> {
    (!speculative).then_some(FOREGROUND)
}

/// Bound only this waiter. Resolver flights run on a detached task, so dropping
/// the waiter leaves the extraction, flight lock and lease insertion intact.
pub(crate) async fn bounded<T>(
    deadline: Option<Duration>,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    let Some(deadline) = deadline else {
        return work.await;
    };
    match tokio::time::timeout(deadline, work).await {
        Ok(result) => result,
        Err(_) => Err(vidcue_providers::browse::FeedRetry::new(TOO_SLOW, Duration::ZERO).into()),
    }
}

/// Engine step durations (ms) copied as `resolution_<step>_ms`.
pub(crate) const ENGINE_STEPS: [&str; 7] = [
    "visitor", "player", "manifest", "webpage", "clients", "js", "fallback",
];

/// Copy the extractor's per-step timings and request count into the reply.
/// The engine writes historical `ytui_` names; `engine_field` also accepts `vidcue_`.
pub(crate) fn copy_engine_timings(data: &Value, reply: &mut Value) {
    for step in ENGINE_STEPS {
        if let Some(ms) =
            crate::indexed_playback::engine_field(data, &format!("{step}_ms")).as_u64()
        {
            reply[format!("resolution_{step}_ms")] = ms.into();
        }
    }
    if let Some(count) = crate::indexed_playback::engine_field(data, "requests").as_u64() {
        reply["resolution_requests"] = count.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolution::{Key, Resolver};
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    #[test]
    fn engine_timings_use_the_names_the_extractor_actually_writes() {
        let data = json!({"ytui_visitor_ms":7,"ytui_player_ms":11,"ytui_manifest_ms":0,
            "ytui_webpage_ms":900,"ytui_clients_ms":2400,"ytui_js_ms":300,
            "ytui_fallback_ms":0,"ytui_requests":5,"vidcue_player_ms":12});
        let mut reply = json!({});
        copy_engine_timings(&data, &mut reply);
        assert_eq!(reply["resolution_visitor_ms"], 7);
        assert_eq!(reply["resolution_player_ms"], 12, "vidcue_ name wins");
        assert_eq!(reply["resolution_manifest_ms"], 0);
        assert_eq!(reply["resolution_webpage_ms"], 900);
        assert_eq!(reply["resolution_clients_ms"], 2400);
        assert_eq!(reply["resolution_js_ms"], 300);
        assert_eq!(reply["resolution_fallback_ms"], 0);
        assert_eq!(reply["resolution_requests"], 5);
        let mut direct = json!({});
        copy_engine_timings(&json!({"ytui_player_ms":40}), &mut direct);
        assert_eq!(direct, json!({"resolution_player_ms":40}));
    }

    #[test]
    fn only_foreground_requests_have_a_deadline() {
        assert_eq!(deadline(false), Some(FOREGROUND));
        assert_eq!(deadline(true), None);
    }

    fn key() -> Key {
        Key {
            epoch: 0,
            account: 0,
            account_index: 0,
            proxy: None,
            url: "https://youtube.test/watch?v=deadline000".into(),
            audio: false,
            quality: "auto".into(),
            audio_language: None,
        }
    }

    #[tokio::test]
    async fn a_slow_foreground_resolve_fails_retryably_and_still_fills_the_cache() {
        // The foreground deadline, scaled down so the test runs in real time.
        let short = Some(Duration::from_millis(150));
        let resolver = Arc::new(Resolver::default());
        let loads = Arc::new(AtomicU64::new(0));
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        let counted = loads.clone();
        let started = tokio::time::Instant::now();
        let error = bounded(
            short,
            resolver.get_or_resolve(key(), false, async move {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = finished.await;
                Ok(json!({"url":"https://cdn.test/slow"}))
            }),
        )
        .await
        .unwrap_err();
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(150), "{waited:?}");
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        assert!(
            error
                .downcast_ref::<vidcue_providers::browse::FeedRetry>()
                .is_some()
        );
        let reply = crate::mobile_error(&error);
        assert_eq!(reply["retryable"], true);
        // The detached flight finishes on its own and leaves a lease behind.
        finish.send(()).unwrap();
        let counted = loads.clone();
        let next = bounded(
            Some(Duration::from_secs(5)),
            resolver.get_or_resolve(key(), false, async move {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"url":"https://cdn.test/duplicate"}))
            }),
        )
        .await
        .unwrap();
        assert_eq!(next["url"], "https://cdn.test/slow");
        assert_eq!(next["resolution_cache_hit"], true);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }
}
