//! Voice commands `/join` and `/leave`, and the listener / channel rules every playback
//! command shares. DC3 moved `/stop`, `/pause`, `/resume` and `/volume` to `music.rs` (with
//! DJ rules) and replaced the DC2-only `/play-file` with `/play source:library`.
//!
//! Everything that controls playback needs the caller in the bot's voice channel, or in some
//! voice channel when the bot is not connected. Stage channels are refused (plan §1).
//! `/join channel:` also needs the caller to be able to see and connect to that channel.
//! `/join` obeys the guild's music text channel, and moving the bot away from listeners is
//! for a DJ among them (like `/leave`).
//!
//! Checks read the player's published status (never its command queue), and every command
//! defers before it waits on the player, so replies meet Discord's 3 s deadline while another
//! join or a recovery runs.

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, ChannelType, GuildId, Permissions};

use super::{Context, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotInVoice,
    NotInBotChannel,
    Stage,
    NotVoice,
    NoAccess,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::NotInVoice => "Join a voice channel first.",
            Self::NotInBotChannel => "Join my voice channel to control playback.",
            Self::Stage => "Stage channels are not supported; pick a voice channel.",
            Self::NotVoice => "That is not a voice channel.",
            Self::NoAccess => "You can't connect to that channel yourself.",
        }
    }
}

/// Playback controls: the caller must be where the bot is, or anywhere in voice if it is not
/// connected.
pub fn check_listener(user: Option<ChannelId>, bot: Option<ChannelId>) -> Result<(), Refusal> {
    match (user, bot) {
        (None, _) => Err(Refusal::NotInVoice),
        (Some(u), Some(b)) if u != b => Err(Refusal::NotInBotChannel),
        _ => Ok(()),
    }
}

/// Only plain voice channels can be joined.
pub fn check_kind(kind: Option<ChannelType>) -> Result<(), Refusal> {
    match kind {
        Some(ChannelType::Voice) => Ok(()),
        Some(ChannelType::Stage) => Err(Refusal::Stage),
        _ => Err(Refusal::NotVoice),
    }
}

/// `/join channel:` acts for the caller, so the caller must be able to see and connect to the
/// channel (Discord resolves the caller's permissions in it). Unknown permissions are refused.
pub fn check_access(caller: Option<Permissions>) -> Result<(), Refusal> {
    let needed = Permissions::VIEW_CHANNEL | Permissions::CONNECT;
    match caller {
        Some(p) if p.contains(needed) || p.administrator() => Ok(()),
        _ => Err(Refusal::NoAccess),
    }
}

/// `/join target` while the bot is in `bot` with `listeners_there` humans: moving it away from
/// listeners needs a DJ among them; an empty channel or the same channel needs nothing more.
pub fn check_move(
    target: ChannelId,
    bot: Option<ChannelId>,
    listeners_there: usize,
    user: Option<ChannelId>,
    dj: bool,
) -> Result<(), &'static str> {
    match bot {
        Some(bot) if bot != target && listeners_there > 0 => {
            check_listener(user, Some(bot)).map_err(Refusal::text)?;
            if dj {
                Ok(())
            } else {
                Err("Only DJs can move me away from listeners.")
            }
        }
        _ => Ok(()),
    }
}

/// The channel `/play` plays in: the bot's (caller must be there), else the caller's,
/// which must be a voice channel. `Ok((channel, needs_join))`.
pub fn play_target(
    user: Option<ChannelId>,
    bot: Option<ChannelId>,
    user_channel_kind: Option<ChannelType>,
) -> Result<(ChannelId, bool), Refusal> {
    check_listener(user, bot)?;
    match (bot, user) {
        (Some(bot), _) => Ok((bot, false)),
        (None, Some(user)) => check_kind(user_channel_kind).map(|()| (user, true)),
        (None, None) => Err(Refusal::NotInVoice),
    }
}

/// Reads the caller's voice channel from the cache (no await: the cache reference is not
/// `Send`).
struct VoiceView {
    guild: GuildId,
    user_channel: Option<ChannelId>,
    user_channel_kind: Option<ChannelType>,
}

