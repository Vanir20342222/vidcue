//! Saved playlists on the dashboard: list, open, create (empty, from the queue or from a
//! link), refresh from that link, play, add, remove, move, rename and delete. Same rules as `/playlist`: anyone in the
//! server may create and play; changing a playlist is for its creator and DJs.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::WebState;
use super::api::{ApiResult, Ctx, entry_json, err, guard, join_if_needed, ok};
use crate::db::playlists::{self, Info};
use crate::db::web as dbw;
use crate::discord::music;
use crate::discord::playlist::queue_entries;
use crate::player::queue::{AddedVia, Position};
use crate::player::sources::SearchSource;

fn may_edit(ctx: &Ctx<'_>, info: &Info) -> bool {
    ctx.access.dj || info.created_by == Some(ctx.session.user.id)
}

/// How many covers the dashboard's playlist collage shows.
const COVERS: usize = 4;

fn info_json(ctx: &Ctx<'_>, info: &Info, covers: &[String]) -> serde_json::Value {
    let covers: Vec<_> = covers
        .iter()
        .filter_map(|a| super::api::artwork_url(a, false))
        .collect();
    json!({
        "id": info.id,
        "name": info.name,
        "tracks": info.tracks,
        "duration_ms": info.duration_ms,
        "artwork": info.artwork.as_deref().and_then(|a| super::api::artwork_url(a, true)),
        "source_url": info.source_url,
        "covers": covers,
        "can_edit": may_edit(ctx, info),
    })
}

fn db_error(error: anyhow::Error) -> axum::response::Response {
    tracing::warn!("playlist database error: {error:#}");
    err(
        StatusCode::SERVICE_UNAVAILABLE,
        "Could not reach the database.",
    )
}

async fn load(state: &WebState, ctx: &Ctx<'_>, id: i64) -> Result<Info, axum::response::Response> {
    let guild = ctx.access.guild.get();
    state
        .store
        .call(move |conn| playlists::get(conn, guild, id))
        .await
        .map_err(db_error)?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "That playlist no longer exists."))
}

fn audit(state: &WebState, ctx: &Ctx<'_>, action: &'static str, info: serde_json::Value) {
    let (guild, user) = (ctx.access.guild.get(), ctx.session.user.id);
    state.store.submit("audit", move |conn| {
        dbw::audit(conn, Some(guild), Some(user), action, &info)
    });
}

pub async fn list(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let lists = state
        .store
        .call(move |conn| {
            playlists::list(conn, guild)?
                .into_iter()
                .map(|p| Ok((playlists::covers(conn, p.id, COVERS)?, p)))
                .collect::<anyhow::Result<Vec<_>>>()
        })
        .await
        .map_err(db_error)?;
    let lists: Vec<_> = lists
        .iter()
        .map(|(covers, p)| info_json(&ctx, p, covers))
        .collect();
    Ok(Json(json!({ "playlists": lists })).into_response())
}

pub async fn show(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, false).await?;
    let info = load(&state, &ctx, id).await?;
    let (covers, items) = state
        .store
        .call(move |conn| {
            Ok((
                playlists::covers(conn, id, COVERS)?,
                playlists::items_with_ids(conn, id, None, AddedVia::Web)?,
            ))
        })
        .await
        .map_err(db_error)?;
    // `item` is the row id that remove and move address: a position would drift when the
    // playlist holds songs this build cannot read (they are left out here).
    let items: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, (item, e))| PlaylistItemJson {
            item: *item,
            entry: entry_json(ctx.link, ctx.access.guild, Some(i), e),
        })
        .collect();
    Ok(
        Json(json!({ "playlist": info_json(&ctx, &info, &covers), "items": items }))
            .into_response(),
    )
}

#[derive(Deserialize)]
pub struct CreateBody {
    name: String,
    /// "empty", "queue" or "link".
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    link: Option<String>,
}

