//! Guild players: one tokio task per guild owns that guild's voice connection, watchdog and
//! current track, and takes commands over an mpsc channel (plan §1). DC2 plays local files
//! only; the queue, resolver and now-playing message arrive in DC3.

pub mod backend;
pub mod source;
pub mod watchdog;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use poise::serenity_prelude::{ChannelId, GuildId, UserId};
use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use self::backend::{
    AudioBackend, BackendEvent, DriverEvent, EventTx, SessionId, TrackControl, TrackId,
};
use self::source::SourceSpec;
use self::watchdog::{Action, Cause, DiagEntry, Input, Phase, Policy, Watchdog};
use crate::state::Health;

/// Highest `/volume` level, in percent (plan §3).
pub const MAX_VOLUME: u16 = 200;
const COMMAND_QUEUE: usize = 32;
/// How often the actor re-reads the connection while deciding whether a 4014/4022 close meant
/// the bot was removed.
const REMOVAL_POLL: Duration = Duration::from_millis(100);

/// A user-facing refusal or failure. The text is safe to show in Discord.
pub type Reply<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct JoinReport {
    /// From the join request until audio may start (connect, retries and settle).
    pub connect_ms: u64,
    /// Joins beyond the first that this request needed.
    pub rejoins: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    pub phase: Phase,
    #[serde(skip)]
    pub channel: Option<ChannelId>,
    /// File name of the current track (never the full path).
    pub playing: Option<String>,
    pub paused: bool,
    pub volume_percent: u16,
}

enum Command {
    Join {
        channel: ChannelId,
        reply: oneshot::Sender<Reply<JoinReport>>,
    },
    Leave {
        reply: oneshot::Sender<()>,
    },
    PlayFile {
        path: PathBuf,
        reply: oneshot::Sender<Reply<()>>,
    },
    Control {
        control: Control,
        reply: oneshot::Sender<Reply<()>>,
    },
    Status {
        reply: oneshot::Sender<Status>,
    },
    TakeDiagnostics {
        reply: oneshot::Sender<Vec<DiagEntry>>,
    },
}

/// Gateway voice state changes. They go through their own unbounded channel so a busy actor
/// (a join can take ~35 s) never drops a kick, and they are handled before queued commands.
#[derive(Clone, Copy, Debug)]
enum Notice {
    /// A member's voice state changed in this guild.
    MemberVoice {
        old: Option<ChannelId>,
        new: Option<ChannelId>,
    },
    /// The bot's own voice state now has no channel. Possibly the echo of the bot's own leave,
    /// so the actor checks the live connection before acting on it.
    BotLeft,
    /// The bot's own voice state moved to another channel (a moderator move, or the echo of
    /// the bot's own join).
    BotMoved(ChannelId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    Stop,
    Pause,
    Resume,
    Volume(u16),
}

/// Sends commands to one guild's player task.
#[derive(Clone)]
pub struct PlayerHandle {
    tx: mpsc::Sender<Command>,
    notices: mpsc::UnboundedSender<Notice>,
    status: watch::Receiver<Status>,
}

const GONE: &str = "The player stopped; try again.";

impl PlayerHandle {
    async fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> Command) -> Result<T, String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(make(reply))
            .await
            .map_err(|_| GONE.to_owned())?;
        rx.await.map_err(|_| GONE.to_owned())
    }

    pub async fn join(&self, channel: ChannelId) -> Reply<JoinReport> {
        self.ask(|reply| Command::Join { channel, reply }).await?
    }

    pub async fn leave(&self) -> Reply<()> {
        self.ask(|reply| Command::Leave { reply }).await
    }

    pub async fn play_file(&self, path: PathBuf) -> Reply<()> {
        self.ask(|reply| Command::PlayFile { path, reply }).await?
    }

    async fn control(&self, control: Control) -> Reply<()> {
        self.ask(|reply| Command::Control { control, reply })
            .await?
    }

    pub async fn stop(&self) -> Reply<()> {
        self.control(Control::Stop).await
    }

    pub async fn pause(&self) -> Reply<()> {
        self.control(Control::Pause).await
    }

    pub async fn resume(&self) -> Reply<()> {
        self.control(Control::Resume).await
    }

    pub async fn volume(&self, percent: u16) -> Reply<()> {
        self.control(Control::Volume(percent)).await
    }

    /// Status after every command queued before this one (waits behind a running join).
    pub async fn status(&self) -> Reply<Status> {
        self.ask(|reply| Command::Status { reply }).await
    }

    /// The latest status the actor published, without waiting for it. Permission checks use
    /// this so they answer within Discord's 3 s deadline while a join or recovery runs.
    pub fn snapshot(&self) -> Option<Status> {
        (!self.tx.is_closed()).then(|| self.status.borrow().clone())
    }

    pub async fn take_diagnostics(&self) -> Reply<Vec<DiagEntry>> {
        self.ask(|reply| Command::TakeDiagnostics { reply }).await
    }

    fn notify(&self, notice: Notice) {
        // Unbounded: gateway voice events are rare and must never be dropped (a kick).
        let _ = self.notices.send(notice);
    }
}

