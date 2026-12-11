use super::migrate::{LATEST_VERSION, schema_version};
use super::*;
use rusqlite::params;

const GUILD: i64 = 100000000000000001;

fn migrated() -> Connection {
    let mut conn = open_in_memory().unwrap();
    assert_eq!(migrate(&mut conn).unwrap(), LATEST_VERSION);
    conn.execute(
        "INSERT INTO guilds (id, name, allowed) VALUES (?1, 'Test guild', 1)",
        [GUILD],
    )
    .unwrap();
    conn
}

fn table_names(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type IN ('table','trigger') ORDER BY name")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn migrates_to_latest_and_creates_every_table() {
    let conn = migrated();
    assert_eq!(schema_version(&conn).unwrap(), LATEST_VERSION);
    let names = table_names(&conn);
    for table in [
        "users",
        "sessions",
        "oauth_pending",
        "guilds",
        "user_guilds",
        "guild_settings",
        "tracks",
        "tracks_fts",
        "tracks_fts_ai",
        "tracks_fts_ad",
        "tracks_fts_au",
        "queue_entries",
        "player_state",
        "history",
        "audit_log",
        "playlists",
        "playlist_items",
        "link_collection_cache",
        "link_isrc_map",
        "link_query_map",
        "link_overrides",
        "link_tokens",
        "encoder_calibration",
        "video_sessions",
    ] {
        assert!(names.iter().any(|n| n == table), "missing {table}");
    }
    let fk: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    let busy: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
        .unwrap();
    assert_eq!(busy, 5000);
}

#[test]
fn rerun_is_a_no_op() {
    let mut conn = migrated();
    let before = table_names(&conn);
    assert_eq!(migrate(&mut conn).unwrap(), LATEST_VERSION);
    assert_eq!(migrate(&mut conn).unwrap(), LATEST_VERSION);
    assert_eq!(table_names(&conn), before);
    let guilds: i64 = conn
        .query_row("SELECT count(*) FROM guilds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(guilds, 1, "data survives a re-run");
}

#[test]
fn refuses_a_newer_schema() {
    let mut conn = open_in_memory().unwrap();
    conn.execute_batch(&format!("PRAGMA user_version = {}", LATEST_VERSION + 1))
        .unwrap();
    let err = migrate(&mut conn).unwrap_err();
    assert!(err.to_string().contains("newer"), "{err}");
}

#[test]
fn file_database_uses_wal_and_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/dcbot.db");
    {
        let mut conn = open(&path).unwrap();
        migrate(&mut conn).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }
    let mut conn = open(&path).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), LATEST_VERSION);
    assert_eq!(migrate(&mut conn).unwrap(), LATEST_VERSION);
}

