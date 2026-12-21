//! Saved playlists per guild (`playlists`, `playlist_items`). Items hold `SourceRef` JSON
//! like the queue, so an imported Spotify song stays a Spotify song until it plays.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::settings::ensure_guild;
use super::web::now_s;
use crate::player::queue::{AddedVia, Entry};

/// Longest playlist name.
pub const NAME_MAX: usize = 60;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Info {
    pub id: i64,
    pub name: String,
    pub tracks: u32,
    pub duration_ms: u64,
    pub created_by: Option<u64>,
    pub source_url: Option<String>,
    /// Artwork of the first item that has one.
    pub artwork: Option<String>,
}

/// A trimmed name, or a user-facing reason it is not acceptable.
pub fn clean_name(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err("Give the playlist a name.".into());
    }
    if name.chars().count() > NAME_MAX {
        return Err(format!(
            "Playlist names can be at most {NAME_MAX} characters."
        ));
    }
    Ok(name)
}

const INFO_SQL: &str = "SELECT p.id, p.name, p.created_by, p.source_url,
        (SELECT COUNT(*) FROM playlist_items i WHERE i.playlist_id = p.id),
        (SELECT COALESCE(SUM(duration_ms), 0) FROM playlist_items i WHERE i.playlist_id = p.id),
        (SELECT artwork_url FROM playlist_items i WHERE i.playlist_id = p.id
            AND artwork_url IS NOT NULL ORDER BY pos, id LIMIT 1)
     FROM playlists p";

fn info_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Info> {
    Ok(Info {
        id: r.get(0)?,
        name: r.get(1)?,
        created_by: r.get::<_, Option<i64>>(2)?.map(|u| u as u64),
        source_url: r.get(3)?,
        tracks: r.get::<_, i64>(4)?.max(0) as u32,
        duration_ms: r.get::<_, i64>(5)?.max(0) as u64,
        artwork: r.get(6)?,
    })
}

pub fn list(conn: &Connection, guild: u64) -> anyhow::Result<Vec<Info>> {
    let mut stmt = conn.prepare(&format!(
        "{INFO_SQL} WHERE p.guild_id = ?1 ORDER BY p.name COLLATE NOCASE"
    ))?;
    let rows = stmt.query_map([guild as i64], info_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Case-insensitive lookup by name.
pub fn find(conn: &Connection, guild: u64, name: &str) -> anyhow::Result<Option<Info>> {
    Ok(conn
        .query_row(
            &format!("{INFO_SQL} WHERE p.guild_id = ?1 AND p.name = ?2 COLLATE NOCASE"),
            params![guild as i64, name.trim()],
            info_row,
        )
        .optional()?)
}

pub fn get(conn: &Connection, guild: u64, id: i64) -> anyhow::Result<Option<Info>> {
    Ok(conn
        .query_row(
            &format!("{INFO_SQL} WHERE p.guild_id = ?1 AND p.id = ?2"),
            params![guild as i64, id],
            info_row,
        )
        .optional()?)
}

/// Creates an empty playlist. `Err` text is user-facing (a duplicate name).
pub fn create(
    conn: &Connection,
    guild: u64,
    name: &str,
    by: Option<u64>,
    source_url: Option<&str>,
) -> anyhow::Result<Result<i64, String>> {
    let name = match clean_name(name) {
        Ok(name) => name,
        Err(text) => return Ok(Err(text)),
    };
    if find(conn, guild, &name)?.is_some() {
        return Ok(Err(format!("A playlist named “{name}” already exists.")));
    }
    ensure_guild(conn, guild)?;
    conn.execute(
        "INSERT INTO playlists (guild_id, name, created_by, source_url, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            guild as i64,
            name,
            by.map(|u| u as i64),
            source_url,
            now_s()
        ],
    )?;
    Ok(Ok(conn.last_insert_rowid()))
}

/// Appends entries; returns how many were added.
pub fn append(conn: &mut Connection, playlist: i64, entries: &[Entry]) -> anyhow::Result<usize> {
    let tx = conn.transaction()?;
    insert_items(&tx, playlist, entries)?;
    tx.commit()?;
    Ok(entries.len())
}

fn insert_items(
    tx: &rusqlite::Transaction<'_>,
    playlist: i64,
    entries: &[Entry],
) -> anyhow::Result<()> {
    let start: f64 = tx.query_row(
        "SELECT COALESCE(MAX(pos), -1) + 1 FROM playlist_items WHERE playlist_id = ?1",
        [playlist],
        |r| r.get(0),
    )?;
    let mut insert = tx.prepare(
        "INSERT INTO playlist_items (playlist_id, pos, kind, source_ref, title, artist,
             duration_ms, artwork_url)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (i, e) in entries.iter().enumerate() {
        insert.execute(params![
            playlist,
            start + i as f64,
            e.source.kind(),
            serde_json::to_string(&e.source)?,
            e.title,
            e.artist,
            e.duration_ms.map(|d| d as i64),
            e.artwork,
        ])?;
    }
    Ok(())
}

/// Replaces every item with `entries` in one transaction: a refresh from the playlist's
/// source link. Returns how many items it held before.
pub fn replace_items(
    conn: &mut Connection,
    playlist: i64,
    entries: &[Entry],
) -> anyhow::Result<usize> {
    let tx = conn.transaction()?;
    let before = tx.execute(
        "DELETE FROM playlist_items WHERE playlist_id = ?1",
        [playlist],
    )?;
    insert_items(&tx, playlist, entries)?;
    tx.commit()?;
    Ok(before)
}

/// The playlist's items in order, as queue entries requested by `requester`.
pub fn items(
    conn: &Connection,
    playlist: i64,
    requester: Option<u64>,
    added_via: AddedVia,
) -> anyhow::Result<Vec<Entry>> {
    Ok(items_with_ids(conn, playlist, requester, added_via)?
        .into_iter()
        .map(|(_, e)| e)
        .collect())
}

/// Like [`items`], with each item's row id. Items from a newer source kind this build does
/// not know are skipped, so a position in this list is not a database offset: change items
/// by their id ([`remove_item`], [`move_item`]) or by a position in this list ([`remove_at`]).
pub fn items_with_ids(
    conn: &Connection,
    playlist: i64,
    requester: Option<u64>,
    added_via: AddedVia,
) -> anyhow::Result<Vec<(i64, Entry)>> {
    let mut stmt = conn.prepare(
        "SELECT id, source_ref, title, artist, duration_ms, artwork_url
         FROM playlist_items WHERE playlist_id = ?1 ORDER BY pos, id",
    )?;
    let rows = stmt.query_map([playlist], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, source, title, artist, duration, artwork) = row?;
        let Ok(source) = serde_json::from_str(&source) else {
            continue;
        };
        out.push((
            id,
            Entry {
                source,
                title,
                artist,
                duration_ms: duration.map(|d| d.max(0) as u64),
                artwork,
                requester,
                added_via,
                live: false,
            },
        ));
    }
    Ok(out)
}

