-- dcbot schema v1 (DC1). Applied by src/db/migrate.rs inside one transaction, then
-- PRAGMA user_version = 1. Connection pragmas (WAL, foreign_keys, busy_timeout) are set
-- per connection in src/db/mod.rs, not here.
-- Discord ids are INTEGER (snowflakes fit in i64); the API and HTML emit them as strings.
-- Times are Unix milliseconds.

CREATE TABLE users (
  id INTEGER PRIMARY KEY, username TEXT NOT NULL, global_name TEXT, avatar TEXT,
  created_at INTEGER NOT NULL, last_login_at INTEGER NOT NULL, last_guild_id INTEGER);

CREATE TABLE sessions (
  token_hash BLOB PRIMARY KEY,               -- sha256(cookie token)
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  csrf TEXT NOT NULL, created_at INTEGER NOT NULL, last_used_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL, ip TEXT, user_agent TEXT);
CREATE INDEX sessions_user ON sessions(user_id);

CREATE TABLE oauth_pending (
  cookie_hash BLOB PRIMARY KEY, state TEXT NOT NULL, pkce_verifier TEXT NOT NULL,
  next_path TEXT, expires_at INTEGER NOT NULL);

CREATE TABLE guilds (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, icon TEXT,
  allowed INTEGER NOT NULL DEFAULT 0,        -- owner allowlist
  bot_joined_at INTEGER, bot_left_at INTEGER);

CREATE TABLE user_guilds (                   -- login snapshot, used for the picker only
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
  is_owner INTEGER NOT NULL, perms_hint TEXT NOT NULL, refreshed_at INTEGER NOT NULL,
  PRIMARY KEY (user_id, guild_id));

CREATE TABLE guild_settings (
  guild_id INTEGER PRIMARY KEY REFERENCES guilds(id) ON DELETE CASCADE,
  default_volume INTEGER NOT NULL DEFAULT 60 CHECK (default_volume BETWEEN 0 AND 200),
  normalize_loudness INTEGER NOT NULL DEFAULT 1,
  dj_role_id INTEGER,                        -- NULL = everyone is DJ
  vote_skip_ratio REAL NOT NULL DEFAULT 0.5 CHECK (vote_skip_ratio > 0 AND vote_skip_ratio <= 1),
  vote_skip_min INTEGER NOT NULL DEFAULT 1,
  web_queue_policy TEXT NOT NULL DEFAULT 'member' CHECK (web_queue_policy IN ('member','dj')),
  upload_policy TEXT NOT NULL DEFAULT 'dj' CHECK (upload_policy IN ('member','dj','manager')),
  default_video_quality TEXT NOT NULL DEFAULT '1080p60'
    CHECK (default_video_quality IN ('720p30','720p60','1080p30','1080p60','1440p30','2160p30')),
  video_auto_downgrade INTEGER NOT NULL DEFAULT 1,
  video_policy TEXT NOT NULL DEFAULT 'dj' CHECK (video_policy IN ('member','dj')),
  resume_music_after_video INTEGER NOT NULL DEFAULT 1,
  autoplay INTEGER NOT NULL DEFAULT 1,       -- YT Music radio continuation
  sponsorblock INTEGER NOT NULL DEFAULT 1,
  sponsorblock_categories TEXT NOT NULL DEFAULT '["sponsor","selfpromo","interaction","music_offtopic"]',
  stay_24_7 INTEGER NOT NULL DEFAULT 0, stay_channel_id INTEGER, -- voice channel to hold/rejoin
  idle_leave_seconds INTEGER NOT NULL DEFAULT 300,
  text_channel_id INTEGER,                   -- NULL = any; elsewhere slash commands get an ephemeral refusal
  announce_now_playing INTEGER NOT NULL DEFAULT 1,
  max_queue_len INTEGER NOT NULL DEFAULT 500,
  max_user_queue INTEGER NOT NULL DEFAULT 50,
  max_track_minutes INTEGER NOT NULL DEFAULT 180,
  updated_at INTEGER NOT NULL, updated_by INTEGER REFERENCES users(id) ON DELETE SET NULL);

CREATE TABLE tracks (                        -- local and uploaded library
  id INTEGER PRIMARY KEY,
  sha256 BLOB NOT NULL, guild_id INTEGER REFERENCES guilds(id) ON DELETE CASCADE, -- NULL = global
  shared INTEGER NOT NULL DEFAULT 0,
  source TEXT NOT NULL CHECK (source IN ('upload','local')),
  path TEXT NOT NULL, original_name TEXT, size_bytes INTEGER NOT NULL,
  container TEXT, codec TEXT, sample_rate INTEGER, channels INTEGER, bitrate INTEGER,
  duration_ms INTEGER, title TEXT NOT NULL, artist TEXT, album TEXT, album_artist TEXT,
  track_no INTEGER, disc_no INTEGER, year INTEGER,
  art_path TEXT, wash TEXT, loudness_lufs REAL,
  status TEXT NOT NULL CHECK (status IN ('processing','ready','rejected')), reject_reason TEXT,
  uploaded_by INTEGER REFERENCES users(id) ON DELETE SET NULL, created_at INTEGER NOT NULL,
  deleted_at INTEGER,
  UNIQUE (sha256, guild_id));
-- UNIQUE treats NULLs as distinct, so global tracks (guild_id NULL) need their own index.
CREATE UNIQUE INDEX tracks_global_sha ON tracks(sha256) WHERE guild_id IS NULL;
CREATE INDEX tracks_guild ON tracks(guild_id, status, deleted_at);

