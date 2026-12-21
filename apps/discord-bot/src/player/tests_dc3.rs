//! DC3 actor flows against the scripted backend and scripted sources: queue advance, failure
//! restarts and skips, autoplay continuation, SponsorBlock, votes, idle leave and restore
//! from the database after a restart. Paused tokio time; no network.

use super::*;
use crate::db::Store;
use crate::player::queue::test_entry;
use std::collections::HashMap;

const ALICE: u64 = 100000000000000021;
const BOB: u64 = 100000000000000022;
const CAROL: u64 = 100000000000000023;

#[derive(Default)]
struct FakeSources {
    /// `(video id, fresh)` per `playable` call.
    calls: Mutex<Vec<(String, bool)>>,
    /// Scripted failures per video id, consumed in order.
    failures: Mutex<HashMap<String, VecDeque<LoadError>>>,
    related: Mutex<Vec<Entry>>,
    related_calls: Mutex<Vec<(String, bool)>>,
    segments: Mutex<Vec<Segment>>,
    /// Video ids that resolve as live streams.
    live: Mutex<HashSet<String>>,
    /// When set, `related` waits for a notification before answering.
    hold_related: Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// Whether `avoid` offers another upload, and the ids it was asked to avoid.
    can_switch: std::sync::atomic::AtomicBool,
    avoided: Mutex<Vec<String>>,
}

fn spec(id: &str) -> SourceSpec {
    SourceSpec {
        input: source::SourceInput::Url(format!("https://media.test/{id}")),
        start: Duration::ZERO,
        headers: Vec::new(),
        user_agent: None,
        input_is_opus: true,
        gain_db: None,
    }
}

fn vid(short: &str) -> String {
    format!("{short:_<11}")
}

#[async_trait]
impl Sources for FakeSources {
    async fn playable(&self, entry: &Entry, fresh: bool) -> Result<Playable, LoadError> {
        let id = entry.source.video_id().unwrap().to_owned();
        self.calls.lock().unwrap().push((id.clone(), fresh));
        if let Some(err) = self
            .failures
            .lock()
            .unwrap()
            .get_mut(&id)
            .and_then(VecDeque::pop_front)
        {
            return Err(err);
        }
        let live = self.live.lock().unwrap().contains(&id);
        Ok(Playable {
            spec: spec(&id),
            live,
            duration: (!live).then_some(Duration::from_secs(180)),
            resolved: None,
        })
    }

    async fn related(&self, video_id: &str, music: bool) -> Vec<Entry> {
        self.related_calls
            .lock()
            .unwrap()
            .push((video_id.to_owned(), music));
        let hold = self.hold_related.lock().unwrap().clone();
        if let Some(hold) = hold {
            hold.notified().await;
        }
        self.related.lock().unwrap().clone()
    }

    async fn segments(&self, _: &str, _: &[String]) -> Vec<Segment> {
        self.segments.lock().unwrap().clone()
    }

    fn avoid(&self, entry: &Entry) -> bool {
        if let Some(id) = entry.source.video_id() {
            self.avoided.lock().unwrap().push(id.to_owned());
        }
        self.can_switch.load(std::sync::atomic::Ordering::SeqCst)
    }
}

struct Harness {
    backend: Arc<FakeBackend>,
    sources: Arc<FakeSources>,
    store: Store,
    players: Players<FakeBackend>,
    announced: mpsc::UnboundedReceiver<Announcement>,
    /// Humans per voice channel, as the gateway cache would count them (unset = unknown).
    humans: Arc<Mutex<HashMap<ChannelId, usize>>>,
}

