//! Music commands (plan §3 music table). Checks read cached state only and answer within
//! Discord's 3 s deadline; anything that waits on the player or the network defers first.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, CreateAutocompleteResponse, GuildId};
use tokio::time::Instant;

use super::perms::{self, Caller};
use super::ratelimit::SLOW_DOWN;
use super::views;
use super::voice::{Refusal, check_listener, play_target};
use super::{Context, Data, Error};
use crate::config::Config;
use crate::db::settings::GuildSettings;
use crate::library;
use crate::player::links::{Linked, classify};
use crate::player::queue::{AddedVia, ClearScope, Entry, LoopMode, Position, SourceRef};
use crate::player::sources::{Catalog, SearchSource};
use crate::player::{Op, PlayerHandle, timeparse};

/// Longest playlist expansion.
const COLLECTION_LIMIT: usize = 5000;
const SUGGEST_BUDGET: Duration = Duration::from_millis(2000);
const SUGGEST_TTL: Duration = Duration::from_secs(300);
const SUGGEST_CACHE: usize = 256;
/// `/play` autocomplete values for library files carry this prefix.
pub const LIBRARY_PREFIX: &str = "library:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum PlayPosition {
    #[name = "end"]
    End,
    #[name = "next"]
    Next,
    #[name = "now"]
    Now,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum LoopChoice {
    #[name = "off"]
    Off,
    #[name = "track"]
    Track,
    #[name = "queue"]
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum ClearChoice {
    #[name = "upcoming"]
    Upcoming,
    #[name = "mine"]
    Mine,
    #[name = "all"]
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Member,
    Listener,
    Dj,
}

/// Autocomplete `(name, value)` pairs.
type Choices = Vec<(String, String)>;

/// Recent `/play` autocomplete answers per query (YouTube Music search is slow).
#[derive(Default)]
pub struct SuggestCache {
    map: Mutex<HashMap<String, (Instant, Choices)>>,
}

impl SuggestCache {
    fn get(&self, key: &str) -> Option<Choices> {
        let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        map.get(key)
            .filter(|(at, _)| at.elapsed() < SUGGEST_TTL)
            .map(|(_, v)| v.clone())
    }

    fn put(&self, key: String, value: Choices) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= SUGGEST_CACHE {
            map.retain(|_, (at, _)| at.elapsed() < SUGGEST_TTL);
            while map.len() >= SUGGEST_CACHE {
                // Evict the oldest answer, never the whole cache.
                let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, (at, _))| *at)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                map.remove(&oldest);
            }
        }
        map.insert(key, (Instant::now(), value));
    }
}

/// The caller, the player and the guild's settings for one interaction.
pub struct Ctl {
    pub caller: Caller,
    pub player: PlayerHandle,
    pub bot_channel: Option<ChannelId>,
    pub settings: GuildSettings,
}

pub async fn settings(data: &Data, guild: GuildId) -> GuildSettings {
    let id = guild.get();
    data.store
        .call(move |conn| crate::db::settings::load(conn, id))
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(%guild, "settings read failed: {err:#}");
            GuildSettings::default()
        })
}

/// Builds the interaction's [`Ctl`]: settings, then the cached voice state (no await while
/// the cache is borrowed).
pub async fn ctl(
    data: &Data,
    cache: &serenity::Cache,
    guild: GuildId,
    member: &serenity::Member,
) -> Ctl {
    let settings = settings(data, guild).await;
    let player = data.players.get(guild);
    let bot_channel = player.snapshot().and_then(|s| s.channel);
    let caller = perms::caller(
        cache,
        guild,
        member,
        bot_channel,
        data.players.bot_user(),
        settings.dj_role_id,
    );
    Ctl {
        caller,
        player,
        bot_channel,
        settings,
    }
}

