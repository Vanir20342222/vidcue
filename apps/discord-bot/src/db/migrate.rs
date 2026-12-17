//! Numbered SQL migrations tracked with `PRAGMA user_version`.

use anyhow::{Context, ensure};
use rusqlite::{Connection, TransactionBehavior};

/// `(version, sql)`: each file brings the schema from `version - 1` to `version`.
const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (
        2,
        include_str!("../../migrations/0002_playlist_artwork.sql"),
    ),
    (
        3,
        include_str!("../../migrations/0003_history_listened.sql"),
    ),
];

pub const LATEST_VERSION: u32 = MIGRATIONS[MIGRATIONS.len() - 1].0;

pub fn schema_version(conn: &Connection) -> anyhow::Result<u32> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Applies every pending migration, each in its own transaction. Running it again is a
/// no-op. Refuses a database written by a newer dcbot instead of guessing.
///
/// Each step takes the write lock first (`BEGIN IMMEDIATE`) and re-reads the version under
/// it, so a second process migrating the same file at once waits and then skips the work.
pub fn migrate(conn: &mut Connection) -> anyhow::Result<u32> {
    ensure_known(schema_version(conn).context("read schema version")?)?;
    for &(version, sql) in MIGRATIONS {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .with_context(|| format!("lock the database for migration {version:04}"))?;
        let current = schema_version(&tx)?;
        ensure_known(current)?;
        if current >= version {
            continue; // dropping `tx` rolls back the empty transaction
        }
        tx.execute_batch(sql)
            .with_context(|| format!("apply migration {version:04}"))?;
        // PRAGMA takes no bound parameters; `version` is a compile-time constant.
        tx.execute_batch(&format!("PRAGMA user_version = {version}"))?;
        tx.commit()
            .with_context(|| format!("commit migration {version:04}"))?;
        tracing::info!(version, "applied database migration");
    }
    schema_version(conn)
}

fn ensure_known(current: u32) -> anyhow::Result<()> {
    ensure!(
        current <= LATEST_VERSION,
        "database schema {current} is newer than this dcbot (knows up to {LATEST_VERSION}); \
         install the newer binary"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_numbered_without_gaps() {
        for (i, (version, _)) in MIGRATIONS.iter().enumerate() {
            assert_eq!(*version as usize, i + 1);
        }
    }
}
