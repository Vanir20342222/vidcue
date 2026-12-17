//! Dashboard JSON API. Every guild route checks membership through the bot (non-members get
//! 404), and every POST checks the session's CSRF token and the request origin.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use poise::serenity_prelude as serenity;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use serenity::{ChannelType, GuildId, UserId};

use super::WebState;
use super::access::{self, Access, BotLink};
use super::auth;
use crate::db::settings::{self as dbs, GuildSettings};
use crate::db::web::{self as dbw, Session};
use crate::discord::music;
use crate::player::queue::{AddedVia, ClearScope, Entry, LoopMode, Position, SourceRef};
use crate::player::sources::SearchSource;
use crate::player::{Op, PlayerHandle, Status, timeparse};

pub type ApiResult = Result<Response, Response>;

pub(crate) fn err(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({ "error": text }))).into_response()
}

fn not_found() -> Response {
    err(StatusCode::NOT_FOUND, "Not found.")
}

pub struct Ctx<'a> {
    pub session: Session,
    pub access: Access,
    pub player: PlayerHandle,
    pub settings: GuildSettings,
    pub link: &'a BotLink,
}

/// Session, guild membership and (for writes) CSRF.
pub async fn guard<'a>(
    state: &'a WebState,
    headers: &HeaderMap,
    guild: u64,
    write: bool,
) -> Result<Ctx<'a>, Response> {
    let session = auth::current(state, headers)
        .await
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "Log in first."))?;
    if write && !auth::csrf_ok(state, headers, &session) {
        return Err(err(StatusCode::FORBIDDEN, "Reload the page and try again."));
    }
    if !state.config.guild_allowed(Some(guild)) {
        return Err(not_found());
    }
    let link = state.link.get().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "The bot is still connecting.",
        )
    })?;
    let guild_id = GuildId::new(guild);
    let settings = state
        .store
        .call(move |conn| dbs::load(conn, guild))
        .await
        .map_err(|error| {
            tracing::warn!(guild, %error, "could not load dashboard guild settings");
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not load server settings.",
            )
        })?;
    let player = link.players.get(guild_id);
    let access = access::resolve(
        link,
        &state.members,
        &player,
        guild_id,
        UserId::new(session.user.id),
        &settings,
    )
    .await
    .ok_or_else(not_found)?;
    Ok(Ctx {
        session,
        access,
        player,
        settings,
        link,
    })
}

#[derive(Serialize)]
pub(crate) struct EntryJson {
    index: Option<usize>,
    title: String,
    artist: Option<String>,
    duration_ms: Option<u64>,
    /// Small artwork for lists.
    artwork: Option<String>,
    /// Large artwork for the hero (may 404 for some videos; the page falls back to `artwork`).
    artwork_large: Option<String>,
    kind: &'static str,
    link: Option<String>,
    live: bool,
    requester: Option<String>,
    /// The requester's user id, so the page can offer listeners "remove" on their own songs only.
    requester_id: Option<String>,
    autoplay: bool,
}

pub(crate) fn entry_json(
    link: &BotLink,
    guild: GuildId,
    index: Option<usize>,
    e: &Entry,
) -> EntryJson {
    EntryJson {
        index,
        title: e.title.clone(),
        artist: e.artist.clone(),
        duration_ms: e.duration_ms,
        artwork: e.artwork.as_deref().and_then(|a| artwork_url(a, false)),
        artwork_large: e.artwork.as_deref().and_then(|a| artwork_url(a, true)),
        kind: e.source.kind(),
        link: e.source.link(),
        live: e.live,
        requester: e.requester.map(|id| requester_name(link, guild, id)),
        requester_id: e.requester.map(|id| id.to_string()),
        autoplay: e.added_via == AddedVia::Autoplay,
    }
}

