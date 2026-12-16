//! `/upload`: add an audio file to the server library from Discord, with the same checks as
//! the dashboard upload. DJs only, like the dashboard.

use poise::serenity_prelude as serenity;

use super::music::{Need, add, gate, library_entry, reply};
use super::{Context, Error};
use crate::player::queue::Position;

/// Upload an audio file to the library (DJs).
#[poise::command(slash_command, guild_only)]
pub async fn upload(
    ctx: Context<'_>,
    #[description = "Audio file (mp3, flac, ogg, opus, m4a, wav…)"] file: serenity::Attachment,
    #[description = "Play it after uploading"] play: Option<bool>,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    if !ctl.caller.dj {
        return reply(ctx, "Only DJs can upload.", true).await;
    }
    if u64::from(file.size) > crate::web::upload::MAX_BYTES {
        return reply(ctx, "Files can be at most 95 MB.", true).await;
    }
    ctx.defer().await?;
    let bytes = match file.download().await {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::warn!("attachment download failed: {err}");
            return reply(ctx, "Could not download that file from Discord.", true).await;
        }
    };
    let config = ctx.data().config.clone();
    let name = match crate::web::upload::ingest_bytes(&config, &file.filename, bytes).await {
        Ok(name) => name,
        Err(text) => return reply(ctx, text, true).await,
    };
    let (guild, user) = (ctl.caller.guild.get(), ctx.author().id.get());
    let detail = serde_json::json!({ "file": name, "via": "discord" });
    ctx.data().store.submit("audit", move |conn| {
        crate::db::web::audit(conn, Some(guild), Some(user), "upload", &detail)
    });
    let entry = library_entry(&name, user);
    let title = entry.title.clone();
    if play.unwrap_or(false) {
        match add(
            ctx.data(),
            &ctl,
            ctx.channel_id(),
            vec![entry],
            Position::End,
            false,
        )
        .await
        {
            Ok(text) => reply(ctx, format!("Uploaded “{title}”. {text}"), false).await,
            Err(text) => reply(ctx, format!("Uploaded “{title}”, but: {text}"), true).await,
        }
    } else {
        reply(
            ctx,
            format!("Uploaded “{title}” to the library. Play it with /play library:{name}"),
            false,
        )
        .await
    }
}
