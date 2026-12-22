//! The next item, ready before it is needed.
//!
//! Once the playing item is committed, the session peeks at what Next would play, resolves
//! it in the background and hands it to mpv as the next playlist entry. mpv opens and buffers
//! it while the current file finishes (`prefetch-playlist`) and switches with no gap; the
//! session then adopts the entry without loading anything. A preload is redone whenever what
//! Next would choose may have changed (queue edits, shuffle, repeat, a reload of this item).

use serde_json::{Value, json};
use vidcue_core::{Media, MediaKind};

use super::{
    App, Load, Now, Repeat, Sleep, Source, after_start, apply_resolved, is_audio_kind,
    is_local_path, op, youtube,
};

/// What a preload was made for; any change makes it stale.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Key {
    token: u64,
    generation: u64,
    queue_rev: u64,
    shuffle: bool,
    quality: String,
}

pub(super) struct Preload {
    key: Key,
    state: State,
    /// Set when Next was pressed: the position was saved, so takeover must not clear it.
    skipped: bool,
}

#[cfg(test)]
impl Preload {
    pub(super) fn url(&self) -> Option<&str> {
        match &self.state {
            State::Ready(r) => Some(&r.now.media.url),
            _ => None,
        }
    }
}

enum State {
    /// Peeking and resolving; keeps the previous preload so an unchanged pick stays in mpv.
    Fetching(Option<Box<Ready>>),
    Ready(Box<Ready>),
    /// Nothing follows, or it can't be preloaded (live, a station, a collection).
    Nothing,
}

struct Ready {
    now: Now,
    entry: i64,
    /// Signed stream URLs expire; a preload this old is resolved again.
    at: f64,
}

const MAX_AGE: f64 = 2.0 * 3600.0;

fn wanted(app: &App) -> Option<Key> {
    let p = &app.player;
    let now = p.now.as_ref()?;
    let ok = p.preload_next
        && now.committed
        && now.settled
        && !now.live
        && now.error.is_none()
        && p.snap.error.is_none()
        && !matches!(now.source, Source::Movie(_) | Source::Radio)
        && p.repeat != Repeat::One
        && p.sleep != Some(Sleep::EndOfTrack)
        && p.loaded_token == Some(now.token);
    ok.then(|| Key {
        token: now.token,
        generation: p.snap.generation,
        queue_rev: p.queue_rev,
        shuffle: p.shuffle,
        quality: now.quality.clone(),
    })
}

/// Starts, refreshes or drops the preload to match what Next would play now.
pub(super) fn tick(app: &mut App) {
    let Some(key) = wanted(app) else {
        drop_preload(app);
        return;
    };
    let clock = app.clock;
    let fresh = app.player.preload.as_ref().is_some_and(|pre| {
        pre.key == key && !matches!(&pre.state, State::Ready(r) if clock - r.at > MAX_AGE)
    });
    if fresh {
        return;
    }
    let previous = match app.player.preload.take().map(|p| p.state) {
        Some(State::Ready(r)) if clock - r.at <= MAX_AGE => Some(r),
        Some(State::Fetching(prev)) => prev,
        _ => None,
    };
    if previous.is_none()
        && let Some(m) = &app.player.mpv
    {
        m.clear_preload();
    }
    fetch(app, key, previous);
}

fn drop_preload(app: &mut App) {
    if app.player.preload.take().is_some()
        && let Some(m) = &app.player.mpv
    {
        m.clear_preload();
    }
}

/// Whether `key` is still the preload being worked on.
fn current(app: &App, key: &Key) -> bool {
    app.player.preload.as_ref().is_some_and(|p| &p.key == key)
}

fn fetch(app: &mut App, key: Key, previous: Option<Box<Ready>>) {
    let Some(now) = app.player.now.clone() else {
        return;
    };
    let mut req = json!({ "shuffle": key.shuffle });
    if let Some(c) = &now.context_id {
        req["context_id"] = json!(c);
    }
    // With shuffle on, keep the pick already made instead of drawing again.
    if let Some(r) = &previous {
        req["preferred_url"] = json!(r.now.media.url);
    }
    app.player.preload = Some(Preload {
        key: key.clone(),
        state: State::Fetching(previous),
        skipped: false,
    });
    app.be.call(op("queue_peek", req), move |app, r, _| {
        if !current(app, &key) {
            return;
        }
        let peeked = r.ok().filter(|v| v.get("url").is_some());
        let entry = peeked
            .as_ref()
            .and_then(|v| v["context_entry"].as_bool())
            .unwrap_or(false);
        let media = peeked.and_then(|v| serde_json::from_value::<Media>(v).ok());
        let previous = match app.player.preload.as_mut().map(|p| &mut p.state) {
            Some(State::Fetching(prev)) => prev.take(),
            _ => None,
        };
        let Some(media) = media.filter(|m| preloadable(m, &now)) else {
            settle(app, State::Nothing);
            return;
        };
        let audio = now.audio || is_audio_kind(&media);
        if let Some(r) = previous {
            if r.now.media.url == media.url && r.now.audio == audio && r.now.context_entry == entry
            {
                settle(app, State::Ready(r));
                return;
            }
            if let Some(m) = &app.player.mpv {
                m.clear_preload();
            }
        }
        let quality = app.player.quality.clone();
        let mut next = Now::new(media.clone(), audio, Source::Stream, quality, 0);
        next.context_id = now.context_id.clone();
        next.context_entry = entry;
        next.resolving = false;
        if let Some(path) = local_path(app, &media, audio) {
            next.source = Source::Local(path.clone());
            let load = Load {
                url: path,
                title: Some(media.title.clone()),
                audio_only: audio,
                ..Default::default()
            };
            ready(app, &key, next, load);
            return;
        }
        if app.player.resume && !audio {
            let url = media.url.clone();
            app.be
                .call(op("position", json!({ "url": url })), move |app, r, _| {
                    let ms = r.ok().and_then(|v| v["milliseconds"].as_u64()).unwrap_or(0);
                    next.resume_at = (ms > 5_000).then(|| ms as f64 / 1000.0);
                    resolve(app, key, next);
                });
        } else {
            resolve(app, key, next);
        }
    });
}