CREATE VIRTUAL TABLE tracks_fts USING fts5(title, artist, album, content='tracks', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER tracks_fts_ai AFTER INSERT ON tracks BEGIN
  INSERT INTO tracks_fts(rowid, title, artist, album) VALUES (new.id, new.title, new.artist, new.album);
END;
CREATE TRIGGER tracks_fts_ad AFTER DELETE ON tracks BEGIN
  INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album)
    VALUES ('delete', old.id, old.title, old.artist, old.album);
END;
CREATE TRIGGER tracks_fts_au AFTER UPDATE OF title, artist, album ON tracks BEGIN
  INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album)
    VALUES ('delete', old.id, old.title, old.artist, old.album);
  INSERT INTO tracks_fts(rowid, title, artist, album) VALUES (new.id, new.title, new.artist, new.album);
END;

CREATE TABLE queue_entries (                 -- persisted so 24/7 and restarts resume
  id INTEGER PRIMARY KEY, guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
  pos REAL NOT NULL,                         -- fractional ordering, cheap moves
  kind TEXT NOT NULL CHECK (kind IN ('youtube','ytmusic','radio','local','spotify','apple','deezer','tidal','soundcloud','url')),
  source_ref TEXT NOT NULL,                  -- JSON: {video_id|track_id|stream_url|isrc, track_meta?, matched_video_id?}
  title TEXT NOT NULL, artist TEXT, artwork_url TEXT, duration_ms INTEGER,
  requested_by INTEGER, added_via TEXT NOT NULL CHECK (added_via IN ('slash','web','autoplay','radio')),
  added_at INTEGER NOT NULL);
CREATE INDEX queue_order ON queue_entries(guild_id, pos);

CREATE TABLE player_state (
  guild_id INTEGER PRIMARY KEY REFERENCES guilds(id) ON DELETE CASCADE,
  current_entry TEXT,                        -- JSON snapshot of the playing item
  position_ms INTEGER NOT NULL DEFAULT 0, paused INTEGER NOT NULL DEFAULT 0,
  volume INTEGER NOT NULL, loop_mode TEXT NOT NULL DEFAULT 'off' CHECK (loop_mode IN ('off','track','queue')),
  voice_channel_id INTEGER, video_active INTEGER NOT NULL DEFAULT 0, video_quality TEXT,
  updated_at INTEGER NOT NULL);

CREATE TABLE history (
  id INTEGER PRIMARY KEY, guild_id INTEGER NOT NULL, played_at INTEGER NOT NULL,
  kind TEXT NOT NULL, source_ref TEXT NOT NULL, title TEXT NOT NULL, artist TEXT, artwork_url TEXT,
  requested_by INTEGER, skipped INTEGER NOT NULL DEFAULT 0);
CREATE INDEX history_guild ON history(guild_id, played_at DESC);

CREATE TABLE audit_log (
  id INTEGER PRIMARY KEY, guild_id INTEGER, user_id INTEGER, at INTEGER NOT NULL,
  action TEXT NOT NULL,                      -- settings.update, upload, track.delete, queue.clear, video.start, login...
  detail TEXT);                              -- JSON; never tokens or signed URLs
CREATE INDEX audit_guild ON audit_log(guild_id, at DESC);

CREATE TABLE playlists (
  id INTEGER PRIMARY KEY, guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
  name TEXT NOT NULL, created_by INTEGER, source_url TEXT, created_at INTEGER NOT NULL,
  UNIQUE (guild_id, name));
CREATE TABLE playlist_items (
  id INTEGER PRIMARY KEY, playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  pos REAL NOT NULL, kind TEXT NOT NULL, source_ref TEXT NOT NULL, title TEXT NOT NULL, artist TEXT,
  duration_ms INTEGER);
CREATE INDEX playlist_items_order ON playlist_items(playlist_id, pos);

CREATE TABLE link_collection_cache (url TEXT PRIMARY KEY, json TEXT NOT NULL, expires_at INTEGER NOT NULL);
CREATE TABLE link_isrc_map (
  isrc TEXT PRIMARY KEY, video_id TEXT NOT NULL, score REAL NOT NULL, checked_at INTEGER NOT NULL);
CREATE TABLE link_query_map (
  key TEXT PRIMARY KEY, video_id TEXT NOT NULL, score REAL NOT NULL, checked_at INTEGER NOT NULL);
CREATE TABLE link_overrides (
  guild_id INTEGER,                          -- NULL = global
  source TEXT NOT NULL, source_id TEXT NOT NULL, video_id TEXT NOT NULL,
  set_by INTEGER, set_at INTEGER NOT NULL, PRIMARY KEY (guild_id, source, source_id));
-- The primary key treats NULL guild_ids as distinct; global upserts target this index with
-- ON CONFLICT (source, source_id) WHERE guild_id IS NULL.
CREATE UNIQUE INDEX link_overrides_global ON link_overrides(source, source_id) WHERE guild_id IS NULL;
CREATE TABLE link_tokens (
  name TEXT PRIMARY KEY, sealed BLOB NOT NULL, expires_at INTEGER); -- AES-GCM with secret.key

CREATE TABLE encoder_calibration (
  rung TEXT PRIMARY KEY, fps REAL NOT NULL, speed REAL NOT NULL, cpu_pct REAL,
  host_load REAL, source_codec TEXT, measured_at INTEGER NOT NULL);
CREATE TABLE video_sessions (
  id TEXT PRIMARY KEY, guild_id INTEGER NOT NULL, started_at INTEGER NOT NULL, ended_at INTEGER,
  requested TEXT NOT NULL, final_rung TEXT, downgrades INTEGER NOT NULL DEFAULT 0, min_speed REAL,
  end_reason TEXT);
