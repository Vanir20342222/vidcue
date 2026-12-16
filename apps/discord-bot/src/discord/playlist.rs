//! `/playlist`: saved playlists per server (plan §3). Anyone may create, save, import and
//! play; changing or deleting a playlist is for its creator and DJs.

use poise::serenity_prelude as serenity;
use serenity::{CreateAutocompleteResponse, CreateEmbed};

use super::music::{Need, add as queue_add, gate, reply, resolve_query};
use super::views;
use super::{Context, Error};
use crate::db::playlists::{self, Info};
use crate::player::queue::{AddedVia, Entry, Position};
use crate::player::sources::SearchSource;
use crate::player::{PlayerHandle, escape_markdown};

const PAGE: usize = 15;
const COLOUR: u32 = 0x1db954;

/// The current item and everything queued after it, in play order.
pub async fn queue_entries(player: &PlayerHandle) -> Vec<Entry> {
    let mut out: Vec<Entry> = player.snapshot().and_then(|s| s.now).into_iter().collect();
    if let Ok(view) = player.queue_page_with_size(0, usize::MAX).await {
        out.extend(view.entries.into_iter().map(|(_, e)| e));
    }
    out
}

fn duration_text(ms: u64) -> String {
    let minutes = ms / 60_000;
    if minutes >= 60 {
        format!("{} h {} min", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

fn may_edit(info: &Info, user: u64, dj: bool) -> bool {
    dj || info.created_by == Some(user)
}

async fn autocomplete_name(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let Some(guild) = ctx.guild_id().map(|g| g.get()) else {
        return CreateAutocompleteResponse::new();
    };
    let lists = ctx
        .data()
        .store
        .call(move |conn| playlists::list(conn, guild))
        .await
        .unwrap_or_default();
    let needle = partial.to_lowercase();
    let choices = lists
        .into_iter()
        .filter(|p| p.name.to_lowercase().contains(&needle))
        .take(25)
        .map(|p| {
            serenity::AutocompleteChoice::new(
                views::clip(&format!("{} ({} songs)", p.name, p.tracks), 100),
                p.name,
            )
        })
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Looks a playlist up by name, replying with a refusal when it does not exist.
async fn named(ctx: Context<'_>, name: &str) -> Result<Option<Info>, Error> {
    let guild = ctx.guild_id().map_or(0, |g| g.get());
    let owned = name.to_owned();
    let found = ctx
        .data()
        .store
        .call(move |conn| playlists::find(conn, guild, &owned))
        .await?;
    if found.is_none() {
        reply(ctx, format!("There is no playlist named “{name}”."), true).await?;
    }
    Ok(found)
}

/// Saved playlists for this server.
#[poise::command(
    slash_command,
    guild_only,
    subcommands(
        "list", "show", "play", "save", "create", "add", "import", "remove", "rename", "delete"
    ),
    subcommand_required
)]
pub async fn playlist(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// All saved playlists.
#[poise::command(slash_command, guild_only)]
async fn list(ctx: Context<'_>) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let guild = ctl.caller.guild.get();
    let lists = ctx
        .data()
        .store
        .call(move |conn| playlists::list(conn, guild))
        .await?;
    if lists.is_empty() {
        return reply(
            ctx,
            "No playlists yet. Use /playlist save to keep the current queue, or /playlist import with a Spotify, Apple Music or YouTube link.",
            true,
        )
        .await;
    }
    let lines: Vec<String> = lists
        .iter()
        .take(40)
        .map(|p| {
            format!(
                "**{}** — {} songs, {}",
                escape_markdown(&p.name),
                p.tracks,
                duration_text(p.duration_ms)
            )
        })
        .collect();
    let embed = CreateEmbed::new()
        .colour(COLOUR)
        .title("Playlists")
        .description(lines.join("\n"));
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
        .await?;
    Ok(())
}

/// The songs in a playlist.
#[poise::command(slash_command, guild_only)]
async fn show(
    ctx: Context<'_>,
    #[description = "Playlist"]
    #[autocomplete = "autocomplete_name"]
    name: String,
    #[description = "Page"]
    #[min = 1]
    page: Option<u32>,
) -> Result<(), Error> {
    if gate(ctx, Need::Member).await?.is_none() {
        return Ok(());
    }
    let Some(info) = named(ctx, &name).await? else {
        return Ok(());
    };
    let id = info.id;
    let items = ctx
        .data()
        .store
        .call(move |conn| playlists::items(conn, id, None, AddedVia::Slash))
        .await?;
    let pages = items.len().div_ceil(PAGE).max(1);
    let page = (page.unwrap_or(1) as usize).clamp(1, pages) - 1;
    let lines: Vec<String> = items
        .iter()
        .enumerate()
        .skip(page * PAGE)
        .take(PAGE)
        .map(|(i, e)| {
            let artist = e
                .artist
                .as_deref()
                .map(|a| format!(" — {}", escape_markdown(a)))
                .unwrap_or_default();
            format!(
                "`{}.` {}{artist}",
                i + 1,
                escape_markdown(&views::clip(&e.title, 80))
            )
        })
        .collect();
    let mut embed = CreateEmbed::new()
        .colour(COLOUR)
        .title(views::clip(&info.name, 200))
        .description(if lines.is_empty() {
            "This playlist is empty.".to_owned()
        } else {
            lines.join("\n")
        })
        .footer(serenity::CreateEmbedFooter::new(format!(
            "{} songs · {} · page {}/{pages}",
            info.tracks,
            duration_text(info.duration_ms),
            page + 1
        )));
    if let Some(art) = info.artwork.as_deref() {
        embed = embed.thumbnail(art);
    }
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
        .await?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum PlayAt {
    #[name = "end of the queue"]
    End,
    #[name = "next"]
    Next,
}

/// Add a playlist to the queue.
#[poise::command(slash_command, guild_only)]
async fn play(
    ctx: Context<'_>,
    #[description = "Playlist"]
    #[autocomplete = "autocomplete_name"]
    name: String,
    #[description = "Shuffle it"] shuffle: Option<bool>,
    #[description = "Where in the queue (default: end)"] position: Option<PlayAt>,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Listener).await? else {
        return Ok(());
    };
    let Some(info) = named(ctx, &name).await? else {
        return Ok(());
    };
    ctx.defer().await?;
    let (id, user) = (info.id, ctx.author().id.get());
    let items = ctx
        .data()
        .store
        .call(move |conn| playlists::items(conn, id, Some(user), AddedVia::Slash))
        .await?;
    if items.is_empty() {
        return reply(ctx, format!("“{}” is empty.", info.name), true).await;
    }
    let position = match position {
        Some(PlayAt::Next) => Position::Next,
        _ => Position::End,
    };
    match queue_add(
        ctx.data(),
        &ctl,
        ctx.channel_id(),
        items,
        position,
        shuffle.unwrap_or(false),
    )
    .await
    {
        Ok(text) => reply(ctx, format!("{text} (playlist “{}”)", info.name), false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Save the current song and the queue as a new playlist.
#[poise::command(slash_command, guild_only)]
async fn save(
    ctx: Context<'_>,
    #[description = "Name for the new playlist"] name: String,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let entries = queue_entries(&ctl.player).await;
    if entries.is_empty() {
        return reply(ctx, "The queue is empty; there is nothing to save.", true).await;
    }
    let (guild, user) = (ctl.caller.guild.get(), ctx.author().id.get());
    let count = entries.len();
    let result = ctx
        .data()
        .store
        .call(move |conn| {
            Ok(
                match playlists::create(conn, guild, &name, Some(user), None)? {
                    Ok(id) => {
                        playlists::append(conn, id, &entries)?;
                        Ok(playlists::get(conn, guild, id)?
                            .map(|i| i.name)
                            .unwrap_or(name))
                    }
                    Err(text) => Err(text),
                },
            )
        })
        .await?;
    match result {
        Ok(name) => reply(ctx, format!("Saved {count} songs as “{name}”."), false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Create an empty playlist.
#[poise::command(slash_command, guild_only)]
async fn create(ctx: Context<'_>, #[description = "Name"] name: String) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let (guild, user) = (ctl.caller.guild.get(), ctx.author().id.get());
    let result = ctx
        .data()
        .store
        .call(move |conn| playlists::create(conn, guild, &name, Some(user), None))
        .await?;
    match result {
        Ok(_) => reply(ctx, "Playlist created. Add songs with /playlist add.", true).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Add a song, a link (a whole album or playlist works), or the current song.
#[poise::command(slash_command, guild_only)]
async fn add(
    ctx: Context<'_>,
    #[description = "Playlist"]
    #[autocomplete = "autocomplete_name"]
    name: String,
    #[description = "Song or link (leave empty to add the current song)"] song: Option<String>,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let Some(info) = named(ctx, &name).await? else {
        return Ok(());
    };
    if !may_edit(&info, ctx.author().id.get(), ctl.caller.dj) {
        return reply(
            ctx,
            "Only its creator and DJs can change this playlist.",
            true,
        )
        .await;
    }
    ctx.defer_ephemeral().await?;
    let user = ctx.author().id.get();
    let entries = match song.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(query) => match resolve_query(ctx.data(), query, SearchSource::Auto, user).await {
            Ok((entries, _)) => entries,
            Err(text) => return reply(ctx, text, true).await,
        },
        None => match ctl.player.snapshot().and_then(|s| s.now) {
            Some(now) => vec![now],
            None => return reply(ctx, "Nothing is playing; name a song to add.", true).await,
        },
    };
    let id = info.id;
    let added = ctx
        .data()
        .store
        .call(move |conn| playlists::append(conn, id, &entries))
        .await?;
    let what = if added == 1 {
        "1 song".to_owned()
    } else {
        format!("{added} songs")
    };
    reply(ctx, format!("Added {what} to “{}”.", info.name), true).await
}

/// Save a Spotify, Apple Music, Deezer or YouTube playlist or album as a playlist here.
#[poise::command(slash_command, guild_only)]
async fn import(
    ctx: Context<'_>,
    #[description = "Playlist or album link"] link: String,
    #[description = "Name for the new playlist"] name: String,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let link = link.trim().to_owned();
    if !link.contains('.') || link.contains(' ') {
        return reply(ctx, "Paste a playlist or album link.", true).await;
    }
    ctx.defer().await?;
    let user = ctx.author().id.get();
    let (entries, notice) = match resolve_query(ctx.data(), &link, SearchSource::Auto, user).await {
        Ok(found) => found,
        Err(text) => return reply(ctx, text, true).await,
    };
    let guild = ctl.caller.guild.get();
    let count = entries.len();
    let result = ctx
        .data()
        .store
        .call(move |conn| {
            Ok(
                match playlists::create(conn, guild, &name, Some(user), Some(&link))? {
                    Ok(id) => {
                        playlists::append(conn, id, &entries)?;
                        Ok(playlists::get(conn, guild, id)?
                            .map(|i| i.name)
                            .unwrap_or(name))
                    }
                    Err(text) => Err(text),
                },
            )
        })
        .await?;
    match result {
        Ok(name) => {
            let mut text =
                format!("Imported {count} songs as “{name}”. Play it with /playlist play.");
            if let Some(notice) = notice {
                text.push(' ');
                text.push_str(&notice);
            }
            reply(ctx, text, false).await
        }
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Remove a song from a playlist by its number (see /playlist show).
#[poise::command(slash_command, guild_only)]
async fn remove(
    ctx: Context<'_>,
    #[description = "Playlist"]
    #[autocomplete = "autocomplete_name"]
    name: String,
    #[description = "Song number"]
    #[min = 1]
    number: u32,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let Some(info) = named(ctx, &name).await? else {
        return Ok(());
    };
    if !may_edit(&info, ctx.author().id.get(), ctl.caller.dj) {
        return reply(
            ctx,
            "Only its creator and DJs can change this playlist.",
            true,
        )
        .await;
    }
    let id = info.id;
    let index = number.saturating_sub(1) as usize;
    let removed = ctx
        .data()
        .store
        .call(move |conn| playlists::remove_at(conn, id, index))
        .await?;
    match removed {
        Some(title) => {
            reply(
                ctx,
                format!("Removed “{title}” from “{}”.", info.name),
                true,
            )
            .await
        }
        None => reply(ctx, format!("“{}” has no song {number}.", info.name), true).await,
    }
}

/// Rename a playlist.
#[poise::command(slash_command, guild_only)]
async fn rename(
    ctx: Context<'_>,
    #[description = "Playlist"]
    #[autocomplete = "autocomplete_name"]
    name: String,
    #[description = "New name"] new_name: String,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let Some(info) = named(ctx, &name).await? else {
        return Ok(());
    };
    if !may_edit(&info, ctx.author().id.get(), ctl.caller.dj) {
        return reply(
            ctx,
            "Only its creator and DJs can change this playlist.",
            true,
        )
        .await;
    }
    let (guild, id) = (ctl.caller.guild.get(), info.id);
    let result = ctx
        .data()
        .store
        .call(move |conn| playlists::rename(conn, guild, id, &new_name))
        .await?;
    match result {
        Ok(name) => reply(ctx, format!("Renamed to “{name}”."), true).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Delete a playlist.
#[poise::command(slash_command, guild_only)]
async fn delete(
    ctx: Context<'_>,
    #[description = "Playlist"]
    #[autocomplete = "autocomplete_name"]
    name: String,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let Some(info) = named(ctx, &name).await? else {
        return Ok(());
    };
    if !may_edit(&info, ctx.author().id.get(), ctl.caller.dj) {
        return reply(
            ctx,
            "Only its creator and DJs can delete this playlist.",
            true,
        )
        .await;
    }
    let (guild, id) = (ctl.caller.guild.get(), info.id);
    ctx.data()
        .store
        .call(move |conn| playlists::delete(conn, guild, id))
        .await?;
    reply(ctx, format!("Deleted “{}”.", info.name), true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creators_and_djs_may_edit() {
        let info = Info {
            id: 1,
            name: "x".into(),
            tracks: 0,
            duration_ms: 0,
            created_by: Some(5),
            source_url: None,
            artwork: None,
        };
        assert!(may_edit(&info, 5, false));
        assert!(may_edit(&info, 6, true));
        assert!(!may_edit(&info, 6, false));
        assert_eq!(duration_text(61 * 60_000), "1 h 1 min");
        assert_eq!(duration_text(59_000), "0 min");
    }
}