pub async fn create(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(guild): Path<u64>,
    Json(body): Json<CreateBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let user = ctx.session.user.id;
    let (entries, link, notice) = match body.from.as_deref() {
        Some("queue") => {
            let entries = queue_entries(&ctx.player).await;
            if entries.is_empty() {
                return Err(err(StatusCode::BAD_REQUEST, "The queue is empty."));
            }
            (entries, None, None)
        }
        Some("link") => {
            let link = body.link.as_deref().unwrap_or_default().trim().to_owned();
            if link.is_empty() || link.len() > 500 {
                return Err(err(
                    StatusCode::BAD_REQUEST,
                    "Paste a playlist or album link.",
                ));
            }
            if !state.limiter.try_acquire(user) {
                return Err(err(StatusCode::TOO_MANY_REQUESTS, "Slow down a little."));
            }
            let (entries, notice) = music::resolve_query_with(
                &state.config,
                &ctx.link.catalog,
                &link,
                SearchSource::Auto,
                user,
            )
            .await
            .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?;
            // Only a real link is kept as the source a refresh reloads from.
            let source = is_link(&link).then_some(link);
            (entries, source, notice)
        }
        _ => (Vec::new(), None, None),
    };
    let count = entries.len();
    let name = body.name;
    let created = state
        .store
        .call(move |conn| {
            Ok(
                match playlists::create(conn, guild, &name, Some(user), link.as_deref())? {
                    Ok(id) => {
                        playlists::append(conn, id, &entries)?;
                        Ok(playlists::get(conn, guild, id)?)
                    }
                    Err(text) => Err(text),
                },
            )
        })
        .await
        .map_err(db_error)?
        .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?
        .ok_or_else(|| {
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not save the playlist.",
            )
        })?;
    audit(
        &state,
        &ctx,
        "playlist.create",
        json!({ "id": created.id, "tracks": count }),
    );
    let mut text = format!("Saved “{}” with {count} songs.", created.name);
    if let Some(notice) = notice {
        text.push(' ');
        text.push_str(&notice);
    }
    Ok(
        Json(json!({ "ok": true, "text": text, "playlist": info_json(&ctx, &created, &[]) }))
            .into_response(),
    )
}

fn is_link(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

/// Reloads a playlist saved from a link: its songs become the source's current songs.
/// Edits made since (added, removed or moved songs) are replaced; the dashboard asks first.
pub async fn refresh(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let info = load(&state, &ctx, id).await?;
    if !may_edit(&ctx, &info) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only its creator and DJs can change this playlist.",
        ));
    }
    let Some(link) = info.source_url.clone().filter(|l| is_link(l)) else {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "This playlist was not saved from a link.",
        ));
    };
    let user = ctx.session.user.id;
    if !state.limiter.try_acquire(user) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "Slow down a little."));
    }
    let (entries, notice) = music::resolve_query_with(
        &state.config,
        &ctx.link.catalog,
        &link,
        SearchSource::Auto,
        user,
    )
    .await
    .map_err(|t| err(StatusCode::BAD_GATEWAY, &t))?;
    if entries.is_empty() {
        // Keep the saved songs rather than emptying the playlist on a bad answer.
        return Err(err(StatusCode::BAD_GATEWAY, "That link has no songs now."));
    }
    let count = entries.len();
    let before = state
        .store
        .call(move |conn| playlists::replace_items(conn, id, &entries))
        .await
        .map_err(db_error)?;
    audit(
        &state,
        &ctx,
        "playlist.refresh",
        json!({ "id": id, "before": before, "tracks": count }),
    );
    let mut text = format!("Updated “{}”: {count} songs (was {before}).", info.name);
    if let Some(notice) = notice {
        text.push(' ');
        text.push_str(&notice);
    }
    Ok(ok(&text))
}

#[derive(Deserialize)]
pub struct PlayBody {
    #[serde(default)]
    shuffle: bool,
    #[serde(default)]
    position: Option<String>,
}

pub async fn play(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
    Json(body): Json<PlayBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    if !ctx.access.can_add() {
        return Err(err(StatusCode::FORBIDDEN, "Join a voice channel first."));
    }
    let info = load(&state, &ctx, id).await?;
    let user = ctx.session.user.id;
    let items = state
        .store
        .call(move |conn| playlists::items(conn, id, Some(user), AddedVia::Web))
        .await
        .map_err(db_error)?;
    if items.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "This playlist is empty."));
    }
    let position = match body.position.as_deref() {
        Some("next") => Position::Next,
        _ => Position::End,
    };
    join_if_needed(&ctx).await?;
    let text = ctx
        .player
        .enqueue(items, position, body.shuffle)
        .await
        .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?;
    Ok(ok(&format!("{text} (“{}”)", info.name)))
}

#[derive(Deserialize)]
pub struct AddBody {
    /// A song or link; empty adds the current song.
    #[serde(default)]
    query: Option<String>,
}