/// Removes the item at a 0-based position in [`items`] (what `/playlist show` numbers);
/// returns its title.
pub fn remove_at(conn: &Connection, playlist: i64, index: usize) -> anyhow::Result<Option<String>> {
    let Some(&(id, _)) = items_with_ids(conn, playlist, None, AddedVia::Slash)?.get(index) else {
        return Ok(None);
    };
    remove_item(conn, playlist, id)
}

/// Removes one item by its row id; returns its title, or `None` when it is not in `playlist`.
pub fn remove_item(conn: &Connection, playlist: i64, item: i64) -> anyhow::Result<Option<String>> {
    let title: Option<String> = conn
        .query_row(
            "DELETE FROM playlist_items WHERE id = ?1 AND playlist_id = ?2 RETURNING title",
            params![item, playlist],
            |r| r.get(0),
        )
        .optional()?;
    Ok(title)
}

/// Up to `limit` distinct artwork URLs from the start of the playlist, for a cover collage.
pub fn covers(conn: &Connection, playlist: i64, limit: usize) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT artwork_url FROM playlist_items
         WHERE playlist_id = ?1 AND artwork_url IS NOT NULL
         GROUP BY artwork_url ORDER BY MIN(pos), MIN(id) LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![playlist, limit as i64], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Moves item `item` (a row id) to just before item `before`, or to the end when `before`