/// YouTube Music artwork comes as `…=w120-h120-…` (Google image server sizes) and video
/// artwork as `hqdefault.jpg`, a 4:3 frame with black bars around 16:9 videos. Lists get a
/// bar-free 16:9 frame (`mqdefault`); the hero gets 544 px squares or the 1280×720 frame.
pub fn artwork_url(url: &str, large: bool) -> Option<String> {
    if !url.starts_with("https://") {
        return None;
    }
    let host = url.split('/').nth(2).unwrap_or_default();
    if host.ends_with("googleusercontent.com") || host.ends_with("ggpht.com") {
        let size = if large { "w544-h544" } else { "w120-h120" };
        return Some(match url.rsplit_once('=') {
            Some((base, params)) if params.starts_with('w') || params.starts_with('s') => {
                let rest: Vec<&str> = params
                    .split('-')
                    .filter(|p| {
                        !(p.starts_with('w') || p.starts_with('h') || p.starts_with('s'))
                            || p.len() == 1
                    })
                    .collect();
                let mut out = format!("{base}={size}");
                for part in rest {
                    out.push('-');
                    out.push_str(part);
                }
                out
            }
            _ => url.to_owned(),
        });
    }
    if host == "i.ytimg.com" {
        let parts: Vec<&str> = url.split('/').collect();
        if parts.len() >= 5 && (parts[3] == "vi" || parts[3] == "vi_webp") {
            let id = parts[4];
            let file = if large { "hq720.jpg" } else { "mqdefault.jpg" };
            return Some(format!("https://i.ytimg.com/vi/{id}/{file}"));
        }
    }
    Some(url.to_owned())
}

fn requester_name(link: &BotLink, guild: GuildId, id: u64) -> String {
    let user = UserId::new(id);
    if let Some(g) = link.cache.guild(guild)
        && let Some(m) = g.voice_states.get(&user).and_then(|s| s.member.as_ref())
    {
        return m.display_name().to_owned();
    }
    link.cache
        .user(user)
        .map_or_else(|| "someone".to_owned(), |u| u.display_name().to_owned())
}

fn channel_name(
    link: &BotLink,
    guild: GuildId,
    channel: Option<serenity::ChannelId>,
) -> Option<String> {
    let channel = channel?;
    link.cache
        .guild(guild)
        .and_then(|g| g.channels.get(&channel).map(|c| c.name.clone()))
}

/// Everything the page shows, in one object (sent on load and on every change).
pub async fn snapshot(ctx: &Ctx<'_>, status: &Status) -> Value {
    let link = ctx.link;
    let guild = ctx.access.guild;
    let queue = ctx
        .player
        .queue_page_with_size(0, usize::MAX)
        .await
        .map(|view| {
            view.entries
                .iter()
                .map(|(i, e)| entry_json(link, guild, Some(*i), e))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({
        "guild": { "id": guild.get().to_string(), "name": ctx.access.guild_name, "icon": ctx.access.guild_icon },
        "me": {
            "dj": ctx.access.dj,
            "manager": ctx.access.manager,
            "can_add": ctx.access.can_add(),
            "voice": channel_name(link, guild, ctx.access.voice),
        },
        "player": {
            "connected": status.channel.is_some(),
            "channel": channel_name(link, guild, status.channel),
            "now": status.now.as_ref().map(|e| entry_json(link, guild, None, e)),
            "loading": status.loading,
            "paused": status.paused,
            "live": status.live,
            "position_ms": status.position().as_millis() as u64,
            "duration_ms": status.duration_ms,
            "volume": status.volume_percent,
            "loop": status.loop_mode.as_str(),
            "autoplay": status.autoplay,
            "votes": status.votes,
            "votes_needed": status.votes_needed,
        },
        "queue": queue,
    })
}

pub async fn state(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let status = ctx
        .player
        .status()
        .await
        .map_err(|e| err(StatusCode::SERVICE_UNAVAILABLE, &e))?;
    let mut body = snapshot(&ctx, &status).await;
    body["csrf"] = json!(ctx.session.csrf);
    Ok(Json(body).into_response())
}

/// Server-sent events: a fresh snapshot whenever the player changes (at most ~3 per second),
/// plus a periodic one so positions and permissions stay current.
pub async fn events(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
) -> Result<impl IntoResponse, Response> {
    guard(&state, &headers, guild, false).await?;
    let rx = state
        .link
        .get()
        .ok_or_else(|| {
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "The bot is still connecting.",
            )
        })?
        .players
        .get(GuildId::new(guild))
        .subscribe();
    let mut shutdown = state.shutdown.clone();
    let stream = futures_util::stream::unfold(
        (state, headers, rx, true),
        move |(state, headers, mut rx, first)| async move {
            if !first {
                let _ = tokio::time::timeout(Duration::from_secs(15), rx.changed()).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            let ctx = guard(&state, &headers, guild, false).await.ok()?;
            let status = rx.borrow_and_update().clone();
            let data = snapshot(&ctx, &status).await;
            drop(ctx);
            let event = Event::default().event("state").data(data.to_string());
            Some((Ok::<_, Infallible>(event), (state, headers, rx, false)))
        },
    );
    let stream = stream.take_until(async move {
        let _ = shutdown.wait_for(|stopping| *stopping).await;
    });
    // The reverse proxy must pass events through at once instead of buffering them.
    let headers = [
        (
            axum::http::HeaderName::from_static("x-accel-buffering"),
            "no",
        ),
        (axum::http::header::CACHE_CONTROL, "no-cache"),
    ];
    Ok((
        headers,
        Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))),
    ))
}

