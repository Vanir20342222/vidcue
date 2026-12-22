//! Who may use which dashboard page, from the bot's own view of the guild (plan §6):
//!
//! - Viewer: a member of an allowlisted guild the bot is in. Anyone else gets 404.
//! - Listener: in the bot's voice channel, or in any voice channel while the bot is not
//!   (the same rule as `/play`). Adding songs needs this, or DJ.
//! - DJ / manager: the same rules as the slash commands (`discord::perms`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, ChannelType, GuildId, Permissions, RoleId, UserId};

use crate::db::settings::GuildSettings;
use crate::discord::perms;
use crate::player::backend::SongbirdBackend;
use crate::player::sources::Catalog;
use crate::player::{PlayerHandle, Players};

/// What the Discord side hands the web server once the gateway is ready.
pub struct BotLink {
    pub players: Arc<Players<SongbirdBackend>>,
    pub catalog: Catalog,
    pub cache: Arc<serenity::Cache>,
    pub http: Arc<serenity::Http>,
}

pub type LinkCell = Arc<OnceLock<BotLink>>;

/// REST member lookups, cached briefly so page loads and polling stay cheap.
type MemberMap = HashMap<(GuildId, UserId), (Instant, Option<MemberInfo>)>;

#[derive(Default)]
pub struct Members {
    cache: Mutex<MemberMap>,
}

const MEMBER_TTL: Duration = Duration::from_secs(60);
/// While Discord's API fails, the last answer is used up to this age. Without it every open
/// dashboard turns into "not found" during a short Discord outage.
const MEMBER_STALE: Duration = Duration::from_secs(600);

#[derive(Clone, Debug)]
pub struct MemberInfo {
    pub roles: Vec<RoleId>,
}

impl Members {
    pub async fn get(
        &self,
        http: &serenity::Http,
        guild: GuildId,
        user: UserId,
    ) -> Option<MemberInfo> {
        let known = self.lock().get(&(guild, user)).cloned();
        if let Some((at, info)) = &known
            && at.elapsed() < MEMBER_TTL
        {
            return info.clone();
        }
        let info = match http.get_member(guild, user).await {
            Ok(m) => Some(MemberInfo { roles: m.roles }),
            Err(serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(e)))
                if e.status_code.as_u16() == 404 =>
            {
                None
            }
            Err(err) => {
                tracing::warn!(%guild, "member lookup failed: {err}");
                return known
                    .filter(|(at, _)| at.elapsed() < MEMBER_STALE)
                    .and_then(|(_, info)| info);
            }
        };
        let mut map = self.lock();
        if map.len() > 1000 {
            map.clear();
        }
        map.insert((guild, user), (Instant::now(), info.clone()));
        info
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemberMap> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Clone, Debug)]
pub struct Access {
    pub guild: GuildId,
    pub guild_name: String,
    pub guild_icon: Option<String>,
    pub manager: bool,
    pub dj: bool,
    pub voice: Option<ChannelId>,
    pub voice_kind: Option<ChannelType>,
    pub bot_channel: Option<ChannelId>,
    pub listeners: HashSet<u64>,
}

impl Access {
    /// May add songs: DJ, or a listener by the `/play` rule.
    pub fn can_add(&self) -> bool {
        self.dj
            || crate::discord::voice::play_target(self.voice, self.bot_channel, self.voice_kind)
                .is_ok()
    }
}

/// Union of `@everyone` and the member's role permissions.
pub fn role_permissions(
    everyone: Permissions,
    roles: &HashMap<RoleId, Permissions>,
    member_roles: &[RoleId],
) -> Permissions {
    member_roles
        .iter()
        .filter_map(|r| roles.get(r))
        .fold(everyone, |acc, p| acc | *p)
}

