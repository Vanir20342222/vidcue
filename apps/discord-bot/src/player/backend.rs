//! The audio engine behind a narrow trait (plan C1), so the pre-planned Lavalink fallback
//! (DC2b) can replace songbird without touching the guild actor or the commands.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use async_trait::async_trait;
use poise::serenity_prelude::{ChannelId, GuildId};
use songbird::error::JoinError;
use songbird::events::context_data::DisconnectReason;
use songbird::input::Input;
use songbird::model::CloseCode;
use songbird::tracks::{Track, TrackHandle};
use songbird::{CoreEvent, Event, EventContext, EventHandler, Songbird, TrackEvent};
use tokio::sync::mpsc;

use super::source::{FfmpegSource, SourceSpec};
use super::watchdog::Cause;

/// One voice connection attempt; driver events carry it so the actor can drop stale ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionId(pub u64);

/// One started track; track events carry it so a replaced track's end is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrackId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverEvent {
    Connected,
    Reconnected,
    Disconnected(Cause),
}

#[derive(Clone, Debug, PartialEq)]
pub enum BackendEvent {
    Driver {
        session: SessionId,
        event: DriverEvent,
    },
    /// `position` is songbird's playback position within this track's input, when known.
    TrackEnded {
        track: TrackId,
        position: Option<Duration>,
    },
    TrackErrored {
        track: TrackId,
        message: String,
        position: Option<Duration>,
    },
}

pub type EventTx = mpsc::UnboundedSender<BackendEvent>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackControl {
    Pause,
    Resume,
    Stop,
    /// Linear gain, 1.0 = 100 %.
    Volume(f32),
}

/// Why a join failed, classified for the watchdog. `detail` is log-safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinFailure {
    pub cause: Cause,
    pub detail: String,
}

impl std::fmt::Display for JoinFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.cause.describe(), self.detail)
    }
}

/// One voice connection and at most one playing track per guild.
#[async_trait]
pub trait AudioBackend: Send + Sync + 'static {
    /// Connects (or moves) the bot to `channel` and returns once the voice driver is connected.
    /// Driver and track events for this session are sent to `events`.
    async fn join(
        &self,
        guild: GuildId,
        channel: ChannelId,
        events: EventTx,
    ) -> Result<SessionId, JoinFailure>;
    /// Disconnects and forgets the guild's connection and track. Leaving when not connected is Ok.
    async fn leave(&self, guild: GuildId) -> anyhow::Result<()>;
    /// Replaces whatever is playing with `source`, starting at linear `volume`.
    async fn play(
        &self,
        guild: GuildId,
        source: SourceSpec,
        volume: f32,
    ) -> anyhow::Result<TrackId>;
    async fn control(&self, guild: GuildId, control: TrackControl) -> anyhow::Result<()>;
    /// Gets `source` ready to start the moment `play` asks for exactly that spec: its process
    /// started and its first packets parsed. `None` discards a prepared source.
    async fn prepare(&self, _guild: GuildId, _source: Option<SourceSpec>) {}
    /// The channel the bot's connection is in right now, as the gateway last reported it.
    /// `None` once Discord removed the bot (or it left). Never waits on the audio mixer.
    async fn connected_channel(&self, guild: GuildId) -> Option<ChannelId>;
}

/// Maps songbird's disconnect reason to the watchdog's cause.
pub fn cause_of(reason: Option<DisconnectReason>) -> Cause {
    match reason {
        // `None`: the user (or Discord, on a channel move) ended it; AttemptDiscarded: a newer
        // join superseded this one. Neither should trigger a rejoin. 4014 and 4022 can mean a
        // moderator removed the bot; the actor checks that before it rejoins
        // (`Cause::may_mean_removed`).
        None | Some(DisconnectReason::Requested | DisconnectReason::AttemptDiscarded) => {
            Cause::Requested
        }
        Some(DisconnectReason::WsClosed(Some(CloseCode::DaveProtocolRequired))) => {
            Cause::DaveRequired
        }
        Some(DisconnectReason::WsClosed(code)) => Cause::WsClosed(code.map(|c| c as u16)),
        Some(DisconnectReason::TimedOut) => Cause::ConnectTimeout,
        Some(DisconnectReason::Io) => Cause::Io,
        Some(DisconnectReason::ProtocolViolation) => Cause::Protocol,
        Some(_) => Cause::Internal,
    }
}