fn voice_view(ctx: Context<'_>) -> Result<VoiceView, Error> {
    let guild = ctx
        .guild_id()
        .ok_or_else(|| anyhow::anyhow!("guild only"))?;
    let cached = ctx
        .guild()
        .ok_or_else(|| anyhow::anyhow!("guild not in cache"))?;
    let user_channel = cached
        .voice_states
        .get(&ctx.author().id)
        .and_then(|state| state.channel_id);
    let user_channel_kind = user_channel.and_then(|c| cached.channels.get(&c).map(|c| c.kind));
    Ok(VoiceView {
        guild,
        user_channel,
        user_channel_kind,
    })
}

fn channel_kind(ctx: Context<'_>, channel: ChannelId) -> Option<ChannelType> {
    ctx.guild()
        .and_then(|g| g.channels.get(&channel).map(|c| c.kind))
}

async fn reply(ctx: Context<'_>, text: impl Into<String>, ephemeral: bool) -> Result<(), Error> {
    let reply = poise::CreateReply::default()
        .content(text)
        .ephemeral(ephemeral);
    ctx.send(reply).await?;
    Ok(())
}

async fn refuse(ctx: Context<'_>, refusal: Refusal) -> Result<(), Error> {
    reply(ctx, refusal.text(), true).await
}

/// Join your voice channel, or the one you pick.
#[poise::command(slash_command, guild_only)]
pub async fn join(
    ctx: Context<'_>,
    #[description = "Voice channel (default: yours)"]
    #[channel_types("Voice")]
    channel: Option<serenity::PartialChannel>,
) -> Result<(), Error> {
    let view = voice_view(ctx)?;
    let member = ctx
        .author_member()
        .await
        .ok_or_else(|| anyhow::anyhow!("no member"))?
        .into_owned();
    let ctl = super::music::ctl(
        ctx.data(),
        &ctx.serenity_context().cache,
        view.guild,
        &member,
    )
    .await;
    // The guild's music text channel applies to /join too (it moves announcements here).
    if let Err(text) = ctl.check(super::music::Need::Member, ctx.channel_id()) {
        return reply(ctx, text, true).await;
    }
    let (target, kind) = match channel {
        Some(channel) => {
            if let Err(refusal) = check_access(channel.permissions) {
                return refuse(ctx, refusal).await;
            }
            (channel.id, Some(channel.kind))
        }
        None => match view.user_channel {
            Some(c) => (c, view.user_channel_kind),
            None => return refuse(ctx, Refusal::NotInVoice).await,
        },
    };
    if let Err(refusal) = check_kind(kind.or_else(|| channel_kind(ctx, target))) {
        return refuse(ctx, refusal).await;
    }
    if let Err(text) = check_move(
        target,
        ctl.bot_channel,
        ctl.caller.listeners.len(),
        ctl.caller.voice,
        ctl.caller.dj,
    ) {
        return reply(ctx, text, true).await;
    }
    // Connecting can take longer than the 3 s interaction deadline (retries, DAVE settle).
    ctx.defer().await?;
    let player = ctl.player;
    ctx.data()
        .nowplaying
        .attach(view.guild, ctx.channel_id(), &player);
    match player.join(target).await {
        Ok(report) => {
            let retry = match report.rejoins {
                0 => String::new(),
                n => format!(" after {n} retr{}", if n == 1 { "y" } else { "ies" }),
            };
            reply(ctx, format!("Joined <#{target}>{retry}."), false).await
        }
        Err(text) => reply(ctx, text, false).await,
    }
}

