//! Guild players: one tokio task per guild owns that guild's voice connection, watchdog,
//! queue and current track, and takes commands over an mpsc channel (plan §1).
//!
//! DC3 adds the persistent queue, stream resolution off the actor (results come back as
//! internal events, so `/skip` works while a URL resolves), re-resolve-and-restart on track
//! failure, seek, autoplay, SponsorBlock skipping, the idle-leave timer and restore after a
//! restart. When everyone leaves its channel the player pauses, leaves after
//! [`ALONE_GRACE`] and rejoins to continue when someone comes back. Every user-facing
//! outcome is a short text the command layer shows as is.

pub mod backend;
pub mod links;
pub mod queue;
pub mod resolve;
pub mod source;
pub mod sources;
pub mod timeparse;
pub mod votes;
pub mod watchdog;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use poise::serenity_prelude::{ChannelId, GuildId, UserId};
use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use vidcue_providers::sponsorblock::{self, Segment};

use self::actor::Actor;
use self::backend::{
    AudioBackend, BackendEvent, DriverEvent, EventTx, SessionId, TrackControl, TrackId,
};
use self::queue::{AddedVia, ClearScope, Entry, GuildQueue, LoopMode, Position, SourceRef};
use self::source::SourceSpec;
use self::sources::{LoadError, NoSources, Playable, Sources};
use self::timeparse::SeekTarget;
use self::votes::SkipDecision;
use self::watchdog::{Cause, DiagEntry, Phase, Policy};
use crate::db::Store;
use crate::db::queue::Snapshot;
use crate::db::settings::GuildSettings;
use crate::state::Health;

/// Highest `/volume` level, in percent (plan §3).
pub const MAX_VOLUME: u16 = 200;
const COMMAND_QUEUE: usize = 32;
/// How often the actor re-reads the connection while deciding whether a 4014/4022 close meant
/// the bot was removed.
const REMOVAL_POLL: Duration = Duration::from_millis(100);
/// Restarts of one item after a stream failure before it is skipped.
pub const MAX_RETRIES: u32 = 2;
/// Items in a row that could not play (load failed, or skipped after the retries) before the
/// player stops and keeps the rest of the queue: when YouTube refuses every stream, skipping
/// would burn through the whole queue in minutes.
pub const MAX_FAILED_IN_ROW: u32 = 3;
/// A track that played this far produced audio: it resets the failed-in-a-row count.
const PLAYED_ENOUGH: Duration = Duration::from_secs(5);
/// A track that stops more than this before its known end failed (expired URL, 403).
const PREMATURE_SLACK: Duration = Duration::from_secs(10);
/// Autoplay adds this many radio songs at a time.
const AUTOPLAY_BATCH: usize = 5;
const PERSIST_EVERY: Duration = Duration::from_secs(10);
pub const QUEUE_PAGE: usize = 10;
const NOTHING: &str = "Nothing is playing.";
const NOT_IN_VOICE: &str = "I'm not in a voice channel yet; use /join first.";
/// How long the bot waits in an emptied channel (paused) before it leaves. A listener whose
/// connection blips comes back within this without a rejoin.
pub const ALONE_GRACE: Duration = Duration::from_secs(30);

/// Counts the humans (bots excluded) in a guild's voice channel, from the gateway cache.
/// `None` when the guild is not cached; the players then never act on an empty channel.
pub type Audience = Arc<dyn Fn(GuildId, ChannelId) -> Option<usize> + Send + Sync>;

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
    /// Title of the current item while it plays or loads (a file name for local files).
    pub playing: Option<String>,
    pub paused: bool,
    pub volume_percent: u16,
    /// The current item while it plays or loads.
    #[serde(skip)]
    pub now: Option<Entry>,
    pub loading: bool,
    pub live: bool,
    /// Position at `position_at`; advances with the clock unless paused.
    pub position_ms: u64,
    #[serde(skip)]
    pub position_at: Option<Instant>,
    pub duration_ms: Option<u64>,
    pub loop_mode: LoopMode,
    pub autoplay: bool,
    pub upcoming: usize,
    /// Skip votes for the current item, and the need computed at the last vote.
    pub votes: usize,
    pub votes_needed: usize,
}

impl Status {
    /// The position now, extrapolated from the last publish.
    pub fn position(&self) -> Duration {
        let base = Duration::from_millis(self.position_ms);
        match self.position_at {
            Some(at) if !self.paused => base + at.elapsed(),
            _ => base,
        }
    }
}