impl Harness {
    /// `idle_leave` 0 disables the idle timer (waiting on the database thread under paused
    /// time would otherwise jump the clock to it).
    async fn new(idle_leave: u64, store: Option<Store>) -> Self {
        let store = store.unwrap_or_else(Store::in_memory);
        store
            .call(move |conn| {
                crate::db::settings::ensure_guild(conn, GUILD.get())?;
                conn.execute(
                    "INSERT INTO guild_settings (guild_id, default_volume, idle_leave_seconds,
                         updated_at) VALUES (?1, 100, ?2, 0)
                     ON CONFLICT(guild_id) DO UPDATE SET idle_leave_seconds = ?2",
                    rusqlite::params![GUILD.get() as i64, idle_leave as i64],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        Self::with_store(store)
    }

    fn with_store(store: Store) -> Self {
        let backend = FakeBackend::script(&[]);
        let sources = Arc::new(FakeSources::default());
        let (tx, announced) = mpsc::unbounded_channel();
        let health = Arc::new(Health::default());
        health.set_gateway_connected(true);
        let players = Players::with_services(
            backend.clone(),
            Policy::new(Duration::from_millis(1500)),
            health,
            Services {
                sources: sources.clone(),
                store: Some(store.clone()),
                announce: Some(tx),
            },
        );
        players.set_bot_user(BOT);
        let humans: Arc<Mutex<HashMap<ChannelId, usize>>> = Arc::default();
        let counts = humans.clone();
        players.set_audience(Arc::new(move |_guild, channel| {
            counts.lock().unwrap().get(&channel).copied()
        }));
        Self {
            backend,
            sources,
            store,
            players,
            announced,
            humans,
        }
    }

    /// `count` humans are now in `channel`; a member's voice state change tells the player.
    fn set_humans(&self, channel: ChannelId, count: usize) {
        self.humans.lock().unwrap().insert(channel, count);
        self.players
            .voice_state_update(GUILD, UserId::new(ALICE), Some(channel), None);
    }

    fn plays(&self) -> Vec<SourceSpec> {
        self.backend
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Play(spec, _) => Some(spec),
                _ => None,
            })
            .collect()
    }

    fn end(&self, position: Option<Duration>) {
        self.backend.send(BackendEvent::TrackEnded {
            track: self.backend.last_track(),
            position,
        });
    }

    /// The track played to its end (180 s, the fake duration).
    fn finish(&self) {
        self.end(Some(Duration::from_secs(180)));
    }

    fn fail(&self, position: Option<Duration>) {
        self.backend.send(BackendEvent::TrackErrored {
            track: self.backend.last_track(),
            message: "HTTP error 403 Forbidden".into(),
            position,
        });
    }

    /// `playable` calls for one song.
    fn calls_for(&self, short: &str) -> Vec<(String, bool)> {
        let id = vid(short);
        let calls = self.sources.calls.lock().unwrap();
        calls.iter().filter(|(v, _)| *v == id).cloned().collect()
    }

    fn prepared(&self) -> Vec<Option<SourceSpec>> {
        self.backend.state.lock().unwrap().prepared.clone()
    }

    fn announcements(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(a) = self.announced.try_recv() {
            out.push(a.text);
        }
        out
    }
}

/// Polls the actor until `done` holds (spawned loads finish between polls).
async fn wait_for(player: &PlayerHandle, done: impl Fn(&Status) -> bool) -> Status {
    for _ in 0..200 {
        let status = player.status().await.unwrap();
        if done(&status) {
            return status;
        }
        tokio::task::yield_now().await;
    }
    panic!("condition never held: {:?}", player.status().await);
}

async fn playing(player: &PlayerHandle, title: &str) -> Status {
    wait_for(player, |s| {
        !s.loading && s.playing.as_deref() == Some(title)
    })
    .await
}

