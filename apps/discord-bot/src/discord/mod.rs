//! Discord gateway and slash commands (serenity 0.12 + poise 0.7).
//!
//! Commands are registered per allowlisted guild (instant updates, nothing global), and
//! a global check refuses every other guild and DMs. Buttons and selects go through the
//! global component router (`router.rs`).

mod commands;
mod components;
pub(crate) mod music;
pub(crate) mod nowplaying;
pub(crate) mod perms;
pub(crate) mod playlist;
pub(crate) mod ratelimit;
mod router;
mod upload;
mod views;
pub(crate) mod voice;

use std::sync::Arc;
use std::time::Instant;

use anyhow::Context as _;
use poise::serenity_prelude as serenity;
use songbird::SerenityInit as _;

use crate::config::{Config, Secret};
use crate::db::Store;
use crate::player::backend::SongbirdBackend;
use crate::player::resolve::{Resolver, YtDlpRs};
use crate::player::sources::{Catalog, LiveSources};
use crate::player::watchdog::Policy;
use crate::player::{Announcement, Players, Services};
use crate::state::Health;

pub type Error = anyhow::Error;
pub type Context<'a> = poise::Context<'a, Data, Error>;
pub type Command = poise::Command<Data, Error>;

pub struct Data {
    pub config: Arc<Config>,
    pub health: Arc<Health>,
    pub players: Arc<Players<SongbirdBackend>>,
    pub started: Instant,
    pub catalog: Catalog,
    pub store: Store,
    pub nowplaying: Arc<nowplaying::NowPlaying>,
    pub searches: views::Searches,
    pub suggest: music::SuggestCache,
    /// Network searches and lyrics lookups started from Discord.
    pub limiter: ratelimit::SearchLimiter,
}

/// Non-privileged intents only: the bot needs guilds and voice states, never message content
/// or the member list.
pub fn intents() -> serenity::GatewayIntents {
    serenity::GatewayIntents::GUILDS | serenity::GatewayIntents::GUILD_VOICE_STATES
}

pub fn commands() -> Vec<Command> {
    vec![
        commands::ping(),
        commands::dashboard(),
        voice::join(),
        voice::leave(),
        music::play(),
        music::search(),
        music::pause(),
        music::resume(),
        music::skip(),
        music::voteskip(),
        music::previous(),
        music::replay(),
        music::stop(),
        music::seek(),
        music::volume(),
        music::loop_mode(),
        music::shuffle(),
        music::nowplaying(),
        music::queue(),
        music::remove(),
        music::move_entry(),
        music::clear(),
        music::autoplay(),
        music::lyrics(),
        music::history(),
        music::grab(),
        playlist::playlist(),
        upload::upload(),
    ]
}

fn guild_ids(config: &Config) -> impl Iterator<Item = serenity::GuildId> + '_ {
    config
        .guild_allowlist
        .iter()
        .map(|&id| serenity::GuildId::new(id))
}

/// Registers the command set in every allowlisted guild. Failures are per guild (the bot
/// may not be invited everywhere yet), so one bad guild does not block the others.
pub async fn register_all(http: &serenity::Http, config: &Config, commands: &[Command]) -> usize {
    let mut ok = 0;
    for guild in guild_ids(config) {
        match poise::builtins::register_in_guild(http, commands, guild).await {
            Ok(()) => {
                ok += 1;
                tracing::info!(%guild, count = commands.len(), "registered guild commands");
            }
            Err(err) => tracing::warn!(%guild, "command registration failed: {err}"),
        }
    }
    ok
}

/// `dcbot register`: REST only, no gateway session.
pub async fn register_once(config: &Config, token: &Secret) -> anyhow::Result<()> {
    let http = serenity::Http::new(token.expose());
    http.set_application_id(serenity::ApplicationId::new(config.discord_client_id));
    let total = config.guild_allowlist.len();
    let ok = register_all(&http, config, &commands()).await;
    anyhow::ensure!(ok == total, "registered in {ok} of {total} guilds");
    println!("Registered commands in {ok} guild(s).");
    Ok(())
}

/// songbird plus the guild players that drive it. One per process.
pub fn voice(
    config: &Config,
    health: Arc<Health>,
    services: Services,
) -> (Arc<songbird::Songbird>, Arc<Players<SongbirdBackend>>) {
    // Connect retries belong to the watchdog, so songbird gives up quickly with the real cause.
    let songbird =
        songbird::Songbird::serenity_from_config(crate::player::backend::songbird_config());
    let backend = SongbirdBackend::new(songbird.clone(), config.ffmpeg.clone());
    let players = Players::with_services(
        Arc::new(backend),
        Policy::new(config.voice_settle),
        health,
        services,
    );
    (songbird, Arc::new(players))
}

