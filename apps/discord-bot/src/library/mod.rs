//! Local library files. DC2 only lists and resolves files under `<DCBOT_LIBRARY>/global` for
//! `/play-file`; scanning, ingest and the database index arrive in DC4.
//!
//! Every user-supplied name is resolved by [`resolve`]: relative, no `..`, and the
//! canonical path (symlinks followed) must stay inside the canonical root.

use std::path::{Component, Path, PathBuf};

/// Extensions offered by autocomplete (ffmpeg decodes them all).
pub const AUDIO_EXTENSIONS: [&str; 10] = [
    "mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "webm", "mka", "wma",
];

/// Discord's limit for an autocomplete choice name and value.
pub const CHOICE_MAX: usize = 100;
/// Discord shows at most 25 autocomplete choices.
pub const CHOICES: usize = 25;
const MAX_DEPTH: usize = 4;
/// Stop walking a huge tree; autocomplete must answer within 3 s.
const MAX_VISITED: usize = 20_000;

#[derive(Debug, PartialEq, Eq)]
pub enum ResolveError {
    /// Empty, absolute, or containing `..` / a root or drive prefix.
    BadName,
    NotFound,
    /// The canonical path left the library (a symlink pointing outside, for example).
    OutsideLibrary,
    NotAFile,
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadName => "That is not a library file name.",
            Self::NotFound | Self::OutsideLibrary => "No such file in the library.",
            Self::NotAFile => "That is a folder, not a file.",
        })
    }
}

/// Resolves a library-relative name to a canonical file path inside `root`.
pub fn resolve(root: &Path, name: &str) -> Result<PathBuf, ResolveError> {
    let name = name.trim();
    let relative = Path::new(name);
    if name.is_empty()
        || name.contains('\0')
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(ResolveError::BadName);
    }
    let root = root.canonicalize().map_err(|_| ResolveError::NotFound)?;
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|_| ResolveError::NotFound)?;
    if !path.starts_with(&root) {
        return Err(ResolveError::OutsideLibrary);
    }
    if !path.is_file() {
        return Err(ResolveError::NotAFile);
    }
    Ok(path)
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

/// Up to [`CHOICES`] library-relative audio file names containing `partial` (case-insensitive),
/// sorted. Hidden entries are skipped, symlinks are not followed while walking, and names too
/// long for a Discord choice are left out. Blocking: call from `spawn_blocking`.
pub fn suggest(root: &Path, partial: &str) -> Vec<String> {
    let needle = partial.trim().to_lowercase();
    let mut found = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_VISITED {
                stack.clear();
                break;
            }
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if depth + 1 < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !kind.is_file() || !is_audio(&path) {
                continue;
            }
            let Some(name) = path
                .strip_prefix(root)
                .ok()
                .and_then(|p| p.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            if name.len() <= CHOICE_MAX && name.to_lowercase().contains(&needle) {
                found.push(name);
            }
        }
    }
    found.sort_unstable_by_key(|n| n.to_lowercase());
    found.truncate(CHOICES);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        outside: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("library/global");
        fs::create_dir_all(root.join("Albums/Example Artist")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join("Intro.mp3"), b"x").unwrap();
        fs::write(root.join("Albums/Example Artist/01 Song.flac"), b"x").unwrap();
        fs::write(root.join("Albums/cover.jpg"), b"x").unwrap();
        fs::write(root.join(".hidden/secret.mp3"), b"x").unwrap();
        fs::write(root.join(format!("{}.mp3", "a".repeat(120))), b"x").unwrap();
        let outside = dir.path().join("outside.mp3");
        fs::write(&outside, b"x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape.mp3")).unwrap();
        std::os::unix::fs::symlink(dir.path(), root.join("up")).unwrap();
        Fixture {
            root,
            outside,
            _dir: dir,
        }
    }

    #[test]
    fn resolves_nested_files_inside_the_root() {
        let f = fixture();
        let path = resolve(&f.root, "Albums/Example Artist/01 Song.flac").unwrap();
        assert!(path.ends_with("Albums/Example Artist/01 Song.flac"));
        assert!(path.is_absolute());
        assert_eq!(
            resolve(&f.root, "./Intro.mp3").unwrap(),
            resolve(&f.root, " Intro.mp3 ").unwrap()
        );
    }

    #[test]
    fn rejects_traversal_absolute_and_empty_names() {
        let f = fixture();
        for name in [
            "",
            "  ",
            "../outside.mp3",
            "Albums/../../outside.mp3",
            "Albums/../Intro.mp3",
            "/etc/passwd",
            f.outside.to_str().unwrap(),
            "Intro.mp3\0.flac",
        ] {
            assert_eq!(
                resolve(&f.root, name),
                Err(ResolveError::BadName),
                "{name:?}"
            );
        }
    }

    #[test]
    fn rejects_symlinks_that_leave_the_root() {
        let f = fixture();
        assert_eq!(
            resolve(&f.root, "escape.mp3"),
            Err(ResolveError::OutsideLibrary)
        );
        assert_eq!(
            resolve(&f.root, "up/outside.mp3"),
            Err(ResolveError::OutsideLibrary)
        );
    }

    #[test]
    fn missing_files_folders_and_missing_root() {
        let f = fixture();
        assert_eq!(resolve(&f.root, "nope.mp3"), Err(ResolveError::NotFound));
        assert_eq!(resolve(&f.root, "Albums"), Err(ResolveError::NotAFile));
        assert_eq!(
            resolve(&f.root.join("missing"), "Intro.mp3"),
            Err(ResolveError::NotFound)
        );
        // The user-facing text does not distinguish "outside" from "missing".
        assert_eq!(
            ResolveError::OutsideLibrary.to_string(),
            ResolveError::NotFound.to_string()
        );
    }

    #[test]
    fn suggestions_are_audio_only_visible_and_short() {
        let f = fixture();
        assert_eq!(
            suggest(&f.root, ""),
            ["Albums/Example Artist/01 Song.flac", "Intro.mp3"]
        );
        assert_eq!(
            suggest(&f.root, "SONG"),
            ["Albums/Example Artist/01 Song.flac"]
        );
        assert!(suggest(&f.root, "secret").is_empty(), "hidden skipped");
        assert!(
            suggest(&f.root, "escape").is_empty(),
            "symlinks not offered"
        );
        assert!(suggest(&f.root, "cover").is_empty(), "not audio");
        assert!(suggest(&f.root.join("missing"), "").is_empty());
    }

    #[test]
    fn suggestions_cap_at_25_sorted() {
        let dir = tempfile::tempdir().unwrap();
        for i in (0..40).rev() {
            fs::write(dir.path().join(format!("track {i:02}.ogg")), b"x").unwrap();
        }
        let names = suggest(dir.path(), "track");
        assert_eq!(names.len(), CHOICES);
        assert_eq!(names[0], "track 00.ogg");
        assert_eq!(names[24], "track 24.ogg");
    }
}