#[derive(Deserialize)]
pub struct OpBody {
    action: String,
    #[serde(default)]
    value: Option<Value>,
}

pub async fn op(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Json(body): Json<OpBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let a = &ctx.access;
    let user = ctx.session.user.id;
    match body.action.as_str() {
        "join" => {
            join_if_needed(&ctx).await?;
            return Ok(ok("Joined."));
        }
        "skip" => {
            if a.bot_channel.is_some() && !a.dj && !a.listeners.contains(&user) {
                return Err(err(
                    StatusCode::FORBIDDEN,
                    "Join the voice channel to vote.",
                ));
            }
            let (_, text) = ctx
                .player
                .vote(user, a.dj, a.listeners.clone())
                .await
                .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?;
            return Ok(ok(&text));
        }
        _ => {}
    }
    let op = match action_op(&body.action, body.value.as_ref(), user, a.dj) {
        None => return Err(err(StatusCode::BAD_REQUEST, "Unknown action.")),
        Some(Err(text)) => return Err(err(StatusCode::BAD_REQUEST, text)),
        Some(Ok(op)) => op,
    };
    // Removing your own songs is open to everyone who may add; everything else is DJ-only.
    let own = matches!(op, Op::Remove { .. } | Op::Clear(ClearScope::Mine(_)));
    if !(a.dj || own && a.can_add()) {
        return Err(err(StatusCode::FORBIDDEN, "Only DJs can do that."));
    }
    ctx.player
        .op(op)
        .await
        .map(|t| ok(&t))
        .map_err(|t| err(StatusCode::BAD_REQUEST, &t))
}

pub(crate) fn ok(text: &str) -> Response {
    Json(json!({ "ok": true, "text": text })).into_response()
}

