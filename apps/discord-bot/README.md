# vidcue-discord-bot (`dcbot`)

A Discord bot for a few private servers, with a web dashboard served from the same
process. It plays YouTube, YouTube Music and library audio in voice channels.

**Status (DC8).** The web dashboard uses the same guild player and queue as the
Discord slash commands. Open it with `/dashboard` or visit the configured public URL.
Sign in with Discord to view your allowlisted servers. The dashboard offers live
playback and queue controls, search, library browsing, audio uploads for DJs and
guild settings for managers. Video playback is outside the current scope.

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
With `DCBOT_YTDLP_FIRST=1`, external yt-dlp (with a PO token provider plugin) goes first and
yt-dlp-rs is the fallback; `DCBOT_YOUTUBE_COOKIES` passes account cookies to it. Extractions
are spaced at least 1.5 s apart, because bursts get a server IP flagged.

When a video cannot be played here (sign-in wall, age gate, region, removed) or its stream
keeps being refused, the bot plays another upload of the same song: search by ISRC, then
YT Music and YouTube by artist and title, then a full-length SoundCloud upload. Failed videos
are avoided for 12 hours and working matches are cached in the database.

`dcbot check-songs <links…> [--limit 250] [--pace 3]` imports links like `/play` and runs
every song through that same path, including ffmpeg producing audio; it exits non-zero when
any song fails.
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

## Dashboard sign-in

Add `<DCBOT_PUBLIC_URL>/auth/callback` to the application's OAuth2 redirects in the
Discord Developer Portal and install the OAuth client secret listed above. The
dashboard requests the `identify` scope and checks guild membership and roles
through the bot. It uses secure cookies and requires HTTPS.
