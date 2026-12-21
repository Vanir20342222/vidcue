# Bot: long streams and short outages no longer lose songs (DC3)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC3
- **Platforms:** Discord bot
- **Status:** fixture/unit verified

## What it does
- A song gets two restarts after stream failures. They were counted over its whole length, so a 24/7
  live stream or a long mix was skipped at its third hiccup, even hours apart. Five minutes of
  playback now renew the count.
- If the media host stopped sending without closing the connection, ffmpeg waited forever and the
  channel stayed silent. ffmpeg now reconnects after 15 s without data.
- A network or DNS outage was treated like a blocked video: the song was avoided for 12 hours and
  replaced by another upload. Network failures are now tried once more after 3 s and never mark the
  video.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Failures hours apart | `cargo test -p vidcue-discord-bot failures_after_long_playback` | pass (in the workspace run) | fixture |
| Silent media host | `cargo test -p vidcue-discord-bot a_silent_media_host` (real ffmpeg, loopback server) | pass (in the workspace run) | fixture |
| Outage does not avoid the video | `cargo test -p vidcue-discord-bot outage` | pass (in the workspace run) | unit |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 873 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- No live Discord or YouTube run.
- Outages are recognised by the extractors' error texts; an unknown text is still treated as a verdict about the video.

## For the plan and parity tables
- DC3: retry budget renews after 5 min of playback; ffmpeg reconnects stalled reads; network failures do not blacklist videos (fixture verified).