fn songs(ids: &[&str], requester: u64) -> Vec<Entry> {
    ids.iter()
        .map(|id| test_entry(id, Some(requester)))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn track_end_plays_the_next_item_and_records_history() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    let err = player
        .enqueue(songs(&["a"], ALICE), Position::End, false)
        .await
        .unwrap_err();
    assert!(err.contains("/join"), "{err}");
    player.join(VOICE).await.unwrap();
    let text = player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    assert_eq!(text, "Playing 2 songs.");
    let status = playing(&player, "Song a").await;
    assert_eq!(status.upcoming, 1);
    assert_eq!(status.duration_ms, Some(180_000));
    let queued = player
        .enqueue(songs(&["c"], BOB), Position::End, false)
        .await
        .unwrap();
    assert_eq!(queued, "Queued **Song c** at #2.");

    h.end(Some(Duration::from_secs(175)));
    playing(&player, "Song b").await;
    assert_eq!(h.plays(), [spec(&vid("a")), spec(&vid("b"))]);
    assert!(
        h.sources
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|(_, fresh)| !fresh),
        "normal starts use the URL cache"
    );
    let history: Vec<(String, bool)> = h
        .store
        .call(|conn| {
            let mut stmt = conn.prepare("SELECT title, skipped FROM history ORDER BY id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
        .unwrap();
    assert_eq!(history, [("Song a".to_owned(), false)]);
}

#[tokio::test(start_paused = true)]
async fn a_failing_stream_is_re_resolved_at_its_position_then_skipped() {
    let mut h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;

    // A 403 mid-stream: a fresh URL, restarted where songbird stopped.
    h.fail(Some(Duration::from_secs(30)));
    playing(&player, "Song a").await;
    // An early clean end (expired URL) counts as a failure too: 30 s + 60 s < 180 s.
    h.end(Some(Duration::from_secs(60)));
    playing(&player, "Song a").await;
    assert_eq!(
        h.plays(),
        [
            spec(&vid("a")),
            spec(&vid("a")).starting_at(Duration::from_secs(30)),
            spec(&vid("a")).starting_at(Duration::from_secs(90)),
        ]
    );
    // Song b, next in the queue, is resolved once while a plays; a's restarts use fresh URLs.
    assert_eq!(h.calls_for("b"), [(vid("b"), false)]);
    assert_eq!(h.calls_for("a")[1..], [(vid("a"), true), (vid("a"), true)]);

    // Third failure: skipped with a message.
    h.fail(None);
    playing(&player, "Song b").await;
    let said = h.announcements();
    assert!(
        said.iter()
            .any(|t| t.contains("Song a") && t.contains("kept failing")),
        "{said:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_keeps_failing_switches_upload_once_before_skipping() {
    let h = Harness::new(0, None).await;
    h.sources
        .can_switch
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    for _ in 0..=MAX_RETRIES {
        h.fail(None);
        playing(&player, "Song a").await;
    }
    // Retries used up: the upload is avoided and the song loads again (another upload).
    assert_eq!(*h.sources.avoided.lock().unwrap(), [vid("a")]);
    for _ in 0..MAX_RETRIES {
        h.fail(None);
        playing(&player, "Song a").await;
    }
    // The other upload fails as often: now it is skipped.
    h.fail(None);
    playing(&player, "Song b").await;
    assert_eq!(
        h.sources.avoided.lock().unwrap().len(),
        1,
        "switched only once"
    );
}

#[tokio::test(start_paused = true)]
async fn unresolvable_items_are_skipped_and_rate_limits_halt() {
    let mut h = Harness::new(0, None).await;
    h.sources.failures.lock().unwrap().extend([
        (
            vid("a"),
            VecDeque::from([LoadError::Failed("video unavailable".into())]),
        ),
        (vid("b"), VecDeque::from([LoadError::RateLimited])),
    ]);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b", "c"], ALICE), Position::End, false)
        .await
        .unwrap();
    // a fails to resolve and is skipped; b is rate-limited: nothing plays, b stays current.
    let status = wait_for(&player, |s| !s.loading && s.upcoming == 1).await;
    assert_eq!(status.playing, None);
    assert!(h.plays().is_empty());
    let said = h.announcements();
    assert!(said[0].contains("Song a") && said[0].contains("video unavailable"));
    assert!(said[1].contains("rate-limiting"), "{said:?}");
    assert_eq!(
        player.queue_page(0).await.unwrap().now.unwrap().title,
        "Song b"
    );
    // /resume tries again with a fresh URL.
    assert_eq!(player.op(Op::Resume).await.unwrap(), "Resumed.");
    playing(&player, "Song b").await;
    assert_eq!(h.calls_for("b").last(), Some(&(vid("b"), true)));
}

/// 2026-12-18: YouTube refused every stream and the player skipped through 65 songs in five
/// minutes. After MAX_FAILED_IN_ROW items in a row it stops and keeps the queue.
#[tokio::test(start_paused = true)]
async fn the_player_stops_after_several_songs_in_a_row_cannot_play() {
    let mut h = Harness::new(0, None).await;
    let refused = || VecDeque::from([LoadError::Failed("no playable version was found".into())]);
    h.sources.failures.lock().unwrap().extend([
        (vid("a"), refused()),
        (vid("b"), refused()),
        (vid("c"), refused()),
    ]);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(
            songs(&["a", "b", "c", "d", "e"], ALICE),
            Position::End,
            false,
        )
        .await
        .unwrap();
    let status = wait_for(&player, |s| !s.loading && s.upcoming == 1).await;
    assert_eq!(status.playing, None);
    assert!(h.plays().is_empty());
    assert_eq!(
        player.queue_page(0).await.unwrap().now.unwrap().title,
        "Song d"
    );
    let said = h.announcements();
    assert!(
        said.last().unwrap().contains("Playback stopped"),
        "{said:?}"
    );
    // d was never asked for: nothing more is fetched until a user resumes.
    assert!(
        !h.sources
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(id, _)| *id == vid("d")),
        "d not loaded"
    );
    assert_eq!(player.op(Op::Resume).await.unwrap(), "Resumed.");
    playing(&player, "Song d").await;
}

#[tokio::test(start_paused = true)]
async fn a_song_that_plays_resets_the_failures_in_a_row() {
    let mut h = Harness::new(0, None).await;
    let refused = || VecDeque::from([LoadError::Failed("video unavailable".into())]);
    h.sources.failures.lock().unwrap().extend([
        (vid("a"), refused()),
        (vid("b"), refused()),
        (vid("d"), refused()),
    ]);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(
            songs(&["a", "b", "c", "d", "e"], ALICE),
            Position::End,
            false,
        )
        .await
        .unwrap();
    playing(&player, "Song c").await;
    h.finish();
    // d fails once more (third failure overall, but not in a row): e plays.
    playing(&player, "Song e").await;
    assert!(
        !h.announcements()
            .iter()
            .any(|t| t.contains("Playback stopped")),
        "not stopped"
    );
}

#[tokio::test(start_paused = true)]
async fn autoplay_continues_with_new_radio_songs() {
    let h = Harness::new(0, None).await;
    *h.sources.related.lock().unwrap() = vec![
        test_entry("a", None),
        test_entry("r1", None),
        test_entry("r1", None),
        test_entry("r2", None),
    ];
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    h.finish();
    let status = playing(&player, "Song r1").await;
    assert_eq!(
        status.upcoming, 1,
        "a (already played) and the duplicate are dropped"
    );
    assert_eq!(
        h.sources.related_calls.lock().unwrap().clone(),
        [(vid("a"), true)],
        "YouTube Music radio for a song"
    );
    let view = player.queue_page(0).await.unwrap();
    assert_eq!(view.now.as_ref().unwrap().added_via, AddedVia::Autoplay);
    assert_eq!(view.now.unwrap().requester, None);

    // Off: the queue just ends.
    assert_eq!(
        player.op(Op::Autoplay(Some(false))).await.unwrap(),
        "Autoplay off."
    );
    player.op(Op::Skip { to: None }).await.unwrap();
    playing(&player, "Song r2").await;
    h.finish();
    let status = wait_for(&player, |s| s.playing.is_none()).await;
    assert!(!status.autoplay);
    assert_eq!(h.sources.related_calls.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn loop_track_repeats_and_position_now_skips() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    assert_eq!(
        player.op(Op::Loop(Some(LoopMode::Track))).await.unwrap(),
        "Looping this song."
    );
    h.finish();
    playing(&player, "Song a").await;
    assert_eq!(
        h.plays(),
        [spec(&vid("a")), spec(&vid("a"))],
        "from the start"
    );
    assert!(
        h.sources
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|(_, fresh)| !fresh),
        "a loop is not a failure"
    );
    let text = player
        .enqueue(songs(&["n"], BOB), Position::Now, false)
        .await
        .unwrap();
    assert_eq!(text, "Playing **Song n**.");
    playing(&player, "Song n").await;
    assert!(
        h.backend
            .calls()
            .contains(&Call::Control(TrackControl::Stop))
    );
    let view = player.queue_page(0).await.unwrap();
    assert_eq!(view.entries[0].1.title, "Song b");
    assert_eq!(view.loop_mode, LoopMode::Track);
}

#[tokio::test(start_paused = true)]
async fn seek_restarts_at_the_target_and_refuses_past_the_end() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    tokio::time::advance(Duration::from_secs(20)).await;
    assert_eq!(
        player.op(Op::Seek(SeekTarget::Relative(30))).await.unwrap(),
        "Seeking to 0:50."
    );
    playing(&player, "Song a").await;
    assert_eq!(
        h.plays().last(),
        Some(&spec(&vid("a")).starting_at(Duration::from_secs(50)))
    );
    assert!(
        player
            .op(Op::Seek(SeekTarget::Absolute(Duration::from_secs(200))))
            .await
            .is_err()
    );
    // A paused song stays paused after a seek.
    player.op(Op::Pause).await.unwrap();
    player
        .op(Op::Seek(SeekTarget::Absolute(Duration::from_secs(10))))
        .await
        .unwrap();
    let status = playing(&player, "Song a").await;
    assert!(status.paused);
    assert_eq!(
        h.backend.calls().last(),
        Some(&Call::Control(TrackControl::Pause))
    );
    // The replaced track's late end does not advance the queue.
    h.backend.send(BackendEvent::TrackEnded {
        track: TrackId(1),
        position: None,
    });
    assert_eq!(
        player.status().await.unwrap().playing.as_deref(),
        Some("Song a")
    );
}

#[tokio::test(start_paused = true)]
async fn sponsorblock_segments_are_skipped() {
    let h = Harness::new(0, None).await;
    *h.sources.segments.lock().unwrap() = vec![Segment {
        start: 10.0,
        end: 25.0,
        category: "music_offtopic".into(),
    }];
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    tokio::time::sleep(Duration::from_millis(11_500)).await;
    playing(&player, "Song a").await;
    assert_eq!(
        h.plays().last(),
        Some(&spec(&vid("a")).starting_at(Duration::from_secs(25)))
    );
    assert_eq!(h.plays().len(), 2, "skipped once");
}

#[tokio::test(start_paused = true)]
async fn vote_skip_needs_the_threshold_but_djs_and_requesters_skip() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b", "c"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    let listeners: HashSet<u64> = [ALICE, BOB, CAROL].into();
    let (decision, text) = player.vote(BOB, false, listeners.clone()).await.unwrap();
    assert_eq!(decision, SkipDecision::Counted { have: 1, need: 2 });
    assert_eq!(text, "Vote counted: 1/2.");
    assert_eq!(player.status().await.unwrap().votes, 1);
    let (decision, _) = player.vote(CAROL, false, listeners.clone()).await.unwrap();
    assert_eq!(decision, SkipDecision::Skip);
    playing(&player, "Song b").await;
    assert_eq!(
        player.status().await.unwrap().votes,
        0,
        "votes reset per song"
    );
    // Alice requested b: her /skip is immediate.
    let (decision, _) = player.vote(ALICE, false, listeners).await.unwrap();
    assert_eq!(decision, SkipDecision::Skip);
    playing(&player, "Song c").await;
}

