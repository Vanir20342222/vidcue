# Desktop: renew an expired stream more than once per video (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** desktop
- **Status:** unit verified

## What it does
When YouTube refuses a stream partway through, the desktop player fetches a new address and continues
at the same place. It did this only once per item, so a long video or mix stopped with an error at the
second refusal. It can now do so again after 5 minutes. A stream that fails again sooner still shows
the error, so nothing loops.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Renewal rule | `cargo test -p vidcue-desktop renewed_again` | pass (in the workspace run) | unit |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 870 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- No live run with a stream that was refused twice.

## For the plan and parity tables
- M9 desktop: stream renewal is limited per 5 minutes instead of per item (unit verified).
