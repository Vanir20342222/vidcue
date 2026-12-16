//! Storage-agnostic cache. The bot implements [`LinkCache`] on its database; this crate
//! only ships the in-memory [`MemoryCache`] used by tests and short-lived tools.
use crate::{Collection, CollectionKind, Source};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::time::Instant;

const DAY: u64 = 86_400;
pub const ISRC_TTL: Duration = Duration::from_secs(90 * DAY);
pub const QUERY_TTL: Duration = Duration::from_secs(30 * DAY);

/// Cache lifetime of an imported collection.
pub fn collection_ttl(kind: CollectionKind) -> Duration {
    match kind {
        CollectionKind::Track | CollectionKind::Album => Duration::from_secs(30 * DAY),
        CollectionKind::Playlist => Duration::from_secs(3600),
        CollectionKind::ArtistTop => Duration::from_secs(DAY),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedMatch {
    pub video_id: String,
    pub score: f32,
    pub low_confidence: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedToken {
    pub value: String,
    /// Seconds since the Unix epoch.
    pub expires_at: u64,
}

/// Key of the `query_map`: normalised artist, title and a 5-second duration bucket.
pub fn override_key(source: Source, source_id: &str) -> String {
    format!("{}:{source_id}", source.as_str())
}

#[async_trait]
pub trait LinkCache: Send + Sync {
    async fn get_collection(&self, key: &str) -> Option<Collection>;
    async fn put_collection(&self, key: &str, collection: &Collection, ttl: Duration);
    async fn get_isrc(&self, isrc: &str) -> Option<CachedMatch>;
    async fn put_isrc(&self, isrc: &str, matched: &CachedMatch, ttl: Duration);
    async fn evict_isrc(&self, isrc: &str);
    async fn get_query(&self, key: &str) -> Option<CachedMatch>;
    async fn put_query(&self, key: &str, matched: &CachedMatch, ttl: Duration);
    async fn evict_query(&self, key: &str);
    /// A "wrong match" fix (`source:id` → video id). `guild` None is the global table.
    /// Overrides never expire.
    async fn get_override(&self, guild: Option<u64>, key: &str) -> Option<String>;
    async fn put_override(&self, guild: Option<u64>, key: &str, video_id: &str);
    async fn get_token(&self, name: &str) -> Option<CachedToken>;
    async fn put_token(&self, name: &str, token: &CachedToken);
    async fn evict_token(&self, name: &str);
}

type Entries<T> = Mutex<HashMap<String, (T, Option<Instant>)>>;

/// In-process cache with the same TTL behaviour a database implementation must have.
#[derive(Default)]
pub struct MemoryCache {
    collections: Entries<Collection>,
    isrc: Entries<CachedMatch>,
    queries: Entries<CachedMatch>,
    overrides: Entries<String>,
    tokens: Entries<CachedToken>,
}

fn get<T: Clone>(entries: &Entries<T>, key: &str) -> Option<T> {
    let mut map = entries
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match map.get(key) {
        Some((_, Some(expires))) if *expires <= Instant::now() => {
            map.remove(key);
            None
        }
        Some((value, _)) => Some(value.clone()),
        None => None,
    }
}
fn put<T>(entries: &Entries<T>, key: &str, value: T, ttl: Option<Duration>) {
    entries
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key.into(), (value, ttl.map(|ttl| Instant::now() + ttl)));
}
fn remove<T>(entries: &Entries<T>, key: &str) {
    entries
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(key);
}
fn scoped(guild: Option<u64>, key: &str) -> String {
    format!("{}|{key}", guild.map(|g| g.to_string()).unwrap_or_default())
}

#[async_trait]
impl LinkCache for MemoryCache {
    async fn get_collection(&self, key: &str) -> Option<Collection> {
        get(&self.collections, key)
    }
    async fn put_collection(&self, key: &str, collection: &Collection, ttl: Duration) {
        put(&self.collections, key, collection.clone(), Some(ttl));
    }
    async fn get_isrc(&self, isrc: &str) -> Option<CachedMatch> {
        get(&self.isrc, isrc)
    }
    async fn put_isrc(&self, isrc: &str, matched: &CachedMatch, ttl: Duration) {
        put(&self.isrc, isrc, matched.clone(), Some(ttl));
    }
    async fn evict_isrc(&self, isrc: &str) {
        remove(&self.isrc, isrc);
    }
    async fn get_query(&self, key: &str) -> Option<CachedMatch> {
        get(&self.queries, key)
    }
    async fn put_query(&self, key: &str, matched: &CachedMatch, ttl: Duration) {
        put(&self.queries, key, matched.clone(), Some(ttl));
    }
    async fn evict_query(&self, key: &str) {
        remove(&self.queries, key);
    }
    async fn get_override(&self, guild: Option<u64>, key: &str) -> Option<String> {
        get(&self.overrides, &scoped(guild, key))
    }
    async fn put_override(&self, guild: Option<u64>, key: &str, video_id: &str) {
        put(&self.overrides, &scoped(guild, key), video_id.into(), None);
    }
    async fn get_token(&self, name: &str) -> Option<CachedToken> {
        let token = get(&self.tokens, name)?;
        (token.expires_at > crate::unix_now()).then_some(token)
    }
    async fn put_token(&self, name: &str, token: &CachedToken) {
        put(&self.tokens, name, token.clone(), None);
    }
    async fn evict_token(&self, name: &str) {
        remove(&self.tokens, name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn entries_expire_after_their_ttl_and_overrides_never_do() {
        let cache = MemoryCache::default();
        let hit = CachedMatch {
            video_id: "fixture0001".into(),
            score: 0.9,
            low_confidence: false,
        };
        cache
            .put_isrc("XX0000000001", &hit, Duration::from_secs(10))
            .await;
        cache.put_override(None, "spotify:a", "fixture0002").await;
        cache
            .put_override(Some(100000000000000001), "spotify:a", "fixture0003")
            .await;
        assert_eq!(cache.get_isrc("XX0000000001").await, Some(hit));
        tokio::time::advance(Duration::from_secs(11)).await;
        assert_eq!(cache.get_isrc("XX0000000001").await, None);
        tokio::time::advance(ISRC_TTL).await;
        assert_eq!(
            cache.get_override(None, "spotify:a").await.as_deref(),
            Some("fixture0002")
        );
        assert_eq!(
            cache
                .get_override(Some(100000000000000001), "spotify:a")
                .await
                .as_deref(),
            Some("fixture0003")
        );
        assert_eq!(
            cache
                .get_override(Some(100000000000000002), "spotify:a")
                .await,
            None
        );
    }

    #[test]
    fn collection_ttls_follow_the_plan() {
        assert_eq!(collection_ttl(CollectionKind::Album).as_secs(), 30 * DAY);
        assert_eq!(collection_ttl(CollectionKind::Playlist).as_secs(), 3600);
        assert_eq!(collection_ttl(CollectionKind::ArtistTop).as_secs(), DAY);
        assert_eq!(ISRC_TTL.as_secs(), 90 * DAY);
        assert_eq!(QUERY_TTL.as_secs(), 30 * DAY);
    }
}