#[tokio::test(start_paused = true)]
async fn queue_ops_go_through_the_actor() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b", "c", "d"], ALICE), Position::End, false)
        .await
        .unwrap();
    player
        .enqueue(songs(&["e"], BOB), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    let remove = |index, user, is_dj| Op::Remove { index, user, is_dj };
    assert!(player.op(remove(1, BOB, false)).await.is_err(), "not Bob's");
    assert_eq!(
        player.op(remove(4, BOB, false)).await.unwrap(),
        "Removed **Song e**."
    );
    player.op(Op::Move { from: 3, to: 1 }).await.unwrap();
    let view = player.queue_page(0).await.unwrap();
    let titles: Vec<&str> = view.entries.iter().map(|(_, e)| e.title.as_str()).collect();
    assert_eq!(titles, ["Song d", "Song b", "Song c"]);
    player.op(Op::Skip { to: Some(2) }).await.unwrap();
    playing(&player, "Song b").await;
    assert_eq!(
        player.op(Op::Previous).await.unwrap(),
        "Back to **Song a**."
    );
    playing(&player, "Song a").await;
    assert_eq!(
        player.op(Op::Clear(ClearScope::Upcoming)).await.unwrap(),
        "Removed 2 songs."
    );
    assert_eq!(
        player.op(Op::Stop { leave: false }).await.unwrap(),
        "Stopped and cleared the queue."
    );
    assert!(player.status().await.unwrap().playing.is_none());
    assert!(player.op(Op::Stop { leave: false }).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn idle_players_leave_after_the_guild_timeout() {
    let mut h = Harness::new(120, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    h.backend.clear_calls();
    tokio::time::sleep(Duration::from_secs(119)).await;
    assert!(h.backend.calls().is_empty());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Idle);
    assert_eq!(h.backend.calls(), [Call::Leave]);
    assert_eq!(
        h.announcements(),
        ["Left the voice channel after 2 min without music."]
    );
}

#[tokio::test(start_paused = true)]
async fn a_restart_restores_the_queue_and_position() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    player.op(Op::Loop(Some(LoopMode::Queue))).await.unwrap();
    // Several periodic snapshots; the last one is at ~83 s.
    tokio::time::sleep(Duration::from_secs(83)).await;
    player.op(Op::Volume(70)).await.unwrap(); // also persists
    // Stop the actor before waiting on the database thread: under paused time its 1 s tick
    // would otherwise jump the clock forward while we wait.
    let store = h.store.clone();
    drop(player);
    drop(h.players);
    let resumable = store
        .call(|conn| crate::db::queue::resumable(conn))
        .await
        .unwrap();
    assert_eq!(resumable, [(GUILD.get(), VOICE.get())]);

    // "Restart": a new process with the same database.
    let h2 = Harness::with_store(store);
    let player = h2.players.get(GUILD);
    let text = player.restore(VOICE).await.unwrap();
    assert_eq!(text, "Resumed **Song a** at 1:23.");
    let status = playing(&player, "Song a").await;
    assert_eq!(status.volume_percent, 70);
    assert_eq!(status.loop_mode, LoopMode::Queue);
    assert_eq!(status.upcoming, 1);
    assert_eq!(h2.backend.calls()[0], Call::Join(VOICE));
    let Some(Call::Play(spec_at, gain)) = h2.backend.calls().get(1).cloned() else {
        panic!("{:?}", h2.backend.calls());
    };
    assert!(
        spec_at.start >= Duration::from_secs(83) && spec_at.start < Duration::from_secs(84),
        "{:?}",
        spec_at.start
    );
    assert!((gain - 0.7).abs() < 1e-6);
    assert_eq!(
        h2.calls_for("a"),
        [(vid("a"), true)],
        "a restart never trusts a cached URL"
    );
}

#[tokio::test(start_paused = true)]
async fn loop_queue_never_requeues_an_item_that_cannot_play() {
    let mut h = Harness::new(0, None).await;
    h.sources.failures.lock().unwrap().insert(
        vid("a"),
        VecDeque::from([LoadError::Failed("video unavailable".into())]),
    );
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player.op(Op::Loop(Some(LoopMode::Queue))).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    let status = playing(&player, "Song b").await;
    assert_eq!(status.upcoming, 0, "a is not queued again");
    // b loops alone; a is never resolved again.
    h.finish();
    playing(&player, "Song b").await;
    let calls = h.sources.calls.lock().unwrap().clone();
    assert_eq!(calls.iter().filter(|(id, _)| *id == vid("a")).count(), 1);
    assert_eq!(h.announcements().len(), 1, "one skip message");

    // A stream that keeps failing is dropped the same way.
    player
        .enqueue(songs(&["c"], ALICE), Position::Next, false)
        .await
        .unwrap();
    player.op(Op::Skip { to: None }).await.unwrap();
    playing(&player, "Song c").await;
    for _ in 0..=MAX_RETRIES {
        h.fail(None);
        tokio::task::yield_now().await;
        wait_for(&player, |s| !s.loading).await;
    }
    playing(&player, "Song b").await;
    let view = player.queue_page(0).await.unwrap();
    let titles: Vec<&str> = view.entries.iter().map(|(_, e)| e.title.as_str()).collect();
    assert!(!titles.contains(&"Song c"), "{titles:?}");
}

#[tokio::test(start_paused = true)]
async fn live_streams_restart_at_the_live_edge() {
    let h = Harness::new(0, None).await;
    h.sources.live.lock().unwrap().insert(vid("l"));
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["l"], ALICE), Position::End, false)
        .await
        .unwrap();
    let status = playing(&player, "Song l").await;
    assert!(status.live);
    tokio::time::sleep(Duration::from_secs(1800)).await;
    h.end(Some(Duration::from_secs(1800)));
    playing(&player, "Song l").await;
    assert_eq!(
        h.plays(),
        [spec(&vid("l")), spec(&vid("l"))],
        "never -ss into a live playlist"
    );
    // Saved for a restart at the live edge too.
    player.op(Op::Volume(80)).await.unwrap();
    let store = h.store.clone();
    drop(player);
    drop(h.players);
    let saved = store
        .call(|conn| crate::db::queue::load(conn, GUILD.get()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.position_ms, 0);
}

