//! The global component router (plan §3): every button and select of the now-playing
//! message, `/search` and `/queue` arrives here as `v1:<area>:<guild>:<gen>:<action>`.
//!
//! Checks read cached state only. Anything that waits on the player (busy for tens of seconds
//! inside a join or a rejoin) or the network acknowledges first, so Discord's 3 s deadline is
//! always met; refusals after that are ephemeral follow-ups.

use poise::serenity_prelude as serenity;
use serenity::{
    ComponentInteraction, ComponentInteractionDataKind, CreateInteractionResponse,
    CreateInteractionResponseFollowup, CreateInteractionResponseMessage, GuildId,
};

use super::components::{Area, CustomId};
use super::music::{self, Need};
use super::{Data, views};
use crate::player::Op;
use crate::player::queue::Position;

fn message(text: impl Into<String>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(
        CreateInteractionResponseMessage::new()
            .content(text)
            .ephemeral(true)
            .allowed_mentions(serenity::CreateAllowedMentions::new()),
    )
}

/// `Defer` (ephemeral) for a new message, `Acknowledge` to edit the clicked one later.
async fn respond(
    ctx: &serenity::Context,
    interaction: &ComponentInteraction,
    response: CreateInteractionResponse,
) {
    if let Err(err) = interaction.create_response(&ctx.http, response).await {
        tracing::warn!("component response failed: {err}");
    }
}

fn deferred() -> CreateInteractionResponse {
    CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true))
}

async fn followup(ctx: &serenity::Context, interaction: &ComponentInteraction, text: String) {
    let message = CreateInteractionResponseFollowup::new()
        .content(text)
        .ephemeral(true)
        .allowed_mentions(serenity::CreateAllowedMentions::new());
    if let Err(err) = interaction.create_followup(&ctx.http, message).await {
        tracing::warn!("component follow-up failed: {err}");
    }
}

pub async fn on_component(
    ctx: &serenity::Context,
    data: &Data,
    interaction: &ComponentInteraction,
) {
    let Some(id) = CustomId::parse(&interaction.data.custom_id) else {
        return; // not ours
    };
    let response = match route(ctx, data, interaction, &id).await {
        Some(response) => response,
        None => return,
    };
    if let Err(err) = interaction.create_response(&ctx.http, response).await {
        tracing::warn!(action = %id.action, "component response failed: {err}");
    }
}

/// `None` when the handler already responded.
async fn route(
    ctx: &serenity::Context,
    data: &Data,
    interaction: &ComponentInteraction,
    id: &CustomId,
) -> Option<CreateInteractionResponse> {
    let guild = interaction.guild_id?;
    if guild.get() != id.guild || !data.config.guild_allowed(Some(guild.get())) {
        return Some(message("This control is not for this server."));
    }
    let member = interaction.member.as_ref()?;
    let ctl = music::ctl(data, &ctx.cache, guild, member).await;
    match id.area {
        Area::Queue => {
            let page = id.action.strip_prefix('p')?.parse().ok()?;
            respond(ctx, interaction, CreateInteractionResponse::Acknowledge).await;
            let view = ctl.player.queue_page(page).await.ok()?;
            let (embed, rows) = views::queue(&view, guild.get());
            let edit = serenity::EditInteractionResponse::new()
                .embed(embed)
                .components(rows);
            let _ = interaction.edit_response(&ctx.http, edit).await;
            None
        }
        Area::Search => search(ctx, data, interaction, id, &ctl, guild).await,
        Area::NowPlaying => {
            if id.generation != data.nowplaying.generation(guild) {
                return stale(ctx, data, interaction, &ctl, guild).await;
            }
            now_playing(ctx, data, interaction, id, &ctl).await
        }
    }
}

/// A button of an old now-playing message (reposted, or from before a restart). The old
/// message loses its buttons, so it can't repost again; a member in an allowed channel gets
/// a fresh player there while something plays.
async fn stale(
    ctx: &serenity::Context,
    data: &Data,
    interaction: &ComponentInteraction,
    ctl: &music::Ctl,
    guild: GuildId,
) -> Option<CreateInteractionResponse> {
    if let Err(text) = ctl.check(Need::Member, interaction.channel_id) {
        return Some(message(text));
    }
    respond(
        ctx,
        interaction,
        CreateInteractionResponse::UpdateMessage(
            CreateInteractionResponseMessage::new().components(Vec::new()),
        ),
    )
    .await;
    let playing = ctl.player.snapshot().is_some_and(|s| s.now.is_some());
    let text = if playing {
        data.nowplaying
            .repost(guild, interaction.channel_id, &ctl.player)
            .await;
        "Those controls were outdated; here is a fresh player."
    } else {
        "Those controls were outdated, and nothing is playing."
    };
    followup(ctx, interaction, text.to_owned()).await;
    None
}

