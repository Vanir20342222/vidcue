# vidcue-discord-bot (`dcbot`)

A Discord bot for a few private servers, with a web dashboard served from the same
process. It plays YouTube, YouTube Music, radio and library audio in voice channels.
Plan, decisions and milestones: [docs/discord-bot/PLAN.md](../../docs/discord-bot/PLAN.md)
(track `DC0`–`DC9`).

**Status: DC3 YouTube playback (fixture/unit verified; live checks pending).** Configuration,
the SQLite schema, `/ping`, `/dashboard`, `GET /healthz`, DAVE voice through songbird 0.6.1
(join watchdog, `dcbot soak-voice`), YouTube / YouTube Music playback with a persistent guild
queue, the music commands and the now-playing controls work offline. Radio, uploads, link
import, video and the dashboard UI are later milestones.

## Build

```sh
cargo build --release --locked -p vidcue-discord-bot   # target/release/dcbot
```

Build for generic x86-64 (never `target-cpu=native`); the binary is copied to the container.
The build needs `cmake` and a C compiler: libopus is compiled from the crate's bundled source
and linked statically (a system libopus found by `pkg-config` is used instead when present).
At run time and in tests, `ffmpeg` with libopus must be installed (`DCBOT_FFMPEG`, default
`/usr/bin/ffmpeg`).

## Commands

| Command | Does |
| --- | --- |
| `dcbot serve` | Migrates the database, connects to Discord, serves the web port |
| `dcbot migrate [--db PATH]` | Creates or upgrades the database and exits (idempotent) |
| `dcbot register` | Registers slash commands in every allowlisted guild (REST only) |
| `dcbot check-config` | Validates the environment and lists which credentials exist, never their values |
| `dcbot gen-key [--out PATH]` | Prints a new 32-byte base64 `secret.key`, or writes it with mode 0600 (never overwrites) |
| `dcbot soak-voice --guild ID --channel ID --file NAME --out FILE [--cycles 50 --seconds 30 --gap 3]` | Live DAVE gate: repeats join → play → leave and appends one JSON line per cycle (connect time, watchdog retries, driver and membership events). Not for CI |

Slash commands (guild-only, allowlisted guilds only): `/ping`, `/dashboard`, `/join [channel]`,
`/leave`, and the music set from plan §3: `/play query [source] [position] [shuffle]`
(autocomplete: YouTube Music songs, recent history, `library:` files under
`<DCBOT_LIBRARY>/global`), `/search`, `/pause`, `/resume`, `/skip [to]`, `/voteskip`,
`/previous`, `/replay`, `/stop [leave]`, `/seek position`, `/volume`, `/loop`, `/shuffle`,
`/nowplaying`, `/queue [page]`, `/remove`, `/move`, `/clear [scope]`, `/autoplay`,
`/lyrics [query]`, `/history [page]` and `/grab`. Playback controls need the caller in the
bot's voice channel (or in voice when the bot is not connected); DJ-only commands follow the
guild's DJ role (no role set: everyone; alone with the bot: DJ). Stage channels are refused.

YouTube streams are resolved in-process by yt-dlp-rs, with `DCBOT_YTDLP` (`--js-runtimes
node`) as the fallback for extractor limitations; both use Node.js 22+ from `DCBOT_NODE`
(default `node` on PATH), detected and never installed. A rate limit never falls back.
Gateway intents: `GUILDS` and `GUILD_VOICE_STATES` (no privileged intents).

## Configuration

Plain settings come from `/etc/dcbot/dcbot.env`; see [deploy/dcbot.env.example](deploy/dcbot.env.example).
Required: `DCBOT_PUBLIC_URL`, `DCBOT_DISCORD_CLIENT_ID`, `DCBOT_GUILD_ALLOWLIST`.
`DCBOT_TRUSTED_PROXIES` lists the reverse proxies whose `X-Forwarded-For` is believed.
`DCBOT_VOICE_SETTLE_MS` (default 1500, at most 10000) is the wait after the voice driver
connects before audio starts: songbird 0.6.1 has no public DAVE-ready signal.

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