#[tokio::test(start_paused = true)]
async fn an_autoplay_lookup_after_leaving_is_dropped() {
    let mut h = Harness::new(0, None).await;
    let hold = Arc::new(tokio::sync::Notify::new());
    *h.sources.hold_related.lock().unwrap() = Some(hold.clone());
    *h.sources.related.lock().unwrap() = vec![test_entry("r1", None)];
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    h.finish();
    wait_for(&player, |s| s.playing.is_none()).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(h.sources.related_calls.lock().unwrap().len(), 1);
    player.leave().await.unwrap();
    hold.notify_one();
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Idle);
    assert_eq!(status.upcoming, 0);
    assert_eq!(
        h.sources.calls.lock().unwrap().len(),
        1,
        "r1 never resolved"
    );
    assert!(h.announcements().is_empty());
}

#[tokio::test(start_paused = true)]
async fn restore_never_replaces_an_active_queue() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    let err = player.restore(VOICE).await.unwrap_err();
    assert!(err.contains("Already playing"), "{err}");
    let status = playing(&player, "Song a").await;
    assert_eq!(status.upcoming, 1);
    assert_eq!(h.plays().len(), 1, "the song was not restarted");
}

/// Starts song a in VOICE with one listener, and lets it play for 10 s.
async fn listening(h: &Harness) -> PlayerHandle {
    h.humans.lock().unwrap().insert(VOICE, 1);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    h.backend.clear_calls();
    player
}

