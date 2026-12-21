//! Guild player actor tests against a scripted fake backend (no network, paused tokio time).

use super::backend::JoinFailure;
use super::watchdog::DiagEvent;
use super::*;
use async_trait::async_trait;
use std::time::Duration;

const GUILD: GuildId = GuildId::new(100000000000000001);
const VOICE: ChannelId = ChannelId::new(100000000000000011);
const OTHER: ChannelId = ChannelId::new(100000000000000012);
const MEMBER: UserId = UserId::new(100000000000000021);
const BOT: UserId = UserId::new(100000000000000009);

#[derive(Clone, Copy, Debug)]
enum JoinOutcome {
    Ok,
    Fail(Cause),
    /// Never completes; the actor's 10 s timeout fires.
    Hang,
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Join(ChannelId),
    Leave,
    Play(SourceSpec, f32),
    Control(TrackControl),
}

#[derive(Default)]
struct FakeState {
    outcomes: VecDeque<JoinOutcome>,
    calls: Vec<Call>,
    events: Option<EventTx>,
    session: u64,
    track: u64,
    /// What songbird's `Call::current_channel` would say.
    connected: Option<ChannelId>,
    /// `prepare` requests, kept apart from `calls` so the existing call lists stay exact.
    prepared: Vec<Option<SourceSpec>>,
}

#[derive(Default)]
struct FakeBackend {
    state: Mutex<FakeState>,
}

impl FakeBackend {
    fn script(outcomes: &[JoinOutcome]) -> Arc<Self> {
        let fake = Self::default();
        fake.state.lock().unwrap().outcomes = outcomes.iter().copied().collect();
        Arc::new(fake)
    }

    fn calls(&self) -> Vec<Call> {
        self.state.lock().unwrap().calls.clone()
    }

    fn clear_calls(&self) {
        self.state.lock().unwrap().calls.clear();
    }

    fn send(&self, event: BackendEvent) {
        let state = self.state.lock().unwrap();
        state.events.as_ref().unwrap().send(event).unwrap();
    }

    fn session(&self) -> SessionId {
        SessionId(self.state.lock().unwrap().session)
    }

    fn last_track(&self) -> TrackId {
        TrackId(self.state.lock().unwrap().track)
    }

    /// Discord removed the bot: songbird has applied the gateway's null voice state.
    fn kick(&self) {
        self.state.lock().unwrap().connected = None;
    }

    /// A moderator moved the bot and songbird followed.
    fn move_to(&self, channel: ChannelId) {
        self.state.lock().unwrap().connected = Some(channel);
    }

    fn disconnect(&self, cause: Cause) {
        self.send(BackendEvent::Driver {
            session: self.session(),
            event: DriverEvent::Disconnected(cause),
        });
    }
}

#[async_trait]
impl AudioBackend for FakeBackend {
    async fn join(
        &self,
        _guild: GuildId,
        channel: ChannelId,
        events: EventTx,
    ) -> Result<SessionId, JoinFailure> {
        let outcome = {
            let mut s = self.state.lock().unwrap();
            s.calls.push(Call::Join(channel));
            s.events = Some(events);
            s.session += 1;
            s.outcomes.pop_front().unwrap_or(JoinOutcome::Ok)
        };
        match outcome {
            JoinOutcome::Ok => {
                self.state.lock().unwrap().connected = Some(channel);
                Ok(self.session())
            }
            JoinOutcome::Fail(cause) => Err(JoinFailure {
                cause,
                detail: "scripted".into(),
            }),
            JoinOutcome::Hang => std::future::pending().await,
        }
    }

    async fn leave(&self, _guild: GuildId) -> anyhow::Result<()> {
        let mut s = self.state.lock().unwrap();
        s.calls.push(Call::Leave);
        s.connected = None;
        Ok(())
    }

    async fn play(
        &self,
        _guild: GuildId,
        source: SourceSpec,
        volume: f32,
    ) -> anyhow::Result<TrackId> {
        let mut s = self.state.lock().unwrap();
        s.calls.push(Call::Play(source, volume));
        s.track += 1;
        Ok(TrackId(s.track))
    }

