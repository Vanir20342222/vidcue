//! Startup repair of the engine's own JSON files.
//!
//! One unreadable value in `config.json`, `library.json` or `lyrics.json` (a damaged file, or
//! one written by a newer version) used to stop the engine, and with it the whole app, on
//! every start until the user cleared all data. Now the original is copied aside, every part
//! that still reads is kept, and the rest starts from its default.
use crate::MobileState;
use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::path::Path;
use vidcue_core::Config;
use vidcue_providers::paths::atomic_write;

const NOTICE: &str = "Some saved data could not be read and was reset. The original file was kept, and your account and downloads are unchanged.";

/// Repairs the files under `root` that no longer read. Returns a notice for the user when
/// something was reset. A file that cannot be opened at all stays an error: it may be fine.
pub(crate) fn recover(root: &Path) -> Result<Option<String>> {
    let config = repair(&root.join("config.json"), |c: &Config| c.validate().is_ok())?;
    let library = repair(&root.join("library.json"), |_: &MobileState| true)?;
    let lyrics = repair(
        &root.join("lyrics.json"),
        |_: &std::collections::HashMap<String, crate::lyrics::Document>| true,
    )?;
    if library {
        // The server still has what was lost here. A fresh first sync merges both sides;
        // the stored cursor would skip everything pulled before.
        repeat_first_sync(&root.join("sync/state.json"))?;
    }
    Ok((config || library || lyrics).then(|| NOTICE.to_owned()))
}

/// True when the file at `path` was unreadable and has been replaced by its readable parts.
fn repair<T: DeserializeOwned + Serialize>(
    path: &Path,
    valid: impl Fn(&T) -> bool,
) -> Result<bool> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if serde_json::from_slice::<T>(&bytes).is_ok_and(|v| valid(&v)) {
        return Ok(false);
    }
    keep_original(path, &bytes)?;
    let kept = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(fields)) => readable_parts(fields, |candidate| {
            serde_json::from_value::<T>(candidate).is_ok_and(|v| valid(&v))
        }),
        _ => Map::new(),
    };
    atomic_write(path, &serde_json::to_vec(&kept)?)?;
    Ok(true)
}

/// Keeps every field that reads on its own, and of a list or map that does not, every entry
/// that does.
fn readable_parts(fields: Map<String, Value>, reads: impl Fn(Value) -> bool) -> Map<String, Value> {
    let alone =
        |name: &str, value: Value| Value::Object(Map::from_iter([(name.to_owned(), value)]));
    let mut kept = Map::new();
    for (name, value) in fields {
        if reads(alone(&name, value.clone())) {
            kept.insert(name, value);
            continue;
        }
        let part = match value {
            Value::Array(items) => Value::Array(
                items
                    .into_iter()
                    .filter(|item| reads(alone(&name, Value::Array(vec![item.clone()]))))
                    .collect(),
            ),
            Value::Object(entries) => Value::Object(
                entries
                    .into_iter()
                    .filter(|(key, item)| reads(alone(&name, alone(key, item.clone()))))
                    .collect(),
            ),
            _ => continue,
        };
        if reads(alone(&name, part.clone())) {
            kept.insert(name, part);
        }
    }
    // Fields can be fine alone and invalid together; then only defaults are safe.
    if reads(Value::Object(kept.clone())) {
        kept
    } else {
        Map::new()
    }
}

fn keep_original(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let copy = path.with_file_name(format!(
        "{name}.unreadable-{}",
        vidcue_core::schedule::unix_now()
    ));
    atomic_write(&copy, bytes).context("Cannot keep a copy of unreadable saved data")
}

fn repeat_first_sync(path: &Path) -> Result<()> {
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(()); // never signed in
    };
    let Ok(Value::Object(mut state)) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(()); // the sync client reports its own damaged state
    };
    state.insert("cursor".into(), 0.into());
    state.insert("first_sync_done".into(), false.into());
    state.insert("shared_cursors".into(), Value::Object(Map::new()));
    atomic_write(path, &serde_json::to_vec(&state)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use serde_json::json;

    fn copies(root: &Path) -> usize {
        std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".unreadable-"))
            .count()
    }

    fn write(root: &Path, name: &str, value: &Value) {
        std::fs::write(root.join(name), value.to_string()).unwrap();
    }

    fn video(id: &str) -> Value {
        json!({"id": id, "title": "Song", "url": format!("https://www.youtube.com/watch?v={id}")})
    }

    #[test]
    fn healthy_and_missing_files_are_untouched() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(recover(dir.path()).unwrap(), None);
        write(
            dir.path(),
            "library.json",
            &json!({"saved": [video("aaaaaaaaaaa")], "future": 1}),
        );
        let before = std::fs::read(dir.path().join("library.json")).unwrap();
        assert_eq!(recover(dir.path()).unwrap(), None);
        assert_eq!(
            std::fs::read(dir.path().join("library.json")).unwrap(),
            before
        );
        assert_eq!(copies(dir.path()), 0);
    }

    #[test]
    fn a_damaged_library_keeps_its_readable_parts_and_syncs_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "library.json",
            &json!({
                "saved": [video("aaaaaaaaaaa"), {"kind": "hologram", "url": "https://youtu.be/bbbbbbbbbbb"}],
                "queue": [video("ccccccccccc")],
                "follows": "not a list",
            }),
        );
        std::fs::create_dir(root.join("sync")).unwrap();
        write(
            root,
            "sync/state.json",
            &json!({"cursor": 42, "first_sync_done": true, "shared_cursors": {"p": 3}, "other": "kept"}),
        );
        let engine = Engine::new(root, &root.join("cache")).unwrap();
        {
            let state = engine.state.lock().unwrap();
            assert_eq!(state.saved.len(), 1);
            assert_eq!(state.saved[0].id, "aaaaaaaaaaa");
            assert_eq!(state.queue.len(), 1);
            assert!(state.follows.is_empty());
        }
        assert_eq!(
            engine.account_notice.lock().unwrap().as_deref(),
            Some(NOTICE)
        );
        assert_eq!(copies(root), 1);
        let sync: Value =
            serde_json::from_slice(&std::fs::read(root.join("sync/state.json")).unwrap()).unwrap();
        assert_eq!(
            sync,
            json!({"cursor": 0, "first_sync_done": false, "shared_cursors": {}, "other": "kept"})
        );
        // Repaired once: the next start finds nothing to do.
        drop(engine);
        assert_eq!(recover(root).unwrap(), None);
        assert_eq!(copies(root), 1);
    }

    #[test]
    fn invalid_settings_reset_alone() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "config.json",
            &json!({
                "theme": "nord", "language": "xx", "concurrency": 4, "seek_seconds": 30, "version": 9,
            }),
        );
        let engine = Engine::new(dir.path(), &dir.path().join("cache")).unwrap();
        let config = engine.config.lock().unwrap().clone();
        assert_eq!(
            (
                config.theme.as_str(),
                config.concurrency,
                config.seek_seconds
            ),
            ("nord", 4, 30)
        );
        assert_eq!(config.language, Config::default().language);
        assert_eq!(copies(dir.path()), 1);
    }

    #[test]
    fn a_truncated_file_starts_empty_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["config.json", "library.json", "lyrics.json"] {
            std::fs::write(dir.path().join(name), b"{\"saved\": [").unwrap();
        }
        Engine::new(dir.path(), &dir.path().join("cache")).unwrap();
        assert_eq!(copies(dir.path()), 3);
    }
}
