# Start even when a saved file is damaged (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** shared engine (Android and desktop)
- **Status:** fixture/unit verified

## What it does
One unreadable value in the settings, library or lyrics file stopped the engine at every start, so the
whole app was unusable until its data was cleared. This could follow file damage or going back to
an older version. Vidcue now keeps a copy of the original as `<file>.unreadable-<time>`, keeps every
setting and entry that still reads, and resets only the rest. The Account page shows a notice. After a library
repair, a signed-in device runs a full first sync, which merges back what the server still has.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Repair, copy, notice and repeated sync | `cargo test -p vidcue-mobile state_files` | pass (in the workspace run) | fixture |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 873 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- Not run on a device. A file that cannot be opened at all (permissions, disk error) still stops the start.
- Copies are not deleted automatically.

## For the plan and parity tables
- Shared engine: unreadable state files are repaired field by field at startup, with the original kept (fixture verified).
