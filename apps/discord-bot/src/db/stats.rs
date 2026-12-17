//! Listening statistics for the dashboard's Stats view, computed from `history`.
//!
//! Every figure covers a half-open window `[from_ms, to_ms)`. Calendar grouping (days, weeks,
//! months, hour of day) uses the viewer's UTC offset so a bar labelled "Monday" holds that
//! viewer's Monday. Listening time only counts rows that recorded it (`listened_ms`, added in
//! schema 3); older rows count as plays only.

use rusqlite::{Connection, params};

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// How the timeline groups plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    Day,
    /// Monday-start weeks.
    Week,
    Month,
}

impl Bucket {
    pub fn as_str(self) -> &'static str {
        match self {
            Bucket::Day => "day",
            Bucket::Week => "week",
            Bucket::Month => "month",
        }
    }

    /// Daily bars up to about three months, weekly up to a year and a bit, then monthly.
    pub fn for_span(span_ms: i64) -> Self {
        if span_ms <= 100 * DAY_MS {
            Bucket::Day
        } else if span_ms <= 400 * DAY_MS {
            Bucket::Week
        } else {
            Bucket::Month
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub plays: u64,
    pub skipped: u64,
    pub listened_ms: u64,
    pub unique_songs: u64,
    /// People who requested at least one song (autoplay excluded).
    pub listeners: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// Local midnight (as Unix ms) at the start of the bucket.
    pub start_ms: i64,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopSong {
    /// The row's stored `source_ref` JSON, so the caller can offer "play again".
    pub source_ref: String,
    pub title: String,
    pub artist: Option<String>,
    pub artwork: Option<String>,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ranked {
    pub key: String,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopListener {
    /// `None` collects autoplay.
    pub user: Option<u64>,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    pub from_ms: i64,
    pub to_ms: i64,
    pub bucket: Bucket,
    pub totals: Totals,
    /// The same figures for the window just before, when the caller asked for one.
    pub previous: Option<Totals>,
    pub timeline: Vec<Point>,
    pub top_songs: Vec<TopSong>,
    pub top_artists: Vec<Ranked>,
    pub listeners: Vec<TopListener>,
    pub sources: Vec<Ranked>,
    /// `[weekday][hour]` play counts, Monday first, in the viewer's time.
    pub heatmap: [[u64; 24]; 7],
    /// The first play that recorded listening time, if any.
    pub listened_since_ms: Option<i64>,
    /// The guild's first recorded play.
    pub first_play_ms: Option<i64>,
}

/// The guild's first recorded play (for an "all time" window).
pub fn first_play(conn: &Connection, guild: u64) -> anyhow::Result<Option<i64>> {
    Ok(conn.query_row(
        "SELECT MIN(played_at) FROM history WHERE guild_id = ?1",
        [guild as i64],
        |r| r.get(0),
    )?)
}

/// Everything the Stats view shows. `offset_ms` is added to UTC to get the viewer's local
/// time (UTC+1 is `3_600_000`). `limit` caps each ranking.
pub fn compute(
    conn: &Connection,
    guild: u64,
    from_ms: i64,
    to_ms: i64,
    offset_ms: i64,
    compare: bool,
    limit: usize,
) -> anyhow::Result<Stats> {
    let g = guild as i64;
    let bucket = Bucket::for_span(to_ms - from_ms);
    let previous = if compare {
        Some(totals(conn, g, from_ms - (to_ms - from_ms), from_ms)?)
    } else {
        None
    };
    Ok(Stats {
        from_ms,
        to_ms,
        bucket,
        totals: totals(conn, g, from_ms, to_ms)?,
        previous,
        timeline: timeline(conn, g, from_ms, to_ms, offset_ms, bucket)?,
        top_songs: top_songs(conn, g, from_ms, to_ms, limit)?,
        top_artists: ranked(
            conn,
            // YouTube's auto-generated "Artist - Topic" channels count as the artist.
            "SELECT TRIM(REPLACE(artist, ' - Topic', '')) AS k, COUNT(*), TOTAL(listened_ms)
             FROM history WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3
               AND artist IS NOT NULL AND TRIM(artist) <> ''
             GROUP BY LOWER(k) ORDER BY 2 DESC, 3 DESC, k LIMIT ?4",
            g,
            from_ms,
            to_ms,
            limit,
        )?,
        listeners: listeners(conn, g, from_ms, to_ms, limit)?,
        sources: ranked(
            conn,
            "SELECT kind, COUNT(*), TOTAL(listened_ms) FROM history
             WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3
             GROUP BY kind ORDER BY 2 DESC, kind LIMIT ?4",
            g,
            from_ms,
            to_ms,
            limit,
        )?,
        heatmap: heatmap(conn, g, from_ms, to_ms, offset_ms)?,
        listened_since_ms: conn.query_row(
            "SELECT MIN(played_at) FROM history WHERE guild_id = ?1 AND listened_ms IS NOT NULL",
            [g],
            |r| r.get(0),
        )?,
        first_play_ms: first_play(conn, guild)?,
    })
}

fn totals(conn: &Connection, g: i64, from: i64, to: i64) -> anyhow::Result<Totals> {
    Ok(conn.query_row(
        "SELECT COUNT(*), TOTAL(skipped), TOTAL(listened_ms), COUNT(DISTINCT source_ref),
                COUNT(DISTINCT requested_by)
         FROM history WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3",
        params![g, from, to],
        |r| {
            Ok(Totals {
                plays: r.get::<_, i64>(0)? as u64,
                skipped: r.get::<_, f64>(1)? as u64,
                listened_ms: r.get::<_, f64>(2)? as u64,
                unique_songs: r.get::<_, i64>(3)? as u64,
                listeners: r.get::<_, i64>(4)? as u64,
            })
        },
    )?)
}

/// Plays per local day from SQL, then rolled into weeks or months and gap-filled so every
/// bucket in the window appears, zeros included.
fn timeline(
    conn: &Connection,
    g: i64,
    from: i64,
    to: i64,
    offset: i64,
    bucket: Bucket,
) -> anyhow::Result<Vec<Point>> {
    let mut stmt = conn.prepare(
        "SELECT (played_at + ?4) / 86400000 AS d, COUNT(*), TOTAL(listened_ms) FROM history
         WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3 GROUP BY d ORDER BY d",
    )?;
    let days: Vec<(i64, u64, u64)> = stmt
        .query_map(params![g, from, to, offset], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, f64>(2)? as u64,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let first = bucket_start((from + offset).div_euclid(DAY_MS), bucket);
    let last = bucket_start((to - 1 + offset).div_euclid(DAY_MS), bucket);
    let mut points = Vec::new();
    let mut day = first;
    while day <= last {
        points.push(Point {
            start_ms: day * DAY_MS - offset,
            plays: 0,
            listened_ms: 0,
        });
        day = next_bucket(day, bucket);
    }
    for (d, plays, listened) in days {
        let start = bucket_start(d, bucket) * DAY_MS - offset;
        if let Ok(i) = points.binary_search_by_key(&start, |p| p.start_ms) {
            points[i].plays += plays;
            points[i].listened_ms += listened;
        }
    }
    Ok(points)
}

/// The first day (days since 1970-01-01) of the bucket holding `day`.
fn bucket_start(day: i64, bucket: Bucket) -> i64 {
    match bucket {
        Bucket::Day => day,
        // 1970-01-01 was a Thursday: Monday is three days before.
        Bucket::Week => day - (day + 3).rem_euclid(7),
        Bucket::Month => {
            let (y, m, _) = civil_from_days(day);
            days_from_civil(y, m, 1)
        }
    }
}

fn next_bucket(start: i64, bucket: Bucket) -> i64 {
    match bucket {
        Bucket::Day => start + 1,
        Bucket::Week => start + 7,
        Bucket::Month => {
            let (y, m, _) = civil_from_days(start);
            if m == 12 {
                days_from_civil(y + 1, 1, 1)
            } else {
                days_from_civil(y, m + 1, 1)
            }
        }
    }
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn top_songs(
    conn: &Connection,
    g: i64,
    from: i64,
    to: i64,
    limit: usize,
) -> anyhow::Result<Vec<TopSong>> {
    // With MAX(), SQLite takes the bare columns from the newest row: its current title.
    let mut stmt = conn.prepare(
        "SELECT source_ref, title, artist, artwork_url, COUNT(*), TOTAL(listened_ms),
                MAX(played_at)
         FROM history WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3
         GROUP BY source_ref ORDER BY 5 DESC, 6 DESC, 7 DESC LIMIT ?4",
    )?;
    let rows = stmt.query_map(params![g, from, to, limit as i64], |r| {
        Ok(TopSong {
            source_ref: r.get(0)?,
            title: r.get(1)?,
            artist: r.get(2)?,
            artwork: r.get(3)?,
            plays: r.get::<_, i64>(4)? as u64,
            listened_ms: r.get::<_, f64>(5)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn ranked(
    conn: &Connection,
    sql: &str,
    g: i64,
    from: i64,
    to: i64,
    limit: usize,
) -> anyhow::Result<Vec<Ranked>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![g, from, to, limit as i64], |r| {
        Ok(Ranked {
            key: r.get(0)?,
            plays: r.get::<_, i64>(1)? as u64,
            listened_ms: r.get::<_, f64>(2)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn listeners(
    conn: &Connection,
    g: i64,
    from: i64,
    to: i64,
    limit: usize,
) -> anyhow::Result<Vec<TopListener>> {
    let mut stmt = conn.prepare(
        "SELECT requested_by, COUNT(*), TOTAL(listened_ms) FROM history
         WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3
         GROUP BY requested_by ORDER BY 2 DESC, 3 DESC LIMIT ?4",
    )?;
    let rows = stmt.query_map(params![g, from, to, limit as i64], |r| {
        Ok(TopListener {
            user: r.get::<_, Option<i64>>(0)?.map(|u| u as u64),
            plays: r.get::<_, i64>(1)? as u64,
            listened_ms: r.get::<_, f64>(2)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn heatmap(
    conn: &Connection,
    g: i64,
    from: i64,
    to: i64,
    offset: i64,
) -> anyhow::Result<[[u64; 24]; 7]> {
    let mut stmt = conn.prepare(
        "SELECT ((played_at + ?4) / 86400000 + 3) % 7, ((played_at + ?4) / 3600000) % 24,
                COUNT(*)
         FROM history WHERE guild_id = ?1 AND played_at >= ?2 AND played_at < ?3
         GROUP BY 1, 2",
    )?;
    let mut grid = [[0u64; 24]; 7];
    let rows = stmt.query_map(params![g, from, to, offset], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (day, hour, plays) = row?;
        // Times before 1970 minus an offset could go negative; such rows cannot exist.
        if let (Ok(day), Ok(hour)) = (usize::try_from(day), usize::try_from(hour))
            && day < 7
            && hour < 24
        {
            grid[day][hour] += plays as u64;
        }
    }
    debug_assert_eq!(HOUR_MS * 24, DAY_MS);
    Ok(grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{migrate, open_in_memory};

    const G: i64 = 7;
    /// 2026-12-14 00:00 UTC, a Monday.
    const MON: i64 = 1_797_206_400_000;

    fn db() -> Connection {
        let mut conn = open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn
    }

    #[allow(clippy::too_many_arguments)]
    fn play(
        conn: &Connection,
        at: i64,
        source: &str,
        title: &str,
        artist: Option<&str>,
        kind: &str,
        user: Option<i64>,
        skipped: bool,
        listened: Option<i64>,
    ) {
        conn.execute(
            "INSERT INTO history (guild_id, played_at, kind, source_ref, title, artist,
                 requested_by, skipped, listened_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![G, at, kind, source, title, artist, user, skipped, listened],
        )
        .unwrap();
    }

    #[test]
    fn calendar_helpers_round_trip() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2026, 12, 14) * DAY_MS, MON);
        for day in [-800, -1, 0, 59, 60, 11_000, 20_436, 40_000] {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day);
        }
        let mon = MON / DAY_MS;
        assert_eq!(bucket_start(mon + 6, Bucket::Week), mon); // Sunday → its Monday
        assert_eq!(
            bucket_start(mon, Bucket::Month),
            days_from_civil(2026, 12, 1)
        );
        assert_eq!(
            next_bucket(days_from_civil(2026, 12, 1), Bucket::Month),
            days_from_civil(2027, 1, 1)
        );
        assert_eq!(Bucket::for_span(30 * DAY_MS), Bucket::Day);
        assert_eq!(Bucket::for_span(365 * DAY_MS), Bucket::Week);
        assert_eq!(Bucket::for_span(1000 * DAY_MS), Bucket::Month);
    }

    #[test]
    fn totals_rankings_and_previous_window() {
        let conn = db();
        let a = r#"{"youtube":{"video_id":"a"}}"#;
        let b = r#"{"youtube":{"video_id":"b"}}"#;
        play(
            &conn,
            MON + 1000,
            a,
            "Old title",
            Some("Band - Topic"),
            "youtube",
            Some(1),
            false,
            Some(200_000),
        );
        play(
            &conn,
            MON + 2000,
            a,
            "Song A",
            Some("Band"),
            "ytmusic",
            Some(2),
            false,
            Some(180_000),
        );
        play(
            &conn,
            MON + 3000,
            b,
            "Song B",
            Some("Solo"),
            "youtube",
            None,
            true,
            Some(20_000),
        );
        // An old row without listening time still counts as a play.
        play(
            &conn,
            MON + 4000,
            b,
            "Song B",
            Some("Solo"),
            "youtube",
            Some(1),
            false,
            None,
        );
        // Outside the window: the week before (previous) and another guild.
        play(
            &conn,
            MON - DAY_MS,
            a,
            "Song A",
            None,
            "youtube",
            Some(1),
            false,
            Some(1),
        );
        conn.execute(
            "INSERT INTO history (guild_id, played_at, kind, source_ref, title) VALUES (8, ?1, 'youtube', 'x', 'x')",
            [MON + 5000],
        )
        .unwrap();

        let s = compute(&conn, G as u64, MON, MON + 7 * DAY_MS, 0, true, 10).unwrap();
        assert_eq!(
            s.totals,
            Totals {
                plays: 4,
                skipped: 1,
                listened_ms: 400_000,
                unique_songs: 2,
                listeners: 2
            }
        );
        assert_eq!(s.previous.as_ref().unwrap().plays, 1);
        assert_eq!(s.top_songs.len(), 2);
        // Ties on plays break on listening time; the newest row names the song.
        assert_eq!(s.top_songs[0].title, "Song A");
        assert_eq!(s.top_songs[0].plays, 2);
        assert_eq!(s.top_songs[0].listened_ms, 380_000);
        assert_eq!(s.top_artists[0].key, "Band");
        assert_eq!(s.top_artists[0].plays, 2);
        assert_eq!(s.listeners[0].user, Some(1));
        assert_eq!(s.listeners[0].plays, 2);
        assert!(s.listeners.iter().any(|l| l.user.is_none() && l.plays == 1));
        assert_eq!(
            s.sources[0],
            Ranked {
                key: "youtube".into(),
                plays: 3,
                listened_ms: 220_000
            }
        );
        assert_eq!(s.first_play_ms, Some(MON - DAY_MS));
        assert_eq!(s.listened_since_ms, Some(MON - DAY_MS));
    }

    #[test]
    fn timeline_fills_gaps_and_follows_the_viewers_day() {
        let conn = db();
        // 23:30 UTC Monday is already Tuesday at UTC+1.
        play(
            &conn,
            MON + 23 * HOUR_MS + 1_800_000,
            "s",
            "S",
            None,
            "youtube",
            None,
            false,
            Some(60_000),
        );
        let utc = compute(&conn, G as u64, MON, MON + 7 * DAY_MS, 0, false, 5).unwrap();
        assert_eq!(utc.bucket, Bucket::Day);
        assert_eq!(utc.timeline.len(), 7);
        assert_eq!(utc.timeline[0].plays, 1);
        assert_eq!(utc.heatmap[0][23], 1);
        assert!(utc.previous.is_none());

        let plus1 = compute(
            &conn,
            G as u64,
            MON - HOUR_MS,
            MON - HOUR_MS + 7 * DAY_MS,
            HOUR_MS,
            false,
            5,
        )
        .unwrap();
        assert_eq!(plus1.timeline[0].start_ms, MON - HOUR_MS);
        assert_eq!(plus1.timeline[1].plays, 1);
        assert_eq!(plus1.timeline[1].listened_ms, 60_000);
        assert_eq!(plus1.heatmap[1][0], 1); // Tuesday 00:xx

        // A year rolls into Monday weeks; every week is present.
        let year = compute(
            &conn,
            G as u64,
            MON - 360 * DAY_MS,
            MON + 5 * DAY_MS,
            0,
            false,
            5,
        )
        .unwrap();
        assert_eq!(year.bucket, Bucket::Week);
        assert!(
            year.timeline
                .windows(2)
                .all(|w| w[1].start_ms - w[0].start_ms == 7 * DAY_MS)
        );
        assert_eq!(year.timeline.last().unwrap().start_ms, MON);
        assert_eq!(year.timeline.last().unwrap().plays, 1);
        assert_eq!(year.timeline.iter().map(|p| p.plays).sum::<u64>(), 1);
    }

    #[test]
    fn long_windows_group_by_calendar_month() {
        let conn = db();
        let jan = days_from_civil(2025, 1, 31) * DAY_MS;
        play(&conn, jan, "s", "S", None, "youtube", None, false, None);
        play(&conn, MON, "s", "S", None, "youtube", None, false, None);
        let s = compute(&conn, G as u64, jan, MON + DAY_MS, 0, false, 5).unwrap();
        assert_eq!(s.bucket, Bucket::Month);
        assert_eq!(s.timeline.len(), 24); // Jan 2025 ..= Dec 2026
        assert_eq!(s.timeline[0].start_ms, days_from_civil(2025, 1, 1) * DAY_MS);
        assert_eq!(s.timeline[1].start_ms, days_from_civil(2025, 2, 1) * DAY_MS);
        assert_eq!(s.timeline[0].plays, 1);
        assert_eq!(s.timeline[23].plays, 1);
        assert_eq!(s.totals.listened_ms, 0);
        assert_eq!(s.listened_since_ms, None);
    }
}