/// One page of `/queue`.
#[derive(Clone, Debug, PartialEq)]
pub struct QueueView {
    pub now: Option<Entry>,
    /// `(1-based index, entry)`.
    pub entries: Vec<(usize, Entry)>,
    pub total: usize,
    pub page: usize,
    pub pages: usize,
    pub total_duration: Duration,
    pub loop_mode: LoopMode,
}

/// A message for the guild's now-playing channel (a skipped item, an idle leave).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub guild: GuildId,
    pub text: String,
}

/// Queue and playback operations that answer with a confirmation text.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Stop {
        leave: bool,
    },
    Pause,
    Resume,
    Volume(u16),
    /// A forced skip (DJ, requester); `to` drops the upcoming items before it.
    Skip {
        to: Option<usize>,
    },
    Previous,
    Replay,
    Seek(SeekTarget),
    /// `None` cycles off → track → queue.
    Loop(Option<LoopMode>),
    Shuffle,
    /// `None` toggles.
    Autoplay(Option<bool>),
    Remove {
        index: usize,
        user: u64,
        is_dj: bool,
    },
    Move {
        from: usize,
        to: usize,
    },
    Clear(ClearScope),
}

enum Command {
    Join {
        channel: ChannelId,
        reply: oneshot::Sender<Reply<JoinReport>>,
    },
    Leave {
        reply: oneshot::Sender<()>,
    },
    /// DC2's direct file play (the soak tool): replaces the current item, no resolution.
    PlayFile {
        path: PathBuf,
        reply: oneshot::Sender<Reply<()>>,
    },
    Enqueue {
        entries: Vec<Entry>,
        position: Position,
        shuffle: bool,
        reply: oneshot::Sender<Reply<String>>,
    },
    Op {
        op: Op,
        reply: oneshot::Sender<Reply<String>>,
    },
    Vote {
        user: u64,
        is_dj: bool,
        listeners: HashSet<u64>,
        reply: oneshot::Sender<Reply<(SkipDecision, String)>>,
    },
    QueuePage {
        page: usize,
        page_size: usize,
        reply: oneshot::Sender<QueueView>,
    },
    Restore {
        channel: ChannelId,
        reply: oneshot::Sender<Reply<String>>,
    },
    Status {
        reply: oneshot::Sender<Status>,
    },
    /// Writes the queue and position now (the process is stopping).
    Save {
        reply: oneshot::Sender<()>,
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

/// Results of work the actor spawned. Stale generations are dropped.
enum Internal {
    Loaded {
        generation: u64,
        start: Duration,
        result: Result<Playable, LoadError>,
    },
    Related {
        generation: u64,
        entries: Vec<Entry>,
    },
    Segments {
        generation: u64,
        segments: Vec<Segment>,
    },
    /// The next item, resolved while the current one plays.
    Prefetched {
        generation: u64,
        result: Result<Playable, LoadError>,
    },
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

    pub async fn enqueue(
        &self,
        entries: Vec<Entry>,
        position: Position,
        shuffle: bool,
    ) -> Reply<String> {
        self.ask(|reply| Command::Enqueue {
            entries,
            position,
            shuffle,
            reply,
        })
        .await?
    }

    pub async fn op(&self, op: Op) -> Reply<String> {
        self.ask(|reply| Command::Op { op, reply }).await?
    }

    #[cfg(test)]
    pub async fn stop(&self) -> Reply<()> {
        self.op(Op::Stop { leave: false }).await.map(drop)
    }

    #[cfg(test)]
    pub async fn pause(&self) -> Reply<()> {
        self.op(Op::Pause).await.map(drop)
    }

    #[cfg(test)]
    pub async fn resume(&self) -> Reply<()> {
        self.op(Op::Resume).await.map(drop)
    }

    #[cfg(test)]
    pub async fn volume(&self, percent: u16) -> Reply<()> {
        self.op(Op::Volume(percent)).await.map(drop)
    }

    /// `/skip` or `/voteskip`: DJs and the requester skip at once, others vote.
    pub async fn vote(
        &self,
        user: u64,
        is_dj: bool,
        listeners: HashSet<u64>,
    ) -> Reply<(SkipDecision, String)> {
        self.ask(|reply| Command::Vote {
            user,
            is_dj,
            listeners,
            reply,
        })
        .await?
    }

    pub async fn queue_page(&self, page: usize) -> Reply<QueueView> {
        self.queue_page_with_size(page, QUEUE_PAGE).await
    }

    pub(crate) async fn queue_page_with_size(
        &self,
        page: usize,
        page_size: usize,
    ) -> Reply<QueueView> {
        self.ask(|reply| Command::QueuePage {
            page,
            page_size,
            reply,
        })
        .await
    }

    /// Rejoins `channel` and resumes the saved queue at the saved position.
    pub async fn restore(&self, channel: ChannelId) -> Reply<String> {
        self.ask(|reply| Command::Restore { channel, reply })
            .await?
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

    /// A receiver for status changes (the now-playing message follows it).
    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.status.clone()
    }

    pub async fn take_diagnostics(&self) -> Reply<Vec<DiagEntry>> {
        self.ask(|reply| Command::TakeDiagnostics { reply }).await
    }

    fn notify(&self, notice: Notice) {
        // Unbounded: gateway voice events are rare and must never be dropped (a kick).
        let _ = self.notices.send(notice);
    }
}

/// What the players need besides the audio backend.
#[derive(Clone)]
pub struct Services {
    pub sources: Arc<dyn Sources>,
    /// Queue persistence and guild settings. `None` keeps everything in memory.
    pub store: Option<Store>,
    pub announce: Option<mpsc::UnboundedSender<Announcement>>,
}

impl Default for Services {
    fn default() -> Self {
        Self {
            sources: Arc::new(NoSources),
            store: None,
            announce: None,
        }
    }
}

/// All guild players, created on first use.
pub struct Players<B: AudioBackend> {
    backend: Arc<B>,
    policy: Policy,
    health: Arc<Health>,
    services: Services,
    players: Mutex<HashMap<GuildId, PlayerHandle>>,
    bot_user: OnceLock<UserId>,
    audience: Arc<OnceLock<Audience>>,
}

impl<B: AudioBackend> Players<B> {
    #[cfg(test)]
    pub fn new(backend: Arc<B>, policy: Policy, health: Arc<Health>) -> Self {
        Self::with_services(backend, policy, health, Services::default())
    }

    pub fn with_services(
        backend: Arc<B>,
        policy: Policy,
        health: Arc<Health>,
        services: Services,
    ) -> Self {
        Self {
            backend,
            policy,
            health,
            services,
            players: Mutex::new(HashMap::new()),
            bot_user: OnceLock::new(),
            audience: Arc::default(),
        }
    }

    pub fn set_bot_user(&self, user: UserId) {
        let _ = self.bot_user.set(user);
    }

    /// Lets the players see who is in their channel: they pause and leave when it empties,
    /// and come back when someone joins it again. Set once, when the gateway is ready.
    pub fn set_audience(&self, audience: Audience) {
        let _ = self.audience.set(audience);
    }

    pub fn bot_user(&self) -> Option<UserId> {
        self.bot_user.get().copied()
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
            self.services.clone(),
            self.audience.clone(),
        );
        let status = actor.subscribe();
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

    /// Saves every player's queue and position and waits until the database has them, so a
    /// restart resumes where the music stopped instead of up to [`PERSIST_EVERY`] earlier.
    pub async fn save_all(&self) {
        let players: Vec<PlayerHandle> = self.map().values().cloned().collect();
        for player in players {
            let _ = player.ask(|reply| Command::Save { reply }).await;
        }
        if let Some(store) = &self.services.store {
            // Jobs run in order: when this one answers, everything before it is written.
            let _ = store.call(|_| Ok(())).await;
        }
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

/// Untrusted text (a YouTube title or artist, lyrics) made inert for Discord Markdown: every
/// character that starts formatting, a masked link `[text](url)`, a heading, list or quote
/// is backslash-escaped (Discord drops the backslash when it renders), and line breaks and
/// other control characters become spaces.
pub fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if c.is_control() {
            out.push(' ');
            continue;
        }
        if matches!(
            c,
            '\\' | '*' | '_' | '`' | '~' | '|' | '[' | ']' | '(' | ')' | '<' | '>' | '#' | '-'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A title in bold, at most 120 characters, escaped with [`escape_markdown`].
pub fn bold(text: &str) -> String {
    let clipped: String = text.trim().chars().take(120).collect();
    format!("**{}**", escape_markdown(clipped.trim()))
}

pub(crate) fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

mod actor;

#[cfg(test)]
mod tests;
