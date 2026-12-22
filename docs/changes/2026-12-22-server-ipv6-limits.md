# Server: attempt limits count an IPv6 network as one client (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** server
- **Status:** fixture/unit verified

## What it does
Login, invite, pairing and reset attempts are limited per client address. An IPv6 customer has a
whole /64 network, so changing the address gave an attacker a fresh budget each time. The limits now
use the /64 network for IPv6 and the single address for IPv4. The trusted proxy and its client are
also recognised when the server listens on a dual-stack address, where IPv4 peers appear as
`::ffff:a.b.c.d`; before, such a setup refused every request.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Shared /64 budget, mapped proxy address | `cargo test -p vidcue-server ipv6` with a local PostgreSQL 17 | pass (in the workspace run) | fixture |
| Whole workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (server database tests against a local PostgreSQL 17) | clean; 871 passed, 0 failed, 28 ignored | fixture |

## Not verified and limits
- People behind one IPv6 network now share a budget, as IPv4 households already do.
- Running throttle windows (15 to 60 min) for IPv6 clients restart once at the upgrade.

## For the plan and parity tables
- Server: attempt limits group IPv6 clients by /64 (fixture verified).