pub(crate) async fn join_if_needed(ctx: &Ctx<'_>) -> Result<(), Response> {
    let a = &ctx.access;
    let (target, needs_join) =
        crate::discord::voice::play_target(a.voice, a.bot_channel, a.voice_kind)
            .map_err(|r| err(StatusCode::FORBIDDEN, r.text()))?;
    if needs_join {
        ctx.player
            .join(target)
            .await
            .map_err(|e| err(StatusCode::BAD_GATEWAY, &e))?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct SearchQuery {
    q: String,
    #[serde(default)]
    source: Option<String>,
}

fn search_source(s: Option<&str>) -> SearchSource {
    match s {
        Some("youtube") => SearchSource::Youtube,
        Some("ytmusic") => SearchSource::Ytmusic,
        Some("library") => SearchSource::Library,
        _ => SearchSource::Auto,
    }
}

/// The text `/play` (and [`enqueue`]) accepts for one search result.
fn play_ref(e: &Entry) -> String {
    match &e.source {
        SourceRef::Youtube {
            video_id,
            music: true,
        } => format!("https://music.youtube.com/watch?v={video_id}"),
        SourceRef::Youtube {
            video_id,
            music: false,
        } => format!("https://www.youtube.com/watch?v={video_id}"),
        SourceRef::Local { name } => format!("{}{name}", music::LIBRARY_PREFIX),
        SourceRef::Linked { meta } => meta.url.clone(),
        SourceRef::Page { url } => url.clone(),
    }
}

pub async fn search(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Query(q): Query<SearchQuery>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let query = q.q.trim().to_owned();
    if query.is_empty() || query.len() > 200 {
        return Ok(Json(json!({ "results": [] })).into_response());
    }
    let source = search_source(q.source.as_deref());
    let user = ctx.session.user.id;
    let results: Vec<Entry> = if source == SearchSource::Library {
        let root = state.config.global_library();
        let names = tokio::task::spawn_blocking(move || crate::library::suggest(&root, &query))
            .await
            .unwrap_or_default();
        names
            .iter()
            .map(|n| music::library_entry(n, user))
            .collect()
    } else {
        if !state.limiter.try_acquire(user) {
            return Err(err(StatusCode::TOO_MANY_REQUESTS, "Slow down a little."));
        }
        tokio::time::timeout(
            Duration::from_secs(15),
            ctx.link.catalog.search(&query, source, Some(user), 20),
        )
        .await
        .map_err(|_| err(StatusCode::GATEWAY_TIMEOUT, "The search took too long."))?
        .map_err(|e| {
            tracing::warn!("web search failed: {e:#}");
            err(StatusCode::BAD_GATEWAY, "The search failed; try again.")
        })?
    };
    let guild_id = ctx.access.guild;
    let results: Vec<Value> = results
        .iter()
        .map(|e| {
            let mut v =
                serde_json::to_value(entry_json(ctx.link, guild_id, None, e)).unwrap_or_default();
            v["ref"] = json!(play_ref(e));
            v
        })
        .collect();
    Ok(Json(json!({ "results": results })).into_response())
}

#[derive(Deserialize)]
pub struct EnqueueBody {
    query: String,
    #[serde(default)]
    position: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    shuffle: bool,
}

pub async fn enqueue(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Json(body): Json<EnqueueBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    if !ctx.access.can_add() {
        return Err(err(StatusCode::FORBIDDEN, "Join a voice channel first."));
    }
    let position = match body.position.as_deref() {
        Some("next") => Position::Next,
        Some("now") if ctx.access.dj => Position::Now,
        Some("now") => return Err(err(StatusCode::FORBIDDEN, "Only DJs can play right away.")),
        _ => Position::End,
    };
    let query = body.query.trim();
    if query.is_empty() || query.len() > 500 {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Type a song, link or file name.",
        ));
    }
    let user = ctx.session.user.id;
    let source = search_source(body.source.as_deref());
    let is_search = source != SearchSource::Library
        && !query.starts_with(music::LIBRARY_PREFIX)
        && !query.starts_with("https://")
        && vidcue_linkresolve::classify(query).is_none();
    if is_search && !state.limiter.try_acquire(user) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "Slow down a little."));
    }
    let (mut entries, notice) =
        music::resolve_query_with(&state.config, &ctx.link.catalog, query, source, user)
            .await
            .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?;
    for e in &mut entries {
        e.added_via = AddedVia::Web;
    }
    join_if_needed(&ctx).await?;
    let text = ctx
        .player
        .enqueue(entries, position, body.shuffle)
        .await
        .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?;
    Ok(ok(&match notice {
        Some(notice) => format!("{text} {notice}"),
        None => text,
    }))
}

#[derive(Serialize, Deserialize)]
pub struct SettingsJson {
    default_volume: u16,
    dj_role_id: Option<String>,
    vote_skip_ratio: f64,
    vote_skip_min: u32,
    autoplay: bool,
    sponsorblock: bool,
    stay_24_7: bool,
    idle_leave_seconds: u64,
    text_channel_id: Option<String>,
}