    async fn control(&self, _guild: GuildId, control: TrackControl) -> anyhow::Result<()> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(Call::Control(control));
        Ok(())
    }

    async fn prepare(&self, _guild: GuildId, source: Option<SourceSpec>) {
        self.state.lock().unwrap().prepared.push(source);
    }

    async fn connected_channel(&self, _guild: GuildId) -> Option<ChannelId> {
        self.state.lock().unwrap().connected
    }
}

fn players(backend: &Arc<FakeBackend>) -> (Players<FakeBackend>, Arc<Health>) {
    let health = Arc::new(Health::default());
    health.set_gateway_connected(true);
    let players = Players::new(
        backend.clone(),
        Policy::new(Duration::from_millis(1500)),
        health.clone(),
    );
    players.set_bot_user(BOT);
    (players, health)
}

fn file(name: &str) -> SourceSpec {
    SourceSpec::file(format!("/library/global/{name}"))
}

#[tokio::test(start_paused = true)]
async fn join_connects_then_settles() {
    let backend = FakeBackend::script(&[JoinOutcome::Ok]);
    let (players, health) = players(&backend);
    let player = players.get(GUILD);
    let report = player.join(VOICE).await.unwrap();
    assert_eq!(report.rejoins, 0);
    assert_eq!(report.connect_ms, 1500, "settle delay before audio");
    assert_eq!(backend.calls(), [Call::Join(VOICE)]);
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(status.channel, Some(VOICE));
    assert!(health.voice_ok());
    // Joining the same channel again is instant and does not reconnect.
    assert_eq!(player.join(VOICE).await.unwrap().connect_ms, 0);
    assert_eq!(backend.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn timeout_and_4017_are_retried_with_leave_and_delay() {
    let backend = FakeBackend::script(&[
        JoinOutcome::Hang,
        JoinOutcome::Fail(Cause::DaveRequired),
        JoinOutcome::Ok,
    ]);
    let (players, health) = players(&backend);
    let player = players.get(GUILD);
    let report = player.join(VOICE).await.unwrap();
    assert_eq!(report.rejoins, 2);
    // 10 s timeout + 1 s + 1 s rejoin delays + 1.5 s settle.
    assert_eq!(report.connect_ms, 13_500);
    assert_eq!(
        backend.calls(),
        [
            Call::Join(VOICE),
            Call::Leave,
            Call::Join(VOICE),
            Call::Leave,
            Call::Join(VOICE)
        ]
    );
    assert!(health.voice_ok(), "recovered");
    let diag = player.take_diagnostics().await.unwrap();
    let failures: Vec<&DiagEvent> = diag
        .iter()
        .map(|d| &d.event)
        .filter(|e| matches!(e, DiagEvent::ConnectFailed { .. }))
        .collect();
    assert_eq!(
        failures,
        [
            &DiagEvent::ConnectFailed {
                attempt: 1,
                cause: Cause::ConnectTimeout
            },
            &DiagEvent::ConnectFailed {
                attempt: 2,
                cause: Cause::DaveRequired
            }
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn three_failures_report_an_error_and_degrade_health() {
    let fail = JoinOutcome::Fail(Cause::DaveRequired);
    let backend = FakeBackend::script(&[fail, fail, fail]);
    let (players, health) = players(&backend);
    let player = players.get(GUILD);
    let err = player.join(VOICE).await.unwrap_err();
    assert!(err.contains("3 tries") && err.contains("4017"), "{err}");
    assert_eq!(backend.calls().last(), Some(&Call::Leave));
    assert!(!health.voice_ok());
    assert!(player.play_file("/x.mp3".into()).await.is_err());
    // Leaving clears the degraded state; a fresh join works.
    player.leave().await.unwrap();
    assert!(health.voice_ok());
    player.join(VOICE).await.unwrap();
    assert!(health.voice_ok());
}

#[tokio::test(start_paused = true)]
async fn playback_commands_map_to_backend_controls() {
    let backend = FakeBackend::script(&[]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    let err = player
        .play_file("/library/global/a.flac".into())
        .await
        .unwrap_err();
    assert!(err.contains("/join"), "{err}");
    assert!(player.pause().await.is_err());
    assert!(player.stop().await.is_err());

    player.join(VOICE).await.unwrap();
    player.volume(150).await.unwrap();
    assert!(player.volume(201).await.is_err());
    backend.clear_calls();
    player
        .play_file("/library/global/a.flac".into())
        .await
        .unwrap();
    player.pause().await.unwrap();
    assert_eq!(player.pause().await.unwrap_err(), "Already paused.");
    assert!(player.status().await.unwrap().paused);
    player.resume().await.unwrap();
    player.volume(50).await.unwrap();
    let status = player.status().await.unwrap();
    assert_eq!(status.playing.as_deref(), Some("a.flac"), "file name only");
    assert_eq!(status.volume_percent, 50);
    player.stop().await.unwrap();
    assert_eq!(player.status().await.unwrap().playing, None);
    assert_eq!(
        backend.calls(),
        [
            Call::Play(file("a.flac"), 1.5),
            Call::Control(TrackControl::Pause),
            Call::Control(TrackControl::Resume),
            Call::Control(TrackControl::Volume(0.5)),
            Call::Control(TrackControl::Stop),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn track_end_clears_only_the_current_track() {
    let backend = FakeBackend::script(&[]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .play_file("/library/global/a.flac".into())
        .await
        .unwrap();
    let first = backend.last_track();
    player
        .play_file("/library/global/b.flac".into())
        .await
        .unwrap();
    // The replaced track's end arrives late and must not clear b.
    backend.send(BackendEvent::TrackEnded {
        track: first,
        position: None,
    });
    assert_eq!(
        player.status().await.unwrap().playing.as_deref(),
        Some("b.flac")
    );
    // DC3: a failed track restarts where songbird says it stopped (twice; each restart's
    // position counts from its own start offset), then it is skipped.
    for retry in 1..=MAX_RETRIES {
        backend.clear_calls();
        backend.send(BackendEvent::TrackErrored {
            track: backend.last_track(),
            message: "decode".into(),
            position: Some(Duration::from_secs(7)),
        });
        assert_eq!(
            player.status().await.unwrap().playing.as_deref(),
            Some("b.flac"),
            "retry {retry}"
        );
        assert_eq!(
            backend.calls(),
            [Call::Play(
                file("b.flac").starting_at(Duration::from_secs(7 * u64::from(retry))),
                1.0
            )]
        );
    }
    backend.send(BackendEvent::TrackErrored {
        track: backend.last_track(),
        message: "decode".into(),
        position: None,
    });
    assert_eq!(player.status().await.unwrap().playing, None);
}

#[tokio::test(start_paused = true)]
async fn runtime_disconnect_rejoins_and_resumes_at_position() {
    let backend = FakeBackend::script(&[]);
    let (players, health) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player
        .play_file("/library/global/a.flac".into())
        .await
        .unwrap();
    // 40 s played, 10 s paused, 2 s played: the replay starts at 42 s.
    tokio::time::advance(Duration::from_secs(40)).await;
    player.pause().await.unwrap();
    tokio::time::advance(Duration::from_secs(10)).await;
    player.resume().await.unwrap();
    tokio::time::advance(Duration::from_secs(2)).await;
    backend.clear_calls();

    // A stale session's disconnect is ignored.
    backend.send(BackendEvent::Driver {
        session: SessionId(999),
        event: DriverEvent::Disconnected(Cause::DaveRequired),
    });
    player.status().await.unwrap();
    assert!(backend.calls().is_empty());

    backend.send(BackendEvent::Driver {
        session: backend.session(),
        event: DriverEvent::Disconnected(Cause::DaveRequired),
    });
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(status.playing.as_deref(), Some("a.flac"));
    assert_eq!(
        backend.calls(),
        [
            Call::Leave,
            Call::Join(VOICE),
            Call::Play(file("a.flac").starting_at(Duration::from_secs(42)), 1.0),
        ]
    );
    assert!(health.voice_ok());

    // A requested disconnect (our own leave) does not rejoin.
    backend.clear_calls();
    backend.send(BackendEvent::Driver {
        session: backend.session(),
        event: DriverEvent::Disconnected(Cause::Requested),
    });
    player.status().await.unwrap();
    assert!(backend.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn membership_changes_are_recorded_and_a_kick_leaves() {
    let backend = FakeBackend::script(&[]);
    let (players, _) = players(&backend);
    // No player yet: updates are dropped, nothing is spawned.
    players.voice_state_update(GUILD, MEMBER, None, Some(VOICE));
    assert!(players.existing(GUILD).is_none());

    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    player.take_diagnostics().await.unwrap();
    players.voice_state_update(GUILD, MEMBER, None, Some(VOICE));
    players.voice_state_update(GUILD, MEMBER, Some(VOICE), Some(OTHER));
    players.voice_state_update(GUILD, MEMBER, Some(OTHER), None);
    let events: Vec<DiagEvent> = player
        .take_diagnostics()
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.event)
        .collect();
    assert_eq!(events, [DiagEvent::MemberJoined, DiagEvent::MemberLeft]);

    backend.clear_calls();
    backend.kick();
    players.voice_state_update(GUILD, BOT, Some(VOICE), None);
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Idle);
    assert_eq!(backend.calls(), [Call::Leave]);
    let diag = player.take_diagnostics().await.unwrap();
    assert!(diag.iter().any(|d| d.event
        == DiagEvent::Removed {
            cause: Cause::Removed
        }));
}

#[tokio::test(start_paused = true)]
async fn the_echo_of_a_watchdog_leave_does_not_undo_the_rejoin() {
    let backend = FakeBackend::script(&[]);
    let (players, health) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    backend.clear_calls();
    // The drop is handled first; Discord's echo of the watchdog's own leave queues up while
    // the actor rejoins and is only read once it is ready again.
    backend.disconnect(Cause::DaveRequired);
    players.voice_state_update(GUILD, BOT, Some(VOICE), None);
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(status.channel, Some(VOICE));
    assert_eq!(backend.calls(), [Call::Leave, Call::Join(VOICE)]);
    assert!(health.voice_ok());
}

#[tokio::test(start_paused = true)]
async fn a_late_echo_after_a_retried_join_keeps_the_bot_in_voice() {
    let backend = FakeBackend::script(&[JoinOutcome::Fail(Cause::Io), JoinOutcome::Ok]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    let joining = tokio::spawn({
        let player = player.clone();
        async move { player.join(VOICE).await }
    });
    // While the actor is in its 1 s backoff, the failed attempt's leave is echoed.
    tokio::time::sleep(Duration::from_millis(500)).await;
    players.voice_state_update(GUILD, BOT, Some(VOICE), None);
    assert_eq!(joining.await.unwrap().unwrap().rejoins, 1);
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(backend.calls().last(), Some(&Call::Join(VOICE)));
}

#[tokio::test(start_paused = true)]
async fn close_4014_after_a_kick_goes_idle_without_rejoining() {
    for code in [4014, 4022] {
        let backend = FakeBackend::script(&[]);
        let (players, health) = players(&backend);
        let player = players.get(GUILD);
        player.join(VOICE).await.unwrap();
        player
            .play_file("/library/global/a.flac".into())
            .await
            .unwrap();
        backend.clear_calls();
        // The voice websocket closes before the gateway's voice state arrives.
        backend.disconnect(Cause::WsClosed(Some(code)));
        tokio::time::sleep(Duration::from_millis(300)).await;
        backend.kick();
        let status = player.status().await.unwrap();
        assert_eq!(status.phase, Phase::Idle, "{code}");
        assert_eq!(status.playing, None);
        assert_eq!(backend.calls(), [Call::Leave], "{code}: no rejoin");
        assert!(health.voice_ok());
    }
}

#[tokio::test(start_paused = true)]
async fn close_4014_while_still_in_voice_rejoins_after_the_grace() {
    let backend = FakeBackend::script(&[]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    backend.clear_calls();
    let before = Instant::now();
    backend.disconnect(Cause::WsClosed(Some(4014)));
    let status = player.status().await.unwrap();
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(backend.calls(), [Call::Leave, Call::Join(VOICE)]);
    // 2 s grace + 1 s backoff + 1.5 s settle.
    assert!(before.elapsed() >= Duration::from_millis(4500));
}

#[tokio::test(start_paused = true)]
async fn a_moderator_move_is_followed_and_stale_moves_are_ignored() {
    let backend = FakeBackend::script(&[]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    // A stale echo (the connection is still in VOICE) changes nothing.
    players.voice_state_update(GUILD, BOT, Some(VOICE), Some(OTHER));
    assert_eq!(player.status().await.unwrap().channel, Some(VOICE));

    backend.move_to(OTHER);
    players.voice_state_update(GUILD, BOT, Some(VOICE), Some(OTHER));
    let status = player.status().await.unwrap();
    assert_eq!(status.channel, Some(OTHER));
    assert_eq!(status.phase, Phase::Ready);
    assert_eq!(player.snapshot().unwrap().channel, Some(OTHER));
    // Members are now counted in the new channel.
    player.take_diagnostics().await.unwrap();
    players.voice_state_update(GUILD, MEMBER, None, Some(OTHER));
    let diag = player.take_diagnostics().await.unwrap();
    assert_eq!(diag.last().unwrap().event, DiagEvent::MemberJoined);
    assert_eq!(backend.calls(), [Call::Join(VOICE)], "no reconnect");
}

#[tokio::test(start_paused = true)]
async fn status_snapshot_answers_while_a_join_is_running() {
    let backend = FakeBackend::script(&[JoinOutcome::Hang]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    let joining = tokio::spawn({
        let player = player.clone();
        async move { player.join(VOICE).await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let snapshot = player.snapshot().unwrap();
    assert_eq!(snapshot.phase, Phase::Connecting { attempt: 1 });
    assert_eq!(snapshot.channel, Some(VOICE));
    joining.await.unwrap().unwrap();
    assert_eq!(player.snapshot().unwrap().phase, Phase::Ready);
}

#[tokio::test(start_paused = true)]
async fn giving_up_forgets_the_channel() {
    let fail = JoinOutcome::Fail(Cause::DaveRequired);
    let backend = FakeBackend::script(&[fail, fail, fail]);
    let (players, _) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap_err();
    let status = player.status().await.unwrap();
    assert!(matches!(status.phase, Phase::Failed { .. }));
    assert_eq!(status.channel, None);
    assert_eq!(player.snapshot().unwrap().channel, None);
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_keeps_dropping_gives_up() {
    let backend = FakeBackend::script(&[]);
    let (players, health) = players(&backend);
    let player = players.get(GUILD);
    player.join(VOICE).await.unwrap();
    for _ in 0..3 {
        backend.disconnect(Cause::DaveRequired);
        assert_eq!(player.status().await.unwrap().phase, Phase::Ready);
    }
    backend.disconnect(Cause::DaveRequired);
    let status = player.status().await.unwrap();
    assert!(matches!(status.phase, Phase::Failed { .. }), "{status:?}");
    assert!(!health.voice_ok());
}

#[tokio::test(start_paused = true)]
async fn players_are_per_guild() {
    let backend = FakeBackend::script(&[]);
    let (players, _) = players(&backend);
    let a = players.get(GUILD);
    let b = players.get(GuildId::new(100000000000000002));
    a.join(VOICE).await.unwrap();
    assert_eq!(b.status().await.unwrap().phase, Phase::Idle);
    assert_eq!(players.map().len(), 2);
}

#[path = "tests_dc3.rs"]
mod dc3;