fn insert_track(conn: &Connection, sha: u8, title: &str, artist: &str) -> i64 {
    conn.execute(
        "INSERT INTO tracks (sha256, guild_id, source, path, size_bytes, title, artist, album,
           status, created_at)
         VALUES (?1, ?2, 'upload', 'objects/ab/cd/x.flac', 1, ?3, ?4, 'Synthetic Album', 'ready', 0)",
        params![vec![sha; 32], GUILD, title, artist],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn fts(conn: &Connection, query: &str) -> Vec<i64> {
    let mut stmt = conn
        .prepare("SELECT rowid FROM tracks_fts WHERE tracks_fts MATCH ?1 ORDER BY rowid")
        .unwrap();
    stmt.query_map([query], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn fts_triggers_follow_insert_update_and_delete() {
    let conn = migrated();
    let a = insert_track(&conn, 1, "Café Nocturne", "Test Artist");
    let b = insert_track(&conn, 2, "Morning Drive", "Other Artist");
    assert_eq!(fts(&conn, "cafe"), vec![a], "diacritics removed");
    assert_eq!(fts(&conn, "artist"), vec![a, b]);

    conn.execute(
        "UPDATE tracks SET title = 'Evening Drive' WHERE id = ?1",
        [a],
    )
    .unwrap();
    assert!(
        fts(&conn, "cafe").is_empty(),
        "old title removed from index"
    );
    assert_eq!(fts(&conn, "drive"), vec![a, b]);

    conn.execute("DELETE FROM tracks WHERE id = ?1", [b])
        .unwrap();
    assert_eq!(fts(&conn, "drive"), vec![a]);
    // The external-content index stays consistent with its table.
    conn.execute(
        "INSERT INTO tracks_fts(tracks_fts) VALUES ('integrity-check')",
        [],
    )
    .unwrap();
}

#[test]
fn check_constraints_reject_bad_values() {
    let conn = migrated();
    let settings = |column: &str, value: &dyn rusqlite::ToSql| {
        conn.execute(
            &format!(
                "INSERT INTO guild_settings (guild_id, updated_at, {column}) VALUES (?1, 0, ?2)"
            ),
            params![GUILD, value],
        )
    };
    assert!(settings("default_volume", &201).is_err());
    assert!(settings("default_volume", &-1).is_err());
    assert!(settings("vote_skip_ratio", &0.0).is_err());
    assert!(settings("video_policy", &"everyone").is_err());
    assert!(settings("upload_policy", &"anyone").is_err());
    assert!(settings("default_video_quality", &"4320p60").is_err());
    assert!(settings("default_volume", &200).is_ok());

    let (policy, categories, max_user_queue): (String, String, i64) = conn
        .query_row(
            "SELECT video_policy, sponsorblock_categories, max_user_queue FROM guild_settings",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(policy, "dj");
    assert_eq!(
        categories,
        r#"["sponsor","selfpromo","interaction","music_offtopic"]"#
    );
    assert_eq!(max_user_queue, 50);

    let queue = |kind: &str, via: &str| {
        conn.execute(
            "INSERT INTO queue_entries (guild_id, pos, kind, source_ref, title, added_via, added_at)
             VALUES (?1, 1.0, ?2, '{}', 'Synthetic', ?3, 0)",
            params![GUILD, kind, via],
        )
    };
    assert!(queue("napster", "slash").is_err());
    assert!(queue("youtube", "telepathy").is_err());
    assert!(queue("youtube", "slash").is_ok());

    assert!(
        conn.execute(
            "INSERT INTO player_state (guild_id, volume, loop_mode, updated_at) VALUES (?1, 60, 'forever', 0)",
            [GUILD],
        )
        .is_err()
    );
}

#[test]
fn foreign_keys_are_enforced_and_cascade() {
    let conn = migrated();
    let orphan = conn.execute(
        "INSERT INTO playlists (guild_id, name, created_at) VALUES (100000000000000099, 'x', 0)",
        [],
    );
    assert!(orphan.is_err(), "unknown guild rejected");

    conn.execute(
        "INSERT INTO playlists (guild_id, name, created_at) VALUES (?1, 'Mix', 0)",
        [GUILD],
    )
    .unwrap();
    let playlist = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO playlist_items (playlist_id, pos, kind, source_ref, title) VALUES (?1, 1.0, 'youtube', '{}', 'Synthetic')",
        [playlist],
    )
    .unwrap();
    conn.execute("DELETE FROM guilds WHERE id = ?1", [GUILD])
        .unwrap();
    let left: i64 = conn
        .query_row("SELECT count(*) FROM playlist_items", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0, "guild delete cascades to playlist items");
}

#[test]
fn global_rows_are_unique_despite_null_guild_ids() {
    let conn = migrated();
    let global_track = |guild: Option<i64>| {
        conn.execute(
            "INSERT INTO tracks (sha256, guild_id, source, path, size_bytes, title, status, created_at)
             VALUES (?1, ?2, 'local', 'objects/ab/cd/x.flac', 1, 'Synthetic', 'ready', 0)",
            params![vec![9u8; 32], guild],
        )
    };
    global_track(None).unwrap();
    assert!(global_track(None).is_err(), "second global copy rejected");
    global_track(Some(GUILD)).unwrap();
    assert!(
        global_track(Some(GUILD)).is_err(),
        "second guild copy rejected"
    );

    let upsert = |video: &str| {
        conn.execute(
            "INSERT INTO link_overrides (guild_id, source, source_id, video_id, set_at)
             VALUES (NULL, 'spotify', 'synthetic-id', ?1, 0)
             ON CONFLICT (source, source_id) WHERE guild_id IS NULL
             DO UPDATE SET video_id = excluded.video_id",
            [video],
        )
        .unwrap()
    };
    upsert("video-a");
    upsert("video-b");
    let (rows, video): (i64, String) = conn
        .query_row(
            "SELECT count(*), max(video_id) FROM link_overrides WHERE guild_id IS NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (rows, video.as_str()),
        (1, "video-b"),
        "global override upserts in place"
    );
}

#[test]
fn deleting_a_user_keeps_their_tracks_and_settings() {
    let conn = migrated();
    let user: i64 = 100000000000000003;
    conn.execute(
        "INSERT INTO users (id, username, created_at, last_login_at) VALUES (?1, 'synthetic', 0, 0)",
        [user],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO guild_settings (guild_id, updated_at, updated_by) VALUES (?1, 0, ?2)",
        [GUILD, user],
    )
    .unwrap();
    let track = insert_track(&conn, 3, "Synthetic", "Test Artist");
    conn.execute(
        "UPDATE tracks SET uploaded_by = ?1 WHERE id = ?2",
        [user, track],
    )
    .unwrap();
    conn.execute("DELETE FROM users WHERE id = ?1", [user])
        .unwrap();
    let (by_settings, by_track): (Option<i64>, Option<i64>) = conn
        .query_row(
            "SELECT (SELECT updated_by FROM guild_settings), (SELECT uploaded_by FROM tracks)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((by_settings, by_track), (None, None));
}

#[test]
fn concurrent_migrations_of_one_file_both_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dcbot.db");
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut conn = open(&path)?;
                migrate(&mut conn)
            })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().unwrap().unwrap(), LATEST_VERSION);
    }
}

