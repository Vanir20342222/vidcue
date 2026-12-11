//! DC2 voice commands: `/join`, `/leave`, `/stop`, `/pause`, `/resume`, `/volume` and the
//! DC2-only `/play-file` (local library playback for the live DAVE gate). DJ rules, the queue
//! and `/play` arrive in DC3.
//!
//! Everything that controls playback needs the caller in the bot's voice channel, or in some
//! voice channel when the bot is not connected. Stage channels are refused (plan §1).
//! `/join channel:` also needs the caller to be able to see and connect to that channel.
//!
//! Checks read the player's published status (never its command queue), and every command
//! defers before it waits on the player, so replies meet Discord's 3 s deadline while another
//! join or a recovery runs.

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, ChannelType, GuildId, Permissions};

use super::{Context, Error};
use crate::library;
use crate::player::MAX_VOLUME;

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

/// The channel `/play-file` plays in: the bot's (caller must be there), else the caller's,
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

/// Reads the caller's voice channel and a channel's type from the cache (no await: the cache
/// reference is not `Send`).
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

/// The bot's channel from the player's last published status: no wait on a busy player.
fn bot_channel(ctx: Context<'_>, guild: GuildId) -> Option<ChannelId> {
    ctx.data().players.existing(guild)?.snapshot()?.channel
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

/// Runs a playback control after the listener check.
async fn with_listener<F, Fut>(ctx: Context<'_>, done: &str, action: F) -> Result<(), Error>
where
    F: FnOnce(crate::player::PlayerHandle) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let view = voice_view(ctx)?;
    let bot = bot_channel(ctx, view.guild);
    if let Err(refusal) = check_listener(view.user_channel, bot) {
        return refuse(ctx, refusal).await;
    }
    // The player may be busy joining or recovering for up to ~35 s.
    ctx.defer().await?;
    let player = ctx.data().players.get(view.guild);
    match action(player).await {
        Ok(()) => reply(ctx, done, false).await,
        Err(text) => reply(ctx, text, true).await,
    }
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
    // Connecting can take longer than the 3 s interaction deadline (retries, DAVE settle).
    ctx.defer().await?;
    match ctx.data().players.get(view.guild).join(target).await {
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

/// Leave the voice channel.
#[poise::command(slash_command, guild_only)]
pub async fn leave(ctx: Context<'_>) -> Result<(), Error> {
    let view = voice_view(ctx)?;
    let Some(bot) = bot_channel(ctx, view.guild) else {
        return reply(ctx, "I'm not in a voice channel.", true).await;
    };
    if let Err(refusal) = check_listener(view.user_channel, Some(bot)) {
        return refuse(ctx, refusal).await;
    }
    ctx.defer().await?;
    match ctx.data().players.get(view.guild).leave().await {
        Ok(()) => reply(ctx, "Left the voice channel.", false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Stop playback (stay in the channel).
#[poise::command(slash_command, guild_only)]
pub async fn stop(ctx: Context<'_>) -> Result<(), Error> {
    with_listener(ctx, "Stopped.", |p| async move { p.stop().await }).await
}

/// Pause playback.
#[poise::command(slash_command, guild_only)]
pub async fn pause(ctx: Context<'_>) -> Result<(), Error> {
    with_listener(ctx, "Paused.", |p| async move { p.pause().await }).await
}

/// Resume playback.
#[poise::command(slash_command, guild_only)]
pub async fn resume(ctx: Context<'_>) -> Result<(), Error> {
    with_listener(ctx, "Resumed.", |p| async move { p.resume().await }).await
}

/// Set the playback volume.
#[poise::command(slash_command, guild_only)]
pub async fn volume(
    ctx: Context<'_>,
    #[description = "Percent, 0 to 200"]
    #[min = 0]
    #[max = 200]
    level: u16,
) -> Result<(), Error> {
    let level = level.min(MAX_VOLUME);
    let done = format!("Volume {level} %.");
    with_listener(ctx, &done, |p| async move { p.volume(level).await }).await
}

async fn autocomplete_file(
    ctx: Context<'_>,
    partial: &str,
) -> serenity::CreateAutocompleteResponse {
    let root = ctx.data().config.global_library();
    let partial = partial.to_owned();
    let names = tokio::task::spawn_blocking(move || library::suggest(&root, &partial))
        .await
        .unwrap_or_default();
    let choices = names
        .into_iter()
        .map(|name| serenity::AutocompleteChoice::new(name.clone(), name))
        .collect();
    serenity::CreateAutocompleteResponse::new().set_choices(choices)
}

/// Play a file from the shared library (DC2 voice test).
#[poise::command(slash_command, guild_only, rename = "play-file")]
pub async fn play_file(
    ctx: Context<'_>,
    #[description = "File in the library"]
    #[autocomplete = "autocomplete_file"]
    query: String,
) -> Result<(), Error> {
    let view = voice_view(ctx)?;
    let bot = bot_channel(ctx, view.guild);
    let (target, needs_join) = match play_target(view.user_channel, bot, view.user_channel_kind) {
        Ok(target) => target,
        Err(refusal) => return refuse(ctx, refusal).await,
    };
    let root = ctx.data().config.global_library();
    let name = query.clone();
    let path = match tokio::task::spawn_blocking(move || library::resolve(&root, &name)).await? {
        Ok(path) => path,
        Err(err) => return reply(ctx, err.to_string(), true).await,
    };
    ctx.defer().await?;
    let player = ctx.data().players.get(view.guild);
    if needs_join && let Err(text) = player.join(target).await {
        return reply(ctx, text, false).await;
    }
    match player.play_file(path).await {
        Ok(()) => {
            let shown: String = query.chars().take(library::CHOICE_MAX).collect();
            reply(
                ctx,
                format!("Playing `{}`.", shown.replace('`', "'")),
                false,
            )
            .await
        }
        Err(text) => reply(ctx, text, false).await,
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