/// Leave the voice channel (the queue is kept).
#[poise::command(slash_command, guild_only)]
pub async fn leave(ctx: Context<'_>) -> Result<(), Error> {
    let guild = ctx
        .guild_id()
        .ok_or_else(|| anyhow::anyhow!("guild only"))?;
    let member = ctx
        .author_member()
        .await
        .ok_or_else(|| anyhow::anyhow!("no member"))?
        .into_owned();
    let ctl = super::music::ctl(ctx.data(), &ctx.serenity_context().cache, guild, &member).await;
    if ctl.bot_channel.is_none() {
        return reply(ctx, "I'm not in a voice channel.", true).await;
    }
    if let Err(text) = ctl.check(super::music::Need::Dj, ctx.channel_id()) {
        return reply(ctx, text, true).await;
    }
    ctx.defer().await?;
    match ctl.player.leave().await {
        Ok(()) => reply(ctx, "Left the voice channel.", false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: ChannelId = ChannelId::new(100000000000000011);
    const B: ChannelId = ChannelId::new(100000000000000012);

    #[test]
    fn listener_rules() {
        assert_eq!(check_listener(None, None), Err(Refusal::NotInVoice));
        assert_eq!(check_listener(None, Some(A)), Err(Refusal::NotInVoice));
        assert_eq!(
            check_listener(Some(B), Some(A)),
            Err(Refusal::NotInBotChannel)
        );
        assert_eq!(check_listener(Some(A), Some(A)), Ok(()));
        assert_eq!(check_listener(Some(A), None), Ok(()));
    }

    #[test]
    fn only_voice_channels_are_joinable() {
        assert_eq!(check_kind(Some(ChannelType::Voice)), Ok(()));
        assert_eq!(check_kind(Some(ChannelType::Stage)), Err(Refusal::Stage));
        assert_eq!(check_kind(Some(ChannelType::Text)), Err(Refusal::NotVoice));
        assert_eq!(check_kind(None), Err(Refusal::NotVoice));
    }

    #[test]
    fn join_by_name_needs_the_callers_own_access() {
        let view_connect = Permissions::VIEW_CHANNEL | Permissions::CONNECT;
        assert_eq!(check_access(Some(view_connect)), Ok(()));
        assert_eq!(
            check_access(Some(view_connect | Permissions::SPEAK)),
            Ok(())
        );
        assert_eq!(check_access(Some(Permissions::ADMINISTRATOR)), Ok(()));
        assert_eq!(
            check_access(Some(Permissions::VIEW_CHANNEL)),
            Err(Refusal::NoAccess)
        );
        assert_eq!(
            check_access(Some(Permissions::CONNECT)),
            Err(Refusal::NoAccess)
        );
        assert_eq!(check_access(None), Err(Refusal::NoAccess));
    }

    #[test]
    fn moving_the_bot_away_from_listeners_needs_a_dj_among_them() {
        // Not connected, or the same channel: anyone (who passed the other checks).
        assert_eq!(check_move(B, None, 0, None, false), Ok(()));
        assert_eq!(check_move(A, Some(A), 3, Some(A), false), Ok(()));
        // Nobody listens in A: anyone may take the bot.
        assert_eq!(check_move(B, Some(A), 0, None, false), Ok(()));
        // A non-DJ (in A, in B, or not in voice) cannot pull the bot away from listeners.
        let refused = Err("Only DJs can move me away from listeners.");
        assert_eq!(check_move(B, Some(A), 2, Some(A), false), refused);
        assert_eq!(
            check_move(B, Some(A), 2, Some(B), false),
            Err(Refusal::NotInBotChannel.text())
        );
        assert_eq!(
            check_move(B, Some(A), 2, None, false),
            Err(Refusal::NotInVoice.text())
        );
        // A DJ elsewhere neither: they must be with the listeners.
        assert_eq!(
            check_move(B, Some(A), 2, Some(B), true),
            Err(Refusal::NotInBotChannel.text())
        );
        assert_eq!(check_move(B, Some(A), 2, Some(A), true), Ok(()));
    }

    #[test]
    fn play_target_joins_the_callers_channel_only_when_needed() {
        assert_eq!(
            play_target(Some(A), None, Some(ChannelType::Voice)),
            Ok((A, true))
        );
        assert_eq!(
            play_target(Some(A), Some(A), Some(ChannelType::Voice)),
            Ok((A, false))
        );
        assert_eq!(
            play_target(Some(A), None, Some(ChannelType::Stage)),
            Err(Refusal::Stage)
        );
        assert_eq!(
            play_target(Some(B), Some(A), Some(ChannelType::Voice)),
            Err(Refusal::NotInBotChannel)
        );
        assert_eq!(play_target(None, None, None), Err(Refusal::NotInVoice));
    }
}
