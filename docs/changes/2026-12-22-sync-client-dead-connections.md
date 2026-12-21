# Sync: notice dead connections and split large uploads (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** shared engine (Android and desktop)
- **Status:** fixture/unit verified

## What it does
Two ways account sync could stop until the app was restarted:

- After a network change or sleep, the app could keep a dead server connection for a long time. It
  looked connected, but changes from other devices, remote control and Jam events did not arrive.
  The server pings every 25 s; after 70 s of silence the app now reconnects.
- An upload held up to 500 changes of any size. Large ones, such as several offline playlists, could
  exceed the server's 2 MB limit or a proxy's 1 MB default. The refused upload was retried unchanged,
  which blocked every later change. Uploads are now also limited to about 512 KB each.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Silent connection replaced, pinging one kept | `cargo test -p vidcue-sync silent` | pass (in the workspace run) | fixture |
| Batch bounds | `cargo test -p vidcue-sync batches` | pass (in the workspace run) | unit |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- Not run on a phone or against the live server. Works with the current server version.

## For the plan and parity tables
- Shared sync client: 70 s silence limit on the server connection; uploads bounded by size (fixture verified).