pub async fn get_settings(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let s = &ctx.settings;
    let (roles, channels) = match ctx.link.cache.guild(ctx.access.guild) {
        Some(g) => {
            let mut roles: Vec<_> = g
                .roles
                .values()
                .filter(|r| r.id.get() != guild && !r.managed)
                .map(|r| {
                    (
                        r.position,
                        json!({ "id": r.id.get().to_string(), "name": r.name }),
                    )
                })
                .collect();
            roles.sort_by_key(|(p, _)| std::cmp::Reverse(*p));
            let mut channels: Vec<_> = g
                .channels
                .values()
                .filter(|c| c.kind == ChannelType::Text)
                .map(|c| {
                    (
                        c.position,
                        json!({ "id": c.id.get().to_string(), "name": c.name }),
                    )
                })
                .collect();
            channels.sort_by_key(|(p, _)| *p);
            (
                roles.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
                channels.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
            )
        }
        None => (Vec::new(), Vec::new()),
    };
    Ok(Json(json!({
        "editable": ctx.access.manager,
        "settings": SettingsJson {
            default_volume: s.default_volume,
            dj_role_id: s.dj_role_id.map(|i| i.to_string()),
            vote_skip_ratio: s.vote_skip_ratio,
            vote_skip_min: s.vote_skip_min,
            autoplay: s.autoplay,
            sponsorblock: s.sponsorblock,
            stay_24_7: s.stay_24_7,
            idle_leave_seconds: s.idle_leave_seconds,
            text_channel_id: s.text_channel_id.map(|i| i.to_string()),
        },
        "roles": roles,
        "channels": channels,
    }))
    .into_response())
}

/// Validates edited settings against the guild (role and channel must exist there).
pub fn apply_settings(
    mut current: GuildSettings,
    body: &SettingsJson,
    role_exists: impl Fn(u64) -> bool,
    channel_exists: impl Fn(u64) -> bool,
) -> Result<GuildSettings, &'static str> {
    let id = |v: &Option<String>| -> Result<Option<u64>, &'static str> {
        match v.as_deref().map(str::trim) {
            None | Some("") => Ok(None),
            Some(s) => s.parse().map(Some).map_err(|_| "Bad id."),
        }
    };
    if body.default_volume > crate::player::MAX_VOLUME {
        return Err("Volume must be 0–200.");
    }
    if !(body.vote_skip_ratio > 0.0 && body.vote_skip_ratio <= 1.0) {
        return Err("Vote ratio must be above 0 and at most 1.");
    }
    if !(1..=100).contains(&body.vote_skip_min) {
        return Err("Minimum votes must be 1–100.");
    }
    if body.idle_leave_seconds > 24 * 3600 {
        return Err("Idle time must be at most 24 hours.");
    }
    let role = id(&body.dj_role_id)?;
    if role.is_some_and(|r| !role_exists(r)) {
        return Err("That role does not exist.");
    }
    let channel = id(&body.text_channel_id)?;
    if channel.is_some_and(|c| !channel_exists(c)) {
        return Err("That channel does not exist.");
    }
    current.default_volume = body.default_volume;
    current.dj_role_id = role;
    current.vote_skip_ratio = body.vote_skip_ratio;
    current.vote_skip_min = body.vote_skip_min;
    current.autoplay = body.autoplay;
    current.sponsorblock = body.sponsorblock;
    current.stay_24_7 = body.stay_24_7;
    current.idle_leave_seconds = body.idle_leave_seconds;
    current.text_channel_id = channel;
    Ok(current)
}