/// The resolver and catalogue behind `/play`.
pub(crate) fn live_sources(config: &Config, catalog: &Catalog) -> anyhow::Result<Arc<LiveSources>> {
    let visitor_catalog = catalog.clone();
    let resolver = Resolver::new(
        Arc::new(YtDlpRs),
        config.ytdlp.clone(),
        config.node.clone(),
        Box::new(move |music| visitor_catalog.visitor(music)),
    )?
    .with_youtube(config.youtube_cookies.clone(), config.ytdlp_first);
    Ok(Arc::new(LiveSources {
        catalog: catalog.clone(),
        resolver: Arc::new(resolver),
        library_root: config.global_library(),
        bad_videos: Default::default(),
    }))
}

/// Builds the client. Run it with `client.start()`; stop it through its shard manager.
pub async fn client(
    config: Arc<Config>,
    health: Arc<Health>,
    token: &Secret,
    store: Store,
    link: crate::web::access::LinkCell,
) -> anyhow::Result<serenity::Client> {
    let catalog = Catalog::new()?.with_links(
        Arc::new(crate::db::links::DbLinkCache::new(store.clone())),
        config.ytdlp.clone(),
    )?;
    let (announce_tx, announce_rx) = tokio::sync::mpsc::unbounded_channel();
    let services = Services {
        sources: live_sources(&config, &catalog)?,
        store: Some(store.clone()),
        announce: Some(announce_tx),
    };
    let (songbird, players) = voice(&config, health.clone(), services);
    let options = poise::FrameworkOptions {
        commands: commands(),
        command_check: Some(|ctx| {
            Box::pin(async move { Ok(allowed(&ctx.data().config, ctx.guild_id())) })
        }),
        skip_checks_for_owners: false,
        on_error: |error| Box::pin(on_error(error)),
        event_handler: |framework, event| {
            Box::pin(on_event(
                framework.serenity_context,
                event,
                framework.user_data,
            ))
        },
        ..Default::default()
    };
    let setup_config = config.clone();
    let framework = poise::Framework::builder()
        .options(options)
        .setup(move |ctx, ready, framework| {
            Box::pin(async move {
                tracing::info!(user = %ready.user.name, guilds = ready.guilds.len(), "gateway ready");
                health.set_gateway_connected(true);
                players.set_bot_user(ready.user.id);
                players.set_audience(audience(ctx.cache.clone(), ready.user.id));
                register_all(&ctx.http, &setup_config, &framework.options().commands).await;
                let nowplaying = nowplaying::NowPlaying::new(ctx.http.clone());
                let _ = link.set(crate::web::access::BotLink {
                    players: players.clone(),
                    catalog: catalog.clone(),
                    cache: ctx.cache.clone(),
                    http: ctx.http.clone(),
                });
                tokio::spawn(forward_announcements(announce_rx, nowplaying.clone()));
                tokio::spawn(restore_all(
                    players.clone(),
                    store.clone(),
                    setup_config.clone(),
                ));
                Ok(Data {
                    config: setup_config,
                    health,
                    players,
                    started: Instant::now(),
                    catalog,
                    store,
                    nowplaying,
                    searches: views::Searches::default(),
                    suggest: music::SuggestCache::default(),
                    limiter: ratelimit::SearchLimiter::default(),
                })
            })
        })
        .build();
    serenity::ClientBuilder::new(token.expose(), intents())
        .application_id(serenity::ApplicationId::new(config.discord_client_id))
        .framework(framework)
        .register_songbird_with(songbird)
        .await
        .context("build Discord client")
}

/// Humans in a voice channel, read from the gateway cache (see `perms::listeners`).
fn audience(cache: Arc<serenity::Cache>, bot: serenity::UserId) -> crate::player::Audience {
    Arc::new(move |guild, channel| {
        let guild = cache.guild(guild)?;
        let states = guild.voice_states.values().map(|s| {
            let is_bot = s.user_id == bot || s.member.as_ref().is_some_and(|m| m.user.bot);
            (s.user_id, s.channel_id, is_bot)
        });
        Some(perms::listeners(states, Some(channel)).len())
    })
}