fn join_failure(err: &JoinError) -> JoinFailure {
    let cause = match err {
        JoinError::Driver(conn) => cause_of(Some(DisconnectReason::from(conn))),
        JoinError::TimedOut => Cause::ConnectTimeout,
        JoinError::Dropped | JoinError::NoSender | JoinError::Serenity(_) => Cause::Gateway,
        _ => Cause::Internal,
    };
    JoinFailure {
        cause,
        detail: err.to_string(),
    }
}

struct DriverRelay {
    session: SessionId,
    tx: EventTx,
}

#[async_trait]
impl EventHandler for DriverRelay {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let event = match ctx {
            EventContext::DriverConnect(_) => DriverEvent::Connected,
            EventContext::DriverReconnect(_) => DriverEvent::Reconnected,
            EventContext::DriverDisconnect(data) => {
                DriverEvent::Disconnected(cause_of(data.reason))
            }
            _ => return None,
        };
        let _ = self.tx.send(BackendEvent::Driver {
            session: self.session,
            event,
        });
        None
    }
}

struct TrackRelay {
    track: TrackId,
    tx: EventTx,
}

#[async_trait]
impl EventHandler for TrackRelay {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let EventContext::Track(states) = ctx else {
            return None;
        };
        let state = states.first().map(|(state, _)| state);
        let position = state.map(|s| s.position);
        let event = match state.map(|s| &s.playing) {
            Some(songbird::tracks::PlayMode::Errored(err)) => BackendEvent::TrackErrored {
                track: self.track,
                message: err.to_string(),
                position,
            },
            _ => BackendEvent::TrackEnded {
                track: self.track,
                position,
            },
        };
        let _ = self.tx.send(event);
        None
    }
}

struct GuildState {
    events: EventTx,
    track: Option<(TrackId, TrackHandle)>,
    /// The next track's ffmpeg, started and probed ahead (see [`AudioBackend::prepare`]).
    prepared: Option<Prepared>,
}

struct Prepared {
    id: u64,
    spec: SourceSpec,
    /// `None` while ffmpeg connects and the Ogg header is parsed.
    input: Option<Input>,
}

/// songbird 0.6.1 (DAVE through davey). Tracks are [`FfmpegSource`]s.
pub struct SongbirdBackend {
    manager: Arc<Songbird>,
    ffmpeg: PathBuf,
    next_id: AtomicU64,
    guilds: Arc<Mutex<HashMap<GuildId, GuildState>>>,
}

