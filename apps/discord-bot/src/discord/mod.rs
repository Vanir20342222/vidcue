//! Discord gateway and slash commands (serenity 0.12 + poise 0.7).
//!
//! Commands are registered per allowlisted guild (instant updates, nothing global), and
//! a global check refuses every other guild and DMs.

mod commands;
mod voice;

use std::sync::Arc;
use std::time::Instant;

use anyhow::Context as _;
use poise::serenity_prelude as serenity;
use songbird::SerenityInit as _;

use crate::config::{Config, Secret};
use crate::player::Players;
use crate::player::backend::SongbirdBackend;
use crate::player::watchdog::Policy;
use crate::state::Health;

pub type Error = anyhow::Error;
pub type Context<'a> = poise::Context<'a, Data, Error>;
pub type Command = poise::Command<Data, Error>;

pub struct Data {
    pub config: Arc<Config>,
    pub health: Arc<Health>,
    pub players: Arc<Players<SongbirdBackend>>,
    pub started: Instant,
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
        voice::stop(),
        voice::pause(),
        voice::resume(),
        voice::volume(),
        voice::play_file(),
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
) -> (Arc<songbird::Songbird>, Arc<Players<SongbirdBackend>>) {
    // Connect retries belong to the watchdog, so songbird gives up quickly with the real cause.
    let songbird =
        songbird::Songbird::serenity_from_config(crate::player::backend::songbird_config());
    let backend = SongbirdBackend::new(songbird.clone(), config.ffmpeg.clone());
    let players = Players::new(Arc::new(backend), Policy::new(config.voice_settle), health);
    (songbird, Arc::new(players))
}

/// Builds the client. Run it with `client.start()`; stop it through its shard manager.
pub async fn client(
    config: Arc<Config>,
    health: Arc<Health>,
    token: &Secret,
) -> anyhow::Result<serenity::Client> {
    let (songbird, players) = voice(&config, health.clone());
    let options = poise::FrameworkOptions {
        commands: commands(),
        command_check: Some(|ctx| {
            Box::pin(async move { Ok(allowed(&ctx.data().config, ctx.guild_id())) })
        }),
        skip_checks_for_owners: false,
        on_error: |error| Box::pin(on_error(error)),
        event_handler: |framework, event| Box::pin(on_event(event, framework.user_data)),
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
                register_all(&ctx.http, &setup_config, &framework.options().commands).await;
                Ok(Data {
                    config: setup_config,
                    health,
                    players,
                    started: Instant::now(),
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

fn allowed(config: &Config, guild: Option<serenity::GuildId>) -> bool {
    config.guild_allowed(guild.map(|g| g.get()))
}

async fn on_event(event: &serenity::FullEvent, data: &Data) -> Result<(), Error> {
    match event {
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
                "stop",
                "pause",
                "resume",
                "volume",
                "play-file"
            ]
        );
        assert!(
            commands
                .iter()
                .all(|c| c.guild_only && c.slash_action.is_some())
        );
    }
}
