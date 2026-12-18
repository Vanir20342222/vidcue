//! A parked listening session (M9): music set aside while a video plays with sound.
//!
//! Parking moves the manual queue and the active playback context (playlist tail, radio list or
//! related items) out of the engine together with the item, its position and the player modes.
//! Swapping puts them back and parks whatever was playing instead, so the two sessions trade
//! places without either losing its queue. The session lives in `library.json`, so it survives
//! the app being closed; the playback context alone is otherwise memory-only.

use super::{Engine, MobileState, PlaybackContext};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcue_core::Media;

/// Bounds that keep a parked session a small part of `library.json`.
const CONTEXT_ITEMS: usize = 300;
const CONSUMED_URLS: usize = 1000;
const DESCRIPTOR_BYTES: usize = 512 * 1024;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParkedSession {
    pub id: String,
    pub media: Media,
    /// Seconds into `media` when it was parked.
    pub position: f64,
    pub video: bool,
    pub queue: Vec<Media>,
    pub context: Option<SavedContext>,
    /// The play request's context descriptor, replayed so the player prepares the same context.
    pub descriptor: Value,
    pub shuffle: bool,
    pub repeat: bool,
    pub parked_at: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedContext {
    pub id: String,
    pub items: Vec<Media>,
    pub prepared: bool,
    pub related: bool,
    pub consumed: Vec<String>,
}

impl ParkedSession {
    /// What the mini player's deck card needs.
    fn summary(&self) -> Value {
        json!({
            "id": self.id,
            "media": self.media,
            "position": self.position,
            "video": self.video,
            "count": self.queue.len() + self.context.as_ref().map_or(0, |c| c.items.len()),
            "shuffle": self.shuffle,
            "repeat": self.repeat,
        })
    }

    /// The summary plus what is needed to start the item again in its own context.
    fn restore(&self) -> Value {
        let mut value = self.summary();
        value["descriptor"] = self.descriptor.clone();
        value["context_id"] = json!(self.context.as_ref().map(|c| c.id.clone()));
        value
    }
}

pub(crate) fn handles(op: &str) -> bool {
    matches!(
        op,
        "parked_session" | "park_session" | "swap_parked" | "discard_parked" | "restore_parked"
    )
}

pub(crate) fn request(engine: &Engine, r: &Value) -> Result<Value> {
    match r["op"].as_str().unwrap_or_default() {
        "parked_session" => Ok(engine
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .parked
            .as_ref()
            .map_or(Value::Null, ParkedSession::restore)),
        "park_session" => {
            let mut session = capture(engine, r)?;
            engine.mutate(|state| {
                session.queue = std::mem::take(&mut state.queue);
                let summary = session.restore();
                state.parked = Some(session);
                Ok(summary)
            })
        }
        "swap_parked" => {
            let id = r["id"].as_str().context("Missing parked session")?;
            let parked = engine
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .parked
                .clone()
                .filter(|p| p.id == id)
                .context("The parked session is no longer available")?;
            let mut current = if r["current"].is_object() {
                Some(capture(engine, &r["current"])?)
            } else {
                None
            };
            *engine
                .playback_context
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                parked.context.clone().map(|c| PlaybackContext {
                    id: c.id,
                    items: c.items.into(),
                    prepared: c.prepared,
                    related: c.related,
                    consumed: c.consumed.into_iter().collect(),
                });
            engine.mutate(|state: &mut MobileState| {
                let waiting = std::mem::take(&mut state.queue);
                state.queue = parked.queue.clone();
                match current.as_mut() {
                    // The session that was playing keeps its own queue.
                    Some(current) => current.queue = waiting,
                    // Nothing was playing: items queued meanwhile follow the parked queue.
                    None => state
                        .queue
                        .extend(waiting.into_iter().take(500 - state.queue.len().min(500))),
                }
                let parked_summary = current.as_ref().map_or(Value::Null, ParkedSession::restore);
                state.parked = current;
                Ok(json!({"restored": parked.restore(), "parked": parked_summary}))
            })
        }
        "discard_parked" => engine.mutate(|state| {
            Ok(json!({"session": state.parked.take().map(serde_json::to_value).transpose()?}))
        }),
        "restore_parked" => {
            let session: ParkedSession = serde_json::from_value(r["session"].clone())?;
            ensure!(!session.id.is_empty(), "Missing parked session");
            engine.mutate(|state| {
                // Undo of a discard: never replace a session parked since then.
                ensure!(state.parked.is_none(), "Another session is parked");
                let summary = session.restore();
                state.parked = Some(session);
                Ok(summary)
            })
        }
        op => anyhow::bail!("Unknown parked-session operation {op}"),
    }
}

/// Takes the item described by `r` and, when it matches, the active playback context out of the
/// engine. The caller moves the queue under its own state mutation.
fn capture(engine: &Engine, r: &Value) -> Result<ParkedSession> {
    let media: Media = serde_json::from_value(r["media"].clone())?;
    vidcue_core::http_url(&media.url)?;
    ensure!(media.retained_bytes() <= 256 * 1024, "Media is too large");
    let position = r["position"]
        .as_f64()
        .filter(|p| p.is_finite() && *p >= 0.0)
        .unwrap_or(0.0);
    let mut descriptor = r["descriptor"].clone();
    if !descriptor.is_object() {
        descriptor = Value::Null;
    } else if serde_json::to_vec(&descriptor).map_or(true, |b| b.len() > DESCRIPTOR_BYTES)
        && let Some(object) = descriptor.as_object_mut()
    {
        // The seed list is only a head start; the context items below or a fresh fetch replace it.
        object.remove("items");
    }
    let context = r["context_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            let mut active = engine
                .playback_context
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            active.take_if(|c| c.id == id).map(|c| SavedContext {
                id: c.id,
                items: c.items.into_iter().take(CONTEXT_ITEMS).collect(),
                prepared: c.prepared,
                related: c.related,
                consumed: c.consumed.into_iter().take(CONSUMED_URLS).collect(),
            })
        });
    Ok(ParkedSession {
        id: uuid::Uuid::new_v4().to_string(),
        media,
        position,
        video: r["video"].as_bool().unwrap_or(false),
        queue: Vec::new(),
        context,
        descriptor,
        shuffle: r["shuffle"].as_bool().unwrap_or(false),
        repeat: r["repeat"].as_bool().unwrap_or(false),
        parked_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(n: u32) -> Media {
        Media {
            id: format!("m{n}"),
            title: format!("Track {n}"),
            url: format!("https://media.test/{n}"),
            ..Default::default()
        }
    }

    fn seed(engine: &Engine, id: &str, items: &[Media]) {
        engine.activate_context(Some(id.into()));
        *engine.playback_context.lock().unwrap() = Some(PlaybackContext {
            id: id.into(),
            items: items.to_vec().into(),
            prepared: true,
            related: false,
            consumed: ["https://media.test/0".to_string()].into(),
        });
    }

    async fn enqueue(engine: &Engine, item: Media) {
        engine
            .request(json!({"op":"enqueue","media":item}))
            .await
            .unwrap();
    }

    fn queue(engine: &Engine) -> Vec<String> {
        engine
            .state
            .lock()
            .unwrap()
            .queue
            .iter()
            .map(|m| m.url.clone())
            .collect()
    }

    #[tokio::test]
    async fn parking_moves_the_queue_and_context_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(&dir.path().join("files"), &dir.path().join("cache")).unwrap();
        seed(&engine, "album", &[media(2), media(3)]);
        enqueue(&engine, media(9)).await;
        let parked = engine
            .request(json!({"op":"park_session","media":media(1),"position":42.5,
                "context_id":"album","descriptor":{"context_id":"album","op":"prepare_context"},
                "shuffle":true}))
            .await
            .unwrap();
        assert_eq!(parked["count"], 3);
        assert_eq!(parked["position"], 42.5);
        assert!(
            queue(&engine).is_empty(),
            "the video starts with an empty queue"
        );
        assert!(engine.playback_context.lock().unwrap().is_none());

        let restarted = Engine::new(&dir.path().join("files"), &dir.path().join("cache")).unwrap();
        let summary = restarted
            .request(json!({"op":"parked_session"}))
            .await
            .unwrap();
        assert_eq!(summary["media"]["url"], "https://media.test/1");
        assert_eq!(summary["shuffle"], true);
    }

    #[tokio::test]
    async fn swapping_restores_the_parked_session_and_parks_the_current_one() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(&dir.path().join("files"), &dir.path().join("cache")).unwrap();
        seed(&engine, "album", &[media(2), media(3)]);
        enqueue(&engine, media(9)).await;
        let id = engine
            .request(json!({"op":"park_session","media":media(1),"position":42.5,
                "context_id":"album","descriptor":{"context_id":"album"}}))
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        // The video's own session.
        seed(&engine, "related", &[media(21)]);
        enqueue(&engine, media(20)).await;

        let swapped = engine
            .request(
                json!({"op":"swap_parked","id":id,"current":{"media":media(10),
                "position":7.0,"video":true,"context_id":"related"}}),
            )
            .await
            .unwrap();
        let restored = &swapped["restored"];
        assert_eq!(restored["media"]["url"], "https://media.test/1");
        assert_eq!(restored["position"], 42.5);
        assert_eq!(restored["context_id"], "album");
        assert_eq!(restored["descriptor"]["context_id"], "album");
        assert_eq!(queue(&engine), ["https://media.test/9"]);
        {
            let context = engine.playback_context.lock().unwrap();
            let context = context.as_ref().unwrap();
            assert_eq!(context.id, "album");
            assert_eq!(context.items.len(), 2);
            assert!(context.consumed.contains("https://media.test/0"));
        }
        assert_eq!(swapped["parked"]["video"], true);
        assert_eq!(
            swapped["parked"]["count"], 2,
            "the video keeps its queue and related item"
        );

        // Swapping back returns the video with its queue.
        let back = engine
            .request(json!({"op":"swap_parked","id":swapped["parked"]["id"],
                "current":{"media":media(1),"position":50.0,"context_id":"album"}}))
            .await
            .unwrap();
        assert_eq!(back["restored"]["media"]["url"], "https://media.test/10");
        assert_eq!(queue(&engine), ["https://media.test/20"]);
        assert_eq!(back["parked"]["position"], 50.0);
    }

    #[tokio::test]
    async fn resuming_with_nothing_playing_keeps_items_queued_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(&dir.path().join("files"), &dir.path().join("cache")).unwrap();
        enqueue(&engine, media(9)).await;
        let id = engine
            .request(json!({"op":"park_session","media":media(1)}))
            .await
            .unwrap()["id"]
            .clone();
        enqueue(&engine, media(8)).await;
        let swapped = engine
            .request(json!({"op":"swap_parked","id":id}))
            .await
            .unwrap();
        assert!(swapped["parked"].is_null());
        assert_eq!(
            queue(&engine),
            ["https://media.test/9", "https://media.test/8"]
        );
        assert!(
            engine
                .request(json!({"op":"parked_session"}))
                .await
                .unwrap()
                .is_null()
        );
        assert!(
            engine
                .request(json!({"op":"swap_parked","id":id}))
                .await
                .is_err(),
            "a stale id never restores twice"
        );
    }

    #[tokio::test]
    async fn discard_can_be_undone_but_never_over_a_newer_session() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(&dir.path().join("files"), &dir.path().join("cache")).unwrap();
        enqueue(&engine, media(9)).await;
        engine
            .request(json!({"op":"park_session","media":media(1)}))
            .await
            .unwrap();
        let discarded = engine
            .request(json!({"op":"discard_parked"}))
            .await
            .unwrap();
        assert!(
            engine
                .request(json!({"op":"parked_session"}))
                .await
                .unwrap()
                .is_null()
        );
        let restored = engine
            .request(json!({"op":"restore_parked","session":discarded["session"]}))
            .await
            .unwrap();
        assert_eq!(restored["count"], 1);
        assert!(
            engine
                .request(json!({"op":"restore_parked","session":discarded["session"]}))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_large_seed_list_is_dropped_from_the_saved_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(&dir.path().join("files"), &dir.path().join("cache")).unwrap();
        let items = vec![json!({"title":"x".repeat(4096)}); 200];
        engine
            .request(json!({"op":"park_session","media":media(1),
                "descriptor":{"context_id":"c","items":items}}))
            .await
            .unwrap();
        let state = engine.state.lock().unwrap();
        let descriptor = &state.parked.as_ref().unwrap().descriptor;
        assert_eq!(descriptor["context_id"], "c");
        assert!(descriptor.get("items").is_none());
    }
}
