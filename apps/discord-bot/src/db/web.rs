//! Dashboard rows: OAuth logins in flight, users, sessions, settings edits and the audit log.
//! Tokens never reach the database: cookies are stored as SHA-256 hashes.

use rusqlite::{Connection, OptionalExtension, params};

use super::settings::{GuildSettings, ensure_guild};

/// Seconds since the Unix epoch.
pub fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Absolute session lifetime and idle limit (plan §6: 30 d absolute, 14 d idle).
pub const SESSION_ABSOLUTE_S: i64 = 30 * 24 * 3600;
pub const SESSION_IDLE_S: i64 = 14 * 24 * 3600;
/// `last_used_at` is refreshed at most this often, so page loads do not all write.
const TOUCH_EVERY_S: i64 = 300;

pub struct Pending {
    pub state: String,
    pub verifier: String,
    pub next: Option<String>,
}

pub fn put_pending(
    conn: &Connection,
    cookie_hash: &[u8],
    pending: &Pending,
    expires_at: i64,
) -> anyhow::Result<()> {
    conn.execute("DELETE FROM oauth_pending WHERE expires_at < ?1", [now_s()])?;
    conn.execute(
        "INSERT OR REPLACE INTO oauth_pending (cookie_hash, state, pkce_verifier, next_path, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![cookie_hash, pending.state, pending.verifier, pending.next, expires_at],
    )?;
    Ok(())
}

