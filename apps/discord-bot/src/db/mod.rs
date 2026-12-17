//! SQLite storage (rusqlite, bundled with FTS5). [`Store`] is the single writer thread; DC3
//! adds queue persistence and guild settings.

pub mod links;
mod migrate;
pub mod playlists;
pub mod queue;
pub mod settings;
pub mod stats;
mod store;
pub mod web;

use std::path::Path;

use anyhow::Context;
use rusqlite::Connection;

pub use migrate::migrate;
pub use store::Store;

/// Opens (creating if needed) the database file with the connection pragmas every
/// dcbot connection uses: WAL, foreign keys on, a 5 s busy timeout.
pub fn open(path: &Path) -> anyhow::Result<Connection> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create database directory {}", parent.display()))?;
    }
    let conn =
        Connection::open(path).with_context(|| format!("open database {}", path.display()))?;
    configure(&conn)?;
    let mode = enable_wal(&conn).with_context(|| format!("enable WAL on {}", path.display()))?;
    anyhow::ensure!(
        mode.eq_ignore_ascii_case("wal"),
        "database {} refused WAL mode (got {mode})",
        path.display()
    );
    Ok(conn)
}

/// SQLite does not run the busy handler for a journal-mode change, so two processes creating
/// the same new file at once (`dcbot migrate` beside `dcbot serve`) would fail instead of
/// waiting. Retry within the same 5 s budget as `busy_timeout`.
fn enable_wal(conn: &Connection) -> rusqlite::Result<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0)) {
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::DatabaseBusy
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

/// An in-memory database with the same pragmas (WAL does not apply to memory).
#[cfg(test)]
pub fn open_in_memory() -> anyhow::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    configure(&conn)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = NORMAL;",
    )
    .context("set connection pragmas")
}

#[cfg(test)]
mod tests;
