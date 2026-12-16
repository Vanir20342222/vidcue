//! `dcbot soak-voice`: the scripted live DAVE gate for milestone DC2 (plan §9).
//!
//! Each cycle joins a voice channel through the same guild player and watchdog the bot uses,
//! plays a local file for a fixed time, then leaves. One JSON line per cycle records the
//! connect time, watchdog retries and every driver/membership event, so a human listener's
//! audibility log can be matched cycle by cycle. This is never run in CI.

use std::io::Write as _;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, ensure};
use poise::serenity_prelude as serenity;
use serde::Serialize;
use serenity::{ChannelId, GuildId};
use songbird::SerenityInit as _;
use tokio::sync::oneshot;

use crate::config::{Config, Secret};
use crate::library;
use crate::player::watchdog::{DiagEntry, DiagEvent, Phase};
use crate::player::{Players, backend::SongbirdBackend};
use crate::state::Health;

#[derive(clap::Args, Debug)]
pub struct SoakArgs {
    /// Guild id (must be in DCBOT_GUILD_ALLOWLIST).
    #[arg(long)]
    guild: NonZeroU64,
    /// Voice channel id to join.
    #[arg(long)]
    channel: NonZeroU64,
    /// Audio file: a name under <DCBOT_LIBRARY>/global, or an absolute path.
    #[arg(long)]
    file: PathBuf,
    /// Number of join → play → leave cycles.
    #[arg(long, default_value_t = 50)]
    cycles: u32,
    /// Seconds to play per cycle.
    #[arg(long, default_value_t = 30)]
    seconds: u64,
    /// Seconds to wait between cycles (after leaving).
    #[arg(long, default_value_t = 3)]
    gap: u64,
    /// JSON lines output, appended to.
    #[arg(long)]
    out: PathBuf,
}

/// One line of the soak log. Holds no ids or tokens: the file can be attached to the evidence.
#[derive(Debug, Serialize)]
pub struct CycleRecord {
    pub cycle: u32,
    pub started_unix_ms: u64,
    /// Joined and the file started.
    pub ok: bool,
    pub connect_ms: Option<u64>,
    /// Joins beyond the first during the join.
    pub join_rejoins: Option<u32>,
    /// Watchdog recoveries while playing (driver dropped mid-track).
    pub play_rejoins: u32,
    pub member_joins: u32,
    pub played_ms: u64,
    /// The track had stopped before the cycle's play time was up.
    pub ended_early: bool,
    pub phase_after_play: &'static str,
    pub error: Option<String>,
    pub events: Vec<DiagEntry>,
}

impl CycleRecord {
    /// Needed at least one rejoin anywhere in the cycle (the plan's "≤2 cycles" budget).
    pub fn needed_rejoin(&self) -> bool {
        self.join_rejoins.unwrap_or(0) > 0 || self.play_rejoins > 0
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub cycles: u32,
    pub failed: u32,
    pub needed_rejoin: u32,
    pub ended_early: u32,
    pub with_member_join: u32,
}

pub fn summarize(records: &[CycleRecord]) -> Summary {
    let count = |f: &dyn Fn(&CycleRecord) -> bool| {
        u32::try_from(records.iter().filter(|r| f(r)).count()).unwrap_or(u32::MAX)
    };
    Summary {
        cycles: u32::try_from(records.len()).unwrap_or(u32::MAX),
        failed: count(&|r| !r.ok),
        needed_rejoin: count(&|r| r.needed_rejoin()),
        ended_early: count(&|r| r.ended_early),
        with_member_join: count(&|r| r.member_joins > 0),
    }
}

/// Counts recoveries (join attempts after the player became ready) and member joins.
fn play_counts(events: &[DiagEntry]) -> (u32, u32) {
    let mut recoveries = 0;
    let mut members = 0;
    for entry in events {
        match entry.event {
            DiagEvent::Disconnected { cause } if entry.phase == "ready" => {
                if cause != crate::player::watchdog::Cause::Requested {
                    recoveries += 1;
                }
            }
            DiagEvent::MemberJoined => members += 1,
            _ => {}
        }
    }
    (recoveries, members)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn resolve_file(config: &Config, file: &Path) -> anyhow::Result<PathBuf> {
    if file.is_absolute() {
        let path = file
            .canonicalize()
            .with_context(|| format!("{}", file.display()))?;
        ensure!(path.is_file(), "{} is not a file", path.display());
        Ok(path)
    } else {
        let name = file.to_str().context("file name is not UTF-8")?;
        library::resolve(&config.global_library(), name)
            .map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))
    }
}