#[tokio::test(start_paused = true)]
async fn an_empty_channel_pauses_leaves_and_resumes_when_someone_joins() {
    let mut h = Harness::new(0, None).await;
    let player = listening(&h).await;

    h.set_humans(VOICE, 0);
    wait_for(&player, |s| s.paused).await;
    assert_eq!(h.backend.calls(), [Call::Control(TrackControl::Pause)]);

    tokio::time::sleep(ALONE_GRACE + Duration::from_secs(1)).await;
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Idle);
    assert_eq!(
        h.backend.calls(),
        [Call::Control(TrackControl::Pause), Call::Leave]
    );
    assert_eq!(
        h.announcements(),
        ["Everyone left, so I paused and left the voice channel. I'll be back when someone joins."]
    );
    assert_eq!(status.upcoming, 1, "the queue is kept");

    // Someone in another channel does not bring the bot back.
    h.set_humans(OTHER, 1);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Idle);

    h.backend.clear_calls();
    h.set_humans(VOICE, 1);
    let status = playing(&player, "Song a").await;
    assert!(!status.paused);
    assert_eq!(status.phase, Phase::Ready);
    let calls = h.backend.calls();
    assert_eq!(calls[0], Call::Join(VOICE));
    let Some(Call::Play(spec_at, _)) = calls.get(1).cloned() else {
        panic!("{calls:?}");
    };
    assert!(
        spec_at.start >= Duration::from_secs(10) && spec_at.start < Duration::from_secs(11),
        "continues where it paused: {:?}",
        spec_at.start
    );
}