async fn forward_announcements(
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Announcement>,
    nowplaying: Arc<nowplaying::NowPlaying>,
) {
    while let Some(Announcement { guild, text }) = rx.recv().await {
        nowplaying.announce(guild, &text).await;
    }
}

/// After a restart: rejoin each allowlisted guild's saved channel and resume its queue at the
/// saved position.
async fn restore_all(players: Arc<Players<SongbirdBackend>>, store: Store, config: Arc<Config>) {
    let saved = match store.call(|conn| crate::db::queue::resumable(conn)).await {
        Ok(saved) => saved,
        Err(err) => {
            tracing::warn!("could not read saved queues: {err:#}");
            return;
        }
    };
    for (guild, channel) in saved {
        if !config.guild_allowed(Some(guild)) {
            continue;
        }
        let player = players.get(serenity::GuildId::new(guild));
        match player.restore(serenity::ChannelId::new(channel)).await {
            Ok(text) => tracing::info!(guild, "restored the queue: {text}"),
            Err(text) => tracing::warn!(guild, "queue not restored: {text}"),
        }
    }
}

fn allowed(config: &Config, guild: Option<serenity::GuildId>) -> bool {
    config.guild_allowed(guild.map(|g| g.get()))
}

async fn on_event(
    ctx: &serenity::Context,
    event: &serenity::FullEvent,
    data: &Data,
) -> Result<(), Error> {
    match event {
        serenity::FullEvent::InteractionCreate {
            interaction: serenity::Interaction::Component(component),
        } => router::on_component(ctx, data, component).await,
        serenity::FullEvent::Ready { .. } | serenity::FullEvent::Resume { .. } => {
            data.health.set_gateway_connected(true);
        }
        serenity::FullEvent::ShardStageUpdate { event } => {
            let connected = event.new == serenity::ConnectionStage::Connected;
            data.health.set_gateway_connected(connected);
            tracing::info!(shard = %event.shard_id, stage = ?event.new, "gateway stage");
        }
        serenity::FullEvent::VoiceStateUpdate { old, new } => {
            if let Some(guild) = new.guild_id {
                let old_channel = old.as_ref().and_then(|o| o.channel_id);
                data.players
                    .voice_state_update(guild, new.user_id, old_channel, new.channel_id);
            }
        }
        serenity::FullEvent::GuildCreate { guild, .. }
            if !data.config.guild_allowed(Some(guild.id.get())) =>
        {
            tracing::warn!(guild = %guild.id, "bot is in a guild that is not allowlisted; ignoring it");
        }
        _ => {}
    }
    Ok(())
}

async fn on_error(error: poise::FrameworkError<'_, Data, Error>) {
    match error {
        poise::FrameworkError::CommandCheckFailed { ctx, .. } => {
            let reply = poise::CreateReply::default()
                .content("dcbot is not enabled here.")
                .ephemeral(true);
            if let Err(err) = ctx.send(reply).await {
                tracing::warn!("could not send refusal: {err}");
            }
        }
        poise::FrameworkError::Command { error, ctx, .. } => {
            tracing::error!(command = %ctx.command().name, "command failed: {error:#}");
            let reply = poise::CreateReply::default()
                .content("Something went wrong.")
                .ephemeral(true);
            let _ = ctx.send(reply).await;
        }
        other => {
            if let Err(err) = poise::builtins::on_error(other).await {
                tracing::warn!("error handler failed: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intents_are_not_privileged() {
        let intents = intents();
        assert!(!intents.is_privileged());
        assert_eq!(
            intents,
            serenity::GatewayIntents::GUILDS | serenity::GatewayIntents::GUILD_VOICE_STATES
        );
    }

    #[test]
    fn command_set_is_guild_only_slash() {
        let commands = commands();
        let names: Vec<&str> = commands.iter().map(|c| c.name.as_ref()).collect();
        assert_eq!(
            names,
            [
                "ping",
                "dashboard",
                "join",
                "leave",
                "play",
                "search",
                "pause",
                "resume",
                "skip",
                "voteskip",
                "previous",
                "replay",
                "stop",
                "seek",
                "volume",
                "loop",
                "shuffle",
                "nowplaying",
                "queue",
                "remove",
                "move",
                "clear",
                "autoplay",
                "lyrics",
                "history",
                "grab",
                "playlist",
                "upload"
            ]
        );
        assert!(
            commands
                .iter()
                .all(|c| c.guild_only && c.slash_action.is_some())
        );
    }
}