pub async fn put_settings(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Json(body): Json<SettingsJson>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    if !ctx.access.manager {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only server managers can change settings.",
        ));
    }
    let g = ctx.link.cache.guild(ctx.access.guild).map(|g| {
        (
            g.roles
                .keys()
                .map(|r| r.get())
                .collect::<std::collections::HashSet<_>>(),
            g.channels
                .values()
                .filter(|c| c.kind == ChannelType::Text)
                .map(|c| c.id.get())
                .collect::<std::collections::HashSet<_>>(),
        )
    });
    let Some((roles, channels)) = g else {
        return Err(err(
            StatusCode::SERVICE_UNAVAILABLE,
            "The bot is still connecting.",
        ));
    };
    let new = apply_settings(
        ctx.settings.clone(),
        &body,
        |r| roles.contains(&r),
        |c| channels.contains(&c),
    )
    .map_err(|t| err(StatusCode::BAD_REQUEST, t))?;
    let user = ctx.session.user.id;
    let autoplay = new.autoplay;
    state
        .store
        .call(move |conn| {
            dbw::save_settings(conn, guild, &new, user, dbw::now_s() * 1000)?;
            dbw::audit(conn, Some(guild), Some(user), "settings.update", &json!({}))
        })
        .await
        .map_err(|e| {
            tracing::warn!("settings save failed: {e:#}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "Saving failed.")
        })?;
    // The running player keeps its own autoplay flag; follow the saved value.
    let _ = ctx.player.op(Op::Autoplay(Some(autoplay))).await;
    Ok(ok("Saved."))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    #[serde(default)]
    page: usize,
}

/// Recently played songs, newest first, each once, with a reference that plays it again.
pub async fn history(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Query(q): Query<HistoryQuery>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let page = q.page.min(50);
    let rows = state
        .store
        .call(move |conn| crate::db::queue::history_page(conn, guild, page, 60))
        .await
        .map_err(|error| {
            tracing::warn!(guild, %error, "history read failed");
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not load the history.",
            )
        })?;
    let mut seen = std::collections::HashSet::new();
    let items: Vec<Value> = rows
        .into_iter()
        .filter_map(|row| {
            let source = row.source?;
            let entry = Entry {
                source,
                title: row.title,
                artist: row.artist,
                duration_ms: None,
                artwork: row.artwork,
                requester: row.requester,
                added_via: AddedVia::Slash,
                live: false,
            };
            let reference = play_ref(&entry);
            seen.insert(reference.clone()).then(|| {
                json!({
                    "title": entry.title,
                    "artist": entry.artist,
                    "artwork": entry.artwork.as_deref().and_then(|a| artwork_url(a, false)),
                    "ref": reference,
                    "kind": entry.source.kind(),
                    "played_at_ms": row.played_at_ms,
                    "requester": entry.requester.map(|id| requester_name(ctx.link, ctx.access.guild, id)),
                })
            })
        })
        .collect();
    Ok(Json(json!({ "items": items, "page": page })).into_response())
}

#[derive(Deserialize)]
pub struct LibraryQuery {
    #[serde(default)]
    q: String,
}

pub async fn library(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Query(q): Query<LibraryQuery>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let root = state.config.global_library();
    let partial = q.q.trim().chars().take(100).collect::<String>();
    let names = tokio::task::spawn_blocking(move || crate::library::suggest(&root, &partial))
        .await
        .unwrap_or_default();
    let user = ctx.session.user.id;
    let items: Vec<Value> = names
        .iter()
        .map(|n| {
            let e = music::library_entry(n, user);
            json!({ "title": e.title, "ref": play_ref(&e), "kind": "local" })
        })
        .collect();
    Ok(Json(json!({ "results": items, "can_upload": ctx.access.dj })).into_response())
}

pub async fn me(State(state): State<WebState>, headers: HeaderMap) -> ApiResult {
    let session = auth::current(&state, &headers)
        .await
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "Log in first."))?;
    let mut guilds = Vec::new();
    if let Some(link) = state.link.get() {
        for &g in &state.config.guild_allowlist {
            let gid = GuildId::new(g);
            let Some((name, icon)) = link
                .cache
                .guild(gid)
                .map(|g| (g.name.clone(), g.icon.map(|h| h.to_string())))
            else {
                continue;
            };
            if state
                .members
                .get(&link.http, gid, UserId::new(session.user.id))
                .await
                .is_some()
            {
                guilds.push(json!({ "id": g.to_string(), "name": name, "icon": icon }));
            }
        }
    }
    Ok(Json(json!({
        "user": {
            "id": session.user.id.to_string(),
            "name": session.user.display_name(),
            "avatar": session.user.avatar,
        },
        "csrf": session.csrf,
        "guilds": guilds,
    }))
    .into_response())
}

