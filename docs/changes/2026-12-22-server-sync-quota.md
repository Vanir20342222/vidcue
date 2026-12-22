# Server: deleted records no longer use up the sync quota (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** server
- **Status:** fixture/unit verified

## What it does
An account may store 100,000 records. Deleted records counted too, because the server keeps a marker
for each so other devices learn about the deletion. "Delete old history or items" therefore never
made room, and a full account stayed full. Updating an existing record also counted as a new one,
so at the limit even resume positions stopped syncing. Now only stored records count, an update
costs only its growth. Deleting a stored record always works; deleting something the server never
stored is refused once an account has 200,000 rows, so markers cannot grow without bound. A refused write is no longer remembered as done, so it can
be sent again once there is room.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Quota at the limit | `cargo test -p vidcue-server quota` with a local PostgreSQL 17 and 100,000 rows | pass (in the workspace run) | fixture |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- No schema change and no migration. Existing deletion markers are kept.
- Each push still sums the account's records once.

## For the plan and parity tables
- Server: sync quota counts live records only; tombstones are bounded separately (fixture verified).
