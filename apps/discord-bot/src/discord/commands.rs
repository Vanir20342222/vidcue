//! DC1 commands. Music, radio, library, playlist and video commands follow in DC3+.

use super::{Context, Error};

/// Gateway latency and the running version.
#[poise::command(slash_command, guild_only)]
pub async fn ping(ctx: Context<'_>) -> Result<(), Error> {
    let latency = ctx.ping().await;
    let uptime = ctx.data().started.elapsed().as_secs();
    let reply = poise::CreateReply::default()
        .content(ping_text(latency.as_millis(), uptime))
        .ephemeral(true);
    ctx.send(reply).await?;
    Ok(())
}

/// A private link to this server's dashboard.
#[poise::command(slash_command, guild_only)]
pub async fn dashboard(ctx: Context<'_>) -> Result<(), Error> {
    let guild = ctx
        .guild_id()
        .ok_or_else(|| anyhow::anyhow!("guild only"))?;
    let url = ctx.data().config.dashboard_url(guild.get());
    let reply = poise::CreateReply::default()
        .content(format!("<{url}>"))
        .ephemeral(true);
    ctx.send(reply).await?;
    Ok(())
}

fn ping_text(latency_ms: u128, uptime_s: u64) -> String {
    // Zero means the shard has not measured a heartbeat yet.
    let latency = if latency_ms == 0 {
        "measuring".to_owned()
    } else {
        format!("{latency_ms} ms")
    };
    format!(
        "Pong · {latency} · up {} · dcbot {}",
        format_uptime(uptime_s),
        env!("CARGO_PKG_VERSION")
    )
}

fn format_uptime(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        s => format!("{}d {}h", s / 86_400, s % 86_400 / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_text_shows_latency_uptime_and_version() {
        let text = ping_text(42, 3_725);
        assert!(text.contains("42 ms"), "{text}");
        assert!(text.contains("up 1h 2m"), "{text}");
        assert!(text.ends_with(env!("CARGO_PKG_VERSION")), "{text}");
        assert!(ping_text(0, 5).contains("measuring"));
    }

    #[test]
    fn uptime_units() {
        assert_eq!(format_uptime(59), "59s");
        assert_eq!(format_uptime(61), "1m");
        assert_eq!(format_uptime(90_061), "1d 1h");
    }
}