/// All guild players, created on first use.
pub struct Players<B: AudioBackend> {
    backend: Arc<B>,
    policy: Policy,
    health: Arc<Health>,
    players: Mutex<HashMap<GuildId, PlayerHandle>>,
    bot_user: OnceLock<UserId>,
}

impl<B: AudioBackend> Players<B> {
    pub fn new(backend: Arc<B>, policy: Policy, health: Arc<Health>) -> Self {
        Self {
            backend,
            policy,
            health,
            players: Mutex::new(HashMap::new()),
            bot_user: OnceLock::new(),
        }
    }

    pub fn set_bot_user(&self, user: UserId) {
        let _ = self.bot_user.set(user);
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<GuildId, PlayerHandle>> {
        self.players.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The guild's player, spawning its task if needed. Must run inside a tokio runtime.
    pub fn get(&self, guild: GuildId) -> PlayerHandle {
        let mut map = self.map();
        if let Some(handle) = map.get(&guild).filter(|h| !h.tx.is_closed()) {
            return handle.clone();
        }
        let (tx, rx) = mpsc::channel(COMMAND_QUEUE);
        let (notices, notices_rx) = mpsc::unbounded_channel();
        let actor = Actor::new(
            guild,
            self.backend.clone(),
            self.policy,
            self.health.clone(),
        );
        let status = actor.status_tx.subscribe();
        tokio::spawn(actor.run(rx, notices_rx));
        let handle = PlayerHandle {
            tx,
            notices,
            status,
        };
        map.insert(guild, handle.clone());
        handle
    }

    /// The guild's player if one exists (never spawns).
    pub fn existing(&self, guild: GuildId) -> Option<PlayerHandle> {
        self.map().get(&guild).cloned()
    }

    /// Forwards a gateway voice state update to the guild's player, if it has one.
    pub fn voice_state_update(
        &self,
        guild: GuildId,
        user: UserId,
        old: Option<ChannelId>,
        new: Option<ChannelId>,
    ) {
        let Some(player) = self.existing(guild) else {
            return;
        };
        if self.bot_user.get() == Some(&user) {
            match new {
                None => player.notify(Notice::BotLeft),
                Some(channel) if old != new => player.notify(Notice::BotMoved(channel)),
                Some(_) => {}
            }
        } else if old != new {
            player.notify(Notice::MemberVoice { old, new });
        }
    }
}

struct Current {
    track: TrackId,
    /// The spec this track started from; `spec.start` is its offset in the file.
    spec: SourceSpec,
    /// Playback position is kept here, not asked from the mixer: songbird parks a mixer whose
    /// connection dropped, and a parked mixer never answers a track's info request.
    started: Instant,
    paused_since: Option<Instant>,
    paused_total: Duration,
}

impl Current {
    fn new(track: TrackId, spec: SourceSpec) -> Self {
        Self {
            track,
            spec,
            started: Instant::now(),
            paused_since: None,
            paused_total: Duration::ZERO,
        }
    }

    fn paused(&self) -> bool {
        self.paused_since.is_some()
    }

    fn set_paused(&mut self, pause: bool) {
        let now = Instant::now();
        match (pause, self.paused_since) {
            (true, None) => self.paused_since = Some(now),
            (false, Some(since)) => {
                self.paused_total += now.saturating_duration_since(since);
                self.paused_since = None;
            }
            _ => {}
        }
    }

    /// Estimated position in the file: start offset plus time played, pauses excluded. It runs
    /// ahead of the audio by ffmpeg's start-up time (well under a second).
    fn position(&self) -> Duration {
        let now = Instant::now();
        let paused = self.paused_total
            + self
                .paused_since
                .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        self.spec.start
            + now
                .saturating_duration_since(self.started)
                .saturating_sub(paused)
    }
}

struct Actor<B: AudioBackend> {
    guild: GuildId,
    backend: Arc<B>,
    watchdog: Watchdog,
    health: Arc<Health>,
    degraded: bool,
    events_tx: EventTx,
    events_rx: mpsc::UnboundedReceiver<BackendEvent>,
    session: Option<SessionId>,
    current: Option<Current>,
    volume: u16,
    epoch: Instant,
    status_tx: watch::Sender<Status>,
}

impl<B: AudioBackend> Actor<B> {
    fn new(guild: GuildId, backend: Arc<B>, policy: Policy, health: Arc<Health>) -> Self {
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let watchdog = Watchdog::new(policy);
        let (status_tx, _) = watch::channel(Status {
            phase: watchdog.phase(),
            channel: None,
            playing: None,
            paused: false,
            volume_percent: 100,
        });
        Self {
            guild,
            backend,
            watchdog,
            health,
            degraded: false,
            events_tx,
            events_rx,
            session: None,
            current: None,
            volume: 100,
            epoch: Instant::now(),
            status_tx,
        }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn gain(&self) -> f32 {
        f32::from(self.volume) / 100.0
    }

    async fn run(
        mut self,
        mut commands: mpsc::Receiver<Command>,
        mut notices: mpsc::UnboundedReceiver<Notice>,
    ) {
        loop {
            tokio::select! {
                // Backend events and gateway notices first, so a command sent after them sees
                // their effect.
                biased;
                Some(event) = self.events_rx.recv() => self.on_backend(event).await,
                Some(notice) = notices.recv() => self.on_notice(notice).await,
                command = commands.recv() => match command {
                    Some(command) => self.on_command(command).await,
                    None => break,
                },
            }
            self.publish();
        }
        if self.watchdog.phase() != Phase::Idle {
            let _ = self.backend.leave(self.guild).await;
        }
        self.set_degraded(false);
    }

    fn set_degraded(&mut self, degraded: bool) {
        if degraded != self.degraded {
            self.degraded = degraded;
            self.health.set_voice_guild_degraded(degraded);
        }
    }

    /// Publishes health and the status snapshot (also between a join's steps).
    fn publish(&mut self) {
        self.set_degraded(self.watchdog.degraded());
        self.status_tx.send_replace(self.status());
    }

    /// Runs the watchdog's actions until it settles. `Some(Ok)` = ready, `Some(Err)` = gave up,
    /// `None` = nothing to wait for (idle, or an ignored input).
    async fn drive(&mut self, input: Input) -> Option<Result<(), (u32, Cause)>> {
        let mut actions: VecDeque<Action> = self.watchdog.on(input, self.now_ms()).into();
        let mut outcome = None;
        while let Some(action) = actions.pop_front() {
            self.publish();
            match action {
                Action::Join {
                    channel,
                    attempt,
                    timeout,
                } => {
                    let join = self
                        .backend
                        .join(self.guild, channel, self.events_tx.clone());
                    let next = match tokio::time::timeout(timeout, join).await {
                        Ok(Ok(session)) => {
                            self.session = Some(session);
                            Input::Connected
                        }
                        Ok(Err(failure)) => {
                            tracing::warn!(guild = %self.guild, attempt, "voice join failed: {failure}");
                            Input::ConnectFailed(failure.cause)
                        }
                        Err(_) => {
                            tracing::warn!(guild = %self.guild, attempt, "voice join timed out");
                            Input::ConnectFailed(Cause::ConnectTimeout)
                        }
                    };
                    actions.extend(self.watchdog.on(next, self.now_ms()));
                }
                Action::Leave => {
                    self.session = None;
                    if let Err(err) = self.backend.leave(self.guild).await {
                        tracing::warn!(guild = %self.guild, "voice leave failed: {err:#}");
                    }
                }
                Action::Wait(duration) => {
                    tokio::time::sleep(duration).await;
                    actions.extend(self.watchdog.on(Input::WaitElapsed, self.now_ms()));
                }
                Action::Ready => outcome = Some(Ok(())),
                Action::Failed { attempts, cause } => {
                    tracing::error!(guild = %self.guild, attempts, "voice gave up: {}", cause.describe());
                    outcome = Some(Err((attempts, cause)));
                }
            }
        }
        self.publish();
        outcome
    }

    async fn on_command(&mut self, command: Command) {
        match command {
            Command::Join { channel, reply } => {
                let _ = reply.send(self.join(channel).await);
            }
            Command::Leave { reply } => {
                self.current = None;
                self.drive(Input::Leave).await;
                let _ = reply.send(());
            }
            Command::PlayFile { path, reply } => {
                let _ = reply.send(self.play(SourceSpec::file(path)).await);
            }
            Command::Control { control, reply } => {
                let _ = reply.send(self.control(control).await);
            }
            Command::Status { reply } => {
                let _ = reply.send(self.status());
            }
            Command::TakeDiagnostics { reply } => {
                let _ = reply.send(self.watchdog.take_diagnostics());
            }
        }
    }

    fn connected(&self) -> bool {
        matches!(self.watchdog.phase(), Phase::Ready | Phase::Settling { .. })
    }

    async fn on_notice(&mut self, notice: Notice) {
        match notice {
            Notice::MemberVoice { old, new } => {
                let mine = self.watchdog.channel();
                if mine.is_some() && new == mine {
                    self.watchdog
                        .on(Input::Membership { joined: true }, self.now_ms());
                } else if mine.is_some() && old == mine {
                    self.watchdog
                        .on(Input::Membership { joined: false }, self.now_ms());
                }
            }
            // The notice may be the echo of the watchdog's own leave, handled only after the
            // rejoin finished. songbird applies the gateway's voice state before the event
            // reaches us, so the live connection tells a real removal from a stale echo.
            Notice::BotLeft => {
                if self.connected() && self.backend.connected_channel(self.guild).await.is_none() {
                    tracing::info!(guild = %self.guild, "removed from voice; leaving");
                    self.current = None;
                    self.drive(Input::Removed(Cause::Removed)).await;
                }
            }
            Notice::BotMoved(channel) => {
                if self.connected()
                    && self.backend.connected_channel(self.guild).await == Some(channel)
                {
                    self.watchdog.on(Input::Moved(channel), self.now_ms());
                }
            }
        }
    }

    async fn join(&mut self, channel: ChannelId) -> Reply<JoinReport> {
        if self.watchdog.phase() == Phase::Ready && self.watchdog.channel() == Some(channel) {
            return Ok(JoinReport {
                connect_ms: 0,
                rejoins: 0,
            });
        }
        let started = Instant::now();
        match self.drive(Input::Join(channel)).await {
            Some(Ok(())) => Ok(JoinReport {
                connect_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                rejoins: self.watchdog.rejoins(),
            }),
            Some(Err((attempts, cause))) => {
                self.current = None;
                Err(format!(
                    "Could not join voice after {attempts} tries: {}.",
                    cause.describe()
                ))
            }
            None => Err("Could not join voice.".into()),
        }
    }

    async fn play(&mut self, spec: SourceSpec) -> Reply<()> {
        if self.watchdog.phase() != Phase::Ready {
            return Err("I'm not in a voice channel yet; use /join first.".into());
        }
        match self
            .backend
            .play(self.guild, spec.clone(), self.gain())
            .await
        {
            Ok(track) => {
                self.current = Some(Current::new(track, spec));
                Ok(())
            }
            Err(err) => {
                tracing::error!(guild = %self.guild, "play failed: {err:#}");
                Err("Playback could not start.".into())
            }
        }
    }

    async fn control(&mut self, control: Control) -> Reply<()> {
        let backend_control = match control {
            Control::Volume(percent) if percent > MAX_VOLUME => {
                return Err(format!("Volume goes from 0 to {MAX_VOLUME}."));
            }
            Control::Volume(percent) => {
                self.volume = percent;
                if self.current.is_none() {
                    return Ok(());
                }
                TrackControl::Volume(self.gain())
            }
            Control::Stop => {
                if self.current.take().is_none() {
                    return Err("Nothing is playing.".into());
                }
                TrackControl::Stop
            }
            Control::Pause | Control::Resume => {
                let pause = control == Control::Pause;
                let Some(current) = self.current.as_mut() else {
                    return Err("Nothing is playing.".into());
                };
                if current.paused() == pause {
                    return Err(if pause {
                        "Already paused."
                    } else {
                        "Not paused."
                    }
                    .into());
                }
                current.set_paused(pause);
                if pause {
                    TrackControl::Pause
                } else {
                    TrackControl::Resume
                }
            }
        };
        self.backend
            .control(self.guild, backend_control)
            .await
            .map_err(|err| {
                tracing::warn!(guild = %self.guild, "track control failed: {err:#}");
                "That did not work; is anything playing?".to_owned()
            })
    }

    fn status(&self) -> Status {
        Status {
            phase: self.watchdog.phase(),
            channel: self.watchdog.channel(),
            playing: self.current.as_ref().map(|c| match &c.spec.input {
                source::SourceInput::File(path) => path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                source::SourceInput::Url(url) => source::redact_url(url),
            }),
            paused: self.current.as_ref().is_some_and(Current::paused),
            volume_percent: self.volume,
        }
    }

    async fn on_backend(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::TrackEnded { track } => {
                if self.current.as_ref().is_some_and(|c| c.track == track) {
                    self.current = None;
                }
            }
            BackendEvent::TrackErrored { track, message } => {
                if self.current.as_ref().is_some_and(|c| c.track == track) {
                    tracing::warn!(guild = %self.guild, "track failed: {message}");
                    self.current = None;
                }
            }
            BackendEvent::Driver { session, event } if Some(session) == self.session => match event
            {
                DriverEvent::Connected => {}
                DriverEvent::Reconnected => {
                    self.watchdog.on(Input::Reconnected, self.now_ms());
                }
                DriverEvent::Disconnected(cause) => self.recover(cause).await,
            },
            // A previous session's late event.
            BackendEvent::Driver { .. } => {}
        }
    }

    /// After a 4014/4022 close, waits up to the policy's grace for the gateway's voice state:
    /// true when Discord removed the bot (kicked, channel deleted), false to rejoin.
    async fn removed_from_voice(&mut self, cause: Cause) -> bool {
        if !cause.may_mean_removed() {
            return false;
        }
        let deadline = Instant::now() + self.watchdog.policy().removal_grace;
        loop {
            match self.backend.connected_channel(self.guild).await {
                None => return true,
                Some(channel) if Instant::now() >= deadline => {
                    // Still in voice: the gateway session dropped, or a moderator moved us.
                    self.watchdog.on(Input::Moved(channel), self.now_ms());
                    return false;
                }
                Some(_) => tokio::time::sleep(REMOVAL_POLL).await,
            }
        }
    }

    /// The driver dropped: rejoin per the watchdog and restart the track where it was.
    async fn recover(&mut self, cause: Cause) {
        // Never ask the mixer here: it is parked and would not answer.
        let resume_at = self.current.as_ref().map(Current::position);
        tracing::warn!(guild = %self.guild, "voice dropped: {}", cause.describe());
        if self.connected() && self.removed_from_voice(cause).await {
            tracing::info!(guild = %self.guild, "removed from voice; leaving");
            self.current = None;
            self.drive(Input::Removed(cause)).await;
            return;
        }
        match self.drive(Input::Disconnected(cause)).await {
            Some(Ok(())) => {
                if let (Some(current), Some(at)) = (self.current.take(), resume_at) {
                    let paused = current.paused();
                    if self.play(current.spec.starting_at(at)).await.is_ok() && paused {
                        let _ = self.control(Control::Pause).await;
                    }
                }
            }
            Some(Err(_)) => self.current = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