fn preloadable(m: &Media, now: &Now) -> bool {
    let station = m.kind == MediaKind::Station || (!youtube(m) && !is_local_path(&m.url));
    m.url != now.media.url && !m.collection() && !m.live && !station
}

fn local_path(app: &App, media: &Media, audio: bool) -> Option<String> {
    if is_local_path(&media.url) {
        Some(media.url.clone())
    } else {
        crate::downloads::local_file(app, media, audio)
    }
}

fn resolve(app: &mut App, key: Key, mut next: Now) {
    if !current(app, &key) {
        return;
    }
    let req = json!({
        "media": next.media,
        "audio": next.audio,
        "quality": next.quality,
        "speculative": true,
    });
    app.be.call(op("resolve", req), move |app, r, _| {
        if !current(app, &key) {
            return;
        }
        let captions_on = app.player.captions_on;
        let load = r
            .ok()
            .and_then(|v: Value| apply_resolved(&mut next, &v, captions_on, None));
        match load {
            Some(load) => ready(app, &key, next, load),
            // A failed preload is not an error: Next resolves the usual way.
            None => settle(app, State::Nothing),
        }
    });
}

fn ready(app: &mut App, key: &Key, now: Now, load: Load) {
    let entry = app.player.mpv.as_ref().and_then(|m| m.preload(&load));
    let state = match entry {
        Some(entry) => State::Ready(Box::new(Ready {
            now,
            entry,
            at: app.clock,
        })),
        None => State::Nothing,
    };
    if current(app, key) {
        settle(app, state);
    }
}

fn settle(app: &mut App, state: State) {
    if let Some(p) = &mut app.player.preload {
        p.state = state;
    }
}

/// Next with a preload in mpv: switch to it there; `take_over` adopts it once it starts.
pub(super) fn skip_to(app: &mut App, automatic: bool) -> bool {
    let token = app.player.now.as_ref().map(|n| n.token);
    let Some(pre) = app
        .player
        .preload
        .as_mut()
        .filter(|p| Some(p.key.token) == token && matches!(p.state, State::Ready(_)))
    else {
        return false;
    };
    pre.skipped = !automatic;
    app.player
        .mpv
        .as_ref()
        .is_some_and(|m| m.command(&["playlist-next"]))
}

/// Adopts the preloaded item once mpv started it; true when it did.
pub(super) fn take_over(app: &mut App) -> bool {
    let p = &mut app.player;
    let token = p.now.as_ref().map(|n| n.token);
    let entry_id = p.snap.entry_id;
    let ours = p.preload.as_ref().is_some_and(|pre| {
        Some(pre.key.token) == token && matches!(&pre.state, State::Ready(r) if r.entry == entry_id)
    });
    if !ours {
        return false;
    }
    let Some(Preload {
        state: State::Ready(ready),
        skipped,
        ..
    }) = p.preload.take()
    else {
        return false;
    };
    if let Some(prev) = p.now.take()
        && !skipped
        && prev.source == Source::Stream
        && !prev.audio
    {
        // It played to the end: nothing to resume.
        app.be.call(
            op(
                "position",
                json!({ "url": prev.media.url, "milliseconds": 0 }),
            ),
            |_, _, _| {},
        );
    }
    let p = &mut app.player;
    p.token += 1;
    let mut now = ready.now;
    now.token = p.token;
    let media = now.media.clone();
    let caption = now.caption;
    p.sponsor.clear();
    p.sponsor_ignore_until = 0.0;
    p.menu = None;
    p.seek_preview = None;
    p.lyrics.reset();
    p.now = Some(now);
    p.loaded_token = Some(p.token);
    p.last_saved = app.clock;
    if let Some(i) = caption {
        app.player.set_caption(Some(i));
    }
    after_start(app, &media);
    true
}