/// Removes and returns a pending login (single use), unless it expired.
pub fn take_pending(
    conn: &Connection,
    cookie_hash: &[u8],
    now: i64,
) -> anyhow::Result<Option<Pending>> {
    let row = conn
        .query_row(
            "DELETE FROM oauth_pending WHERE cookie_hash = ?1
             RETURNING state, pkce_verifier, next_path, expires_at",
            [cookie_hash],
            |r| {
                Ok((
                    Pending {
                        state: r.get(0)?,
                        verifier: r.get(1)?,
                        next: r.get(2)?,
                    },
                    r.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    Ok(row.and_then(|(p, exp)| (exp >= now).then_some(p)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub id: u64,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
}

impl User {
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
}

pub fn upsert_user(conn: &Connection, user: &User, now: i64) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO users (id, username, global_name, avatar, created_at, last_login_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT(id) DO UPDATE SET username = ?2, global_name = ?3, avatar = ?4, last_login_at = ?5",
        params![user.id as i64, user.username, user.global_name, user.avatar, now],
    )?;
    Ok(())
}

pub struct NewSession<'a> {
    pub token_hash: &'a [u8],
    pub user: u64,
    pub csrf: &'a str,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

pub fn create_session(conn: &Connection, s: &NewSession<'_>, now: i64) -> anyhow::Result<()> {
    conn.execute(
        "DELETE FROM sessions WHERE expires_at < ?1 OR last_used_at < ?2",
        params![now, now - SESSION_IDLE_S],
    )?;
    conn.execute(
        "INSERT INTO sessions (token_hash, user_id, csrf, created_at, last_used_at, expires_at, ip, user_agent)
         VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7)",
        params![
            s.token_hash,
            s.user as i64,
            s.csrf,
            now,
            now + SESSION_ABSOLUTE_S,
            s.ip,
            s.user_agent
        ],
    )?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Session {
    pub user: User,
    pub csrf: String,
}

/// The live session for a cookie hash: not expired and used within the idle limit.
pub fn session(conn: &Connection, token_hash: &[u8], now: i64) -> anyhow::Result<Option<Session>> {
    let row = conn
        .query_row(
            "SELECT u.id, u.username, u.global_name, u.avatar, s.csrf, s.last_used_at
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.expires_at >= ?2 AND s.last_used_at >= ?3",
            params![token_hash, now, now - SESSION_IDLE_S],
            |r| {
                Ok((
                    Session {
                        user: User {
                            id: r.get::<_, i64>(0)? as u64,
                            username: r.get(1)?,
                            global_name: r.get(2)?,
                            avatar: r.get(3)?,
                        },
                        csrf: r.get(4)?,
                    },
                    r.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((session, last_used)) = row else {
        return Ok(None);
    };
    if now - last_used > TOUCH_EVERY_S {
        conn.execute(
            "UPDATE sessions SET last_used_at = ?2 WHERE token_hash = ?1",
            params![token_hash, now],
        )?;
    }
    Ok(Some(session))
}

pub fn delete_session(conn: &Connection, token_hash: &[u8]) -> anyhow::Result<()> {
    conn.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash])?;
    Ok(())
}

/// Writes every dashboard-editable setting at once.
pub fn save_settings(
    conn: &Connection,
    guild: u64,
    s: &GuildSettings,
    updated_by: u64,
    now_ms: i64,
) -> anyhow::Result<()> {
    ensure_guild(conn, guild)?;
    let categories = serde_json::to_string(&s.sponsorblock_categories)?;
    conn.execute(
        "INSERT INTO guild_settings (guild_id, default_volume, dj_role_id, vote_skip_ratio,
            vote_skip_min, autoplay, sponsorblock, sponsorblock_categories, stay_24_7,
            idle_leave_seconds, text_channel_id, updated_at, updated_by)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(guild_id) DO UPDATE SET default_volume = ?2, dj_role_id = ?3,
            vote_skip_ratio = ?4, vote_skip_min = ?5, autoplay = ?6, sponsorblock = ?7,
            sponsorblock_categories = ?8, stay_24_7 = ?9, idle_leave_seconds = ?10,
            text_channel_id = ?11, updated_at = ?12, updated_by = ?13",
        params![
            guild as i64,
            s.default_volume,
            s.dj_role_id.map(|id| id as i64),
            s.vote_skip_ratio,
            s.vote_skip_min,
            s.autoplay,
            s.sponsorblock,
            categories,
            s.stay_24_7,
            s.idle_leave_seconds as i64,
            s.text_channel_id.map(|id| id as i64),
            now_ms,
            updated_by as i64,
        ],
    )?;
    Ok(())
}

/// One audit row. `detail` is JSON without tokens or signed URLs.
pub fn audit(
    conn: &Connection,
    guild: Option<u64>,
    user: Option<u64>,
    action: &str,
    detail: &serde_json::Value,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO audit_log (guild_id, user_id, at, action, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            guild.map(|g| g as i64),
            user.map(|u| u as i64),
            now_s(),
            action,
            detail.to_string()
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut conn = crate::db::open_in_memory().unwrap();
        crate::db::migrate(&mut conn).unwrap();
        conn
    }

    fn user() -> User {
        User {
            id: 100000000000000002,
            username: "tester".into(),
            global_name: Some("Tester".into()),
            avatar: None,
        }
    }

    #[test]
    fn pending_logins_are_single_use_and_expire() {
        let conn = db();
        let pending = Pending {
            state: "s".into(),
            verifier: "v".into(),
            next: Some("/g/1".into()),
        };
        put_pending(&conn, b"h1", &pending, now_s() + 600).unwrap();
        let got = take_pending(&conn, b"h1", now_s()).unwrap().unwrap();
        assert_eq!(
            (got.state.as_str(), got.next.as_deref()),
            ("s", Some("/g/1"))
        );
        assert!(
            take_pending(&conn, b"h1", now_s()).unwrap().is_none(),
            "single use"
        );
        put_pending(&conn, b"h2", &pending, now_s() - 1).unwrap();
        assert!(
            take_pending(&conn, b"h2", now_s()).unwrap().is_none(),
            "expired"
        );
    }

    #[test]
    fn sessions_expire_by_age_and_idle_time() {
        let conn = db();
        upsert_user(&conn, &user(), 0).unwrap();
        let now = now_s();
        let new = NewSession {
            token_hash: b"t",
            user: user().id,
            csrf: "c",
            ip: None,
            user_agent: None,
        };
        create_session(&conn, &new, now).unwrap();
        let live = session(&conn, b"t", now).unwrap().unwrap();
        assert_eq!(
            (live.user.display_name(), live.csrf.as_str()),
            ("Tester", "c")
        );
        assert!(session(&conn, b"x", now).unwrap().is_none());
        assert!(
            session(&conn, b"t", now + SESSION_IDLE_S + 1)
                .unwrap()
                .is_none(),
            "idle"
        );
        assert!(
            session(&conn, b"t", now + SESSION_ABSOLUTE_S + 1)
                .unwrap()
                .is_none()
        );
        delete_session(&conn, b"t").unwrap();
        assert!(session(&conn, b"t", now).unwrap().is_none());
    }

    #[test]
    fn settings_round_trip_and_audit() {
        let conn = db();
        upsert_user(&conn, &user(), 0).unwrap();
        let guild = 100000000000000001;
        let mut s = GuildSettings {
            default_volume: 80,
            dj_role_id: Some(100000000000000009),
            autoplay: false,
            sponsorblock_categories: vec!["sponsor".into()],
            ..GuildSettings::default()
        };
        save_settings(&conn, guild, &s, user().id, 1).unwrap();
        assert_eq!(super::super::settings::load(&conn, guild).unwrap(), s);
        s.dj_role_id = None;
        save_settings(&conn, guild, &s, user().id, 2).unwrap();
        assert_eq!(super::super::settings::load(&conn, guild).unwrap(), s);
        audit(
            &conn,
            Some(guild),
            Some(user().id),
            "settings.update",
            &serde_json::json!({}),
        )
        .unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
}
