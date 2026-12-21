# Desktop: covers come back after a network failure (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** desktop
- **Status:** unit verified

## What it does
A cover or thumbnail that failed to load once stayed empty until Vidcue was restarted, so starting
without a network left gaps everywhere. Failed pictures are now fetched again after 15 s, with longer
pauses up to 10 minutes. When the picture cache is full, the longest unseen picture is dropped
first. Before, it was the oldest loaded one, often a cover still on screen, which then flickered.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Retry pauses, eviction order | `cargo test -p vidcue-desktop images` | pass (in the workspace run) | unit |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- An idle window asks again at its next redraw, not on its own timer.
- Not checked with a real outage.

## For the plan and parity tables
- M9 desktop: failed artwork is retried with backoff; the picture cache evicts least recently used (unit verified).