#[tokio::test(start_paused = true)]
async fn a_listener_back_within_the_grace_resumes_without_a_rejoin() {
    let h = Harness::new(0, None).await;
    let player = listening(&h).await;
    h.set_humans(VOICE, 0);
    wait_for(&player, |s| s.paused).await;
    tokio::time::sleep(ALONE_GRACE / 2).await;
    h.set_humans(VOICE, 1);
    wait_for(&player, |s| !s.paused).await;
    tokio::time::sleep(ALONE_GRACE * 2).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Ready);
    assert_eq!(
        h.backend.calls(),
        [
            Call::Control(TrackControl::Pause),
            Call::Control(TrackControl::Resume)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_song_a_listener_paused_stays_paused_after_the_rejoin() {
    let h = Harness::new(0, None).await;
    let player = listening(&h).await;
    player.op(Op::Pause).await.unwrap();
    h.set_humans(VOICE, 0);
    tokio::time::sleep(ALONE_GRACE + Duration::from_secs(1)).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Idle);
    h.set_humans(VOICE, 1);
    let status = wait_for(&player, |s| {
        s.phase == Phase::Ready && !s.loading && s.playing.is_some()
    })
    .await;
    assert!(status.paused);
}

#[tokio::test(start_paused = true)]
async fn an_empty_channel_with_nothing_queued_is_left_for_good() {
    let mut h = Harness::new(0, None).await;
    h.humans.lock().unwrap().insert(VOICE, 1);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    h.set_humans(VOICE, 0);
    tokio::time::sleep(ALONE_GRACE + Duration::from_secs(1)).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Idle);
    assert!(h.announcements().is_empty());
    h.backend.clear_calls();
    h.set_humans(VOICE, 1);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(h.backend.calls().is_empty(), "nothing to come back for");
}

