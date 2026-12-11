//! The guild queue (plan §3): current item, upcoming items, history, loop mode, per-user
//! cap. Pure data; the actor owns one and persists snapshots through `db::queue`.

use std::collections::VecDeque;
use std::time::Duration;

use rand::seq::SliceRandom as _;
use serde::{Deserialize, Serialize};

/// Played items remembered for `/previous` and autoplay de-duplication.
pub const HISTORY: usize = 50;

/// What to play, stored as `queue_entries.source_ref` JSON. Never a signed stream URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceRef {
    Youtube {
        video_id: String,
        music: bool,
    },
    /// A library-relative file name under `<DCBOT_LIBRARY>/global`.
    Local {
        name: String,
    },
}

impl SourceRef {
    /// `queue_entries.kind`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Youtube { music: true, .. } => "ytmusic",
            Self::Youtube { music: false, .. } => "youtube",
            Self::Local { .. } => "local",
        }
    }

    pub fn video_id(&self) -> Option<&str> {
        match self {
            Self::Youtube { video_id, .. } => Some(video_id),
            Self::Local { .. } => None,
        }
    }

    /// A public link for `/grab` and the now-playing embed.
    pub fn link(&self) -> Option<String> {
        self.video_id().map(|id| {
            super::links::watch_url(id, matches!(self, Self::Youtube { music: true, .. }))
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddedVia {
    #[default]
    Slash,
    Web,
    Autoplay,
}

impl AddedVia {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Slash => "slash",
            Self::Web => "web",
            Self::Autoplay => "autoplay",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "web" => Self::Web,
            "autoplay" => Self::Autoplay,
            _ => Self::Slash,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub source: SourceRef,
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<u64>,
    pub artwork: Option<String>,
    /// Discord user id; `None` for autoplay.
    pub requester: Option<u64>,
    pub added_via: AddedVia,
    #[serde(default)]
    pub live: bool,
}

impl Entry {
    pub fn duration(&self) -> Option<Duration> {
        self.duration_ms.map(Duration::from_millis)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    #[default]
    Off,
    Track,
    Queue,
}

impl LoopMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Queue => "queue",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "track" => Self::Track,
            "queue" => Self::Queue,
            _ => Self::Off,
        }
    }

    /// The Loop button cycles off → track → queue → off.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Track,
            Self::Track => Self::Queue,
            Self::Queue => Self::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    End,
    Next,
    /// Next, and skip the current item.
    Now,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClearScope {
    Upcoming,
    Mine(u64),
    /// Upcoming items and the current one (stops playback).
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueError {
    /// The per-user cap: how many the user may still add.
    UserCap {
        cap: usize,
    },
    Full {
        cap: usize,
    },
    BadIndex,
}

impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UserCap { cap } => write!(f, "You can have at most {cap} songs in the queue."),
            Self::Full { cap } => write!(f, "The queue is full ({cap} songs)."),
            Self::BadIndex => f.write_str("There is no song at that position."),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuildQueue {
    pub current: Option<Entry>,
    pub upcoming: VecDeque<Entry>,
    /// Most recent last.
    pub history: VecDeque<Entry>,
    pub loop_mode: LoopMode,
}

impl GuildQueue {
    /// Adds `entries` (all by one requester) at `position`, refusing the whole batch beyond
    /// `user_cap` or `max_len`. Returns the 1-based index of the first added entry.
    pub fn add(
        &mut self,
        entries: Vec<Entry>,
        position: Position,
        user_cap: usize,
        max_len: usize,
    ) -> Result<usize, QueueError> {
        if self.upcoming.len() + entries.len() > max_len {
            return Err(QueueError::Full { cap: max_len });
        }
        if let Some(user) = entries.first().and_then(|e| e.requester) {
            let mine = self
                .upcoming
                .iter()
                .filter(|e| e.requester == Some(user))
                .count();
            if mine + entries.len() > user_cap {
                return Err(QueueError::UserCap { cap: user_cap });
            }
        }
        Ok(match position {
            Position::End => {
                let at = self.upcoming.len() + 1;
                self.upcoming.extend(entries);
                at
            }
            Position::Next | Position::Now => {
                for entry in entries.into_iter().rev() {
                    self.upcoming.push_front(entry);
                }
                1
            }
        })
    }

    fn remember(&mut self, entry: Entry) {
        self.history.push_back(entry);
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
    }

    /// Moves to the next item. `automatic` (the track ended by itself) honours loop-track;
    /// a skip does not. Loop-queue sends the finished item to the back.
    pub fn advance(&mut self, automatic: bool) -> Option<&Entry> {
        if automatic && self.loop_mode == LoopMode::Track && self.current.is_some() {
            return self.current.as_ref();
        }
        if let Some(done) = self.current.take() {
            if self.loop_mode == LoopMode::Queue {
                self.upcoming.push_back(done.clone());
            }
            self.remember(done);
        }
        self.current = self.upcoming.pop_front();
        self.current.as_ref()
    }

    /// Ends the current item without loop-queue sending it to the back: an item that failed
    /// to play is never queued again.
    pub fn drop_current(&mut self) {
        if let Some(done) = self.current.take() {
            self.remember(done);
        }
    }

    /// Before a skip to upcoming item `to` (1-based): drops the items in front of it. With
    /// loop-queue the current item and then the dropped ones go to the back, in that order, so
    /// the cycle keeps its order; the current item is then already ended.
    pub fn drop_before(&mut self, to: usize) -> Result<(), QueueError> {
        if to == 0 || to > self.upcoming.len() {
            return Err(QueueError::BadIndex);
        }
        if self.loop_mode == LoopMode::Queue
            && let Some(done) = self.current.take()
        {
            self.upcoming.push_back(done.clone());
            self.remember(done);
        }
        for _ in 1..to {
            if let Some(entry) = self.upcoming.pop_front()
                && self.loop_mode == LoopMode::Queue
            {
                self.upcoming.push_back(entry);
            }
        }
        Ok(())
    }

    /// Plays the last finished item again; the current one goes back to the front. With
    /// loop-queue the finished item's copy at the back is removed, so it plays once per cycle.
    pub fn previous(&mut self) -> Option<&Entry> {
        let previous = self.history.pop_back()?;
        if self.loop_mode == LoopMode::Queue && self.upcoming.back() == Some(&previous) {
            self.upcoming.pop_back();
        }
        if let Some(current) = self.current.take() {
            self.upcoming.push_front(current);
        }
        self.current = Some(previous);
        self.current.as_ref()
    }

    pub fn shuffle(&mut self) {
        self.upcoming
            .make_contiguous()
            .shuffle(&mut rand::thread_rng());
    }

    /// Moves upcoming item `from` to `to` (both 1-based).
    pub fn move_entry(&mut self, from: usize, to: usize) -> Result<(), QueueError> {
        let len = self.upcoming.len();
        if from == 0 || to == 0 || from > len || to > len {
            return Err(QueueError::BadIndex);
        }
        let entry = self.upcoming.remove(from - 1).ok_or(QueueError::BadIndex)?;
        self.upcoming.insert(to - 1, entry);
        Ok(())
    }

    /// Removes upcoming item `index` (1-based).
    pub fn remove(&mut self, index: usize) -> Result<Entry, QueueError> {
        index
            .checked_sub(1)
            .and_then(|i| self.upcoming.remove(i))
            .ok_or(QueueError::BadIndex)
    }

    /// Returns how many entries were removed (the current one counts for `All`).
    pub fn clear(&mut self, scope: ClearScope) -> usize {
        let before = self.upcoming.len();
        match scope {
            ClearScope::Mine(user) => self.upcoming.retain(|e| e.requester != Some(user)),
            ClearScope::Upcoming | ClearScope::All => self.upcoming.clear(),
        }
        let mut removed = before - self.upcoming.len();
        if scope == ClearScope::All && self.current.take().is_some() {
            removed += 1;
        }
        removed
    }

    /// Video ids of the current, upcoming and recently played items (autoplay skips them).
    pub fn known_ids(&self) -> std::collections::HashSet<String> {
        self.current
            .iter()
            .chain(&self.upcoming)
            .chain(&self.history)
            .filter_map(|e| e.source.video_id().map(str::to_owned))
            .collect()
    }

    /// Total length of upcoming items with a known duration.
    pub fn upcoming_duration(&self) -> Duration {
        self.upcoming.iter().filter_map(Entry::duration).sum()
    }
}

#[cfg(test)]
pub fn test_entry(id: &str, requester: Option<u64>) -> Entry {
    Entry {
        source: SourceRef::Youtube {
            video_id: format!("{id:_<11}"),
            music: true,
        },
        title: format!("Song {id}"),
        artist: Some("Synthetic artist".into()),
        duration_ms: Some(180_000),
        artwork: None,
        requester,
        added_via: AddedVia::Slash,
        live: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: u64 = 100000000000000021;
    const BOB: u64 = 100000000000000022;

    fn titles(q: &GuildQueue) -> Vec<String> {
        q.upcoming.iter().map(|e| e.title.clone()).collect()
    }

    fn queue(ids: &[&str]) -> GuildQueue {
        let mut q = GuildQueue::default();
        let entries = ids.iter().map(|id| test_entry(id, Some(ALICE))).collect();
        q.add(entries, Position::End, 50, 500).unwrap();
        q
    }

    #[test]
    fn add_positions_and_caps() {
        let mut q = queue(&["a", "b"]);
        assert_eq!(
            q.add(vec![test_entry("c", Some(BOB))], Position::End, 50, 500),
            Ok(3)
        );
        assert_eq!(
            q.add(vec![test_entry("d", Some(BOB))], Position::Next, 50, 500),
            Ok(1)
        );
        assert_eq!(titles(&q), ["Song d", "Song a", "Song b", "Song c"]);
        assert_eq!(
            q.add(vec![test_entry("e", Some(ALICE))], Position::End, 2, 500),
            Err(QueueError::UserCap { cap: 2 })
        );
        assert_eq!(
            q.add(vec![test_entry("e", None)], Position::End, 2, 4),
            Err(QueueError::Full { cap: 4 })
        );
        // Autoplay entries (no requester) are not capped per user.
        assert!(
            q.add(vec![test_entry("e", None)], Position::End, 0, 500)
                .is_ok()
        );
    }

    #[test]
    fn advance_with_loop_modes() {
        let mut q = queue(&["a", "b"]);
        assert_eq!(q.advance(true).unwrap().title, "Song a");
        q.loop_mode = LoopMode::Track;
        assert_eq!(q.advance(true).unwrap().title, "Song a", "track repeats");
        assert_eq!(q.advance(false).unwrap().title, "Song b", "a skip moves on");
        q.loop_mode = LoopMode::Queue;
        assert_eq!(
            q.advance(true).unwrap().title,
            "Song b",
            "a one-item loop repeats"
        );
    }

    #[test]
    fn loop_queue_cycles_and_off_drains() {
        let mut q = queue(&["a", "b"]);
        q.loop_mode = LoopMode::Queue;
        let order: Vec<String> = (0..5)
            .map(|_| q.advance(true).unwrap().title.clone())
            .collect();
        assert_eq!(order, ["Song a", "Song b", "Song a", "Song b", "Song a"]);
        q.loop_mode = LoopMode::Off;
        assert_eq!(q.advance(true).unwrap().title, "Song b");
        assert_eq!(q.advance(true), None);
        assert!(q.current.is_none());
        assert_eq!(q.history.back().unwrap().title, "Song b");
    }

    #[test]
    fn skip_to_previous_move_remove_clear() {
        let mut q = queue(&["a", "b", "c", "d"]);
        q.advance(false);
        q.drop_before(2).unwrap();
        assert_eq!(q.advance(false).unwrap().title, "Song c");
        assert_eq!(titles(&q), ["Song d"]);
        assert!(q.drop_before(5).is_err() && q.drop_before(0).is_err());
        assert_eq!(q.previous().unwrap().title, "Song a");
        assert_eq!(titles(&q), ["Song c", "Song d"]);

        q.add(vec![test_entry("x", Some(BOB))], Position::End, 50, 500)
            .unwrap();
        q.move_entry(3, 1).unwrap();
        assert_eq!(titles(&q), ["Song x", "Song c", "Song d"]);
        assert!(q.move_entry(0, 1).is_err() && q.move_entry(1, 4).is_err());
        assert_eq!(q.remove(2).unwrap().title, "Song c");
        assert!(q.remove(0).is_err() && q.remove(9).is_err());

        assert_eq!(q.clear(ClearScope::Mine(BOB)), 1);
        assert_eq!(titles(&q), ["Song d"]);
        assert_eq!(q.clear(ClearScope::Upcoming), 1);
        assert!(q.current.is_some());
        q.add(vec![test_entry("y", None)], Position::End, 50, 500)
            .unwrap();
        assert_eq!(q.clear(ClearScope::All), 2);
        assert!(q.current.is_none());
    }

    #[test]
    fn loop_queue_skip_to_keeps_the_cycle_order() {
        let mut q = queue(&["C", "a", "b", "c", "d"]);
        q.loop_mode = LoopMode::Queue;
        q.advance(false);
        q.drop_before(3).unwrap();
        assert_eq!(q.advance(false).unwrap().title, "Song c");
        // The same cycle as C, a, b, c, d.
        assert_eq!(titles(&q), ["Song d", "Song C", "Song a", "Song b"]);
        assert_eq!(q.history.back().unwrap().title, "Song C");
    }

    #[test]
    fn loop_queue_previous_does_not_duplicate() {
        let mut q = queue(&["a", "b"]);
        q.loop_mode = LoopMode::Queue;
        q.advance(true);
        q.advance(true);
        assert_eq!(titles(&q), ["Song a"]);
        assert_eq!(q.previous().unwrap().title, "Song a");
        assert_eq!(titles(&q), ["Song b"]);
        // The current b went to the front; the cycle is a, b again.
        assert_eq!(q.advance(true).unwrap().title, "Song b");
        assert_eq!(q.advance(true).unwrap().title, "Song a");
        assert_eq!(titles(&q), ["Song b"]);
    }

    #[test]
    fn a_dropped_item_is_not_looped() {
        let mut q = queue(&["a", "b"]);
        q.loop_mode = LoopMode::Queue;
        q.advance(true);
        q.drop_current();
        assert_eq!(q.advance(false).unwrap().title, "Song b");
        assert!(q.upcoming.is_empty(), "a is not queued again");
        assert_eq!(q.history.back().unwrap().title, "Song a");
        assert_eq!(q.advance(true).unwrap().title, "Song b", "b loops alone");
    }

    #[test]
    fn shuffle_keeps_every_entry_and_history_is_bounded() {
        let ids: Vec<String> = (0..30).map(|i| format!("s{i}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let mut q = queue(&refs);
        let mut before = titles(&q);
        q.shuffle();
        let mut after = titles(&q);
        before.sort();
        after.sort();
        assert_eq!(before, after);
        for _ in 0..30 {
            q.advance(false);
        }
        assert!(q.history.len() <= HISTORY);
        assert_eq!(q.known_ids().len(), 30);
    }

    #[test]
    fn source_ref_json_is_stable() {
        let source = SourceRef::Youtube {
            video_id: "abcdefghijk".into(),
            music: true,
        };
        let json = serde_json::to_string(&source).unwrap();
        assert_eq!(
            json,
            r#"{"type":"youtube","video_id":"abcdefghijk","music":true}"#
        );
        assert_eq!(source.kind(), "ytmusic");
        assert_eq!(
            source.link().as_deref(),
            Some("https://music.youtube.com/watch?v=abcdefghijk")
        );
        let local = SourceRef::Local {
            name: "a/b.flac".into(),
        };
        assert_eq!(local.kind(), "local");
        assert_eq!(local.link(), None);
        assert_eq!(LoopMode::Off.next().next().next(), LoopMode::Off);
    }
}