async fn search(
    ctx: &serenity::Context,
    data: &Data,
    interaction: &ComponentInteraction,
    id: &CustomId,
    ctl: &music::Ctl,
    guild: GuildId,
) -> Option<CreateInteractionResponse> {
    let user = interaction.user.id.get();
    if id.action == "pick" {
        let ComponentInteractionDataKind::StringSelect { values } = &interaction.data.kind else {
            return None;
        };
        return Some(if data.searches.select(id.generation, user, values) {
            CreateInteractionResponse::Acknowledge
        } else {
            message("These results expired; search again.")
        });
    }
    let position = match id.action.as_str() {
        "add" => Position::End,
        "next" => Position::Next,
        _ => return None,
    };
    if let Err(text) = ctl.check(Need::Listener, interaction.channel_id) {
        return Some(message(text));
    }
    let Some(entries) = data.searches.take(id.generation, guild.get(), user) else {
        return Some(message("These results expired; search again."));
    };
    // Joining can take longer than the 3 s deadline: acknowledge, then edit.
    let _ = interaction
        .create_response(
            &ctx.http,
            CreateInteractionResponse::Defer(
                CreateInteractionResponseMessage::new().ephemeral(true),
            ),
        )
        .await;
    let text = music::add(data, ctl, interaction.channel_id, entries, position, false)
        .await
        .unwrap_or_else(|text| text);
    let edit = serenity::EditInteractionResponse::new()
        .content(text)
        .embeds(Vec::new())
        .components(Vec::new());
    let _ = interaction.edit_response(&ctx.http, edit).await;
    None
}

async fn now_playing(
    ctx: &serenity::Context,
    data: &Data,
    interaction: &ComponentInteraction,
    id: &CustomId,
    ctl: &music::Ctl,
) -> Option<CreateInteractionResponse> {
    let paused = ctl.player.snapshot().is_some_and(|s| s.paused);
    let (need, op) = match id.action.as_str() {
        "queue" => {
            respond(ctx, interaction, deferred()).await;
            let edit = match ctl.player.queue_page(0).await {
                Ok(view) => {
                    let (embed, rows) = views::queue(&view, ctl.caller.guild.get());
                    serenity::EditInteractionResponse::new()
                        .embed(embed)
                        .components(rows)
                }
                Err(text) => serenity::EditInteractionResponse::new().content(text),
            };
            let _ = interaction.edit_response(&ctx.http, edit).await;
            return None;
        }
        "lyrics" => {
            if !data.limiter.try_acquire(ctl.caller.user.get()) {
                return Some(message(super::ratelimit::SLOW_DOWN));
            }
            respond(ctx, interaction, deferred()).await;
            let embed = views::lyrics(data, ctl.player.snapshot().as_ref(), None).await;
            let edit = serenity::EditInteractionResponse::new().embed(embed);
            let _ = interaction.edit_response(&ctx.http, edit).await;
            return None;
        }
        "skip" => {
            if let Err(text) = ctl.check(Need::Listener, interaction.channel_id) {
                return Some(message(text));
            }
            respond(ctx, interaction, CreateInteractionResponse::Acknowledge).await;
            let listeners = ctl.caller.listeners.clone();
            match ctl
                .player
                .vote(ctl.caller.user.get(), ctl.caller.dj, listeners)
                .await
            {
                // The now-playing message shows the skip.
                Ok((crate::player::votes::SkipDecision::Skip, _)) => {}
                Ok((_, text)) | Err(text) => followup(ctx, interaction, text).await,
            }
            return None;
        }
        "prev" => (Need::Dj, Op::Previous),
        "pause" if paused => (Need::Dj, Op::Resume),
        "pause" => (Need::Dj, Op::Pause),
        "stop" => (Need::Dj, Op::Stop { leave: false }),
        "loop" => (Need::Dj, Op::Loop(None)),
        "shuffle" => (Need::Dj, Op::Shuffle),
        "autoplay" => (Need::Dj, Op::Autoplay(None)),
        _ => return None,
    };
    if let Err(text) = ctl.check(need, interaction.channel_id) {
        return Some(message(text));
    }
    respond(ctx, interaction, CreateInteractionResponse::Acknowledge).await;
    // The now-playing message shows a change; only a refusal needs words.
    if let Err(text) = ctl.player.op(op).await {
        followup(ctx, interaction, text).await;
    }
    None
}
