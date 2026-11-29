# Desktop autoplay after playback ends (M4/M5/M9)

- **Date:** 2026-11-29
- **Milestone:** M4 / M5 / M9
- **Platforms:** desktop
- **Status:** fixture/unit verified

## What it does

When a song or video finishes, the desktop player advances to the manual
queue first, then to the playback context. The player previously marked the
current load generation as handled before the file played. The libmpv wrapper
assigned that same generation to completion and failure notifications, so the
player skipped both. Notifications now have their own sequence. The player
checks the current playback request before handling a notification, and a
pending Next response expires when the selection changes.

## Evidence

The regression test uses generated local media, embedded libmpv and null
audio. It checks that a finished video starts the manual queue entry first
and that the finished song then starts the next item from the active list.

| Check | Command | Result | Level |
| --- | --- | --- | --- |
| Formatting | `cargo fmt --all -- --check` | Passed | Static |
| Clippy | `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | Passed | Static |
| Workspace tests | `cargo test --workspace --locked --offline` | 597 passed, 26 ignored, including 102 desktop passes | Fixture/unit |

## Not verified and limits

Live YouTube recommendations and audio on a physical output device are
outside this offline check.

## For the plan and parity tables

M4/M5/M9 desktop playback advances after a song or video finishes. The manual
queue takes priority over the active playback context.
