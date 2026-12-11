# Discord bot skeleton: config, schema, /ping, /healthz (DC1)

- **Date:** 2026-12-11
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC1
- **Platforms:** new workspace member `apps/discord-bot` (server, Linux)
- **Status:** fixture/unit verified
- **Depends on:** the DC0 plan PR (`docs/discord-bot/PLAN.md`, branch `docs/dc0-discord-bot-plan`); merge it first so the plan links resolve.

## What it does
Adds the `vidcue-discord-bot` package (binary `dcbot`), the first step of the Discord bot track in
`docs/discord-bot/PLAN.md`. `dcbot serve` reads `DCBOT_*` settings and systemd credentials,
creates or upgrades the SQLite database, connects to Discord with non-privileged intents
(`GUILDS`, `GUILD_VOICE_STATES`) and registers `/ping` and `/dashboard` in each allowlisted guild.
A global check refuses DMs and every other guild with an ephemeral reply. The same process
serves `GET /healthz` (`{"ok":true,"voice":"ok|degraded","golive":"down"}`) and a placeholder
`/` page, with CSP, `nosniff`, `Referrer-Policy`, `frame-ancestors 'none'` and HSTS on https.

Other subcommands: `migrate`, `register`, `check-config` (lists credentials as present or missing,
never values) and `gen-key` (32 random bytes, base64, to stdout or a new 0600 file).
Migration `0001_init.sql` creates the full schema from plan §6: the web-dashboard base
tables with the plan's `guild_settings` changes, `tracks_fts` with sync triggers, playlists,
the `link_*` caches, `encoder_calibration` and `video_sessions`. The schema version is
tracked with `PRAGMA user_version`, and each connection uses WAL, `foreign_keys=ON` and `busy_timeout=5000`.

`deploy/` holds the hardened `dcbot.service` (three `LoadCredential`s,
`MemoryDenyWriteExecute=no`, `@resources` not denied), an env example, an nftables
template and an idempotent `install.sh`.

Deviations from the plan §6 schema, made before anything ships: `tracks_global_sha` and
`link_overrides_global` are partial unique indexes for `guild_id IS NULL` rows, because SQLite
treats NULLs as distinct in `UNIQUE` and composite primary keys, so global tracks and global
overrides were never deduplicated. `tracks.uploaded_by` and `guild_settings.updated_by` use
`ON DELETE SET NULL`, so deleting a user (a data-removal request) is not blocked by attribution.

Size: about 900 non-test Rust lines plus the SQL schema and deploy files, above the usual
400-line guide. DC1's acceptance is one deployable process (bot online, `/ping`, `/healthz`
through the proxy), and the schema is the plan's v1 in a single migration, so a part on its own
would not run or be testable end to end. If review prefers, it splits cleanly into
(a) crate, config, database and migration; (b) Discord client with `/ping` and `/dashboard`;
(c) web server, `/healthz` and client IP; (d) `deploy/`.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Formatting | `cargo fmt --all -- --check` | pass | unit |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass | unit |
| Workspace tests | `cargo test --workspace --locked` | pass (all crates, 0 failed) | unit/fixture |
| Bot tests (35) | `cargo test -p vidcue-discord-bot --locked` | pass | unit/fixture |
| Config | allowlists, duplicates, missing/invalid required vars named (public URL must be a bare origin, ids must fit in i64), secret redaction in `Debug`/`Display` | pass | unit |
| Migrations | in-memory to latest, idempotent re-run, newer schema refused, WAL file DB reopen, four threads migrating one file at once (`BEGIN IMMEDIATE` + version re-read) | pass | unit |
| Schema | FTS5 insert/update/delete triggers + `integrity-check`; CHECK constraints reject bad values; FK cascade; one global row per sha256 and per global override (upsert in place); user delete sets attribution to NULL | pass | unit |
| Web | `/healthz` via `tower::ServiceExt::oneshot`; security headers on 200 and 404; X-Forwarded-For only from trusted peers, right-most untrusted hop | pass | unit |
| gen-key | 44-char base64 of 32 bytes, file mode 0600, written via a temporary file and hard link, refuses to overwrite (also an empty file), no temp file left | pass | unit |
| CLI smoke | `dcbot gen-key` (stdout and `--out`, 0600, refuses overwrite), `dcbot migrate` twice on a temp DB (WAL, `user_version` 1), `dcbot check-config` with dev credentials and with a missing required var; `dcbot serve` on an occupied port exits 1 with `bind …: Address already in use` | ok | local |
| Deploy files | `sh -n install.sh`; rendered nftables template checked with `nft -c -f` and loaded twice in a throwaway network namespace (one table, four rules: atomic replace); `systemd-analyze verify dcbot.service` (only complaint: `/usr/local/bin/dcbot` absent on the build host) | ok | local |

## Not verified and limits
- **Live checks still pending:** bot online in one guild and `/ping` answering; `/dashboard` link;
  `curl https://dcbot.example.org/healthz` through the reverse proxy returning 200; the uptime
  monitor added and up; `nft list ruleset` showing the 8080 restriction, checked from another LAN host.
- Container provisioning, the proxy host and the uptime monitor (plan §8 steps 1, 9, 10) are
  operator steps and were not done in this change.
- `voice` in `/healthz` reflects only the gateway connection; `golive` is always `down` until DC6.
- The CI runner's cmake/libopus check moves to DC2, because DC1 does not depend on songbird.
- Dependencies added to `Cargo.lock`: serenity 0.12.5 and poise 0.7.1 bring 33 new packages,
  including the rustls 0.22 / tokio-tungstenite 0.21 duplicates noted in the plan.

## For the plan and parity tables
- DC1: `apps/discord-bot` skeleton (config, credentials, SQLite schema v1, `/ping`, `/dashboard`,
  `/healthz`, deploy unit/installer/nftables) is fixture/unit verified; live bot, proxy and monitor checks are pending.