/// is `None`, and renumbers the playlist; returns its title, or `None` when either item is not
/// in `playlist`. Items this build cannot play keep their place relative to the others.
pub fn move_item(
    conn: &mut Connection,
    playlist: i64,
    item: i64,
    before: Option<i64>,
) -> anyhow::Result<Option<String>> {
    let tx = conn.transaction()?;
    let mut rows: Vec<(i64, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, title FROM playlist_items WHERE playlist_id = ?1 ORDER BY pos, id",
        )?;
        stmt.query_map([playlist], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    if before == Some(item) {
        return Ok(rows.into_iter().find(|r| r.0 == item).map(|r| r.1));
    }
    let Some(from) = rows.iter().position(|r| r.0 == item) else {
        return Ok(None);
    };
    let moved = rows.remove(from);
    let to = match before {
        None => rows.len(),
        Some(b) => match rows.iter().position(|r| r.0 == b) {
            Some(to) => to,
            None => return Ok(None),
        },
    };
    let title = moved.1.clone();
    rows.insert(to, moved);
    {
        let mut update = tx.prepare("UPDATE playlist_items SET pos = ?1 WHERE id = ?2")?;
        for (i, (id, _)) in rows.iter().enumerate() {
            update.execute(params![i as f64, id])?;
        }
    }
    tx.commit()?;
    Ok(Some(title))
}

pub fn delete(conn: &Connection, guild: u64, playlist: i64) -> anyhow::Result<bool> {
    conn.execute(
        "DELETE FROM playlist_items WHERE playlist_id IN
            (SELECT id FROM playlists WHERE id = ?1 AND guild_id = ?2)",
        params![playlist, guild as i64],
    )?;
    Ok(conn.execute(
        "DELETE FROM playlists WHERE id = ?1 AND guild_id = ?2",
        params![playlist, guild as i64],
    )? > 0)
}

pub fn rename(
    conn: &Connection,
    guild: u64,
    playlist: i64,
    name: &str,
) -> anyhow::Result<Result<String, String>> {
    let name = match clean_name(name) {
        Ok(name) => name,
        Err(text) => return Ok(Err(text)),
    };
    if let Some(other) = find(conn, guild, &name)?
        && other.id != playlist
    {
        return Ok(Err(format!("A playlist named “{name}” already exists.")));
    }
    conn.execute(
        "UPDATE playlists SET name = ?1 WHERE id = ?2 AND guild_id = ?3",
        params![name, playlist, guild as i64],
    )?;
    Ok(Ok(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::queue::test_entry;

    const G: u64 = 42;

    fn conn() -> Connection {
        let mut conn = crate::db::open_in_memory().unwrap();
        crate::db::migrate(&mut conn).unwrap();
        conn
    }

    #[test]
    fn replace_items_swaps_the_snapshot_and_keeps_the_source_link() {
        let mut conn = conn();
        let link = "https://open.spotify.com/playlist/fixture";
        let id = create(&conn, G, "Later", Some(7), Some(link))
            .unwrap()
            .unwrap();
        append(
            &mut conn,
            id,
            &[test_entry("a", None), test_entry("b", None)],
        )
        .unwrap();
        let fresh = [
            test_entry("b", None),
            test_entry("c", None),
            test_entry("d", None),
        ];
        assert_eq!(replace_items(&mut conn, id, &fresh).unwrap(), 2);
        let titles: Vec<_> = items(&conn, id, None, AddedVia::Web)
            .unwrap()
            .into_iter()
            .map(|e| e.title)
            .collect();
        let want: Vec<_> = fresh.iter().map(|e| e.title.clone()).collect();
        assert_eq!(titles, want);
        let info = get(&conn, G, id).unwrap().unwrap();
        assert_eq!((info.tracks, info.source_url.as_deref()), (3, Some(link)));
    }

    #[test]
    fn create_append_list_and_remove() {
        let mut conn = conn();
        let id = create(&conn, G, "  Road   trip ", Some(7), None)
            .unwrap()
            .unwrap();
        assert!(
            create(&conn, G, "road trip", None, None).unwrap().is_err(),
            "names are unique ignoring case"
        );
        assert!(create(&conn, G, "", None, None).unwrap().is_err());
        let mut a = test_entry("a", Some(1));
        a.artwork = Some("https://example.invalid/a.jpg".into());
        a.duration_ms = Some(1000);
        let mut b = test_entry("b", Some(1));
        b.duration_ms = Some(2000);
        assert_eq!(append(&mut conn, id, &[a.clone(), b.clone()]).unwrap(), 2);
        let mut c = test_entry("c", None);
        c.duration_ms = None;
        assert_eq!(append(&mut conn, id, &[c]).unwrap(), 1);

        let info = find(&conn, G, "ROAD TRIP").unwrap().unwrap();
        assert_eq!(info.name, "Road trip");
        assert_eq!(info.tracks, 3);
        assert_eq!(info.duration_ms, 3000);
        assert_eq!(
            info.artwork.as_deref(),
            Some("https://example.invalid/a.jpg")
        );
        assert_eq!(list(&conn, G).unwrap().len(), 1);
        assert!(list(&conn, G + 1).unwrap().is_empty());

        let loaded = items(&conn, id, Some(9), AddedVia::Web).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].source, a.source);
        assert_eq!(loaded[1].source, b.source);
        assert_eq!(loaded[0].requester, Some(9));
        assert_eq!(loaded[0].added_via, AddedVia::Web);

        assert_eq!(
            covers(&conn, id, 4).unwrap(),
            vec!["https://example.invalid/a.jpg".to_owned()]
        );
        let order = |conn: &Connection| -> Vec<String> {
            items(conn, id, None, AddedVia::Web)
                .unwrap()
                .into_iter()
                .map(|e| e.title)
                .collect()
        };
        let before = order(&conn);
        let ids: Vec<i64> = items_with_ids(&conn, id, None, AddedVia::Web)
            .unwrap()
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(
            move_item(&mut conn, id, ids[0], None).unwrap().as_deref(),
            Some(a.title.as_str())
        );
        assert_eq!(
            order(&conn),
            vec![before[1].clone(), before[2].clone(), before[0].clone()]
        );
        assert!(
            move_item(&mut conn, id, ids[0], Some(9999))
                .unwrap()
                .is_none()
        );
        assert!(move_item(&mut conn, id, 9999, None).unwrap().is_none());
        assert_eq!(
            move_item(&mut conn, id, ids[0], Some(ids[1]))
                .unwrap()
                .as_deref(),
            Some(a.title.as_str())
        );
        assert_eq!(order(&conn), before);

        assert_eq!(
            remove_at(&conn, id, 1).unwrap().as_deref(),
            Some(b.title.as_str())
        );
        assert!(remove_at(&conn, id, 5).unwrap().is_none());
        assert_eq!(items(&conn, id, None, AddedVia::Slash).unwrap().len(), 2);

        assert_eq!(rename(&conn, G, id, "Gym").unwrap().unwrap(), "Gym");
        assert!(
            !delete(&conn, G + 1, id).unwrap(),
            "other guilds cannot delete it"
        );
        assert!(delete(&conn, G, id).unwrap());
        assert!(list(&conn, G).unwrap().is_empty());
    }

    /// An item with a source kind this build cannot read is hidden from `items`, so positions
    /// shown to people skip it. Removing and moving must still hit the song they picked.
    #[test]
    fn unknown_items_do_not_shift_edits() {
        let mut conn = conn();
        let id = create(&conn, G, "Mixed", None, None).unwrap().unwrap();
        let (a, b, c) = (
            test_entry("a", None),
            test_entry("b", None),
            test_entry("c", None),
        );
        append(&mut conn, id, std::slice::from_ref(&a)).unwrap();
        conn.execute(
            "INSERT INTO playlist_items (playlist_id, pos, kind, source_ref, title)
             VALUES (?1, 1, 'future', '{\"Future\":{\"x\":1}}', 'Hidden')",
            [id],
        )
        .unwrap();
        append(&mut conn, id, &[b.clone(), c.clone()]).unwrap();
        let titles = |conn: &Connection| -> Vec<String> {
            items(conn, id, None, AddedVia::Web)
                .unwrap()
                .into_iter()
                .map(|e| e.title)
                .collect()
        };
        assert_eq!(
            titles(&conn),
            vec![a.title.clone(), b.title.clone(), c.title.clone()]
        );
        let ids: Vec<i64> = items_with_ids(&conn, id, None, AddedVia::Web)
            .unwrap()
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(ids.len(), 3);

        // Shown position 1 is "b" (the database offset 1 is the hidden item).
        assert_eq!(
            move_item(&mut conn, id, ids[1], Some(ids[0]))
                .unwrap()
                .as_deref(),
            Some(b.title.as_str())
        );
        assert_eq!(
            titles(&conn),
            vec![b.title.clone(), a.title.clone(), c.title.clone()]
        );
        assert_eq!(
            move_item(&mut conn, id, ids[0], None).unwrap().as_deref(),
            Some(a.title.as_str())
        );
        assert_eq!(
            titles(&conn),
            vec![b.title.clone(), c.title.clone(), a.title.clone()]
        );

        // `/playlist remove 2` removes the second song it showed.
        assert_eq!(
            remove_at(&conn, id, 1).unwrap().as_deref(),
            Some(c.title.as_str())
        );
        assert!(remove_at(&conn, id, 2).unwrap().is_none());
        assert_eq!(
            remove_item(&conn, id, ids[1]).unwrap().as_deref(),
            Some(b.title.as_str())
        );
        assert!(remove_item(&conn, id, ids[1]).unwrap().is_none());
        assert!(
            remove_item(&conn, id + 1, ids[0]).unwrap().is_none(),
            "an item id from another playlist is refused"
        );
        assert_eq!(titles(&conn), vec![a.title.clone()]);
        let hidden: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM playlist_items WHERE playlist_id = ?1 AND title = 'Hidden'",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hidden, 1, "the unreadable item stays");
    }
}
