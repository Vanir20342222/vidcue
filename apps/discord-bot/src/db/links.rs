//! The link-import cache (plan §5) on the bot database: imported collections, ISRC and
//! query matches, and wrong-match overrides. Web-player tokens stay in memory only; they
//! are public and cheap to fetch again after a restart.

use std::time::Duration;

use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use vidcue_linkresolve::{
    CachedMatch, CachedToken, Collection, LinkCache, MemoryCache,
    cache::{ISRC_TTL, QUERY_TTL},
};

use super::Store;
use super::web::now_s;

pub struct DbLinkCache {
    store: Store,
    tokens: MemoryCache,
}

impl DbLinkCache {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            tokens: MemoryCache::default(),
        }
    }

    async fn get_match(
        &self,
        table: &'static str,
        column: &'static str,
        key: &str,
        ttl: Duration,
    ) -> Option<CachedMatch> {
        let key = key.to_owned();
        let oldest = now_s() - ttl.as_secs() as i64;
        self.store
            .call(move |conn| {
                Ok(conn
                    .query_row(
                        &format!(
                            "SELECT video_id, score FROM {table} WHERE {column} = ?1 AND checked_at > ?2"
                        ),
                        params![key, oldest],
                        |row| {
                            Ok(CachedMatch {
                                video_id: row.get(0)?,
                                score: row.get::<_, f64>(1)? as f32,
                                low_confidence: false,
                            })
                        },
                    )
                    .optional()?)
            })
            .await
            .ok()
            .flatten()
    }

    fn put_match(&self, table: &'static str, column: &'static str, key: &str, hit: &CachedMatch) {
        let (key, video, score) = (key.to_owned(), hit.video_id.clone(), f64::from(hit.score));
        self.store.submit("link match", move |conn| {
            conn.execute(
                &format!(
                    "INSERT INTO {table} ({column}, video_id, score, checked_at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT ({column}) DO UPDATE SET video_id = ?2, score = ?3, checked_at = ?4"
                ),
                params![key, video, score, now_s()],
            )?;
            Ok(())
        });
    }

    fn evict(&self, table: &'static str, column: &'static str, key: &str) {
        let key = key.to_owned();
        self.store.submit("link evict", move |conn| {
            conn.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), [key])?;
            Ok(())
        });
    }
}

/// `source:source_id` as built by `vidcue_linkresolve::cache::override_key`.
fn split_override(key: &str) -> Option<(&str, &str)> {
    key.split_once(':')
}