/// Maps a dashboard action to a player operation; `None` for unknown actions.
pub fn action_op(
    action: &str,
    value: Option<&Value>,
    user: u64,
    dj: bool,
) -> Option<Result<Op, &'static str>> {
    let num = || value.and_then(Value::as_u64);
    let text = || value.and_then(Value::as_str);
    Some(Ok(match action {
        "pause" => Op::Pause,
        "resume" => Op::Resume,
        "previous" => Op::Previous,
        "replay" => Op::Replay,
        "stop" => Op::Stop { leave: false },
        "leave" => Op::Stop { leave: true },
        "shuffle" => Op::Shuffle,
        "autoplay" => Op::Autoplay(value.and_then(Value::as_bool)),
        "loop" => Op::Loop(text().map(LoopMode::parse)),
        "volume" => match num() {
            Some(v) if v <= u64::from(crate::player::MAX_VOLUME) => Op::Volume(v as u16),
            _ => return Some(Err("Volume must be 0–200.")),
        },
        "seek" => {
            let raw = match value {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) => s.clone(),
                _ => return Some(Err("Seek needs a position.")),
            };
            match timeparse::parse(&raw) {
                Some(t) => Op::Seek(t),
                None => return Some(Err("Use a time like 1:23.")),
            }
        }
        "remove" => match num() {
            Some(index) => Op::Remove {
                index: index as usize,
                user,
                is_dj: dj,
            },
            None => return Some(Err("Which song?")),
        },
        "move" => {
            let pair = value.and_then(Value::as_array);
            match pair.map(|p| {
                (
                    p.first().and_then(Value::as_u64),
                    p.get(1).and_then(Value::as_u64),
                )
            }) {
                Some((Some(from), Some(to))) => Op::Move {
                    from: from as usize,
                    to: to as usize,
                },
                _ => return Some(Err("Move needs two positions.")),
            }
        }
        "clear" => Op::Clear(match text() {
            Some("mine") => ClearScope::Mine(user),
            Some("all") => ClearScope::All,
            _ => ClearScope::Upcoming,
        }),
        _ => return None,
    }))
}

#[cfg(test)]
mod artwork_tests {
    use super::artwork_url;

    #[test]
    fn music_art_is_resized_and_video_frames_lose_their_bars() {
        let m = "https://yt3.googleusercontent.com/abc=w120-h120-l90-rj";
        assert_eq!(
            artwork_url(m, true).unwrap(),
            "https://yt3.googleusercontent.com/abc=w544-h544-l90-rj"
        );
        assert_eq!(artwork_url(m, false).unwrap(), m);
        let big = "https://yt3.googleusercontent.com/x=w544-h544-s-l90-rj";
        assert_eq!(
            artwork_url(big, false).unwrap(),
            "https://yt3.googleusercontent.com/x=w120-h120-s-l90-rj"
        );
        let v = "https://i.ytimg.com/vi/fPg-o9YBmhg/hqdefault.jpg?sqp=abc&rs=def";
        assert_eq!(
            artwork_url(v, false).unwrap(),
            "https://i.ytimg.com/vi/fPg-o9YBmhg/mqdefault.jpg"
        );
        assert_eq!(
            artwork_url(v, true).unwrap(),
            "https://i.ytimg.com/vi/fPg-o9YBmhg/hq720.jpg"
        );
        assert_eq!(artwork_url("http://insecure.invalid/a.jpg", true), None);
        assert_eq!(
            artwork_url("https://cdn.example.org/a.jpg", true).unwrap(),
            "https://cdn.example.org/a.jpg"
        );
    }
}

#[derive(Deserialize)]
pub struct StatsQuery {
    /// `30d`, `90d`, `365d` or `all`.
    #[serde(default)]
    range: Option<String>,
    /// Minutes to add to UTC for the viewer's local time (UTC+1 is `60`).
    #[serde(default)]
    tz: i64,
}

/// How many days a named range covers; `None` is "all time".
fn range_days(range: Option<&str>) -> Result<Option<i64>, Response> {
    match range.unwrap_or("30d") {
        "30d" => Ok(Some(30)),
        "90d" => Ok(Some(90)),
        "365d" => Ok(Some(365)),
        "all" => Ok(None),
        _ => Err(err(StatusCode::BAD_REQUEST, "Unknown range.")),
    }
}