pub async fn add(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
    Json(body): Json<AddBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let info = load(&state, &ctx, id).await?;
    if !may_edit(&ctx, &info) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only its creator and DJs can change this playlist.",
        ));
    }
    let user = ctx.session.user.id;
    let entries = match body
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        Some(query) if query.len() > 500 => {
            return Err(err(StatusCode::BAD_REQUEST, "That is too long."));
        }
        Some(query) => {
            if !state.limiter.try_acquire(user) {
                return Err(err(StatusCode::TOO_MANY_REQUESTS, "Slow down a little."));
            }
            music::resolve_query_with(
                &state.config,
                &ctx.link.catalog,
                query,
                SearchSource::Auto,
                user,
            )
            .await
            .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?
            .0
        }
        None => ctx
            .player
            .snapshot()
            .and_then(|s| s.now)
            .map(|now| vec![now])
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Nothing is playing."))?,
    };
    let added = state
        .store
        .call(move |conn| playlists::append(conn, id, &entries))
        .await
        .map_err(db_error)?;
    let what = if added == 1 {
        "1 song".to_owned()
    } else {
        format!("{added} songs")
    };
    Ok(ok(&format!("Added {what} to “{}”.", info.name)))
}

#[derive(Serialize)]
struct PlaylistItemJson {
    item: i64,
    #[serde(flatten)]
    entry: super::api::EntryJson,
}

#[derive(Deserialize)]
pub struct RemoveBody {
    /// The item's row id from `show`.
    item: i64,
}

pub async fn remove(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
    Json(body): Json<RemoveBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let info = load(&state, &ctx, id).await?;
    if !may_edit(&ctx, &info) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only its creator and DJs can change this playlist.",
        ));
    }
    let item = body.item;
    let removed = state
        .store
        .call(move |conn| playlists::remove_item(conn, id, item))
        .await
        .map_err(db_error)?
        .ok_or_else(|| {
            err(
                StatusCode::NOT_FOUND,
                "That song is no longer in the playlist.",
            )
        })?;
    Ok(ok(&format!("Removed “{removed}”.")))
}

#[derive(Deserialize)]
pub struct MoveBody {
    /// The moved item's row id from `show`.
    item: i64,
    /// The row id it now sits before; `None` moves it to the end.
    #[serde(default)]
    before: Option<i64>,
}

/// Drag-to-reorder on the dashboard: moves one item, addressed by row ids.
pub async fn move_item(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
    Json(body): Json<MoveBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let info = load(&state, &ctx, id).await?;
    if !may_edit(&ctx, &info) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only its creator and DJs can change this playlist.",
        ));
    }
    let (item, before) = (body.item, body.before);
    let moved = state
        .store
        .call(move |conn| playlists::move_item(conn, id, item, before))
        .await
        .map_err(db_error)?
        .ok_or_else(|| {
            err(
                StatusCode::NOT_FOUND,
                "That song is no longer in the playlist.",
            )
        })?;
    Ok(ok(&format!("Moved “{moved}”.")))
}

#[derive(Deserialize)]
pub struct RenameBody {
    name: String,
}

pub async fn rename(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
    Json(body): Json<RenameBody>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let info = load(&state, &ctx, id).await?;
    if !may_edit(&ctx, &info) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only its creator and DJs can change this playlist.",
        ));
    }
    let name = body.name;
    let renamed = state
        .store
        .call(move |conn| playlists::rename(conn, guild, id, &name))
        .await
        .map_err(db_error)?
        .map_err(|t| err(StatusCode::BAD_REQUEST, &t))?;
    Ok(ok(&format!("Renamed to “{renamed}”.")))
}

pub async fn delete(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((guild, id)): Path<(u64, i64)>,
) -> ApiResult {
    let ctx = guard(&state, &headers, guild, true).await?;
    let info = load(&state, &ctx, id).await?;
    if !may_edit(&ctx, &info) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Only its creator and DJs can delete this playlist.",
        ));
    }
    state
        .store
        .call(move |conn| playlists::delete(conn, guild, id))
        .await
        .map_err(db_error)?;
    audit(
        &state,
        &ctx,
        "playlist.delete",
        json!({ "id": id, "name": info.name }),
    );
    Ok(ok(&format!("Deleted “{}”.", info.name)))
}