#[tokio::test(start_paused = true)]
async fn a_24_7_guild_pauses_in_an_empty_channel_but_stays() {
    let h = Harness::new(0, None).await;
    h.store
        .call(|conn| {
            conn.execute(
                "UPDATE guild_settings SET stay_24_7 = 1 WHERE guild_id = ?1",
                rusqlite::params![GUILD.get() as i64],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let player = listening(&h).await;
    h.set_humans(VOICE, 0);
    wait_for(&player, |s| s.paused).await;
    tokio::time::sleep(ALONE_GRACE * 4).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Ready);
    h.set_humans(VOICE, 1);
    wait_for(&player, |s| !s.paused).await;
    assert!(!h.backend.calls().contains(&Call::Leave));
}

#[tokio::test(start_paused = true)]
async fn a_join_command_while_away_forgets_the_old_channel() {
    let h = Harness::new(0, None).await;
    let player = listening(&h).await;
    h.set_humans(VOICE, 0);
    tokio::time::sleep(ALONE_GRACE + Duration::from_secs(1)).await;
    h.humans.lock().unwrap().insert(OTHER, 1);
    player.join(OTHER).await.unwrap();
    h.backend.clear_calls();
    h.set_humans(VOICE, 1);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!h.backend.calls().contains(&Call::Join(VOICE)));
    assert_eq!(player.status().await.unwrap().channel, Some(OTHER));
}

/// Owner request 2026-12-21: no loading between songs. The next song resolves while the
/// current one plays, its ffmpeg starts in the last 20 s, and the end starts it without a
/// second resolve.
#[tokio::test(start_paused = true)]
async fn the_next_song_is_resolved_early_and_warmed_before_the_end() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    wait_for(&player, |_| !h.calls_for("b").is_empty()).await;
    assert!(h.prepared().is_empty(), "not warmed long before the end");

    // 165 s into the 180 s song: inside the last 20 s.
    tokio::time::sleep(Duration::from_secs(165)).await;
    wait_for(&player, |_| !h.prepared().is_empty()).await;
    assert_eq!(h.prepared(), [Some(spec(&vid("b")))]);

    h.finish();
    playing(&player, "Song b").await;
    assert_eq!(h.plays(), [spec(&vid("a")), spec(&vid("b"))]);
    assert_eq!(
        h.calls_for("b"),
        [(vid("b"), false)],
        "resolved once, ahead"
    );
}

/// A queue change that puts another song next prefetches that one, and a warmed-up song that
/// is no longer next is discarded.
#[tokio::test(start_paused = true)]
async fn a_queue_change_retargets_the_prefetch() {
    let h = Harness::new(0, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a", "b"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    tokio::time::sleep(Duration::from_secs(165)).await;
    wait_for(&player, |_| !h.prepared().is_empty()).await;

    player
        .enqueue(songs(&["c"], BOB), Position::Next, false)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    wait_for(&player, |_| h.prepared().len() >= 3).await;
    assert_eq!(
        h.prepared(),
        [Some(spec(&vid("b"))), None, Some(spec(&vid("c")))]
    );
    h.finish();
    playing(&player, "Song c").await;
    assert_eq!(h.calls_for("c"), [(vid("c"), false)]);
}

/// Settings saved on the dashboard used to reach a running player only after a restart.
#[tokio::test(start_paused = true)]
async fn saved_settings_reach_the_running_player() {
    let h = Harness::new(120, None).await;
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    h.backend.clear_calls();
    let settings = GuildSettings {
        idle_leave_seconds: 600,
        autoplay: false,
        default_volume: 20,
        ..GuildSettings::default()
    };
    player.apply_settings(settings.clone()).await.unwrap();
    let status = player.status().await.unwrap();
    assert!(!status.autoplay);
    assert_eq!(status.volume_percent, 100, "the current volume stays");
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert!(
        h.backend.calls().is_empty(),
        "the old 2 min timeout is gone"
    );
    // 24/7 cancels the timer altogether.
    player
        .apply_settings(GuildSettings {
            stay_24_7: true,
            ..settings.clone()
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert!(h.backend.calls().is_empty(), "24/7 stays");
    player.apply_settings(settings).await.unwrap();
    tokio::time::sleep(Duration::from_secs(601)).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Idle);
    assert_eq!(h.backend.calls(), [Call::Leave]);
}

#[tokio::test(start_paused = true)]
async fn switching_24_7_changes_what_an_empty_channel_does() {
    let h = Harness::new(0, None).await;
    h.set_humans(VOICE, 1);
    let player = h.players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .enqueue(songs(&["a"], ALICE), Position::End, false)
        .await
        .unwrap();
    playing(&player, "Song a").await;
    h.set_humans(VOICE, 0);
    wait_for(&player, |s| s.paused).await;
    let stay = GuildSettings {
        stay_24_7: true,
        idle_leave_seconds: 0,
        ..GuildSettings::default()
    };
    player.apply_settings(stay.clone()).await.unwrap();
    tokio::time::sleep(ALONE_GRACE * 3).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Ready);
    player
        .apply_settings(GuildSettings {
            stay_24_7: false,
            ..stay
        })
        .await
        .unwrap();
    tokio::time::sleep(ALONE_GRACE * 2).await;
    assert_eq!(player.status().await.unwrap().phase, Phase::Idle);
}