impl Ctl {
    /// `channel` is where the interaction happened (for the text-channel restriction).
    pub fn check(&self, need: Need, channel: ChannelId) -> Result<(), String> {
        if let Some(only) = self.settings.text_channel_id
            && only != channel.get()
        {
            return Err(format!("Use <#{only}> for music commands."));
        }
        if need == Need::Member {
            return Ok(());
        }
        check_listener(self.caller.voice, self.bot_channel).map_err(|r| r.text().to_owned())?;
        if need == Need::Dj && !self.caller.dj {
            return Err("Only DJs can do that.".into());
        }
        Ok(())
    }

    /// Joins the caller's channel when the bot is not in voice yet.
    pub async fn ensure_joined(&self) -> Result<(), String> {
        let (target, needs_join) =
            play_target(self.caller.voice, self.bot_channel, self.caller.voice_kind)
                .map_err(|r: Refusal| r.text().to_owned())?;
        if needs_join {
            self.player.join(target).await?;
        }
        Ok(())
    }
}

pub(crate) async fn reply(
    ctx: Context<'_>,
    text: impl Into<String>,
    ephemeral: bool,
) -> Result<(), Error> {
    let reply = poise::CreateReply::default()
        .content(text)
        .ephemeral(ephemeral)
        .allowed_mentions(serenity::CreateAllowedMentions::new());
    ctx.send(reply).await?;
    Ok(())
}

/// The [`Ctl`] for a slash command after `need` passed, or `None` after an ephemeral refusal.
pub(crate) async fn gate(ctx: Context<'_>, need: Need) -> Result<Option<Ctl>, Error> {
    let guild = ctx
        .guild_id()
        .ok_or_else(|| anyhow::anyhow!("guild only"))?;
    let member = ctx
        .author_member()
        .await
        .ok_or_else(|| anyhow::anyhow!("no member"))?
        .into_owned();
    let ctl = ctl(
        ctx.data(),
        ctx.serenity_context().cache.as_ref(),
        guild,
        &member,
    )
    .await;
    match ctl.check(need, ctx.channel_id()) {
        Ok(()) => Ok(Some(ctl)),
        Err(text) => {
            reply(ctx, text, true).await?;
            Ok(None)
        }
    }
}

