//! Optional on-disk copy of public, versioned player JavaScript, so a restarted
//! process does not download 2-4 MiB again before its first challenged stream.
//! Only URLs that already passed `player_assets`' public `/s/player/` checks reach
//! this module; no account replies, cookies or stream URLs are ever written.
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub(super) const LIFETIME: Duration = Duration::from_secs(6 * 3600);
const MAX_FILES: usize = 3;
const PREFIX: &str = "player-";

/// One file per versioned URL. The URL is stored on the first line and checked
/// on every read, so a sanitized-name collision can never return another script.
fn file(dir: &Path, url: &str) -> PathBuf {
    let path = url.split_once("/s/player/").map_or("", |(_, path)| path);
    let name: String = path
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(160)
        .collect();
    dir.join(format!("{PREFIX}{name}.js"))
}

fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    // A modification time in the future is not trusted to be fresh.
    SystemTime::now().duration_since(modified).ok()
}

/// A stored script and its age, or None when it is missing, expired, too
/// large, not UTF-8, or recorded for a different URL.
pub(super) fn read(dir: &Path, url: &str, limit: usize) -> Option<(String, Duration)> {
    read_within(dir, url, limit, LIFETIME)
}

/// `read` for a directory whose files stay useful for `lifetime`.
pub(super) fn read_within(
    dir: &Path,
    url: &str,
    limit: usize,
    lifetime: Duration,
) -> Option<(String, Duration)> {
    let path = file(dir, url);
    let age = age(&path).filter(|age| *age < lifetime);
    let Some(age) = age else {
        let _ = fs::remove_file(&path);
        return None;
    };
    if fs::metadata(&path).ok()?.len() > (limit + url.len() + 1) as u64 {
        return None;
    }
    let text = String::from_utf8(fs::read(&path).ok()?).ok()?;
    let (stored, body) = text.split_once('\n')?;
    (stored == url && !body.is_empty() && body.len() <= limit).then(|| (body.to_owned(), age))
}

/// Best effort: a full disk or read-only directory only costs the next download.
pub(super) fn write(dir: &Path, url: &str, body: &str, limit: usize) {
    write_within(dir, url, body, limit, LIFETIME);
}

pub(super) fn remove(dir: &Path, url: &str) {
    let _ = fs::remove_file(file(dir, url));
}

pub(super) fn write_within(dir: &Path, url: &str, body: &str, limit: usize, lifetime: Duration) {
    if body.is_empty() || body.len() > limit || url.contains('\n') {
        return;
    }
    let store = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        // Atomic: readers see either no file or a complete one.
        let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
        temporary.write_all(url.as_bytes())?;
        temporary.write_all(b"\n")?;
        temporary.write_all(body.as_bytes())?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(file(dir, url))
            .map_err(|error| error.error)?;
        Ok(())
    };
    if store().is_ok() {
        prune(dir, lifetime);
    }
}

/// Keep the newest few versions; remove expired and older ones.
fn prune(dir: &Path, lifetime: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, Duration)> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?;
            (name.starts_with(PREFIX) && name.ends_with(".js")).then_some(())?;
            let age = age(&path).unwrap_or(Duration::MAX);
            Some((path, age))
        })
        .collect();
    files.sort_by_key(|(_, age)| *age);
    for (index, (path, age)) in files.iter().enumerate() {
        if index >= MAX_FILES || *age >= lifetime {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://www.youtube.com/s/player/12345678/player_ias.vflset/en_US/base.js";

    #[test]
    fn stored_scripts_round_trip_validate_their_url_and_stay_bounded() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path(), URL, 64).is_none());
        write(dir.path(), URL, "var player;", 64);
        let (body, age) = read(dir.path(), URL, 64).unwrap();
        assert_eq!(body, "var player;");
        assert!(age < LIFETIME);
        // Over the per-response limit: never written, never returned.
        write(dir.path(), URL, &"x".repeat(65), 64);
        assert_eq!(read(dir.path(), URL, 64).unwrap().0, "var player;");
        assert!(read(dir.path(), URL, 4).is_none());
        // A colliding file name recorded for another URL is a miss.
        let other = URL.replace("en_US/base.js", "en_US_base.js");
        assert_eq!(file(dir.path(), URL), file(dir.path(), &other));
        assert!(read(dir.path(), &other, 64).is_none());
        // Expired files are misses and are removed.
        fs::File::options()
            .write(true)
            .open(file(dir.path(), URL))
            .unwrap()
            .set_modified(SystemTime::now() - LIFETIME - Duration::from_secs(60))
            .unwrap();
        assert!(read(dir.path(), URL, 64).is_none());
        assert!(!file(dir.path(), URL).exists());
        for n in 0..5 {
            let url = URL.replace("12345678", &format!("0000000{n}"));
            write(dir.path(), &url, "var newer;", 64);
        }
        let stored = fs::read_dir(dir.path())
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_str()
                    .unwrap()
                    .starts_with(PREFIX)
            })
            .count();
        assert!(stored <= MAX_FILES, "{stored}");
    }
}