impl SongbirdBackend {
    pub fn new(manager: Arc<Songbird>, ffmpeg: PathBuf) -> Self {
        Self {
            manager,
            ffmpeg,
            next_id: AtomicU64::new(1),
            guilds: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn next(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn guilds(&self) -> std::sync::MutexGuard<'_, HashMap<GuildId, GuildState>> {
        self.guilds.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn handle(&self, guild: GuildId) -> Option<TrackHandle> {
        self.guilds()
            .get(&guild)
            .and_then(|g| g.track.as_ref().map(|(_, h)| h.clone()))
    }
}

#[async_trait]
impl AudioBackend for SongbirdBackend {
    async fn join(
        &self,
        guild: GuildId,
        channel: ChannelId,
        events: EventTx,
    ) -> Result<SessionId, JoinFailure> {
        let session = SessionId(self.next());
        let call = self.manager.get_or_insert(guild);
        {
            let mut call = call.lock().await;
            call.remove_all_global_events();
            for event in [
                CoreEvent::DriverConnect,
                CoreEvent::DriverReconnect,
                CoreEvent::DriverDisconnect,
            ] {
                call.add_global_event(
                    Event::Core(event),
                    DriverRelay {
                        session,
                        tx: events.clone(),
                    },
                );
            }
        }
        // A channel move keeps the playing track; only the event sink is replaced.
        self.guilds()
            .entry(guild)
            .and_modify(|state| state.events = events.clone())
            .or_insert(GuildState {
                events,
                track: None,
                prepared: None,
            });
        self.manager
            .join(guild, channel)
            .await
            .map(|_| session)
            .map_err(|e| join_failure(&e))
    }

    async fn leave(&self, guild: GuildId) -> anyhow::Result<()> {
        self.guilds().remove(&guild);
        // Drop the track (and so kill its ffmpeg child) first: when the gateway cannot send the
        // leave, `remove` fails before it drops the Call, and a parked mixer would otherwise
        // keep the track and a blocked ffmpeg alive.
        if let Some(call) = self.manager.get(guild) {
            call.lock().await.stop();
        }
        // `remove` drops the Call: its driver and DAVE session go with it, so a rejoin starts
        // from a clean handshake. If it fails, the Call is already disconnected locally and the
        // next join reuses it.
        match self.manager.remove(guild).await {
            Ok(()) | Err(JoinError::NoCall) => Ok(()),
            Err(err) => Err(anyhow::Error::new(err).context("leave voice")),
        }
    }

    async fn play(
        &self,
        guild: GuildId,
        source: SourceSpec,
        volume: f32,
    ) -> anyhow::Result<TrackId> {
        let tx = self
            .guilds()
            .get(&guild)
            .map(|g| g.events.clone())
            .context("not connected to voice")?;
        let call = self.manager.get(guild).context("not connected to voice")?;
        // A prepared source for this spec starts at once; any other is dropped (and its
        // ffmpeg killed).
        let prepared = self
            .guilds()
            .get_mut(&guild)
            .and_then(|g| g.prepared.take())
            .filter(|p| p.spec == source)
            .and_then(|p| p.input);
        let input = match prepared {
            Some(input) => input,
            None => FfmpegSource::spawn(&self.ffmpeg, &source)
                .with_context(|| format!("start {}", self.ffmpeg.display()))?
                .into(),
        };
        let handle = call
            .lock()
            .await
            .play_only(Track::new(input).volume(volume));
        let track = TrackId(self.next());
        for event in [TrackEvent::End, TrackEvent::Error] {
            let relay = TrackRelay {
                track,
                tx: tx.clone(),
            };
            if handle.add_event(Event::Track(event), relay).is_err() {
                // Already finished before the handler could attach.
                let _ = tx.send(BackendEvent::TrackEnded {
                    track,
                    position: None,
                });
                break;
            }
        }
        if let Some(state) = self.guilds().get_mut(&guild) {
            state.track = Some((track, handle));
        }
        Ok(track)
    }

    async fn control(&self, guild: GuildId, control: TrackControl) -> anyhow::Result<()> {
        let Some(handle) = self.handle(guild) else {
            anyhow::ensure!(
                matches!(control, TrackControl::Stop | TrackControl::Volume(_)),
                "nothing is playing"
            );
            return Ok(());
        };
        let result = match control {
            TrackControl::Pause => handle.pause(),
            TrackControl::Resume => handle.play(),
            TrackControl::Stop => {
                if let Some(state) = self.guilds().get_mut(&guild) {
                    state.track = None;
                    state.prepared = None;
                }
                handle.stop()
            }
            TrackControl::Volume(v) => handle.set_volume(v),
        };
        match result {
            Ok(()) => Ok(()),
            // The track ended between the lookup and the call.
            Err(_) if matches!(control, TrackControl::Stop | TrackControl::Volume(_)) => Ok(()),
            Err(err) => Err(anyhow::Error::new(err).context("track control")),
        }
    }

    async fn prepare(&self, guild: GuildId, source: Option<SourceSpec>) {
        let id = self.next();
        {
            let mut guilds = self.guilds();
            let Some(state) = guilds.get_mut(&guild) else {
                return;
            };
            state.prepared = source.clone().map(|spec| Prepared {
                id,
                spec,
                input: None,
            });
        }
        let Some(spec) = source else { return };
        let input: Input = match FfmpegSource::spawn(&self.ffmpeg, &spec) {
            Ok(source) => source.into(),
            Err(err) => {
                tracing::warn!(guild = %guild, "prepare failed: {err:#}");
                return;
            }
        };
        // Connecting and parsing the first packets can take a while; the actor keeps going.
        let guilds = self.guilds.clone();
        tokio::spawn(async move {
            use songbird::input::codecs::{get_codec_registry, get_probe};
            let parsed = input
                .make_playable_async(get_codec_registry(), get_probe())
                .await;
            let mut guilds = guilds.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(input) = parsed
                && let Some(p) = guilds
                    .get_mut(&guild)
                    .and_then(|g| g.prepared.as_mut())
                    .filter(|p| p.id == id)
            {
                p.input = Some(input);
            }
        });
    }

    async fn connected_channel(&self, guild: GuildId) -> Option<ChannelId> {
        let call = self.manager.get(guild)?;
        let channel = call.lock().await.current_channel();
        channel.map(|c| ChannelId::from(c.0))
    }
}

/// songbird's own connect retries would hide the real close code behind the watchdog's 10 s
/// timeout (default: 5 retries with backoff, 10 s each). Keep the one retry it insists on
/// (`retry_limit` is a `NonZeroU8`) short, so a failed connect reaches the watchdog with its
/// cause well inside `Policy::connect_timeout`: 4 s + 0.25 s + 4 s < 10 s.
pub fn songbird_config() -> songbird::Config {
    use songbird::driver::retry::{Retry, Strategy};
    songbird::Config::default()
        .driver_retry(Retry {
            strategy: Strategy::Every(Duration::from_millis(250).into()),
            retry_limit: Some(std::num::NonZeroU8::MIN),
        })
        .driver_timeout(Some(DRIVER_TIMEOUT))
        .gateway_timeout(Some(GATEWAY_TIMEOUT))
}

const DRIVER_TIMEOUT: Duration = Duration::from_secs(4);
const GATEWAY_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnect_reasons_map_to_watchdog_causes() {
        assert_eq!(cause_of(None), Cause::Requested);
        assert_eq!(
            cause_of(Some(DisconnectReason::Requested)),
            Cause::Requested
        );
        assert_eq!(
            cause_of(Some(DisconnectReason::AttemptDiscarded)),
            Cause::Requested
        );
        assert_eq!(
            cause_of(Some(DisconnectReason::WsClosed(Some(
                CloseCode::DaveProtocolRequired
            )))),
            Cause::DaveRequired
        );
        assert_eq!(
            cause_of(Some(DisconnectReason::WsClosed(Some(
                CloseCode::Disconnected
            )))),
            Cause::WsClosed(Some(4014))
        );
        assert_eq!(
            cause_of(Some(DisconnectReason::WsClosed(None))),
            Cause::WsClosed(None)
        );
        assert_eq!(
            cause_of(Some(DisconnectReason::TimedOut)),
            Cause::ConnectTimeout
        );
        assert_eq!(cause_of(Some(DisconnectReason::Io)), Cause::Io);
        assert_eq!(
            cause_of(Some(DisconnectReason::ProtocolViolation)),
            Cause::Protocol
        );
        assert_eq!(cause_of(Some(DisconnectReason::Internal)), Cause::Internal);
    }

    #[test]
    fn removal_close_codes_are_checked_before_a_rejoin() {
        for code in [CloseCode::Disconnected, CloseCode::CallTerminated] {
            let cause = cause_of(Some(DisconnectReason::WsClosed(Some(code))));
            assert!(cause.may_mean_removed(), "{cause:?}");
        }
        for cause in [
            Cause::DaveRequired,
            Cause::WsClosed(Some(4006)),
            Cause::WsClosed(None),
            Cause::Io,
        ] {
            assert!(!cause.may_mean_removed(), "{cause:?}");
        }
    }

    #[test]
    fn songbird_retries_end_before_the_watchdog_timeout() {
        let config = songbird_config();
        let policy = super::super::watchdog::Policy::new(Duration::from_millis(1500));
        let retry = config.driver_retry;
        assert_eq!(retry.retry_limit.map(std::num::NonZeroU8::get), Some(1));
        let songbird::driver::retry::Strategy::Every(wait) = retry.strategy else {
            panic!("fixed retry wait expected");
        };
        let driver = Duration::from(config.driver_timeout.unwrap());
        // Two driver attempts and the wait between them fit inside the watchdog's timeout.
        assert!(driver * 2 + Duration::from(wait) < policy.connect_timeout);
        assert!(Duration::from(config.gateway_timeout.unwrap()) < policy.connect_timeout);
    }

    #[test]
    fn join_errors_map_to_causes() {
        assert_eq!(
            join_failure(&JoinError::TimedOut).cause,
            Cause::ConnectTimeout
        );
        assert_eq!(join_failure(&JoinError::Dropped).cause, Cause::Gateway);
        assert_eq!(join_failure(&JoinError::NoCall).cause, Cause::Internal);
        assert!(!join_failure(&JoinError::NoSender).detail.is_empty());
    }
}
