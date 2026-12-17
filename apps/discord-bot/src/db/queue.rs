//! Queue persistence (`queue_entries`, `player_state`, `history`) so a restart resumes the
//! queue at the saved position. Rows hold `SourceRef` JSON only, never signed stream URLs.

use rusqlite::{Connection, OptionalExtension, params};

use super::settings::ensure_guild;
use crate::player::queue::{AddedVia, Entry, GuildQueue, LoopMode, SourceRef};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub queue: GuildQueue,
    pub position_ms: u64,
    pub paused: bool,
    pub volume: u16,
    pub voice_channel: Option<u64>,
}

/// Rewrites the guild's queue and player state in one transaction.
pub fn save(conn: &mut Connection, guild: u64, snap: &Snapshot, now_ms: i64) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    ensure_guild(&tx, guild)?;
    let g = guild as i64;
    tx.execute("DELETE FROM queue_entries WHERE guild_id = ?1", [g])?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO queue_entries (guild_id, pos, kind, source_ref, title, artist, artwork_url,
                 duration_ms, requested_by, added_via, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        for (i, e) in snap.queue.upcoming.iter().enumerate() {
            insert.execute(params![
                g,
                i as f64,
                e.source.kind(),
                serde_json::to_string(&e.source)?,
                e.title,
                e.artist,
                e.artwork,
                e.duration_ms.map(|d| d as i64),
                e.requester.map(|u| u as i64),
                e.added_via.as_str(),
                now_ms,
            ])?;
        }
    }
    let current = snap
        .queue
        .current
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    tx.execute(
        "INSERT INTO player_state (guild_id, current_entry, position_ms, paused, volume, loop_mode,
             voice_channel_id, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(guild_id) DO UPDATE SET current_entry = ?2, position_ms = ?3, paused = ?4,
             volume = ?5, loop_mode = ?6, voice_channel_id = ?7, updated_at = ?8",
        params![
            g,
            current,
            snap.position_ms as i64,
            snap.paused,
            i64::from(snap.volume),
            snap.queue.loop_mode.as_str(),
            snap.voice_channel.map(|c| c as i64),
            now_ms,
        ],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn load(conn: &Connection, guild: u64) -> anyhow::Result<Option<Snapshot>> {
    let g = guild as i64;
    let state = conn
        .query_row(
            "SELECT current_entry, position_ms, paused, volume, loop_mode, voice_channel_id
             FROM player_state WHERE guild_id = ?1",
            [g],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((current, position, paused, volume, loop_mode, channel)) = state else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT source_ref, title, artist, artwork_url, duration_ms, requested_by, added_via
         FROM queue_entries WHERE guild_id = ?1 ORDER BY pos, id",
    )?;
    let rows = stmt.query_map([g], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Entry {
                source: SourceRef::Local {
                    name: String::new(),
                },
                title: r.get(1)?,
                artist: r.get(2)?,
                artwork: r.get(3)?,
                duration_ms: r.get::<_, Option<i64>>(4)?.map(|d| d.max(0) as u64),
                requester: r.get::<_, Option<i64>>(5)?.map(|u| u as u64),
                added_via: AddedVia::parse(&r.get::<_, String>(6)?),
                live: false,
            },
        ))
    })?;
    let mut queue = GuildQueue {
        loop_mode: LoopMode::parse(&loop_mode),
        current: current.and_then(|json| serde_json::from_str(&json).ok()),
        ..Default::default()
    };
    for row in rows {
        let (source, mut entry) = row?;
        // A row from a newer source kind this build does not know is skipped, not fatal.
        if let Ok(source) = serde_json::from_str(&source) {
            entry.source = source;
            queue.upcoming.push_back(entry);
        }
    }
    Ok(Some(Snapshot {
        queue,
        position_ms: position.max(0) as u64,
        paused,
        volume: volume.clamp(0, 200) as u16,
        voice_channel: channel.map(|c| c as u64),
    }))
}

/// Guilds whose saved state has a voice channel and something to play: `(guild, channel)`.
pub fn resumable(conn: &Connection) -> anyhow::Result<Vec<(u64, u64)>> {
    let mut stmt = conn.prepare(
        "SELECT p.guild_id, p.voice_channel_id FROM player_state p
         WHERE p.voice_channel_id IS NOT NULL
           AND (p.current_entry IS NOT NULL
                OR EXISTS (SELECT 1 FROM queue_entries q WHERE q.guild_id = p.guild_id))",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn add_history(
    conn: &Connection,
    guild: u64,
    entry: &Entry,
    skipped: bool,
    listened_ms: Option<u64>,
    now_ms: i64,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO history (guild_id, played_at, kind, source_ref, title, artist, artwork_url,
             requested_by, skipped, listened_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            guild as i64,
            now_ms,
            entry.source.kind(),
            serde_json::to_string(&entry.source)?,
            entry.title,
            entry.artist,
            entry.artwork,
            entry.requester.map(|u| u as i64),
            skipped,
            listened_ms.map(|ms| ms.min(i64::MAX as u64) as i64),
        ],
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRow {
    pub played_at_ms: i64,
    pub title: String,
    pub artist: Option<String>,
    pub source: Option<SourceRef>,
    pub requester: Option<u64>,
    pub skipped: bool,
    pub artwork: Option<String>,
}

/// Newest first. `page` is 0-based.
pub fn history_page(
    conn: &Connection,
    guild: u64,
    page: usize,
    per_page: usize,
) -> anyhow::Result<Vec<HistoryRow>> {
    let mut stmt = conn.prepare(
        "SELECT played_at, title, artist, source_ref, requested_by, skipped, artwork_url FROM history
         WHERE guild_id = ?1 ORDER BY played_at DESC, id DESC LIMIT ?2 OFFSET ?3",
    )?;
    let rows = stmt.query_map(
        params![guild as i64, per_page as i64, (page * per_page) as i64],
        |r| {
            Ok(HistoryRow {
                played_at_ms: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                source: serde_json::from_str(&r.get::<_, String>(3)?).ok(),
                requester: r.get::<_, Option<i64>>(4)?.map(|u| u as u64),
                skipped: r.get(5)?,
                artwork: r.get(6)?,
            })
        },
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Distinct recent YouTube titles containing `needle` (case-insensitive), newest first, for
/// `/play` autocomplete.
pub fn recent_matches(
    conn: &Connection,
    guild: u64,
    needle: &str,
    limit: usize,
) -> anyhow::Result<Vec<(String, SourceRef)>> {
    let pattern = format!(
        "%{}%",
        needle
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let mut stmt = conn.prepare(
        "SELECT title, source_ref FROM history
         WHERE guild_id = ?1 AND kind IN ('youtube','ytmusic') AND title LIKE ?2 ESCAPE '\\'
         GROUP BY source_ref ORDER BY MAX(played_at) DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![guild as i64, pattern, limit as i64], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (title, source) = row?;
        if let Ok(source) = serde_json::from_str(&source) {
            out.push((title, source));
        }
    }
    Ok(out)
}