struct Handler {
    players: Arc<Players<SongbirdBackend>>,
    ready: Mutex<Option<oneshot::Sender<()>>>,
}

#[serenity::async_trait]
impl serenity::EventHandler for Handler {
    async fn ready(&self, _ctx: serenity::Context, ready: serenity::Ready) {
        self.players.set_bot_user(ready.user.id);
        if let Some(tx) = self.ready.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(());
        }
    }

    async fn voice_state_update(
        &self,
        _ctx: serenity::Context,
        old: Option<serenity::VoiceState>,
        new: serenity::VoiceState,
    ) {
        if let Some(guild) = new.guild_id {
            let old_channel = old.as_ref().and_then(|o| o.channel_id);
            self.players
                .voice_state_update(guild, new.user_id, old_channel, new.channel_id);
        }
    }
}

pub async fn run(config: Config, token: &Secret, args: SoakArgs) -> anyhow::Result<()> {
    ensure!(
        config.guild_allowed(Some(args.guild.get())),
        "--guild is not in DCBOT_GUILD_ALLOWLIST"
    );
    ensure!(
        args.cycles > 0 && args.seconds > 0,
        "--cycles and --seconds must be positive"
    );
    let file = resolve_file(&config, &args.file)?;
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&args.out)
        .with_context(|| format!("open {}", args.out.display()))?;

    let health = Arc::new(Health::default());
    let (songbird, players) = crate::discord::voice(&config, health, Default::default());
    let (ready_tx, ready_rx) = oneshot::channel();
    let handler = Handler {
        players: players.clone(),
        ready: Mutex::new(Some(ready_tx)),
    };
    let mut client = serenity::ClientBuilder::new(token.expose(), crate::discord::intents())
        .application_id(serenity::ApplicationId::new(config.discord_client_id))
        .event_handler(handler)
        .register_songbird_with(songbird)
        .await
        .context("build Discord client")?;
    let shards = client.shard_manager.clone();
    let gateway = tokio::spawn(async move { client.start().await });
    tokio::time::timeout(Duration::from_secs(30), ready_rx)
        .await
        .context("gateway not ready within 30 s")?
        .context("client stopped before ready")?;

    let guild = GuildId::from(args.guild);
    let channel = ChannelId::from(args.channel);
    let player = players.get(guild);
    let mut records = Vec::new();
    let interrupted = tokio::select! {
        () = async {
            for cycle in 1..=args.cycles {
                let record = run_cycle(&player, channel, &file, &args, cycle).await;
                eprintln!(
                    "cycle {cycle}/{}: {} connect={:?} ms join_rejoins={:?} play_rejoins={} members={}{}",
                    args.cycles,
                    if record.ok { "ok" } else { "FAILED" },
                    record.connect_ms,
                    record.join_rejoins,
                    record.play_rejoins,
                    record.member_joins,
                    record.error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default(),
                );
                if let Err(err) = serde_json::to_writer(&mut out, &record)
                    .map_err(anyhow::Error::from)
                    .and_then(|()| out.write_all(b"\n").map_err(Into::into))
                    .and_then(|()| out.flush().map_err(Into::into))
                {
                    eprintln!("could not write {}: {err:#}", args.out.display());
                }
                records.push(record);
                if cycle < args.cycles {
                    tokio::time::sleep(Duration::from_secs(args.gap)).await;
                }
            }
        } => false,
        _ = tokio::signal::ctrl_c() => true,
    };
    let _ = player.leave().await;
    shards.shutdown_all().await;
    gateway.abort();

    let summary = summarize(&records);
    eprintln!(
        "{}summary: {}",
        if interrupted { "interrupted; " } else { "" },
        serde_json::to_string(&summary)?
    );
    Ok(())
}

