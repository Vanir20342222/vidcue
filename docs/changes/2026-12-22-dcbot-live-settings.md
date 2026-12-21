# Bot: dashboard settings apply to the running player (DC8)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC8
- **Platforms:** Discord bot
- **Status:** fixture/unit verified

## What it does
Saving settings on the dashboard changed the database, but a running player kept the values from its
start. Only autoplay was passed on. 24/7 mode, the idle time, vote-skip rules and SponsorBlock took
effect after the next bot restart. They now apply at once: timers restart with the new values, and
turning on 24/7 cancels a pending leave. The current volume stays, because the default volume is only
the starting value.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Settings reach a running player | `cargo test -p vidcue-discord-bot settings` and `24_7` | pass (in the workspace run) | fixture |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- No live Discord run.
- Turning SponsorBlock on applies from the next song.

## For the plan and parity tables
- DC8: saved guild settings apply to the running player without a restart (fixture verified).
