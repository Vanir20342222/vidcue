//! dcbot: Vidcue's Discord bot and guild dashboard (milestone track DC, see
//! docs/discord-bot/PLAN.md). DC1 is the skeleton: config, database, `/ping`,
//! `/dashboard` and `/healthz`. DC2 adds DAVE voice: songbird behind `AudioBackend`, the
//! guild player actor, the join watchdog and `dcbot soak-voice`. DC3 adds YouTube / YouTube
//! Music playback, the persistent guild queue and the music command set.

mod check;
mod config;
mod db;
mod discord;
mod keys;
mod library;
mod player;
mod soak;
mod state;
#[cfg(test)]
mod test_http;
mod web;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use clap::{Parser, Subcommand};

use crate::config::{Config, Secrets};
use crate::state::Health;

#[derive(Parser)]
#[command(name = "dcbot", version, about = "Vidcue Discord bot and dashboard")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the bot and the web server.
    Serve,
    /// Create or upgrade the database, then exit.
    Migrate {
        /// Database file (default: DCBOT_DB, or /var/lib/dcbot/dcbot.db).
        #[arg(long, env = "DCBOT_DB")]
        db: Option<PathBuf>,
    },
    /// Print a new 32-byte base64 secret.key, or write it to a new file with mode 0600.
    GenKey {
        /// Write to this path instead of stdout. Refuses to overwrite.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Register slash commands in every allowlisted guild, then exit.
    Register,
    /// Validate the environment and list which credentials are present (never their values).
    CheckConfig,
    /// Live DAVE gate (plan DC2): repeat join, play a local file, leave; one JSON line per cycle.
    SoakVoice(soak::SoakArgs),
    /// Import links like /play and check that every song plays here (match, stream, audio).
    CheckSongs(check::CheckArgs),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,serenity=warn".into()),
        )
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_writer(std::io::stderr)
        .init();

    match Cli::parse().command {
        Command::GenKey { out: None } => println!("{}", keys::generate()),
        Command::GenKey { out: Some(path) } => {
            keys::write_new(&path)?;
            eprintln!("Wrote {}", path.display());
        }
        Command::Migrate { db } => {
            let path = db.unwrap_or_else(|| PathBuf::from(config::DEFAULT_DB));
            let mut conn = db::open(&path)?;
            let version = db::migrate(&mut conn)?;
            println!("Database {} is at schema {version}.", path.display());
        }
        Command::CheckConfig => check_config()?,
        Command::Register => {
            let config = Config::from_env()?;
            let secrets = Secrets::load()?;
            discord::register_once(&config, secrets.require_bot_token()?).await?;
        }
        Command::Serve => serve().await?,
        Command::CheckSongs(args) => check::run(Config::from_env()?, args).await?,
        Command::SoakVoice(args) => {
            let config = Config::from_env()?;
            let secrets = Secrets::load()?;
            soak::run(config, secrets.require_bot_token()?, args).await?;
        }
    }
    Ok(())
}

fn check_config() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let secrets = Secrets::load()?;
    println!("{config:#?}");
    let present = |s: &Option<config::Secret>| if s.is_some() { "present" } else { "MISSING" };
    println!(
        "credential {}: {}",
        config::CRED_BOT_TOKEN,
        present(&secrets.bot_token)
    );
    println!(
        "credential {}: {}",
        config::CRED_OAUTH_SECRET,
        present(&secrets.oauth_client_secret)
    );
    println!(
        "credential {}: {}",
        config::CRED_SECRET_KEY,
        present(&secrets.secret_key)
    );
    if let Some(key) = &secrets.secret_key {
        keys::decode(key.expose()).context("secret.key")?;
    }
    secrets.require_bot_token()?;
    println!("Configuration OK.");
    Ok(())
}

/// How long a stop waits for the players to save (a player that is joining voice answers late).
const SAVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

async fn serve() -> anyhow::Result<()> {
    let config = Arc::new(Config::from_env()?);
    let secrets = Secrets::load()?;
    let token = secrets.require_bot_token()?.clone();

    let db_path = config.db_path.clone();
    let (conn, version) = tokio::task::spawn_blocking(move || {
        let mut conn = db::open(&db_path)?;
        let version = db::migrate(&mut conn)?;
        anyhow::Ok((conn, version))
    })
    .await??;
    tracing::info!(version, "database ready");
    let store = db::Store::spawn(conn)?;

    let health = Arc::new(Health::default());
    let link = web::access::LinkCell::default();
    let oauth = web::auth::OAuth::discord(
        config.discord_client_id,
        secrets.oauth_client_secret.clone(),
        &config.public_url,
    )?;
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let web_state = web::WebState::new(
        health.clone(),
        stop_rx.clone(),
        config.clone(),
        store.clone(),
        link.clone(),
        oauth,
    );
    // Bind before spawning: a taken or invalid address fails startup (and systemd restarts us).
    let listener = web::bind(config.bind).await?;
    let mut web_stop = stop_rx;
    let mut web_task = tokio::spawn(web::serve(listener, web_state, async move {
        let _ = web_stop.wait_for(|stop| *stop).await;
    }));

    let bot = link.clone();
    let mut client = discord::client(config.clone(), health.clone(), &token, store, link).await?;
    let shards = client.shard_manager.clone();
    let mut discord_task = tokio::spawn(async move { client.start().await });

    // Any of the three ending stops the process with its reason; a failed web server must not
    // leave a bot running without /healthz.
    let mut web_done = false;
    let outcome = tokio::select! {
        signal = shutdown_signal() => signal.map(|name| tracing::info!("{name} received, stopping")),
        result = &mut discord_task => Err(match result {
            Ok(Ok(())) => anyhow::anyhow!("Discord client stopped"),
            Ok(Err(err)) => anyhow::Error::new(err).context("Discord client failed"),
            Err(err) => anyhow::Error::new(err).context("Discord task panicked"),
        }),
        result = &mut web_task => {
            web_done = true;
            Err(match result {
                Ok(Ok(())) => anyhow::anyhow!("web server stopped"),
                Ok(Err(err)) => err.context("web server failed"),
                Err(err) => anyhow::Error::new(err).context("web task panicked"),
            })
        }
    };
    let _ = stop_tx.send(true);
    // Before the gateway closes: losing the voice connection would change what is saved.
    if let Some(bot) = bot.get()
        && tokio::time::timeout(SAVE_TIMEOUT, bot.players.save_all())
            .await
            .is_err()
    {
        tracing::warn!("a player was busy; its last periodic snapshot is used after the restart");
    }
    shards.shutdown_all().await;
    health.set_gateway_connected(false);
    if !web_done {
        let stopped = match web_task.await {
            Ok(result) => result.context("web server failed"),
            Err(err) => Err(anyhow::Error::new(err).context("web task panicked")),
        };
        if let Err(err) = stopped {
            // Report the first failure; log a later one instead of hiding the cause.
            if outcome.is_err() {
                tracing::error!("{err:#}");
            } else {
                return Err(err);
            }
        }
    }
    outcome
}

async fn shutdown_signal() -> anyhow::Result<&'static str> {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r.map(|()| "SIGINT").map_err(Into::into),
        _ = term.recv() => Ok("SIGTERM"),
    }
}