#[async_trait]
impl LinkCache for DbLinkCache {
    async fn get_collection(&self, key: &str) -> Option<Collection> {
        let key = key.to_owned();
        let json: Option<String> = self
            .store
            .call(move |conn| {
                Ok(conn
                    .query_row(
                        "SELECT json FROM link_collection_cache WHERE url = ?1 AND expires_at > ?2",
                        params![key, now_s()],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
            .ok()
            .flatten();
        json.and_then(|json| serde_json::from_str(&json).ok())
    }

    async fn put_collection(&self, key: &str, collection: &Collection, ttl: Duration) {
        let Ok(json) = serde_json::to_string(collection) else {
            return;
        };
        let key = key.to_owned();
        let expires = now_s() + ttl.as_secs() as i64;
        self.store.submit("link collection", move |conn| {
            conn.execute(
                "INSERT INTO link_collection_cache (url, json, expires_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (url) DO UPDATE SET json = ?2, expires_at = ?3",
                params![key, json, expires],
            )?;
            conn.execute(
                "DELETE FROM link_collection_cache WHERE expires_at <= ?1",
                [now_s()],
            )?;
            Ok(())
        });
    }

    async fn get_isrc(&self, isrc: &str) -> Option<CachedMatch> {
        self.get_match("link_isrc_map", "isrc", isrc, ISRC_TTL)
            .await
    }
    async fn put_isrc(&self, isrc: &str, matched: &CachedMatch, _ttl: Duration) {
        self.put_match("link_isrc_map", "isrc", isrc, matched);
    }
    async fn evict_isrc(&self, isrc: &str) {
        self.evict("link_isrc_map", "isrc", isrc);
    }
    async fn get_query(&self, key: &str) -> Option<CachedMatch> {
        self.get_match("link_query_map", "key", key, QUERY_TTL)
            .await
    }
    async fn put_query(&self, key: &str, matched: &CachedMatch, _ttl: Duration) {
        self.put_match("link_query_map", "key", key, matched);
    }
    async fn evict_query(&self, key: &str) {
        self.evict("link_query_map", "key", key);
    }

    async fn get_override(&self, guild: Option<u64>, key: &str) -> Option<String> {
        let (source, id) = split_override(key)?;
        let (source, id) = (source.to_owned(), id.to_owned());
        let guild = guild.map(|g| g as i64);
        self.store
            .call(move |conn| {
                Ok(conn
                    .query_row(
                        "SELECT video_id FROM link_overrides
                         WHERE guild_id IS ?1 AND source = ?2 AND source_id = ?3",
                        params![guild, source, id],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
            .ok()
            .flatten()
    }

    async fn put_override(&self, guild: Option<u64>, key: &str, video_id: &str) {
        let Some((source, id)) = split_override(key) else {
            return;
        };
        let (source, id, video) = (source.to_owned(), id.to_owned(), video_id.to_owned());
        let guild = guild.map(|g| g as i64);
        self.store.submit("link override", move |conn| {
            conn.execute(
                "DELETE FROM link_overrides WHERE guild_id IS ?1 AND source = ?2 AND source_id = ?3",
                params![guild, source, id],
            )?;
            conn.execute(
                "INSERT INTO link_overrides (guild_id, source, source_id, video_id, set_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![guild, source, id, video, now_s()],
            )?;
            Ok(())
        });
    }

    async fn get_token(&self, name: &str) -> Option<CachedToken> {
        self.tokens.get_token(name).await
    }
    async fn put_token(&self, name: &str, token: &CachedToken) {
        self.tokens.put_token(name, token).await;
    }
    async fn evict_token(&self, name: &str) {
        self.tokens.evict_token(name).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcue_linkresolve::{CollectionKind, Source, TrackMeta, cache::override_key};

    fn hit(id: &str) -> CachedMatch {
        CachedMatch {
            video_id: id.into(),
            score: 0.9,
            low_confidence: false,
        }
    }

    #[tokio::test]
    async fn matches_overrides_and_collections_round_trip() {
        let cache = DbLinkCache::new(Store::in_memory());
        cache
            .put_isrc("XX0000000001", &hit("fixture0001"), ISRC_TTL)
            .await;
        cache
            .put_query("artist|song|42", &hit("fixture0002"), QUERY_TTL)
            .await;
        assert_eq!(
            cache.get_isrc("XX0000000001").await.unwrap().video_id,
            "fixture0001"
        );
        assert_eq!(
            cache.get_query("artist|song|42").await.unwrap().video_id,
            "fixture0002"
        );
        cache
            .put_isrc("XX0000000001", &hit("fixture0003"), ISRC_TTL)
            .await;
        assert_eq!(
            cache.get_isrc("XX0000000001").await.unwrap().video_id,
            "fixture0003"
        );
        cache.evict_isrc("XX0000000001").await;
        cache.evict_query("artist|song|42").await;
        assert!(cache.get_isrc("XX0000000001").await.is_none());
        assert!(cache.get_query("artist|song|42").await.is_none());

        let key = override_key(Source::Spotify, "0000000000000000000001");
        cache.put_override(None, &key, "fixture0004").await;
        cache.put_override(Some(7), &key, "fixture0005").await;
        cache.put_override(None, &key, "fixture0006").await;
        assert_eq!(
            cache.get_override(None, &key).await.as_deref(),
            Some("fixture0006")
        );
        assert_eq!(
            cache.get_override(Some(7), &key).await.as_deref(),
            Some("fixture0005")
        );
        assert!(cache.get_override(Some(8), &key).await.is_none());

        let collection = Collection::single(TrackMeta {
            source: Source::Deezer,
            source_id: "1".into(),
            title: "Song".into(),
            ..TrackMeta::default()
        });
        cache
            .put_collection("deezer:track:1", &collection, Duration::from_secs(60))
            .await;
        let loaded = cache.get_collection("deezer:track:1").await.unwrap();
        assert_eq!(loaded.kind, CollectionKind::Track);
        assert_eq!(loaded, collection);
        cache
            .put_collection("deezer:track:2", &collection, Duration::ZERO)
            .await;
        assert!(
            cache.get_collection("deezer:track:2").await.is_none(),
            "expired"
        );
    }
}
