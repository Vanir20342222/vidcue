//! The guild player actor: one task per guild owning the voice connection, the watchdog,
//! the queue and the current track (see the module docs in `mod.rs`).

use super::watchdog::{Action, Input, Watchdog};
use super::*;

#[path = "prefetch.rs"]
mod prefetch;

struct Current {
    track: TrackId,
    /// The spec this track started from; `spec.start` is its offset in the input.
    spec: SourceSpec,
    live: bool,
    duration: Option<Duration>,
    /// Playback position is kept here, not asked from the mixer: songbird parks a mixer whose
    /// connection dropped, and a parked mixer never answers a track's info request.
    started: Instant,
    paused_since: Option<Instant>,
    paused_total: Duration,
}

impl Current {
    fn new(track: TrackId, spec: SourceSpec, live: bool, duration: Option<Duration>) -> Self {
        Self {
            track,
            spec,
            live,
            duration,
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

    /// Where a restart of this track starts: its position, or the live edge for a live
    /// stream (a live HLS playlist holds only a sliding window, so it cannot seek back).
    fn resume_point(&self) -> Duration {
        if self.live {
            Duration::ZERO
        } else {
            self.position()
        }
    }

    /// Estimated position in the input: start offset plus time played, pauses excluded. It
    /// runs ahead of the audio by ffmpeg's start-up time (well under a second).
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

/// How far a track got, in milliseconds, capped at its length (the position estimate runs
/// slightly ahead of the audio).
fn listened_ms(position: Duration, duration: Option<Duration>) -> u64 {
    millis(duration.map_or(position, |d| position.min(d)))
}

/// The channel the player left because everyone else did; it rejoins when someone returns.
#[derive(Clone, Copy)]
struct Away {
    channel: ChannelId,
    /// A listener had paused the song before the channel emptied: it stays paused.
    paused: bool,
}

pub(super) struct Actor<B: AudioBackend> {
    guild: GuildId,
    backend: Arc<B>,
    watchdog: Watchdog,
    health: Arc<Health>,
    services: Services,
    settings: GuildSettings,
    degraded: bool,
    events_tx: EventTx,
    events_rx: mpsc::UnboundedReceiver<BackendEvent>,
    internal_tx: mpsc::UnboundedSender<Internal>,
    internal_rx: mpsc::UnboundedReceiver<Internal>,
    session: Option<SessionId>,
    queue: GuildQueue,
    current: Option<Current>,
    /// A spec for the current item that needs no resolution (`play_file`).
    direct: Option<SourceSpec>,
    /// Bumped whenever a different item becomes current (or the queue ends).
    item_gen: u64,
    /// Bumped whenever a load starts or is cancelled.
    load_gen: u64,
    loading: bool,
    /// The next item, resolved (and near the end warmed up) before it is needed.
    prefetch: Option<prefetch::Prefetch>,
    prefetch_gen: u64,
    autoplaying: bool,
    /// Where the current item resumes while nothing plays it (rate limit, leave, restore).
    resume_at: Duration,
    retries: u32,
    /// The current item already switched to another upload after its stream kept failing.
    switched: bool,
    /// Items in a row that could not play; see [`MAX_FAILED_IN_ROW`].
    failed_in_row: u32,
    pending_pause: bool,
    voters: HashSet<u64>,
    votes_needed: usize,
    segments: Vec<Segment>,
    sponsor_ignore_until: f64,
    autoplay: bool,
    idle_deadline: Option<Instant>,
    audience: Arc<OnceLock<Audience>>,
    /// Nobody but the bot is in its channel.
    alone: bool,
    /// The channel emptied: leave at this time unless someone comes back.
    alone_deadline: Option<Instant>,
    /// The player paused the song itself because the channel emptied.
    alone_paused: bool,
    away: Option<Away>,
    last_persist: Instant,
    volume: u16,
    epoch: Instant,
    status_tx: watch::Sender<Status>,
}

impl<B: AudioBackend> Actor<B> {
    pub(super) fn new(
        guild: GuildId,
        backend: Arc<B>,
        policy: Policy,
        health: Arc<Health>,
        services: Services,
        audience: Arc<OnceLock<Audience>>,
    ) -> Self {
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let (internal_tx, internal_rx) = mpsc::unbounded_channel();
        // Without a database there are no guild settings: full volume, like DC2.
        let settings = GuildSettings {
            default_volume: 100,
            ..GuildSettings::default()
        };
        let actor = Self {
            guild,
            backend,
            watchdog: Watchdog::new(policy),
            health,
            services,
            degraded: false,
            events_tx,
            events_rx,
            internal_tx,
            internal_rx,
            session: None,
            queue: GuildQueue::default(),
            current: None,
            direct: None,
            item_gen: 0,
            load_gen: 0,
            loading: false,
            prefetch: None,
            prefetch_gen: 0,
            autoplaying: false,
            resume_at: Duration::ZERO,
            retries: 0,
            switched: false,
            failed_in_row: 0,
            pending_pause: false,
            voters: HashSet::new(),
            votes_needed: 0,
            segments: Vec::new(),
            sponsor_ignore_until: 0.0,
            autoplay: settings.autoplay,
            volume: settings.default_volume,
            settings,
            idle_deadline: None,
            audience,
            alone: false,
            alone_deadline: None,
            alone_paused: false,
            away: None,
            last_persist: Instant::now(),
            epoch: Instant::now(),
            status_tx: watch::channel(Status {
                phase: Phase::Idle,
                channel: None,
                playing: None,
                paused: false,
                volume_percent: 100,
                now: None,
                loading: false,
                live: false,
                position_ms: 0,
                position_at: None,
                duration_ms: None,
                loop_mode: LoopMode::Off,
                autoplay: true,
                upcoming: 0,
                votes: 0,
                votes_needed: 0,
            })
            .0,
        };
        actor.status_tx.send_replace(actor.status());
        actor
    }

    fn now_ms(&self) -> u64 {
        millis(self.epoch.elapsed())
    }

    fn gain(&self) -> f32 {
        f32::from(self.volume) / 100.0
    }

    pub(super) fn subscribe(&self) -> watch::Receiver<Status> {
        self.status_tx.subscribe()
    }

    pub(super) async fn run(
        mut self,
        mut commands: mpsc::Receiver<Command>,
        mut notices: mpsc::UnboundedReceiver<Notice>,
    ) {
        if let Some(store) = self.services.store.clone() {
            let guild = self.guild.get();
            match store
                .call(move |conn| crate::db::settings::load(conn, guild))
                .await
            {
                Ok(settings) => {
                    self.volume = settings.default_volume;
                    self.autoplay = settings.autoplay;
                    self.settings = settings;
                }
                Err(err) => tracing::warn!(guild = %self.guild, "settings load failed: {err:#}"),
            }
            self.publish();
        }
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let idle = self.idle_deadline;
            let alone = self.alone_deadline;
            tokio::select! {
                // Backend events and gateway notices first, so a command sent after them sees
                // their effect.
                biased;
                Some(event) = self.events_rx.recv() => self.on_backend(event).await,
                Some(notice) = notices.recv() => self.on_notice(notice).await,
                Some(internal) = self.internal_rx.recv() => self.on_internal(internal).await,
                command = commands.recv() => match command {
                    Some(command) => self.on_command(command).await,
                    None => break,
                },
                _ = tick.tick(), if self.current.is_some() => self.on_tick().await,
                () = async move {
                    match idle {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => self.on_idle().await,
                () = async move {
                    match alone {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => self.on_alone().await,
            }
            self.check_audience().await;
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

    fn announce(&self, text: impl Into<String>) {
        if let Some(tx) = &self.services.announce {
            let _ = tx.send(Announcement {
                guild: self.guild,
                text: text.into(),
            });
        }
    }

    /// Publishes health, the idle timer and the status snapshot (also between a join's steps).
    fn publish(&mut self) {
        self.set_degraded(self.watchdog.degraded());
        let idle = self.ready()
            && self.current.is_none()
            && !self.loading
            && !self.autoplaying
            && !self.settings.stay_24_7
            && self.settings.idle_leave_seconds > 0;
        if !idle {
            self.idle_deadline = None;
        } else if self.idle_deadline.is_none() {
            self.idle_deadline =
                Some(Instant::now() + Duration::from_secs(self.settings.idle_leave_seconds));
        }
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
                self.away = None;
                let result = self.join(channel).await;
                if result.is_ok() {
                    self.kick_off().await;
                }
                let _ = reply.send(result);
            }
            Command::Leave { reply } => {
                self.away = None;
                self.halt();
                self.drive(Input::Leave).await;
                self.persist();
                let _ = reply.send(());
            }
            Command::PlayFile { path, reply } => {
                let _ = reply.send(self.play_file(path).await);
            }
            Command::Enqueue {
                entries,
                position,
                shuffle,
                reply,
            } => {
                let _ = reply.send(self.enqueue(entries, position, shuffle).await);
                self.persist();
            }
            Command::Op { op, reply } => {
                let _ = reply.send(self.op(op).await);
                self.persist();
            }
            Command::Vote {
                user,
                is_dj,
                listeners,
                reply,
            } => {
                let _ = reply.send(self.vote(user, is_dj, &listeners).await);
                self.persist();
            }
            Command::QueuePage {
                page,
                page_size,
                reply,
            } => {
                let _ = reply.send(self.queue_view(page, page_size));
            }
            Command::Restore { channel, reply } => {
                self.away = None;
                let _ = reply.send(self.restore(channel).await);
                self.persist();
            }
            Command::Settings { settings, reply } => {
                self.apply_settings(*settings);
                let _ = reply.send(());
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

    fn ready(&self) -> bool {
        self.watchdog.phase() == Phase::Ready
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
                    self.halt();
                    self.drive(Input::Removed(Cause::Removed)).await;
                    self.persist();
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
        if self.ready() && self.watchdog.channel() == Some(channel) {
            return Ok(JoinReport {
                connect_ms: 0,
                rejoins: 0,
            });
        }
        let started = Instant::now();
        match self.drive(Input::Join(channel)).await {
            Some(Ok(())) => Ok(JoinReport {
                connect_ms: millis(started.elapsed()),
                rejoins: self.watchdog.rejoins(),
            }),
            Some(Err((attempts, cause))) => {
                self.halt();
                Err(format!(
                    "Could not join voice after {attempts} tries: {}.",
                    cause.describe()
                ))
            }
            None => Err("Could not join voice.".into()),
        }
    }

    /// Stops the track and any pending work, keeping the queue (it resumes on the next join,
    /// play or `/resume`).
    fn halt(&mut self) {
        if let Some(current) = self.current.take() {
            self.resume_at = current.resume_point();
        }
        self.cancel_load();
        self.autoplaying = false;
    }

    fn cancel_load(&mut self) {
        self.load_gen += 1;
        self.loading = false;
    }

    /// Starts the queue if nothing plays it (after a join, or a play into a halted queue).
    async fn kick_off(&mut self) {
        if !self.ready() || self.current.is_some() || self.loading {
            return;
        }
        if self.queue.current.is_some() {
            let at = std::mem::take(&mut self.resume_at);
            self.load(at, false).await;
        } else if !self.queue.upcoming.is_empty() {
            self.next_item(false).await;
        }
    }

    async fn play_file(&mut self, path: PathBuf) -> Reply<()> {
        if !self.ready() {
            return Err(NOT_IN_VOICE.into());
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(done) = self.queue.current.take() {
            self.finished(&done, true);
        }
        self.queue.current = Some(Entry {
            source: SourceRef::Local { name: name.clone() },
            title: name,
            artist: None,
            duration_ms: None,
            artwork: None,
            requester: None,
            added_via: AddedVia::Slash,
            live: false,
        });
        self.begin_item();
        let spec = SourceSpec::file(path);
        self.direct = Some(spec.clone());
        self.cancel_load();
        self.play_spec(spec, false, None).await
    }

    /// Starts `spec` on the backend as the current track.
    async fn play_spec(
        &mut self,
        spec: SourceSpec,
        live: bool,
        duration: Option<Duration>,
    ) -> Reply<()> {
        if !self.ready() {
            return Err(NOT_IN_VOICE.into());
        }
        match self
            .backend
            .play(self.guild, spec.clone(), self.gain())
            .await
        {
            Ok(track) => {
                self.current = Some(Current::new(track, spec, live, duration));
                if std::mem::take(&mut self.pending_pause) {
                    self.pause_track(true).await;
                }
                self.prefetch_next().await;
                Ok(())
            }
            Err(err) => {
                tracing::error!(guild = %self.guild, "play failed: {err:#}");
                Err("Playback could not start.".into())
            }
        }
    }

    /// A different item became `queue.current`: reset per-item state and look up its
    /// SponsorBlock segments.
    fn begin_item(&mut self) {
        self.item_gen += 1;
        self.autoplaying = false;
        self.retries = 0;
        self.switched = false;
        self.voters.clear();
        self.votes_needed = 0;
        self.segments.clear();
        self.sponsor_ignore_until = 0.0;
        self.direct = None;
        self.resume_at = Duration::ZERO;
        let Some(id) = self
            .queue
            .current
            .as_ref()
            .and_then(|e| e.source.video_id())
            .map(str::to_owned)
        else {
            return;
        };
        if !self.settings.sponsorblock || self.settings.sponsorblock_categories.is_empty() {
            return;
        }
        let (sources, tx, generation) = (
            self.services.sources.clone(),
            self.internal_tx.clone(),
            self.item_gen,
        );
        let categories = self.settings.sponsorblock_categories.clone();
        tokio::spawn(async move {
            let segments = sources.segments(&id, &categories).await;
            let _ = tx.send(Internal::Segments {
                generation,
                segments,
            });
        });
    }

    /// Plays `queue.current` from `start`: at once for a direct spec, else resolves it off
    /// the actor and continues in `on_loaded`. The old track keeps playing until then, so a
    /// seek has no gap beyond ffmpeg's start.
    async fn load(&mut self, start: Duration, fresh: bool) {
        let Some(entry) = self.queue.current.clone() else {
            return;
        };
        self.cancel_load();
        if let Some(spec) = self.direct.clone() {
            if let Err(text) = self.play_spec(spec.starting_at(start), false, None).await {
                self.announce(text);
            }
            return;
        }
        self.loading = true;
        // Resolved while the previous item played: no wait on YouTube. It goes through the
        // internal queue like any load, handled on the actor's next turn.
        if start.is_zero()
            && !fresh
            && let Some(result) = self.take_prefetched(&entry)
        {
            let _ = self.internal_tx.send(Internal::Loaded {
                generation: self.load_gen,
                start,
                result,
            });
            return;
        }
        let (sources, tx, generation) = (
            self.services.sources.clone(),
            self.internal_tx.clone(),
            self.load_gen,
        );
        tokio::spawn(async move {
            let result = sources.playable(&entry, fresh).await;
            let _ = tx.send(Internal::Loaded {
                generation,
                start,
                result,
            });
        });
    }

    async fn on_internal(&mut self, internal: Internal) {
        match internal {
            Internal::Loaded {
                generation,
                start,
                result,
            } if generation == self.load_gen => {
                self.loading = false;
                self.on_loaded(start, result).await;
                // A skip or halt here changed the queue outside a command.
                self.persist();
            }
            Internal::Related {
                generation,
                entries,
            } if generation == self.item_gen => {
                self.on_related(entries).await;
            }
            Internal::Segments {
                generation,
                segments,
            } if generation == self.item_gen => {
                self.segments = segments;
            }
            Internal::Prefetched { generation, result } => {
                self.on_prefetched(generation, result).await;
            }
            _ => {}
        }
    }

    async fn on_loaded(&mut self, start: Duration, result: Result<Playable, LoadError>) {
        let Some(entry) = self.queue.current.clone() else {
            return;
        };
        match result {
            Ok(playable) => {
                // An imported song plays as its YouTube match from now on (autoplay, loop,
                // history and /grab use it).
                if let Some(source) = playable.resolved.clone()
                    && let Some(current) = self.queue.current.as_mut()
                    && current.source == entry.source
                {
                    current.source = *source;
                }
                // Live streams always restart at the live edge (restarts, resume, restore).
                let start = if playable.live { Duration::ZERO } else { start };
                let duration = playable.duration.or_else(|| entry.duration());
                if let Err(text) = self
                    .play_spec(playable.spec.starting_at(start), playable.live, duration)
                    .await
                {
                    self.stop_track().await;
                    self.resume_at = start;
                    self.announce(text);
                }
            }
            Err(LoadError::RateLimited) => {
                // Never hammer YouTube: stop (a seek's old track too), keep the item, and wait
                // for a user action.
                self.stop_track().await;
                self.resume_at = start;
                self.announce(
                    "YouTube is rate-limiting the bot. Playback stopped; try /resume in a few minutes.",
                );
            }
            Err(LoadError::Failed(reason)) => {
                tracing::warn!(guild = %self.guild, "load failed: {reason}");
                self.announce(format!(
                    "Skipped {}: {}.",
                    bold(&entry.title),
                    escape_markdown(&reason)
                ));
                self.finished(&entry, true);
                self.stop_track().await;
                // Never looped back: an item that cannot play would be retried forever.
                self.queue.drop_current();
                self.after_failed_item().await;
            }
        }
    }

    /// Records a finished item in the history table, with how far the playing track got.
    fn finished(&self, entry: &Entry, skipped: bool) {
        let listened = self
            .current
            .as_ref()
            .map(|current| listened_ms(current.position(), current.duration));
        self.record_finished(entry, skipped, listened);
    }

    /// Records a finished item; `listened_ms` feeds the dashboard's listening time and is
    /// `None` when nothing was playing (a load failure).
    fn record_finished(&self, entry: &Entry, skipped: bool, listened: Option<u64>) {
        if let Some(store) = &self.services.store {
            let (guild, entry, now) = (self.guild.get(), entry.clone(), unix_ms());
            store.submit("history", move |conn| {
                crate::db::queue::add_history(conn, guild, &entry, skipped, listened, now)
            });
        }
    }

    /// Moves the queue on and plays the next item; when it is empty, autoplay may continue.
    async fn next_item(&mut self, automatic: bool) {
        let repeat = automatic && self.queue.loop_mode == LoopMode::Track;
        self.current = None;
        if self.queue.advance(automatic).is_none() {
            self.cancel_load();
            self.item_gen += 1;
            self.voters.clear();
            self.segments.clear();
            if let Some(last) = self.queue.history.back().cloned() {
                self.maybe_autoplay(&last);
            }
            return;
        }
        if repeat {
            self.retries = 0;
            self.switched = false;
            self.voters.clear();
            self.sponsor_ignore_until = 0.0;
        } else {
            self.begin_item();
        }
        self.load(Duration::ZERO, false).await;
    }

    fn maybe_autoplay(&mut self, last: &Entry) {
        let Some(id) = last.source.video_id().map(str::to_owned) else {
            return;
        };
        if !self.autoplay || !self.ready() {
            return;
        }
        let music = matches!(last.source, SourceRef::Youtube { music: true, .. });
        let (sources, tx, generation) = (
            self.services.sources.clone(),
            self.internal_tx.clone(),
            self.item_gen,
        );
        self.autoplaying = true;
        tokio::spawn(async move {
            // The YouTube Music radio (RDAMVM<id>) for songs; related videos otherwise.
            let entries = sources.related(&id, music).await;
            let _ = tx.send(Internal::Related {
                generation,
                entries,
            });
        });
    }

    async fn on_related(&mut self, entries: Vec<Entry>) {
        self.autoplaying = false;
        // Left voice (or never got there) while the lookup ran: nothing to continue.
        if self.queue.current.is_some() || !self.autoplay || !self.ready() {
            return;
        }
        let known = self.queue.known_ids();
        let mut seen = HashSet::new();
        let fresh: Vec<Entry> = entries
            .into_iter()
            .filter(|e| {
                e.source
                    .video_id()
                    .is_some_and(|id| !known.contains(id) && seen.insert(id.to_owned()))
            })
            .map(|e| Entry {
                added_via: AddedVia::Autoplay,
                requester: None,
                ..e
            })
            .take(AUTOPLAY_BATCH)
            .collect();
        if fresh.is_empty() {
            self.announce("Autoplay found nothing new; the queue is empty.");
            return;
        }
        self.queue.add(fresh, Position::End);
        self.next_item(false).await;
        self.persist();
    }

    async fn enqueue(
        &mut self,
        mut entries: Vec<Entry>,
        position: Position,
        shuffle: bool,
    ) -> Reply<String> {
        if !self.ready() {
            return Err(NOT_IN_VOICE.into());
        }
        let Some(first) = entries.first().map(|e| e.title.clone()) else {
            return Err("Nothing to add.".into());
        };
        if shuffle {
            use rand::seq::SliceRandom as _;
            entries.shuffle(&mut rand::thread_rng());
        }
        let count = entries.len();
        let index = self.queue.add(entries, position);
        let what = if count == 1 {
            bold(&first)
        } else {
            format!("{count} songs")
        };
        if position == Position::Now && self.queue.current.is_some() {
            self.skip_current().await;
            return Ok(format!("Playing {what}."));
        }
        if self.current.is_none() && !self.loading {
            let halted = self.queue.current.is_some();
            self.autoplaying = false;
            self.kick_off().await;
            if !halted {
                return Ok(format!("Playing {what}."));
            }
        }
        Ok(format!("Queued {what} at #{index}."))
    }

    /// Ends the current item as skipped and plays the next one.
    async fn skip_current(&mut self) {
        if let Some(done) = self.queue.current.clone() {
            self.finished(&done, true);
        }
        self.stop_track().await;
        self.next_item(false).await;
    }

    async fn stop_track(&mut self) {
        self.cancel_load();
        if self.current.take().is_some()
            && let Err(err) = self.backend.control(self.guild, TrackControl::Stop).await
        {
            tracing::warn!(guild = %self.guild, "stop failed: {err:#}");
        }
    }

    async fn pause_track(&mut self, pause: bool) -> bool {
        let Some(current) = self.current.as_mut() else {
            return false;
        };
        current.set_paused(pause);
        let control = if pause {
            TrackControl::Pause
        } else {
            TrackControl::Resume
        };
        if let Err(err) = self.backend.control(self.guild, control).await {
            tracing::warn!(guild = %self.guild, "track control failed: {err:#}");
            return false;
        }
        true
    }

    async fn op(&mut self, op: Op) -> Reply<String> {
        match op {
            Op::Volume(percent) => self.set_volume(percent).await,
            Op::Stop { leave } => {
                self.away = None;
                self.stop(leave).await
            }
            Op::Pause | Op::Resume => self.pause(op == Op::Pause).await,
            Op::Skip { to } => {
                let Some(done) = self.queue.current.clone() else {
                    return Err(NOTHING.into());
                };
                if let Some(to) = to {
                    // With loop-queue this also ends the current item (sent to the back).
                    self.queue.drop_before(to).map_err(|e| e.to_string())?;
                }
                self.finished(&done, true);
                self.stop_track().await;
                self.next_item(false).await;
                Ok(format!("Skipped {}.", bold(&done.title)))
            }
            Op::Previous => {
                if self.queue.history.is_empty() {
                    return Err("Nothing played before this.".into());
                }
                self.stop_track().await;
                self.queue.previous();
                self.begin_item();
                self.load(Duration::ZERO, false).await;
                let title = self.queue.current.as_ref().map(|e| e.title.as_str());
                Ok(format!("Back to {}.", bold(title.unwrap_or_default())))
            }
            Op::Replay => {
                if self.queue.current.is_none() {
                    return Err(NOTHING.into());
                }
                self.sponsor_ignore_until = 0.0;
                self.pending_pause = self.current.as_ref().is_some_and(Current::paused);
                self.load(Duration::ZERO, false).await;
                Ok("Replaying from the start.".into())
            }
            Op::Seek(target) => self.seek(target).await,
            Op::Loop(mode) => {
                let mode = mode.unwrap_or_else(|| self.queue.loop_mode.next());
                self.queue.loop_mode = mode;
                Ok(match mode {
                    LoopMode::Off => "Loop off.",
                    LoopMode::Track => "Looping this song.",
                    LoopMode::Queue => "Looping the queue.",
                }
                .into())
            }
            Op::Shuffle => {
                if self.queue.upcoming.len() < 2 {
                    return Err("Need at least two songs in the queue to shuffle.".into());
                }
                self.queue.shuffle();
                Ok(format!("Shuffled {} songs.", self.queue.upcoming.len()))
            }
            Op::Autoplay(enabled) => Ok(self.set_autoplay(enabled.unwrap_or(!self.autoplay))),
            Op::Remove { index, user, is_dj } => {
                let entry = index
                    .checked_sub(1)
                    .and_then(|i| self.queue.upcoming.get(i))
                    .ok_or("There is no song at that position.")?;
                if !is_dj && entry.requester != Some(user) {
                    return Err("You can only remove songs you added.".into());
                }
                let removed = self.queue.remove(index).map_err(|e| e.to_string())?;
                Ok(format!("Removed {}.", bold(&removed.title)))
            }
            Op::Move { from, to } => {
                self.queue.move_entry(from, to).map_err(|e| e.to_string())?;
                Ok(format!("Moved #{from} to #{to}."))
            }
            Op::Clear(scope) => {
                if scope == ClearScope::All {
                    if let Some(done) = self.queue.current.clone() {
                        self.finished(&done, true);
                    }
                    self.stop_track().await;
                    self.item_gen += 1;
                    self.autoplaying = false;
                }
                let removed = self.queue.clear(scope);
                Ok(format!(
                    "Removed {removed} song{}.",
                    if removed == 1 { "" } else { "s" }
                ))
            }
        }
    }

    async fn set_volume(&mut self, percent: u16) -> Reply<String> {
        if percent > MAX_VOLUME {
            return Err(format!("Volume goes from 0 to {MAX_VOLUME}."));
        }
        self.volume = percent;
        if self.current.is_some() {
            self.backend
                .control(self.guild, TrackControl::Volume(self.gain()))
                .await
                .map_err(|_| "That did not work; is anything playing?".to_owned())?;
        }
        Ok(format!("Volume {percent} %."))
    }

    async fn stop(&mut self, leave: bool) -> Reply<String> {
        let busy = self.current.is_some() || self.loading || self.queue.current.is_some();
        if !leave && !busy && self.queue.upcoming.is_empty() {
            return Err(NOTHING.into());
        }
        if let Some(done) = self.queue.current.clone() {
            self.finished(&done, true);
        }
        self.queue.clear(ClearScope::All);
        self.item_gen += 1;
        self.autoplaying = false;
        self.stop_track().await;
        if leave {
            self.drive(Input::Leave).await;
            return Ok("Stopped and left.".into());
        }
        Ok("Stopped and cleared the queue.".into())
    }

    async fn pause(&mut self, pause: bool) -> Reply<String> {
        let done = if pause { "Paused." } else { "Resumed." };
        if self.loading {
            // Applies to the track the running load starts (a seek's old track pauses too).
            self.pending_pause = pause;
            if self.current.is_none() {
                return Ok(done.into());
            }
        }
        let Some(current) = self.current.as_ref() else {
            // A halted item (rate limit, failed restart) resumes with a fresh URL.
            if !pause && self.queue.current.is_some() && self.ready() {
                let at = std::mem::take(&mut self.resume_at);
                self.load(at, true).await;
                return Ok(done.into());
            }
            return Err(NOTHING.into());
        };
        if current.paused() == pause {
            return Err(if pause {
                "Already paused."
            } else {
                "Not paused."
            }
            .into());
        }
        if !self.pause_track(pause).await {
            return Err("That did not work; is anything playing?".into());
        }
        Ok(done.into())
    }

    async fn seek(&mut self, target: SeekTarget) -> Reply<String> {
        let Some(current) = self.current.as_ref() else {
            return Err(NOTHING.into());
        };
        if current.live {
            return Err("Live streams can't seek.".into());
        }
        let to = target.apply(current.position());
        if current.duration.is_some_and(|d| to >= d) {
            return Err("That is past the end of the song.".into());
        }
        // A paused song stays paused at its new position.
        self.pending_pause = current.paused();
        // Landing inside a segment on purpose: don't skip it again.
        let at = to.as_secs_f64();
        self.sponsor_ignore_until = self
            .segments
            .iter()
            .filter(|s| at >= s.start && at < s.end)
            .map(|s| s.end)
            .fold(0.0, f64::max);
        self.load(to, false).await;
        Ok(format!("Seeking to {}.", timeparse::format(to)))
    }

    /// Settings saved on the dashboard. The volume stays: `default_volume` is where a new
    /// player starts, and `/volume` may have changed it since.
    fn apply_settings(&mut self, settings: GuildSettings) {
        let autoplay = settings.autoplay;
        if !settings.sponsorblock {
            self.segments.clear();
        }
        self.settings = settings;
        // Both timers restart with the new values; `publish` sets the idle one.
        self.idle_deadline = None;
        self.alone_deadline =
            (self.alone && !self.settings.stay_24_7).then(|| Instant::now() + ALONE_GRACE);
        if autoplay != self.autoplay {
            self.set_autoplay(autoplay);
        }
    }

    fn set_autoplay(&mut self, enabled: bool) -> String {
        self.autoplay = enabled;
        self.settings.autoplay = enabled;
        if let Some(store) = &self.services.store {
            let (guild, now) = (self.guild.get(), unix_ms());
            store.submit("autoplay setting", move |conn| {
                crate::db::settings::set_autoplay(conn, guild, enabled, now)
            });
        }
        if !enabled {
            self.autoplaying = false;
        } else if self.current.is_none()
            && !self.loading
            && self.queue.current.is_none()
            && self.queue.upcoming.is_empty()
            && let Some(last) = self.queue.history.back().cloned()
        {
            self.maybe_autoplay(&last);
        }
        if enabled {
            "Autoplay on."
        } else {
            "Autoplay off."
        }
        .into()
    }

    async fn vote(
        &mut self,
        user: u64,
        is_dj: bool,
        listeners: &HashSet<u64>,
    ) -> Reply<(SkipDecision, String)> {
        let Some(entry) = self.queue.current.clone() else {
            return Err(NOTHING.into());
        };
        let force = is_dj || entry.requester == Some(user);
        let decision = votes::decide(
            &mut self.voters,
            user,
            force,
            listeners,
            self.settings.vote_skip_ratio,
            self.settings.vote_skip_min,
        );
        let text = match decision {
            SkipDecision::Skip => {
                self.skip_current().await;
                format!("Skipped {}.", bold(&entry.title))
            }
            SkipDecision::Counted { have, need } => {
                self.votes_needed = need;
                format!("Vote counted: {have}/{need}.")
            }
            SkipDecision::AlreadyVoted { have, need } => {
                self.votes_needed = need;
                format!("You already voted: {have}/{need}.")
            }
        };
        Ok((decision, text))
    }

    fn queue_view(&self, page: usize, page_size: usize) -> QueueView {
        let total = self.queue.upcoming.len();
        let pages = total.div_ceil(page_size).max(1);
        let page = page.min(pages - 1);
        QueueView {
            now: self.queue.current.clone(),
            entries: self
                .queue
                .upcoming
                .iter()
                .enumerate()
                .skip(page * page_size)
                .take(page_size)
                .map(|(i, e)| (i + 1, e.clone()))
                .collect(),
            total,
            page,
            pages,
            total_duration: self.queue.upcoming_duration(),
            loop_mode: self.queue.loop_mode,
        }
    }

    async fn restore(&mut self, channel: ChannelId) -> Reply<String> {
        const NONE_SAVED: &str = "Nothing is saved.";
        // Only an idle player takes the saved queue: a /play during the startup restore of
        // other guilds must not be replaced by an older snapshot.
        if self.ready()
            || self.current.is_some()
            || self.loading
            || self.queue.current.is_some()
            || !self.queue.upcoming.is_empty()
        {
            return Err("Already playing; the saved queue was not restored.".into());
        }
        let store = self.services.store.clone().ok_or(NONE_SAVED)?;
        let guild = self.guild.get();
        let snapshot = store
            .call(move |conn| crate::db::queue::load(conn, guild))
            .await
            .map_err(|err| {
                tracing::warn!(%guild, "restore failed: {err:#}");
                "The saved queue could not be read.".to_owned()
            })?
            .ok_or(NONE_SAVED)?;
        if snapshot.queue.current.is_none() && snapshot.queue.upcoming.is_empty() {
            return Err(NONE_SAVED.into());
        }
        let position = Duration::from_millis(snapshot.position_ms);
        self.queue = snapshot.queue;
        self.volume = snapshot.volume.min(MAX_VOLUME);
        self.join(channel).await?;
        if self.queue.current.is_none() {
            self.next_item(false).await;
        } else {
            self.begin_item();
            self.pending_pause = snapshot.paused;
            self.load(position, true).await;
        }
        let title = self
            .queue
            .current
            .as_ref()
            .map_or_else(String::new, |e| e.title.clone());
        Ok(format!(
            "Resumed {} at {}.",
            bold(&title),
            timeparse::format(position)
        ))
    }

    /// Writes the queue and player state (off the actor, in submission order).
    fn persist(&mut self) {
        let Some(store) = &self.services.store else {
            return;
        };
        self.last_persist = Instant::now();
        let snapshot = Snapshot {
            queue: GuildQueue {
                history: VecDeque::new(),
                ..self.queue.clone()
            },
            position_ms: millis(
                self.current
                    .as_ref()
                    .map_or(self.resume_at, Current::resume_point),
            ),
            paused: self
                .current
                .as_ref()
                .map_or(self.pending_pause, Current::paused),
            volume: self.volume,
            voice_channel: self.watchdog.channel().map(ChannelId::get),
        };
        let (guild, now) = (self.guild.get(), unix_ms());
        store.submit("queue snapshot", move |conn| {
            crate::db::queue::save(conn, guild, &snapshot, now)
        });
    }

    /// Once a second while a track plays: SponsorBlock skips and the periodic snapshot.
    async fn on_tick(&mut self) {
        if self.loading {
            return;
        }
        self.prefetch_next().await;
        let Some(current) = self.current.as_ref() else {
            return;
        };
        if !current.paused()
            && let Some(target) = sponsorblock::skip_target(
                &self.segments,
                current.position().as_secs_f64(),
                self.sponsor_ignore_until,
            )
        {
            let end = current.duration.map(|d| d.as_secs_f64());
            if end.is_some_and(|end| target >= end - 1.0) {
                // The segment runs to the end: the song is over.
                if let Some(done) = self.queue.current.clone() {
                    self.finished(&done, false);
                }
                self.stop_track().await;
                self.next_item(true).await;
                self.persist();
            } else {
                self.sponsor_ignore_until = target;
                self.load(Duration::from_secs_f64(target), false).await;
            }
            return;
        }
        if self.last_persist.elapsed() >= PERSIST_EVERY {
            self.persist();
        }
    }

    async fn on_idle(&mut self) {
        self.idle_deadline = None;
        if self.ready() && self.current.is_none() && !self.loading && !self.autoplaying {
            let minutes = self.settings.idle_leave_seconds.div_ceil(60);
            tracing::info!(guild = %self.guild, "idle; leaving voice");
            self.drive(Input::Leave).await;
            self.persist();
            self.announce(format!(
                "Left the voice channel after {minutes} min without music."
            ));
        }
    }

    fn humans(&self, channel: ChannelId) -> Option<usize> {
        self.audience
            .get()
            .and_then(|count| count(self.guild, channel))
    }

    /// After every event: pauses when the bot's channel empties (leaving after
    /// [`ALONE_GRACE`] unless the guild is 24/7), resumes when someone returns, and rejoins
    /// the channel it left once someone is back there.
    async fn check_audience(&mut self) {
        if let Some(away) = self.away {
            if self.humans(away.channel).is_some_and(|n| n > 0) {
                self.come_back(away).await;
            }
            return;
        }
        let Some(channel) = self.watchdog.channel() else {
            self.alone = false;
            self.alone_deadline = None;
            self.alone_paused = false;
            return;
        };
        if !self.ready() {
            return;
        }
        let Some(humans) = self.humans(channel) else {
            return;
        };
        if humans == 0 && !self.alone {
            tracing::info!(guild = %self.guild, "voice channel emptied; pausing");
            self.alone = true;
            if !self.settings.stay_24_7 {
                self.alone_deadline = Some(Instant::now() + ALONE_GRACE);
            }
            self.alone_paused = self.pause_for_absence(true).await;
        } else if humans > 0 && self.alone {
            self.alone = false;
            self.alone_deadline = None;
            if std::mem::take(&mut self.alone_paused) {
                tracing::info!(guild = %self.guild, "a listener came back; resuming");
                self.pause_for_absence(false).await;
            }
        }
    }

    /// Pauses (or resumes) whatever plays or loads; true when it changed something.
    async fn pause_for_absence(&mut self, pause: bool) -> bool {
        match self.current.as_ref() {
            Some(current) if current.paused() != pause => self.pause_track(pause).await,
            Some(_) => false,
            None if self.loading && self.pending_pause != pause => {
                self.pending_pause = pause;
                true
            }
            None => false,
        }
    }

    /// The channel stayed empty for the grace period: leave it, keeping the queue and the
    /// position, and come back when someone joins it.
    async fn on_alone(&mut self) {
        self.alone_deadline = None;
        let Some(channel) = self.watchdog.channel() else {
            return;
        };
        if !self.ready() || self.humans(channel) != Some(0) {
            return;
        }
        let user_paused = !self.alone_paused
            && self
                .current
                .as_ref()
                .map_or(self.pending_pause, Current::paused);
        self.alone = false;
        self.alone_paused = false;
        let resumable = self.queue.current.is_some() || !self.queue.upcoming.is_empty();
        tracing::info!(guild = %self.guild, "voice channel stayed empty; leaving");
        self.halt();
        self.pending_pause = false;
        self.drive(Input::Leave).await;
        self.persist();
        if resumable {
            self.away = Some(Away {
                channel,
                paused: user_paused,
            });
            self.announce(
                "Everyone left, so I paused and left the voice channel. I'll be back when someone joins.",
            );
        }
    }

    /// Someone joined the channel the player left: rejoin and continue where it stopped.
    async fn come_back(&mut self, away: Away) {
        self.away = None;
        tracing::info!(guild = %self.guild, "a listener joined; rejoining voice");
        match self.join(away.channel).await {
            Ok(_) => {
                if self.queue.current.is_some() {
                    self.pending_pause = away.paused;
                }
                self.kick_off().await;
                self.persist();
            }
            Err(text) => self.announce(text),
        }
    }

    fn status(&self) -> Status {
        let active = self.current.is_some() || self.loading;
        let now = self.queue.current.clone().filter(|_| active);
        Status {
            phase: self.watchdog.phase(),
            channel: self.watchdog.channel(),
            playing: now.as_ref().map(|e| e.title.clone()),
            paused: self
                .current
                .as_ref()
                .map_or(self.pending_pause, Current::paused),
            volume_percent: self.volume,
            loading: self.loading,
            live: self.current.as_ref().is_some_and(|c| c.live),
            position_ms: millis(
                self.current
                    .as_ref()
                    .map_or(Duration::ZERO, Current::position),
            ),
            position_at: self.current.as_ref().map(|_| Instant::now()),
            duration_ms: self
                .current
                .as_ref()
                .and_then(|c| c.duration)
                .or_else(|| now.as_ref().and_then(Entry::duration))
                .map(millis),
            now,
            loop_mode: self.queue.loop_mode,
            autoplay: self.autoplay,
            upcoming: self.queue.upcoming.len(),
            votes: self.voters.len(),
            votes_needed: self.votes_needed,
        }
    }

    async fn on_backend(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::TrackEnded { track, position } => {
                self.on_track_stopped(track, position, None).await;
            }
            BackendEvent::TrackErrored {
                track,
                message,
                position,
            } => {
                self.on_track_stopped(track, position, Some(message)).await;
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

    /// The current track stopped by itself: the next item, or a restart at the songbird-
    /// reported position when it stopped early (expired URL, 403, decoder error).
    async fn on_track_stopped(
        &mut self,
        track: TrackId,
        position: Option<Duration>,
        error: Option<String>,
    ) {
        if !self.current.as_ref().is_some_and(|c| c.track == track) {
            return; // a replaced track's late event
        }
        let Some(current) = self.current.take() else {
            return;
        };
        if self.loading {
            return; // a seek or restart replaces it
        }
        let at = position.map_or_else(|| current.position(), |p| current.spec.start + p);
        let premature = error.is_some()
            || current.live
            || current.duration.is_some_and(|d| at + PREMATURE_SLACK < d);
        let Some(entry) = self.queue.current.clone() else {
            return;
        };
        let listened = Some(listened_ms(at, current.duration));
        if !premature || at >= PLAYED_ENOUGH {
            self.failed_in_row = 0;
        }
        if !premature {
            self.record_finished(&entry, false, listened);
            self.next_item(true).await;
            self.persist();
            return;
        }
        tracing::warn!(
            guild = %self.guild,
            at_ms = millis(at),
            retries = self.retries,
            "track stopped early: {}",
            error.as_deref().unwrap_or("ended before its duration")
        );
        if self.retries < MAX_RETRIES {
            self.retries += 1;
            self.pending_pause = current.paused();
            // A fresh URL: the old one expired or was refused (403).
            self.load(at, true).await;
        } else if !self.switched && self.services.sources.avoid(&entry) {
            // This upload keeps being refused here: play another upload of the song.
            self.switched = true;
            self.retries = 0;
            self.pending_pause = current.paused();
            self.load(at, true).await;
        } else {
            self.announce(format!(
                "Skipped {}: the stream kept failing.",
                bold(&entry.title)
            ));
            self.record_finished(&entry, true, listened);
            // Never looped back: an item that keeps failing would be retried forever.
            self.queue.drop_current();
            self.after_failed_item().await;
            self.persist();
        }
    }

    /// After an item was skipped because it could not play: the next item, unless
    /// [`MAX_FAILED_IN_ROW`] items in a row failed. Then the next item becomes current without
    /// loading and the player waits for `/resume`, keeping the rest of the queue.
    async fn after_failed_item(&mut self) {
        self.failed_in_row += 1;
        if self.failed_in_row < MAX_FAILED_IN_ROW || self.queue.upcoming.is_empty() {
            self.next_item(false).await;
            return;
        }
        self.failed_in_row = 0;
        tracing::error!(
            guild = %self.guild,
            "{MAX_FAILED_IN_ROW} items in a row could not play; playback stopped"
        );
        self.current = None;
        self.queue.advance(false);
        self.begin_item();
        self.halt();
        self.announce(format!(
            "Playback stopped: {MAX_FAILED_IN_ROW} songs in a row could not be streamed \
             (YouTube may be refusing the bot). The rest of the queue is kept; \
             try /resume in a few minutes."
        ));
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
        let resume_at = self.current.as_ref().map(Current::resume_point);
        tracing::warn!(guild = %self.guild, "voice dropped: {}", cause.describe());
        if self.connected() && self.removed_from_voice(cause).await {
            tracing::info!(guild = %self.guild, "removed from voice; leaving");
            self.halt();
            self.drive(Input::Removed(cause)).await;
            self.persist();
            return;
        }
        match self.drive(Input::Disconnected(cause)).await {
            Some(Ok(())) => {
                if let (Some(current), Some(at)) = (self.current.take(), resume_at) {
                    self.pending_pause = current.paused();
                    let spec = current.spec.starting_at(at);
                    if self
                        .play_spec(spec, current.live, current.duration)
                        .await
                        .is_err()
                    {
                        self.pending_pause = false;
                        self.resume_at = at;
                    }
                }
            }
            Some(Err(_)) => self.halt(),
            None => {}
        }
    }
}
