# Desktop: play downloaded files on Windows, keep an unreadable download list (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** desktop
- **Status:** unit verified

## What it does
- On Windows, files opened from Downloads → Library did not play. A path such as `C:\Users\…` was not
  recognised as a file and was sent to the stream resolver as a radio address. Drive and network-share
  paths are now treated as files, also when the next song is preloaded.
- If `downloads.json` could not be read (damaged, or written by a newer version), Vidcue started with an
  empty list and overwrote the file at the next save. The unreadable file is now kept beside it as
  `downloads.unreadable-<time>`.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Path rules, kept download list | `cargo test -p vidcue-desktop files_are_told_apart` and `unreadable_queue` | pass (in the workspace run) | unit |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- Not run on Windows; the path rules are tested on Linux.

## For the plan and parity tables
- M9 desktop: local file playback recognises Windows paths (unit verified; no Windows run).