/// The caller's rights in `guild`, or `None` when they are not a member (or the bot is not
/// in that guild).
pub async fn resolve(
    link: &BotLink,
    members: &Members,
    player: &PlayerHandle,
    guild: GuildId,
    user: UserId,
    settings: &GuildSettings,
) -> Option<Access> {
    let member = members.get(&link.http, guild, user).await?;
    let bot_user = link.players.bot_user();
    let bot_channel = player.snapshot().and_then(|s| s.channel);
    let g = link.cache.guild(guild)?;
    let everyone = g
        .roles
        .get(&RoleId::new(guild.get()))
        .map(|r| r.permissions)
        .unwrap_or_default();
    let roles: HashMap<RoleId, Permissions> =
        g.roles.iter().map(|(id, r)| (*id, r.permissions)).collect();
    let manager = perms::is_manager(
        g.owner_id == user,
        role_permissions(everyone, &roles, &member.roles),
    );
    let voice = g.voice_states.get(&user).and_then(|s| s.channel_id);
    let voice_kind = voice.and_then(|c| g.channels.get(&c).map(|c| c.kind));
    let states: Vec<_> = g
        .voice_states
        .values()
        .map(|s| {
            let bot = Some(s.user_id) == bot_user || s.member.as_ref().is_some_and(|m| m.user.bot);
            (s.user_id, s.channel_id, bot)
        })
        .collect();
    let listeners = perms::listeners(states, bot_channel);
    let alone = listeners.len() == 1 && listeners.contains(&user.get());
    let dj = perms::is_dj(manager, settings.dj_role_id, &member.roles, alone);
    Some(Access {
        guild,
        guild_name: g.name.clone(),
        guild_icon: g.icon.map(|h| h.to_string()),
        manager,
        dj,
        voice,
        voice_kind,
        bot_channel,
        listeners,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_permissions_union_includes_everyone() {
        let a = RoleId::new(100000000000000041);
        let b = RoleId::new(100000000000000042);
        let roles = HashMap::from([
            (a, Permissions::MANAGE_GUILD),
            (b, Permissions::SEND_MESSAGES),
        ]);
        let p = role_permissions(Permissions::VIEW_CHANNEL, &roles, &[a]);
        assert!(p.manage_guild() && p.view_channel() && !p.send_messages());
        assert_eq!(
            role_permissions(Permissions::empty(), &roles, &[]),
            Permissions::empty()
        );
    }

    #[tokio::test]
    async fn a_discord_outage_keeps_known_members_for_a_while() {
        use std::sync::atomic::{AtomicU16, Ordering};
        let status = Arc::new(AtomicU16::new(200));
        let answer = status.clone();
        let (base, seen) = crate::test_http::serve(move |_| {
            let body = serde_json::json!({
                "user": { "id": "100000000000000021", "username": "alice", "discriminator": "0" },
                "roles": ["100000000000000041"], "joined_at": "2026-01-01T00:00:00Z",
                "deaf": false, "mute": false, "flags": 0
            });
            (answer.load(Ordering::SeqCst), body.to_string().into_bytes())
        })
        .await;
        let http = serenity::HttpBuilder::new("test-token")
            .proxy(base)
            .ratelimiter_disabled(true)
            .build();
        let (guild, alice) = (
            GuildId::new(100000000000000001),
            UserId::new(100000000000000021),
        );
        let members = Members::default();
        assert_eq!(
            members.get(&http, guild, alice).await.unwrap().roles.len(),
            1
        );
        let age = |by: Duration| {
            for (at, _) in members.lock().values_mut() {
                *at = Instant::now().checked_sub(by).unwrap();
            }
        };
        status.store(500, Ordering::SeqCst);
        age(MEMBER_TTL * 2);
        assert!(
            members.get(&http, guild, alice).await.is_some(),
            "stale answer"
        );
        age(MEMBER_STALE + Duration::from_secs(1));
        assert!(members.get(&http, guild, alice).await.is_none(), "too old");
        // "Not a member" is an answer, not an outage.
        age(MEMBER_TTL * 2);
        status.store(404, Ordering::SeqCst);
        assert!(members.get(&http, guild, alice).await.is_none());
        status.store(500, Ordering::SeqCst);
        age(MEMBER_TTL * 2);
        assert!(members.get(&http, guild, alice).await.is_none());
        assert!(seen.lock().unwrap().len() >= 5);
    }
}
