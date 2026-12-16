//! Live smoke run against the real services. Not run by default:
//! `LINKRESOLVE_LINKS="url1 url2" cargo test -p vidcue-linkresolve --test live -- --ignored --nocapture`
use std::sync::Arc;
use vidcue_linkresolve::{MemoryCache, Resolver, SourcesConfig};
use vidcue_providers::browse::Browser;

#[tokio::test]
#[ignore = "live network"]
async fn import_and_match_links() {
    let links = std::env::var("LINKRESOLVE_LINKS").expect("set LINKRESOLVE_LINKS");
    let http = vidcue_providers::http_client(None).unwrap();
    let resolver = Resolver::new(
        Browser::new(http.clone(), None, 0),
        http,
        Arc::new(MemoryCache::default()),
        SourcesConfig {
            ytdlp: Some("yt-dlp".into()),
            ..SourcesConfig::default()
        },
    );
    for link in links.split_whitespace() {
        let started = std::time::Instant::now();
        match resolver.import_text(link).await {
            Ok(collection) => {
                println!(
                    "{link}\n  {:?} “{}”: {} tracks (total {:?}, truncated {}) in {:.1}s",
                    collection.kind,
                    collection.title,
                    collection.tracks.len(),
                    collection.total,
                    collection.truncated,
                    started.elapsed().as_secs_f32()
                );
                for track in collection.tracks.iter().take(3) {
                    let matched = resolver.match_track(None, track).await;
                    println!(
                        "  {} – {} [{:?} isrc {:?}] -> {matched:?}",
                        track.artists.join(", "),
                        track.title,
                        track.duration_ms,
                        track.isrc
                    );
                }
            }
            Err(error) => println!("{link}\n  ERROR {error}"),
        }
    }
}