async fn run_cycle(
    player: &crate::player::PlayerHandle,
    channel: ChannelId,
    file: &Path,
    args: &SoakArgs,
    cycle: u32,
) -> CycleRecord {
    let mut record = CycleRecord {
        cycle,
        started_unix_ms: unix_ms(),
        ok: false,
        connect_ms: None,
        join_rejoins: None,
        play_rejoins: 0,
        member_joins: 0,
        played_ms: 0,
        ended_early: false,
        phase_after_play: "idle",
        error: None,
        events: Vec::new(),
    };
    let _ = player.take_diagnostics().await;
    match player.join(channel).await {
        Ok(report) => {
            record.connect_ms = Some(report.connect_ms);
            record.join_rejoins = Some(report.rejoins);
            eprintln!("cycle {cycle}: joined; listener, note whether audio is audible");
            match player.play_file(file.to_path_buf()).await {
                Ok(()) => {
                    record.ok = true;
                    let started = tokio::time::Instant::now();
                    tokio::time::sleep(Duration::from_secs(args.seconds)).await;
                    record.played_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    if let Ok(status) = player.status().await {
                        record.phase_after_play = status.phase.name();
                        record.ended_early =
                            status.playing.is_none() || status.phase != Phase::Ready;
                    }
                }
                Err(text) => record.error = Some(text),
            }
        }
        Err(text) => record.error = Some(text),
    }
    let _ = player.leave().await;
    record.events = player.take_diagnostics().await.unwrap_or_default();
    let (recoveries, members) = play_counts(&record.events);
    record.play_rejoins = recoveries;
    record.member_joins = members;
    record
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::watchdog::Cause;

    fn record(cycle: u32) -> CycleRecord {
        CycleRecord {
            cycle,
            started_unix_ms: 1,
            ok: true,
            connect_ms: Some(1700),
            join_rejoins: Some(0),
            play_rejoins: 0,
            member_joins: 0,
            played_ms: 30_000,
            ended_early: false,
            phase_after_play: "ready",
            error: None,
            events: vec![],
        }
    }

    fn entry(phase: &'static str, event: DiagEvent) -> DiagEntry {
        DiagEntry {
            at_ms: 0,
            phase,
            event,
        }
    }

    #[test]
    fn play_counts_only_unrequested_drops_while_ready() {
        let events = [
            entry("connecting", DiagEvent::JoinAttempt { attempt: 1 }),
            entry(
                "ready",
                DiagEvent::Disconnected {
                    cause: Cause::DaveRequired,
                },
            ),
            entry(
                "ready",
                DiagEvent::Disconnected {
                    cause: Cause::Requested,
                },
            ),
            entry("idle", DiagEvent::Disconnected { cause: Cause::Io }),
            entry("ready", DiagEvent::MemberJoined),
            entry("ready", DiagEvent::MemberLeft),
        ];
        assert_eq!(play_counts(&events), (1, 1));
    }

    #[test]
    fn summary_counts_the_gate_criteria() {
        let mut failed = record(2);
        failed.ok = false;
        failed.join_rejoins = Some(2);
        failed.error = Some("Could not join voice after 3 tries".into());
        let mut rejoined = record(3);
        rejoined.play_rejoins = 1;
        rejoined.member_joins = 1;
        let mut early = record(4);
        early.ended_early = true;
        let summary = summarize(&[record(1), failed, rejoined, early]);
        assert_eq!(
            summary,
            Summary {
                cycles: 4,
                failed: 1,
                needed_rejoin: 2,
                ended_early: 1,
                with_member_join: 1,
            }
        );
    }

    #[test]
    fn zero_ids_are_refused_while_parsing() {
        use clap::Parser as _;
        #[derive(clap::Parser)]
        struct Cli {
            #[command(flatten)]
            soak: SoakArgs,
        }
        let parse = |guild: &str, channel: &str| {
            Cli::try_parse_from([
                "soak-voice",
                "--guild",
                guild,
                "--channel",
                channel,
                "--file",
                "soak.opus",
                "--out",
                "soak.jsonl",
            ])
        };
        assert!(parse("100000000000000001", "0").is_err());
        assert!(parse("0", "100000000000000011").is_err());
        let ok = parse("100000000000000001", "100000000000000011").unwrap();
        assert_eq!(ok.soak.channel.get(), 100000000000000011);
    }

    #[test]
    fn records_hold_no_ids() {
        let mut r = record(1);
        r.events = vec![entry("ready", DiagEvent::MemberJoined)];
        let line = serde_json::to_string(&r).unwrap();
        assert!(!line.contains("100000000000000"), "{line}");
        assert!(line.contains("\"connect_ms\":1700"), "{line}");
        assert!(line.contains("\"kind\":\"member_joined\""), "{line}");
    }
}