async fn run_op(ctx: Context<'_>, need: Need, op: Op) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, need).await? else {
        return Ok(());
    };
    ctx.defer().await?;
    match ctl.player.op(op).await {
        Ok(text) => reply(ctx, text, false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

pub fn library_entry(name: &str, requester: u64) -> Entry {
    let title = std::path::Path::new(name)
        .file_stem()
        .map_or_else(|| name.to_owned(), |s| s.to_string_lossy().into_owned());
    Entry {
        source: SourceRef::Local {
            name: name.to_owned(),
        },
        title,
        artist: None,
        duration_ms: None,
        artwork: None,
        requester: Some(requester),
        added_via: AddedVia::Slash,
        live: false,
    }
}

/// Queue entries for a query, plus a notice to show with them (a cut-short import).
pub type Resolved = (Vec<Entry>, Option<String>);

/// What `/play query` means: a library file, a YouTube video or playlist link, a Spotify,
/// Apple Music, Deezer, SoundCloud or Bandcamp link, or a search.
pub async fn resolve_query(
    data: &Data,
    query: &str,
    source: SearchSource,
    requester: u64,
) -> Result<Resolved, String> {
    resolve_query_with(&data.config, &data.catalog, query, source, requester).await
}

/// [`resolve_query`] without the Discord command data (the dashboard uses it too).
pub async fn resolve_query_with(
    config: &Config,
    catalog: &Catalog,
    query: &str,
    source: SearchSource,
    requester: u64,
) -> Result<Resolved, String> {
    let query = query.trim();
    if let Some(name) = query.strip_prefix(LIBRARY_PREFIX).or(match source {
        SearchSource::Library => Some(query),
        _ => None,
    }) {
        let (root, owned) = (config.global_library(), name.to_owned());
        tokio::task::spawn_blocking(move || library::resolve(&root, &owned))
            .await
            .map_err(|_| "Library lookup failed.".to_owned())?
            .map_err(|e| e.to_string())?;
        return Ok((vec![library_entry(name, requester)], None));
    }
    if let Some(imported) = catalog.import(query, Some(requester)).await {
        let (entries, notice) = imported?;
        if entries.is_empty() {
            return Err("That link has no songs.".into());
        }
        return Ok((entries, notice));
    }
    let timeout = |secs| Duration::from_secs(secs);
    let mut entries = match classify(query) {
        Some(Linked::Video { id, music }) => {
            let found = tokio::time::timeout(timeout(10), catalog.details(&id, music))
                .await
                .ok()
                .and_then(Result::ok)
                .flatten();
            vec![found.unwrap_or_else(|| Entry {
                source: SourceRef::Youtube {
                    video_id: id.clone(),
                    music,
                },
                title: "YouTube video".into(),
                artist: None,
                duration_ms: None,
                artwork: None,
                requester: None,
                added_via: AddedVia::Slash,
                live: false,
            })]
        }
        Some(Linked::Collection { id, music }) => tokio::time::timeout(
            timeout(30),
            catalog.collection(&id, music, COLLECTION_LIMIT),
        )
        .await
        .map_err(|_| "That playlist took too long to load.".to_owned())?
        .map_err(|err| {
            tracing::warn!("collection failed: {err:#}");
            "That playlist could not be loaded.".to_owned()
        })?,
        None if query.starts_with("http://") || query.starts_with("https://") => {
            return Err(
                "That site is not supported. Links from YouTube, Spotify, Apple Music, Deezer, SoundCloud and Bandcamp work."
                    .into(),
            );
        }
        None => tokio::time::timeout(timeout(15), catalog.search(query, source, None, 1))
            .await
            .map_err(|_| "The search took too long.".to_owned())?
            .map_err(|err| {
                tracing::warn!("search failed: {err:#}");
                "The search failed; try again.".to_owned()
            })?,
    };
    if entries.is_empty() {
        return Err("Nothing found for that.".into());
    }
    for entry in &mut entries {
        entry.requester = Some(requester);
    }
    Ok((entries, None))
}

/// Whether `/play query` runs a network search (not a link or a library file).
fn searches_network(query: &str, source: Option<SearchSource>) -> bool {
    let query = query.trim();
    source != Some(SearchSource::Library)
        && !query.starts_with(LIBRARY_PREFIX)
        && !query.starts_with("http://")
        && !query.starts_with("https://")
        && classify(query).is_none()
        && vidcue_linkresolve::classify(query).is_none()
}

/// Joins if needed, follows the guild's now-playing message in `channel`, and enqueues.
pub async fn add(
    data: &Data,
    ctl: &Ctl,
    channel: ChannelId,
    entries: Vec<Entry>,
    position: Position,
    shuffle: bool,
) -> Result<String, String> {
    ctl.ensure_joined().await?;
    data.nowplaying
        .attach(ctl.caller.guild, channel, &ctl.player);
    ctl.player.enqueue(entries, position, shuffle).await
}

fn choice(title: &str, artist: Option<&str>) -> String {
    let name = match artist {
        Some(a) => format!("{title} — {a}"),
        None => title.to_owned(),
    };
    views::clip(&name, 100)
}

async fn autocomplete_play(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let data = ctx.data();
    let partial = partial.trim().to_owned();
    if partial.starts_with("http")
        || classify(&partial).is_some()
        || vidcue_linkresolve::classify(&partial).is_some()
    {
        let choices = (partial.len() <= 100)
            .then(|| serenity::AutocompleteChoice::new(partial.clone(), partial.clone()));
        return CreateAutocompleteResponse::new().set_choices(choices.into_iter().collect());
    }
    let guild = ctx.guild_id().map_or(0, GuildId::get);
    let user = ctx.author().id.get();
    let needle = partial.clone();
    let recent = tokio::time::timeout(
        Duration::from_millis(500),
        data.store
            .call(move |conn| crate::db::queue::recent_matches(conn, guild, &needle, 5)),
    );
    let (root, needle) = (data.config.global_library(), partial.clone());
    let files = tokio::time::timeout(
        Duration::from_millis(500),
        tokio::task::spawn_blocking(move || library::suggest(&root, &needle)),
    );
    let key = partial.to_lowercase();
    let songs = async {
        if partial.chars().count() < 2 {
            return Vec::new();
        }
        if let Some(hit) = data.suggest.get(&key) {
            return hit;
        }
        // Over the limit: only cached, recent and library choices.
        if !data.limiter.try_acquire(user) {
            return Vec::new();
        }
        let search = data
            .catalog
            .search(&partial, SearchSource::Ytmusic, None, 15);
        let found: Vec<(String, String)> = match tokio::time::timeout(SUGGEST_BUDGET, search).await
        {
            Ok(Ok(entries)) => entries
                .iter()
                .filter_map(|e| Some((choice(&e.title, e.artist.as_deref()), e.source.link()?)))
                .collect(),
            _ => return Vec::new(),
        };
        data.suggest.put(key.clone(), found.clone());
        found
    };
    let (recent, files, songs) = tokio::join!(recent, files, songs);
    let mut out: Vec<(String, String)> = Vec::new();
    out.extend(
        recent
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(title, source)| {
                Some((choice(&format!("↺ {title}"), None), source.link()?))
            }),
    );
    out.extend(songs);
    out.extend(
        files
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
            .into_iter()
            .take(5)
            .map(|name| {
                (
                    choice(&format!("📁 {name}"), None),
                    format!("{LIBRARY_PREFIX}{name}"),
                )
            })
            .filter(|(_, value)| value.len() <= 100),
    );
    let mut seen = std::collections::HashSet::new();
    let choices = out
        .into_iter()
        .filter(|(_, value)| seen.insert(value.clone()))
        .take(25)
        .map(|(name, value)| serenity::AutocompleteChoice::new(name, value))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Play a song, a YouTube / YouTube Music link or playlist, or a library file.
#[poise::command(slash_command, guild_only)]
pub async fn play(
    ctx: Context<'_>,
    #[description = "Song, link or library file"]
    #[autocomplete = "autocomplete_play"]
    query: String,
    #[description = "Where to search (default: auto)"] source: Option<SearchSource>,
    #[description = "Where in the queue (default: end)"] position: Option<PlayPosition>,
    #[description = "Shuffle a playlist before adding it"] shuffle: Option<bool>,
) -> Result<(), Error> {
    let position = match position.unwrap_or(PlayPosition::End) {
        PlayPosition::End => Position::End,
        PlayPosition::Next => Position::Next,
        PlayPosition::Now => Position::Now,
    };
    let need = if position == Position::Now {
        Need::Dj
    } else {
        Need::Listener
    };
    let Some(ctl) = gate(ctx, need).await? else {
        return Ok(());
    };
    if let Err(refusal) = play_target(ctl.caller.voice, ctl.bot_channel, ctl.caller.voice_kind) {
        return reply(ctx, refusal.text(), true).await;
    }
    let user = ctx.author().id.get();
    if searches_network(&query, source) && !ctx.data().limiter.try_acquire(user) {
        return reply(ctx, SLOW_DOWN, true).await;
    }
    ctx.defer().await?;
    let source = source.unwrap_or(SearchSource::Auto);
    let result = match resolve_query(ctx.data(), &query, source, user).await {
        Ok((entries, notice)) => add(
            ctx.data(),
            &ctl,
            ctx.channel_id(),
            entries,
            position,
            shuffle.unwrap_or(false),
        )
        .await
        .map(|text| match notice {
            Some(notice) => format!("{text}\n{notice}"),
            None => text,
        }),
        Err(text) => Err(text),
    };
    match result {
        Ok(text) => reply(ctx, text, false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Search and pick songs to add.
#[poise::command(slash_command, guild_only)]
pub async fn search(
    ctx: Context<'_>,
    #[description = "What to look for"] query: String,
    #[description = "Where to search (default: auto)"] source: Option<SearchSource>,
) -> Result<(), Error> {
    if gate(ctx, Need::Member).await?.is_none() {
        return Ok(());
    }
    if !ctx.data().limiter.try_acquire(ctx.author().id.get()) {
        return reply(ctx, SLOW_DOWN, true).await;
    }
    ctx.defer_ephemeral().await?;
    let source = match source.unwrap_or(SearchSource::Auto) {
        SearchSource::Library => SearchSource::Auto,
        other => other,
    };
    let user = ctx.author().id.get();
    let found = tokio::time::timeout(
        Duration::from_secs(15),
        ctx.data().catalog.search(&query, source, Some(user), 25),
    )
    .await;
    let entries = match found {
        Ok(Ok(entries)) if !entries.is_empty() => entries,
        Ok(Ok(_)) => return reply(ctx, "Nothing found.", true).await,
        _ => return reply(ctx, "The search failed; try again.", true).await,
    };
    let guild = ctx.guild_id().map_or(0, GuildId::get);
    let id = ctx.data().searches.insert(guild, user, entries.clone());
    let (embed, rows) = views::search(&entries, guild, id);
    let reply = poise::CreateReply::default()
        .embed(embed)
        .components(rows)
        .ephemeral(true);
    ctx.send(reply).await?;
    Ok(())
}

/// Pause playback.
#[poise::command(slash_command, guild_only)]
pub async fn pause(ctx: Context<'_>) -> Result<(), Error> {
    run_op(ctx, Need::Dj, Op::Pause).await
}

/// Resume playback.
#[poise::command(slash_command, guild_only)]
pub async fn resume(ctx: Context<'_>) -> Result<(), Error> {
    run_op(ctx, Need::Dj, Op::Resume).await
}

/// Skip the song (DJs and the requester at once; others vote).
#[poise::command(slash_command, guild_only)]
pub async fn skip(
    ctx: Context<'_>,
    #[description = "Skip to this queue position (DJ)"]
    #[min = 1]
    to: Option<u32>,
) -> Result<(), Error> {
    if let Some(to) = to {
        return run_op(
            ctx,
            Need::Dj,
            Op::Skip {
                to: Some(to as usize),
            },
        )
        .await;
    }
    vote(ctx, true).await
}

/// Vote to skip the song.
#[poise::command(slash_command, guild_only)]
pub async fn voteskip(ctx: Context<'_>) -> Result<(), Error> {
    vote(ctx, false).await
}

async fn vote(ctx: Context<'_>, dj_skips: bool) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Listener).await? else {
        return Ok(());
    };
    ctx.defer().await?;
    let is_dj = dj_skips && ctl.caller.dj;
    match ctl
        .player
        .vote(ctl.caller.user.get(), is_dj, ctl.caller.listeners.clone())
        .await
    {
        Ok((_, text)) => reply(ctx, text, false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Play the previous song.
#[poise::command(slash_command, guild_only)]
pub async fn previous(ctx: Context<'_>) -> Result<(), Error> {
    run_op(ctx, Need::Dj, Op::Previous).await
}

/// Play the current song from the start.
#[poise::command(slash_command, guild_only)]
pub async fn replay(ctx: Context<'_>) -> Result<(), Error> {
    run_op(ctx, Need::Dj, Op::Replay).await
}

/// Stop and clear the queue.
#[poise::command(slash_command, guild_only)]
pub async fn stop(
    ctx: Context<'_>,
    #[description = "Also leave the voice channel"] leave: Option<bool>,
) -> Result<(), Error> {
    let leave = leave.unwrap_or(false);
    run_op(ctx, Need::Dj, Op::Stop { leave }).await
}

/// Jump to a position: 1:23, 83, +30 or -10.
#[poise::command(slash_command, guild_only)]
pub async fn seek(
    ctx: Context<'_>,
    #[description = "1:23, 83, +30 or -10"] position: String,
) -> Result<(), Error> {
    match timeparse::parse(&position) {
        Some(target) => run_op(ctx, Need::Dj, Op::Seek(target)).await,
        None => reply(ctx, "Use a position like 1:23, 83, +30 or -10.", true).await,
    }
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
    run_op(ctx, Need::Dj, Op::Volume(level)).await
}

/// Loop the song or the queue.
#[poise::command(slash_command, guild_only, rename = "loop")]
pub async fn loop_mode(
    ctx: Context<'_>,
    #[description = "off, track or queue (default: next mode)"] mode: Option<LoopChoice>,
) -> Result<(), Error> {
    let mode = mode.map(|m| match m {
        LoopChoice::Off => LoopMode::Off,
        LoopChoice::Track => LoopMode::Track,
        LoopChoice::Queue => LoopMode::Queue,
    });
    run_op(ctx, Need::Dj, Op::Loop(mode)).await
}

/// Shuffle the queue.
#[poise::command(slash_command, guild_only)]
pub async fn shuffle(ctx: Context<'_>) -> Result<(), Error> {
    run_op(ctx, Need::Dj, Op::Shuffle).await
}

/// Post the player controls here.
#[poise::command(slash_command, guild_only)]
pub async fn nowplaying(ctx: Context<'_>) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    if ctl.player.snapshot().and_then(|s| s.now).is_none() {
        return reply(ctx, "Nothing is playing.", true).await;
    }
    ctx.data()
        .nowplaying
        .repost(ctl.caller.guild, ctx.channel_id(), &ctl.player)
        .await;
    reply(ctx, "Posted the player.", true).await
}

/// Show the queue.
#[poise::command(slash_command, guild_only)]
pub async fn queue(
    ctx: Context<'_>,
    #[description = "Page"]
    #[min = 1]
    page: Option<u32>,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    ctx.defer_ephemeral().await?;
    let page = page.map_or(0, |p| p.saturating_sub(1) as usize);
    let view = ctl
        .player
        .queue_page(page)
        .await
        .map_err(anyhow::Error::msg)?;
    let (embed, rows) = views::queue(&view, ctl.caller.guild.get());
    ctx.send(
        poise::CreateReply::default()
            .embed(embed)
            .components(rows)
            .ephemeral(true),
    )
    .await?;
    Ok(())
}

/// Remove a song from the queue (DJs, or your own songs).
#[poise::command(slash_command, guild_only)]
pub async fn remove(
    ctx: Context<'_>,
    #[description = "Queue position"]
    #[min = 1]
    index: u32,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Listener).await? else {
        return Ok(());
    };
    ctx.defer().await?;
    let op = Op::Remove {
        index: index as usize,
        user: ctl.caller.user.get(),
        is_dj: ctl.caller.dj,
    };
    match ctl.player.op(op).await {
        Ok(text) => reply(ctx, text, false).await,
        Err(text) => reply(ctx, text, true).await,
    }
}

/// Move a song in the queue.
#[poise::command(slash_command, guild_only, rename = "move")]
pub async fn move_entry(
    ctx: Context<'_>,
    #[description = "From position"]
    #[min = 1]
    from: u32,
    #[description = "To position"]
    #[min = 1]
    to: u32,
) -> Result<(), Error> {
    let op = Op::Move {
        from: from as usize,
        to: to as usize,
    };
    run_op(ctx, Need::Dj, op).await
}

/// Clear the queue: upcoming songs, your songs, or everything.
#[poise::command(slash_command, guild_only)]
pub async fn clear(
    ctx: Context<'_>,
    #[description = "What to clear (default: upcoming)"] scope: Option<ClearChoice>,
) -> Result<(), Error> {
    let user = ctx.author().id.get();
    let (need, scope) = match scope.unwrap_or(ClearChoice::Upcoming) {
        ClearChoice::Mine => (Need::Listener, ClearScope::Mine(user)),
        ClearChoice::Upcoming => (Need::Dj, ClearScope::Upcoming),
        ClearChoice::All => (Need::Dj, ClearScope::All),
    };
    run_op(ctx, need, Op::Clear(scope)).await
}

/// Keep playing related songs when the queue ends.
#[poise::command(slash_command, guild_only)]
pub async fn autoplay(
    ctx: Context<'_>,
    #[description = "On or off (default: toggle)"] enabled: Option<bool>,
) -> Result<(), Error> {
    run_op(ctx, Need::Dj, Op::Autoplay(enabled)).await
}

/// Lyrics for the current song, or for a search.
#[poise::command(slash_command, guild_only)]
pub async fn lyrics(
    ctx: Context<'_>,
    #[description = "Song to look up (default: the current one)"] query: Option<String>,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    if !ctx.data().limiter.try_acquire(ctl.caller.user.get()) {
        return reply(ctx, SLOW_DOWN, true).await;
    }
    ctx.defer_ephemeral().await?;
    let status = ctl.player.snapshot();
    let embed = views::lyrics(ctx.data(), status.as_ref(), query.as_deref()).await;
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
        .await?;
    Ok(())
}

/// Recently played songs.
#[poise::command(slash_command, guild_only)]
pub async fn history(
    ctx: Context<'_>,
    #[description = "Page"]
    #[min = 1]
    page: Option<u32>,
) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let (guild, page) = (
        ctl.caller.guild.get(),
        page.map_or(0, |p| p.saturating_sub(1) as usize),
    );
    let rows = ctx
        .data()
        .store
        .call(move |conn| crate::db::queue::history_page(conn, guild, page, 10))
        .await?;
    let embed = views::history(&rows, page);
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
        .await?;
    Ok(())
}

/// Send yourself a link to the current song.
#[poise::command(slash_command, guild_only)]
pub async fn grab(ctx: Context<'_>) -> Result<(), Error> {
    let Some(ctl) = gate(ctx, Need::Member).await? else {
        return Ok(());
    };
    let Some(entry) = ctl.player.snapshot().and_then(|s| s.now) else {
        return reply(ctx, "Nothing is playing.", true).await;
    };
    let text = match entry.source.link() {
        Some(link) => format!("{} — {link}", entry.title),
        None => format!("{} (from the server library)", entry.title),
    };
    let dm = serenity::CreateMessage::new()
        .content(text)
        .allowed_mentions(serenity::CreateAllowedMentions::new());
    match ctx.author().direct_message(ctx, dm).await {
        Ok(_) => reply(ctx, "Sent you a DM.", true).await,
        Err(_) => reply(ctx, "I couldn't DM you; check your privacy settings.", true).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_entries_use_the_file_stem() {
        let e = library_entry("albums/One Song.flac", 7);
        assert_eq!(e.title, "One Song");
        assert_eq!(
            e.source,
            SourceRef::Local {
                name: "albums/One Song.flac".into()
            }
        );
        assert_eq!(e.requester, Some(7));
    }

    #[test]
    fn only_searches_spend_the_search_limit() {
        assert!(searches_network("some song", None));
        assert!(searches_network("some song", Some(SearchSource::Ytmusic)));
        assert!(!searches_network("some song", Some(SearchSource::Library)));
        assert!(!searches_network("library:a.flac", None));
        assert!(!searches_network(
            "https://www.youtube.com/watch?v=abcdefghijk",
            None
        ));
        assert!(!searches_network("https://example.org/a", None));
    }

    #[test]
    fn suggest_cache_evicts_the_oldest_answer_only() {
        let cache = SuggestCache::default();
        for i in 0..SUGGEST_CACHE {
            cache.put(format!("q{i}"), Vec::new());
        }
        cache.put("new".into(), Vec::new());
        let map = cache.map.lock().unwrap();
        assert_eq!(map.len(), SUGGEST_CACHE);
        assert!(map.contains_key("new"));
    }

    #[test]
    fn choices_fit_discord() {
        let long = "x".repeat(150);
        assert_eq!(choice(&long, Some("a")).chars().count(), 100);
        assert_eq!(choice("Song", Some("Artist")), "Song — Artist");
    }
}