mod dc3 {
    use super::super::queue::{self as q, Snapshot};
    use super::super::settings::{self, GuildSettings};
    use super::*;
    use crate::player::queue::{GuildQueue, LoopMode, Position, SourceRef, test_entry};

    const G: u64 = 100000000000000001;
    const CHANNEL: u64 = 100000000000000011;
    const USER: u64 = 100000000000000021;

    fn fresh() -> Connection {
        let mut conn = open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn
    }

    #[test]
    fn queue_snapshot_round_trips() {
        let mut conn = fresh();
        assert_eq!(q::load(&conn, G).unwrap(), None);
        let mut queue = GuildQueue {
            loop_mode: LoopMode::Queue,
            ..Default::default()
        };
        let mut local = test_entry("c", None);
        local.source = SourceRef::Local {
            name: "albums/c.flac".into(),
        };
        queue
            .add(
                vec![
                    test_entry("a", Some(USER)),
                    test_entry("b", Some(USER)),
                    local,
                ],
                Position::End,
                50,
                500,
            )
            .unwrap();
        queue.advance(false);
        let snap = Snapshot {
            queue,
            position_ms: 83_000,
            paused: true,
            volume: 80,
            voice_channel: Some(CHANNEL),
        };
        q::save(&mut conn, G, &snap, 1).unwrap();
        // Saving again replaces rather than appends.
        q::save(&mut conn, G, &snap, 2).unwrap();
        let mut loaded = q::load(&conn, G).unwrap().unwrap();
        assert!(
            loaded.queue.history.is_empty(),
            "history lives in its own table"
        );
        loaded.queue.history = snap.queue.history.clone();
        assert_eq!(loaded, snap);
        assert_eq!(q::resumable(&conn).unwrap(), vec![(G, CHANNEL)]);

        // An empty queue with nothing current is not resumable.
        let idle = Snapshot {
            voice_channel: Some(CHANNEL),
            volume: 60,
            ..Default::default()
        };
        q::save(&mut conn, G, &idle, 3).unwrap();
        assert!(q::resumable(&conn).unwrap().is_empty());
    }

    #[test]
    fn history_pages_and_autocomplete_matches() {
        let conn = fresh();
        for (i, id) in ["a", "b", "a", "c"].iter().enumerate() {
            let entry = test_entry(id, Some(USER));
            q::add_history(&conn, G, &entry, i == 1, i as i64).unwrap();
        }
        let page = q::history_page(&conn, G, 0, 2).unwrap();
        assert_eq!(
            page.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["Song c", "Song a"]
        );
        let page2 = q::history_page(&conn, G, 1, 2).unwrap();
        assert!(page2[0].skipped && page2[0].title == "Song b");
        let matches = q::recent_matches(&conn, G, "song", 10).unwrap();
        assert_eq!(matches.len(), 3, "distinct sources");
        assert_eq!(matches[0].0, "Song c");
        assert!(q::recent_matches(&conn, G, "%", 10).unwrap().is_empty());
    }

    #[test]
    fn settings_default_then_autoplay_toggle() {
        let conn = fresh();
        assert_eq!(settings::load(&conn, G).unwrap(), GuildSettings::default());
        settings::set_autoplay(&conn, G, false, 5).unwrap();
        let loaded = settings::load(&conn, G).unwrap();
        assert!(!loaded.autoplay);
        assert_eq!(
            loaded.sponsorblock_categories,
            GuildSettings::default().sponsorblock_categories,
            "schema default matches the Rust default"
        );
        assert_eq!(loaded.idle_leave_seconds, 300);
        settings::set_autoplay(&conn, G, true, 6).unwrap();
        assert!(settings::load(&conn, G).unwrap().autoplay);
    }

    #[tokio::test]
    async fn store_runs_jobs_in_order() {
        let store = super::super::Store::in_memory();
        for i in 0..20 {
            store.submit("history", move |conn| {
                q::add_history(conn, G, &test_entry("a", None), false, i)?;
                Ok(())
            });
        }
        let count: i64 = store
            .call(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM history", [], |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(count, 20);
    }
}
