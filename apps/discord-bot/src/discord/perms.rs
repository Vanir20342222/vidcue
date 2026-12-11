//! Who may do what (plan §3, §6): pure rules plus the cache reads that feed them.
//!
//! - Manager: the guild owner, ADMINISTRATOR or MANAGE_GUILD.
//! - DJ: a manager, a member with the guild's DJ role, anyone when no DJ role is set, or a
//!   listener alone with the bot.
//! - Listener: in the bot's voice channel (or in any voice channel while the bot is not).

use std::collections::HashSet;

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, GuildId, Permissions, RoleId, UserId};

pub fn is_manager(is_guild_owner: bool, permissions: Permissions) -> bool {
    is_guild_owner || permissions.administrator() || permissions.manage_guild()
}

pub fn is_dj(manager: bool, dj_role: Option<u64>, roles: &[RoleId], alone_with_bot: bool) -> bool {
    manager
        || alone_with_bot
        || match dj_role {
            None => true,
            Some(role) => roles.iter().any(|r| r.get() == role),
        }
}

/// Human members in `channel` (bots excluded), from `(user, channel, is_bot)` voice states.
pub fn listeners(
    states: impl IntoIterator<Item = (UserId, Option<ChannelId>, bool)>,
    channel: Option<ChannelId>,
) -> HashSet<u64> {
    let Some(channel) = channel else {
        return HashSet::new();
    };
    states
        .into_iter()
        .filter(|(_, c, bot)| *c == Some(channel) && !bot)
        .map(|(u, _, _)| u.get())
        .collect()
}

/// Everything a command or button needs to decide, read from the cache without awaiting.
#[derive(Clone, Debug)]
pub struct Caller {
    pub guild: GuildId,
    pub user: UserId,
    pub voice: Option<ChannelId>,
    pub voice_kind: Option<serenity::ChannelType>,
    pub dj: bool,
    /// Humans in the bot's channel (empty while the bot is not in voice).
    pub listeners: HashSet<u64>,
}

/// Builds a [`Caller`] from the cached guild. `member` is the interaction's member, whose
/// `permissions` Discord resolves for the channel the interaction came from.
pub fn caller(
    cache: &serenity::Cache,
    guild: GuildId,
    member: &serenity::Member,
    bot_channel: Option<ChannelId>,
    bot_user: Option<UserId>,
    dj_role: Option<u64>,
) -> Caller {
    let user = member.user.id;
    let (owner, voice, voice_kind, states) = match cache.guild(guild) {
        Some(g) => {
            let voice = g.voice_states.get(&user).and_then(|s| s.channel_id);
            let kind = voice.and_then(|c| g.channels.get(&c).map(|c| c.kind));
            let states: Vec<_> = g
                .voice_states
                .values()
                .map(|s| {
                    let bot = Some(s.user_id) == bot_user
                        || s.member.as_ref().is_some_and(|m| m.user.bot);
                    (s.user_id, s.channel_id, bot)
                })
                .collect();
            (g.owner_id == user, voice, kind, states)
        }
        None => (false, None, None, Vec::new()),
    };
    let listeners = listeners(states, bot_channel);
    let manager = is_manager(owner, member.permissions.unwrap_or_default());
    let alone = listeners.len() == 1 && listeners.contains(&user.get());
    Caller {
        guild,
        user,
        voice,
        voice_kind,
        dj: is_dj(manager, dj_role, &member.roles, alone),
        listeners,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLE: u64 = 100000000000000031;
    const OTHER_ROLE: u64 = 100000000000000032;

    #[test]
    fn manager_table() {
        let table = [
            (true, Permissions::empty(), true),
            (false, Permissions::ADMINISTRATOR, true),
            (false, Permissions::MANAGE_GUILD, true),
            (
                false,
                Permissions::MANAGE_CHANNELS | Permissions::KICK_MEMBERS,
                false,
            ),
            (false, Permissions::empty(), false),
        ];
        for (owner, perms, want) in table {
            assert_eq!(is_manager(owner, perms), want, "{owner} {perms:?}");
        }
    }

    #[test]
    fn dj_table() {
        let has = [RoleId::new(ROLE)];
        let other = [RoleId::new(OTHER_ROLE)];
        // (manager, dj_role, roles, alone) -> dj
        type Row<'a> = (bool, Option<u64>, &'a [RoleId], bool, bool);
        let table: [Row; 7] = [
            (false, None, &[], false, true),
            (false, Some(ROLE), &has, false, true),
            (false, Some(ROLE), &other, false, false),
            (false, Some(ROLE), &[], false, false),
            (true, Some(ROLE), &[], false, true),
            (false, Some(ROLE), &[], true, true),
            (false, Some(ROLE), &other, true, true),
        ];
        for (manager, role, roles, alone, want) in table {
            assert_eq!(
                is_dj(manager, role, roles, alone),
                want,
                "{manager} {role:?} {roles:?} {alone}"
            );
        }
    }

    #[test]
    fn listeners_are_humans_in_the_bots_channel() {
        let a = ChannelId::new(100000000000000011);
        let b = ChannelId::new(100000000000000012);
        let u = |n: u64| UserId::new(100000000000000020 + n);
        let states = vec![
            (u(1), Some(a), false),
            (u(2), Some(a), false),
            (u(3), Some(b), false),
            (u(4), Some(a), true),
            (u(5), None, false),
        ];
        let got = listeners(states.clone(), Some(a));
        assert_eq!(got, [u(1).get(), u(2).get()].into());
        assert!(listeners(states, None).is_empty());
    }
}
