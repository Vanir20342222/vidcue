# Server: close connections of devices that went away (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** server
- **Status:** fixture/unit verified

## What it does
A phone that loses its network never closes its WebSocket. The server kept such a connection until
TCP gave up, which can take many minutes: the device stayed online for the user's other devices
and friends, and it held one of the three connections a device may have, so a phone that changed
networks a few times was refused with "Too many open connections". The server now closes a
connection that sent nothing for 60 s, not even the answer to its 25 s ping, and one that does not
take a frame within 10 s. A database error during the periodic revocation check no longer
disconnects every device at once; only a definite "revoked" does.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Silent socket closed, answering socket kept | `cargo test -p vidcue-server silent_sockets` with a local PostgreSQL 17 | pass (in the workspace run) | fixture |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 870 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- Not run behind the production proxy or with a real phone.
- CI has no PostgreSQL, so the database tests are skipped there and only ran locally.

## For the plan and parity tables
- Server: silent WebSocket connections are closed after 60 s; a database outage no longer disconnects devices (fixture verified).
