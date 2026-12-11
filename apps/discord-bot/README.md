# vidcue-discord-bot (`dcbot`)

A Discord bot for a few private servers, with a web dashboard served from the same
process. It plays YouTube, YouTube Music, radio and library audio in voice channels.
Plan, decisions and milestones: [docs/discord-bot/PLAN.md](../../docs/discord-bot/PLAN.md)
(track `DC0`–`DC9`).

**Status: DC1 skeleton.** Configuration, the SQLite schema, `/ping`, `/dashboard` and
`GET /healthz` work. Voice, playback, the dashboard UI and link import are later milestones.

## Build

```sh
cargo build --release --locked -p vidcue-discord-bot   # target/release/dcbot
```

Build for generic x86-64 (never `target-cpu=native`); the binary is copied to the container.

## Commands

| Command | Does |
| --- | --- |
| `dcbot serve` | Migrates the database, connects to Discord, serves the web port |
| `dcbot migrate [--db PATH]` | Creates or upgrades the database and exits (idempotent) |
| `dcbot register` | Registers slash commands in every allowlisted guild (REST only) |
| `dcbot check-config` | Validates the environment and lists which credentials exist, never their values |
| `dcbot gen-key [--out PATH]` | Prints a new 32-byte base64 `secret.key`, or writes it with mode 0600 (never overwrites) |

Slash commands (guild-only, allowlisted guilds only): `/ping`, `/dashboard`.
Gateway intents: `GUILDS` and `GUILD_VOICE_STATES` (no privileged intents).

## Configuration

Plain settings come from `/etc/dcbot/dcbot.env`; see [deploy/dcbot.env.example](deploy/dcbot.env.example).
Required: `DCBOT_PUBLIC_URL`, `DCBOT_DISCORD_CLIENT_ID`, `DCBOT_GUILD_ALLOWLIST`.
`DCBOT_TRUSTED_PROXIES` lists the reverse proxies whose `X-Forwarded-For` is believed.

Secrets are systemd credentials (`LoadCredential=`, read from `$CREDENTIALS_DIRECTORY`). For
development, point `DCBOT_CREDENTIALS_DIR` at a directory holding the same file names, kept
outside the checkout, for example `$XDG_RUNTIME_DIR/dcbot-creds`. The app's `.gitignore` also
ignores these names and `.dev-credentials/`, but never commit a token or key to this public repo.

| Credential (file in `/etc/dcbot/`, root 0600) | Source |
| --- | --- |
| `discord-bot-token` | Developer Portal, Bot tab, Reset Token |
| `discord-oauth-client-secret` | Developer Portal, OAuth2 tab (dashboard login, DC8) |
| `secret.key` | `dcbot gen-key`; the installer creates it. Back it up apart from the database |

## Deploy

```sh
PROXY_IP=192.0.2.5 SSH_NETS=192.0.2.0/24 sh deploy/install.sh ./dcbot
```

`deploy/install.sh` is idempotent. It creates the `dcbot` user and the `dcbot-ipc` group,
`/var/lib/dcbot` and `/etc/dcbot`, installs the binary atomically, generates `secret.key`
once, migrates the database as `dcbot`, loads the nftables rule (only the proxy and
localhost reach the web port), installs the hardened [deploy/dcbot.service](deploy/dcbot.service)
and restarts it. It does not start the service until both Discord credentials exist.
Then put the proxy host in front of the web port and point an uptime monitor at
`https://dcbot.example.org/healthz`, which returns `{"ok":true,"voice":…,"golive":…}`.

## Terms of service note

The optional Go Live video sidecar (DC6) streams with a separate Discord *user* account.
Automating a user account breaks Discord's Terms of Service and can get that account banned.
It is opt-in, never used for music, and the bot runs without it.