#[cfg(test)]
#[test]
fn stats_ranges() {
    assert_eq!(range_days(None).unwrap(), Some(30));
    assert_eq!(range_days(Some("365d")).unwrap(), Some(365));
    assert_eq!(range_days(Some("all")).unwrap(), None);
    assert_eq!(
        range_days(Some("7y")).unwrap_err().status(),
        StatusCode::BAD_REQUEST
    );
}

/// Listening statistics for the Stats view: totals with the previous period, a timeline,
/// rankings and a weekday × hour heatmap, in the viewer's time zone.
pub async fn stats(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Query(q): Query<StatsQuery>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    const DAY: i64 = 86_400_000;
    let days = range_days(q.range.as_deref())?;
    let offset = q.tz.clamp(-14 * 60, 14 * 60) * 60_000;
    let now = crate::player::unix_ms();
    // Windows start at the viewer's local midnight so the first bar is a whole day.
    let local_midnight = move |ms: i64| (ms + offset).div_euclid(DAY) * DAY - offset;
    let result = state
        .store
        .call(move |conn| {
            let from = match days {
                Some(days) => local_midnight(now) - (days - 1) * DAY,
                None => crate::db::stats::first_play(conn, guild)?
                    .map_or(local_midnight(now) - 29 * DAY, local_midnight),
            };
            crate::db::stats::compute(conn, guild, from, now + 1, offset, days.is_some(), 10)
        })
        .await
        .map_err(|error| {
            tracing::warn!(guild, %error, "stats read failed");
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not load the statistics.",
            )
        })?;
    let totals = |t: &crate::db::stats::Totals| {
        json!({
            "plays": t.plays,
            "skipped": t.skipped,
            "listened_ms": t.listened_ms,
            "unique_songs": t.unique_songs,
            "listeners": t.listeners,
        })
    };
    let ranked = |list: &[crate::db::stats::Ranked]| {
        list.iter()
            .map(|r| json!({ "name": r.key, "plays": r.plays, "listened_ms": r.listened_ms }))
            .collect::<Vec<_>>()
    };
    let songs: Vec<Value> = result
        .top_songs
        .iter()
        .map(|s| {
            let reference = serde_json::from_str::<SourceRef>(&s.source_ref)
                .ok()
                .map(|source| {
                    play_ref(&Entry {
                        source,
                        title: s.title.clone(),
                        artist: s.artist.clone(),
                        duration_ms: None,
                        artwork: None,
                        requester: None,
                        added_via: AddedVia::Slash,
                        live: false,
                    })
                });
            json!({
                "title": s.title,
                "artist": s.artist,
                "artwork": s.artwork.as_deref().and_then(|a| artwork_url(a, false)),
                "ref": reference,
                "plays": s.plays,
                "listened_ms": s.listened_ms,
            })
        })
        .collect();
    let listeners: Vec<Value> = result
        .listeners
        .iter()
        .map(|l| {
            json!({
                "name": l.user.map(|id| requester_name(ctx.link, ctx.access.guild, id)),
                "autoplay": l.user.is_none(),
                "plays": l.plays,
                "listened_ms": l.listened_ms,
            })
        })
        .collect();
    Ok(Json(json!({
        "range": q.range.as_deref().unwrap_or("30d"),
        "from_ms": result.from_ms,
        "to_ms": result.to_ms,
        "bucket": result.bucket.as_str(),
        "totals": totals(&result.totals),
        "previous": result.previous.as_ref().map(totals),
        "timeline": result.timeline.iter().map(|p| json!([p.start_ms, p.plays, p.listened_ms])).collect::<Vec<_>>(),
        "top_songs": songs,
        "top_artists": ranked(&result.top_artists),
        "listeners": listeners,
        "sources": ranked(&result.sources),
        "heatmap": result.heatmap,
        "listened_since_ms": result.listened_since_ms,
        "first_play_ms": result.first_play_ms,
    }))
    .into_response())
}
