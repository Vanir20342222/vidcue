//! `guild_settings` rows. A guild without a row uses the schema defaults.

use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Debug, PartialEq)]
pub struct GuildSettings {
    pub default_volume: u16,
    pub dj_role_id: Option<u64>,
    pub vote_skip_ratio: f64,
    pub vote_skip_min: u32,
    pub autoplay: bool,
    pub sponsorblock: bool,
    pub sponsorblock_categories: Vec<String>,
    pub stay_24_7: bool,
    pub idle_leave_seconds: u64,
    pub text_channel_id: Option<u64>,
    pub max_queue_len: usize,
    pub max_user_queue: usize,
}

impl Default for GuildSettings {
    /// The `0001_init.sql` column defaults.
    fn default() -> Self {
        Self {
            default_volume: 60,
            dj_role_id: None,
            vote_skip_ratio: 0.5,
            vote_skip_min: 1,
            autoplay: true,
            sponsorblock: true,
            sponsorblock_categories: ["sponsor", "selfpromo", "interaction", "music_offtopic"]
                .map(String::from)
                .to_vec(),
            stay_24_7: false,
            idle_leave_seconds: 300,
            text_channel_id: None,
            max_queue_len: 500,
            max_user_queue: 50,
        }
    }
}

/// Creates the `guilds` row that per-guild tables reference.
pub fn ensure_guild(conn: &Connection, guild: u64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO guilds (id, name, allowed) VALUES (?1, '', 1) ON CONFLICT(id) DO NOTHING",
        [guild as i64],
    )?;
    Ok(())
}

pub fn load(conn: &Connection, guild: u64) -> anyhow::Result<GuildSettings> {
    let row = conn
        .query_row(
            "SELECT default_volume, dj_role_id, vote_skip_ratio, vote_skip_min, autoplay,
                    sponsorblock, sponsorblock_categories, stay_24_7, idle_leave_seconds,
                    text_channel_id, max_queue_len, max_user_queue
             FROM guild_settings WHERE guild_id = ?1",
            [guild as i64],
            |r| {
                let categories: String = r.get(6)?;
                Ok(GuildSettings {
                    default_volume: r.get::<_, i64>(0)?.clamp(0, 200) as u16,
                    dj_role_id: r.get::<_, Option<i64>>(1)?.map(|id| id as u64),
                    vote_skip_ratio: r.get(2)?,
                    vote_skip_min: r.get::<_, i64>(3)?.clamp(1, 1000) as u32,
                    autoplay: r.get(4)?,
                    sponsorblock: r.get(5)?,
                    sponsorblock_categories: serde_json::from_str(&categories)
                        .unwrap_or_else(|_| GuildSettings::default().sponsorblock_categories),
                    stay_24_7: r.get(7)?,
                    idle_leave_seconds: r.get::<_, i64>(8)?.max(0) as u64,
                    text_channel_id: r.get::<_, Option<i64>>(9)?.map(|id| id as u64),
                    max_queue_len: r.get::<_, i64>(10)?.clamp(1, 10_000) as usize,
                    max_user_queue: r.get::<_, i64>(11)?.clamp(1, 10_000) as usize,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

/// `/autoplay enabled:`.
pub fn set_autoplay(
    conn: &Connection,
    guild: u64,
    enabled: bool,
    now_ms: i64,
) -> anyhow::Result<()> {
    ensure_guild(conn, guild)?;
    conn.execute(
        "INSERT INTO guild_settings (guild_id, autoplay, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(guild_id) DO UPDATE SET autoplay = ?2, updated_at = ?3",
        params![guild as i64, enabled, now_ms],
    )?;
    Ok(())
}
