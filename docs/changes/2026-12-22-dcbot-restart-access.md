# Bot: exact position after a restart, dashboard through Discord outages (DC8)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC8
- **Platforms:** Discord bot
- **Status:** fixture/unit verified

## What it does
- On a stop, every player now saves its queue and position before the gateway closes, so music
  resumes where it stopped instead of up to 10 s earlier, and the last queue edits are always written.
- The dashboard asks Discord whether you are a member. When Discord's API failed, every open
  dashboard changed to "Not found" and its live updates ended. The last known answer is now used for
  up to 10 minutes while the API fails. A real "not a member" still applies at once.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Position saved on stop | `cargo test -p vidcue-discord-bot stopping_saves` | pass (in the workspace run) | fixture |
| Member lookup during an outage | `cargo test -p vidcue-discord-bot discord_outage` (loopback API) | pass (in the workspace run) | fixture |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- Not run under systemd with a live voice connection.
- Someone removed from the server while the API is down keeps dashboard access for at most 10 minutes.

## For the plan and parity tables
- DC8: players save on shutdown; dashboard access tolerates short Discord API outages (fixture verified).
