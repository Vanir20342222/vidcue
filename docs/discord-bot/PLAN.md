# Vidcue Discord bot ("dcbot"): plan (DC track)

Status: **plan only** (DC0). Nothing below is implemented yet. Each milestone records its evidence in a `docs/changes/` note.

Owner decisions (2026-12-11): an official bot account for commands and audio; an opt-in throwaway *user* account (selfbot sidecar) for Go Live video, accepted by the owner despite the Discord ToS/ban risk; default 1080p60, 4K (2160p30) on request with automatic step-down; YouTube, YouTube Music, radio, local library and uploads; Spotify/Apple Music/Deezer/Tidal/SoundCloud links matched to YouTube Music; a Discord-OAuth web dashboard; English; a few private servers.

**Sources.** Five research reports, plus read-only checks I ran on 2026-12-11 against `origin/main` @ 5fa1910 and public registries:
- Cargo.lock versions: `git show origin/main:Cargo.lock`.
- `@dank074/discord-video-stream`: npm `latest` is 7.0.0. Master b9a4df2 has full SHA `b9a4df2948265fcd532d4d4bd3000ef62e90ba9f`. Its `package.json` has **no `prepare` script**. `https://pkg.pr.new/@dank074/discord-video-stream@b9a4df2` returns **404**.
- Node 24 LTS latest: v24.24.0 (2026-12-07).
- yt-dlp latest: 2026.12.06.
- htmx: 2.0.11 is the latest 2.x line (`next` is 4.0.2). htmx-ext-sse: 2.2.4. askama: 0.16.1.
- PR title regex in `tools/ci/check_pr.py` accepts any scope `[A-Za-z0-9/,. _-]+`.


**Milestone track.** I use `DC0`–`DC9`. Example PR title: `feat(DC3): guild queue and YouTube playback`.

---

## 0. Conflicts between reports, and how I resolved them

| # | Conflict | Decision | Trusted report and why |
|---|---|---|---|
| C1 | Audio engine: songbird 0.6.1, or Lavalink 4.2.2, or music through the selfbot | **songbird =0.6.1 behind an `AudioBackend` trait.** It must pass a hard live gate at DC2. Lavalink 4.2.2 + lavalink-rs 0.15 is the pre-planned fallback. Music never goes through the alt. | **rust-discord:** it compiled a probe in the workspace. Both rust-discord and golive-selfbot reject the selfbot-for-music idea (ban risk, and it couples music to video). |
| C2 | Video library build | **Vendor a tarball built from full SHA b9a4df29…** plus our max-bitrate patch, committed under `golive/vendor/`. Fallback: npm `7.0.0`. | **golive-selfbot** for the choice of b9a4df2 (`startStreamSession`/`playStream2`). Its pkg.pr.new install path is wrong: I checked, the URL is 404. A git dependency would not build either, because there is no `prepare` script. |
| C3 | Who runs the video ffmpeg | **The Rust bot spawns the ffmpeg encoder.** It streams NUT to the sidecar over a Unix media socket. The sidecar only holds the Discord session and calls `playStream2(readable, {format:"nut"})`. | **Overrides golive-selfbot.** Downgrade, seek and progress parsing then live in Rust, where they can be tested deterministically. The process holding the alt token never parses untrusted media. One cgroup (dcbot) carries the CPU. |
| C4 | Stream resolver: Path A (vidcue-services worker) or Path B (yt-dlp-rs in-process) | **Path B:** `yt_dlp_rs::YoutubeDl` in `spawn_blocking`, with Semaphore(3) and a 30 s timeout. We reimplement `fallback_eligible`, external yt-dlp `parse`, and Node detection (about 150 lines, with tests). | **vidcue-backend.** vidcue-services pulls keyring/libdbus/openssl-src/rookie/zbus and its mpv player, none of which a server needs. `apps/server` and `vidcue-mobile` already avoid it. |
| C5 | Songbird input: `HttpRequest` or ffmpeg | **One `FfmpegSource` for every audio source** (YouTube, SoundCloud HLS, radio, local files, uploads). It outputs Ogg/Opus into songbird `ChildContainer`. Seek means restarting ffmpeg with `-ss`. | **Overrides rust-discord's `HttpRequest` suggestion.** It gives one restart-at-position path for seek, expiry, 403 and reconnect. ffmpeg handles YouTube range throttling, ICY, HLS and the loudness gain. CPU per guild is a few percent. |
| C6 | CT sizing: homelab-deploy says 12 cores with cpulimit 10; golive-selfbot says 4K needs most of 24 threads | **`--cores 20`, no cpulimit, `--cpuunits 50`, 4096 MB RAM, 2048 MB swap.** | **homelab-deploy** for RAM (the host is overcommitted). For CPU, a cpulimit would cap 4K even when the host is idle. A low cpuunits lets the game servers win when the host is contended, and auto-downgrade absorbs the slowdown. |
| C7 | 4K bitrate: homelab-deploy 15–25 Mbit/s, golive-selfbot 12–16 | **2160p30 at 14 M target / 18 M max**, with the op-12 `max_bitrate` patched to match. **1080p60 at 8 M / 10 M.** Raise only after a loss-free live test. | **golive-selfbot:** the 10 M library hard-code and the Nitro 4K reference of about 8 M are evidence; homelab-deploy's figure is only an estimate. |
| C8 | 4K source codec | **Prefer VP9 at ≤30 fps.** No AV1 at 2160p. AV1 only as a last resort at ≤1080p. | All three reports agree (no AVX2 for dav1d; YouTube serves 2160p only as VP9 or AV1). |
| C9 | Spotify approach | **Embed page first, with no credentials.** The official API is opt-in and off by default, with the policy warning shown. spotify-tokener is **not deployed** (300–500 MB of RAM we can't spare, and it breaks every few months). | **link-import.** It has dated evidence that client credentials can no longer read playlists, and that Spotify's policy forbids this use. rust-discord's "LavaSrc approach" is the same matching idea. |
| C10 | Link-import crate placement and rate limiter | **New crate `crates/vidcue-linkresolve`.** Its storage is a trait, so the crate has no rusqlite. Rate limiting is a hand-rolled per-host limiter (tokio, testable with `time::pause`) instead of `governor`. | **link-import** for the design. I add zero new dependencies (governor is not locked). |
| C11 | systemd hardening | **`MemoryDenyWriteExecute=no` on BOTH units.** Also drop `@resources` from the syscall deny list on both. | **Extends homelab-deploy.** dcbot spawns Node for yt-dlp-rs JS challenges, and V8's JIT needs W+X. x264 may call setpriority/affinity. |
| C12 | `/healthz` exposure | **Public, minimal response:** `{"ok":true,"voice":"ok|degraded","golive":"ready|down"}`. Details are on `/admin`. | **homelab-deploy:** Kuma reaches it through NPM, so an "NPM IP only" rule (web-dashboard) protects nothing extra. |
| C13 | SponsorBlock default categories | `["sponsor","selfpromo","interaction","music_offtopic"]`. | **Neither report as written.** web-dashboard's default includes `intro`/`outro`, which cut songs on music uploads. vidcue's `["sponsor"]` is too narrow for video. |
| C14 | Templates | askama 0.16.1. | **web-dashboard:** about 15 components is where hand-escaping breaks. |

---

## 1. Architecture

### Processes

```
                         Discord gateway / REST / voice (UDP+DAVE)        Discord (user gateway, WebRTC+DAVE)
                                     ▲                                                ▲
┌──────────────── LXC container "dcbot" (Debian 13, <bot-ip>) ─────────────────────────┼──────────┐
│                                                                                    │          │
│  dcbot.service  (User=dcbot, /usr/local/bin/dcbot serve)                           │          │
│  ┌──────────────────────────────────────────────────────────┐                      │          │
│  │ poise/serenity gateway ── interactions/components        │                      │          │
│  │ GuildPlayer actors (1/guild, mpsc) ── queue/votes/DJ     │                      │          │
│  │ songbird =0.6.1 driver ── Opus ── davey(DAVE) ── UDP ────┼──► bot voice conn    │          │
│  │   ▲ ChildContainer(Ogg/Opus)                             │                      │          │
│  │   └─ ffmpeg (audio, 1 per playing guild)                 │                      │          │
│  │ Resolver: vidcue-providers Browser + yt-dlp-rs (blocking)│── node (JS challenges)          │
│  │           └ fallback: /usr/local/bin/yt-dlp --js-runtimes node                  │          │
│  │ vidcue-linkresolve (Spotify/Apple/Deezer/Tidal/SC → YT)  │                      │          │
│  │ VideoController ── spawns `nice -n5 ffmpeg` (x264+opus → NUT stdout)            │          │
│  │        │ JSON-RPC (ctl)          │ raw NUT bytes (media)                         │          │
│  │ axum web :8080 (dashboard, SSE, uploads, OAuth)          │                      │          │
│  │ SQLite /var/lib/dcbot/dcbot.db (rusqlite, WAL)           │                      │          │
│  └────────┼──────────────────────────┼──────────────────────┘                      │          │
│           ▼ /run/dcbot-golive/ctl.sock   ▼ /run/dcbot-golive/media.sock (0660, group dcbot-ipc)│
│  dcbot-golive.service (User=dcbot-golive, node 24 /opt/dcbot-golive/src/main.ts)   │          │
│  ┌──────────────────────────────────────────────────────────┐                      │          │
│  │ @lng2004/discord.js-selfbot-v13 3.7.2 (impit TLS)        │── user gateway ──────┘          │
│  │ @dank074/discord-video-stream b9a4df2+patch              │                                 │
│  │   voice conn (DAVE) + startStreamSession (Go Live conn,  │── WebRTC/node-datachannel ──────┘
│  │   own DAVE group) + playStream2(NUT readable)            │
│  └──────────────────────────────────────────────────────────┘
│  NPM <proxy-ip> ──https://dcbot.example.org──► :8080 (nftables: only NPM + localhost)
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

### IPC protocol (bot ↔ sidecar), protocol version 1

**Control channel.** The sidecar listens on `ctl.sock`, newline-delimited JSON-RPC 2.0. The bot is the client and reconnects with backoff (0.5 s doubling to 10 s). Access control:
- The socket is mode 0660, group `dcbot-ipc` (both users are members).
- `RuntimeDirectory=dcbot-golive`, `RuntimeDirectoryMode=0750`.

**Requests, bot → sidecar.** Every request carries `session_id` (uuid) and is idempotent per `(session_id, method)`.
- `hello{protocol:1}` returns `{version, dvs_commit, account_id, ready}`.
- `ping{}` every 10 s. If 3 are missed, the bot treats the sidecar as down.
- `join{guild_id, channel_id}` returns `{ok}`. The alt joins self-muted and self-deafened (`selfDeaf:true` is fine for streaming).
- `stream_open{session_id}` calls `startStreamSession()`. That is STREAM_CREATE (op 18), then STREAM_SERVER_UPDATE, then a new Identify with its own DAVE group. Returns `{stream_key}`.
- `stream_play{session_id, media_token, width, height, fps, v_max_kbps, start_ms}`:
  - The sidecar waits up to 5 s for a `media.sock` connection whose first line is `{"token":"<media_token>"}\n`.
  - It then calls `playStream2(rest_of_socket, conn, {format:"nut"})` with `setVideoAttributes`/`max_bitrate = v_max_kbps*1000`.
  - Returns `{ok}`.
- `stream_stop{session_id}` aborts the current play but keeps the Go Live session. Use it between items, on seek and on downgrade.
- `pause{session_id}` and `resume{session_id}`. The sidecar sends `streamer.sendOpcode(22, {stream_key, paused:true|false})`. The bot does the ffmpeg kill and respawn itself.
- `stream_close{session_id}` calls `stopStream()`, which sends STREAM_DELETE.
- `leave{}`.
- `status{}` returns `{state:"idle|joining|in_voice|live|paused|error", guild_id, channel_id, position_ms, w, h, fps, viewers, dave_ready, pacer_lag_ms}`.

**Notifications, sidecar → bot.**
- `ready`, `voice_joined`
- `stream_started{codec,w,h,fps}`
- `position{ms}`: once per second, taken from the library's PTS controller. **This is the source of truth for resume, seek and downgrade.**
- `pacer{lag_ms, underruns}`: once per second.
- `viewer_joined` / `viewer_left{count}`
- `dave_ready`
- `ended{reason:"eof|stopped|error"}`
- `stream_deleted{reason}`
- `disconnected{close_code}`: 4017 means DAVE failure.
- `error{code,message}`

**Error codes:**

| Code | Meaning |
|---|---|
| -32001 | busy (another guild) |
| -32002 | not_in_voice |
| -32003 | dave_failed |
| -32004 | session_gone |
| -32005 | bad_state |
| -32006 | media_timeout |

**Ownership.** The bot owns the queue, DJ/vote rules, profile table, ffmpeg and downgrade logic. The sidecar owns the Discord user session and reconnects itself. After a sidecar restart the bot re-issues `join` + `stream_open` + `stream_play` at the last position. Viewers must click Watch again in that case only.

### Audio data flow

1. Slash command or button, or a web POST.
2. The `GuildPlayer` actor (mpsc) makes the queue decision.
3. Resolve the stream:
   - YouTube/YTM: yt-dlp-rs with selector `bestaudio[acodec^=opus]/bestaudio`.
   - Radio: `RadioBrowser::resolve_playlist`.
   - Local: the file path.
   - Other links: linkresolve to a YouTube id.
4. `ffmpeg -ss <pos> -i <url|file> -vn` produces Opus/Ogg. It uses `-c:a copy` when the source is Opus, there is no gain and volume is 100; otherwise `-c:a libopus -b:a 128k`.
5. songbird `ChildContainer`, then the mixer, then Opus, then davey DAVE encryption, then RTP/UDP.

**Volume** is `TrackHandle::set_volume` and needs no restart. **Seek, 403 and URL expiry** all mean a restart at the songbird-reported position.

### Video data flow

1. `/video play` and the video lock is acquired. **There is one alt, so there is one stream across all guilds.**
2. The guild's music pauses. It resumes afterwards if `resume_music_after_video=1`.
3. yt-dlp-rs resolves with the per-rung selector, giving separate video and audio URLs plus headers.
4. RPC `join`, then `stream_open`.
5. The bot spawns ffmpeg (x264 + libopus into NUT on stdout).
6. `tokio::io::copy` sends stdout to `media.sock`, counting bytes.
7. The sidecar runs `playStream2`: annex-B conversion, packetizers, DAVE, WebRTC.

A/V sync comes from the single muxed NUT plus the library's `syncStream`.

### DAVE handling

**Bot (songbird 0.6.1):**
- Identify sends `max_dave_protocol_version:1`.
- **Join protocol:**
  1. `join()`.
  2. Wait for `DriverConnect`. If 0.6.1 exposes a DAVE/MLS-ready signal, gate on it (to be confirmed in the DC2 spike). Otherwise wait a fixed 1500 ms settle.
  3. Enqueue.
- **Watchdog:**
  - If the driver reports no connect within 10 s, or `DriverDisconnect`, or 4017: leave, wait 1 s, rejoin. At most 3 tries, then post an error.
  - On every membership change in the bot's channel (someone joins), record the event. This is the DC2 measurement point for issue #310 mode 3.
- **Stage channels:** refused in v1 (koe #43 / semantics). Voice channels only.

**Sidecar:** the library does DAVE for both the parent voice connection and the separate Go Live connection (group `rtc_server_id-1`).
- `dave_ready` fires only once the first viewer joins; frames before that are irrelevant.
- `disconnected{4017}` makes the bot retry `join` + `stream_open` once, then report "Video unavailable (E2EE handshake failed)".

**Pinning:** `songbird = "=0.6.1"`, and the DVS commit is pinned. Watch songbird PR #319 (davey 0.2), and do not take it until it passes DC2 again.

---

## 2. Dependencies

### Rust: `apps/discord-bot/Cargo.toml` (package `vidcue-discord-bot`, bin `dcbot`, `version.workspace = true`)

| Crate | Spec | In origin/main Cargo.lock? |
|---|---|---|
| vidcue-core, vidcue-providers | path | yes (members) |
| vidcue-linkresolve | path (new crate) | new member |
| yt-dlp-rs | `git = "https://github.com/aagedal/yt-dlp-rs", rev = "f67d96bdf98c5b821d0c9bf6175d328a0fa8ceab"` (patched to `vendor/`) | yes |
| tokio / tokio-util | workspace (1.54.0 / 0.7.20) | yes |
| reqwest | `{ workspace = true, features = ["rustls-tls"] }` 0.12.28 | yes |
| serde, serde_json, toml, uuid, url, anyhow | workspace | yes |
| **serenity** | `=0.12.5`, `default-features=false`, features `builder,cache,client,gateway,model,http,utils,collector,voice,rustls_backend` | **no** (adds rustls 0.22.4 and tokio-tungstenite 0.21 duplicates) |
| **poise** | `=0.7.1` | **no** |
| **songbird** | `=0.6.1`, `default-features=false`, features `driver,gateway,serenity,rustls,tws` (no `builtin-queue`) | **no** (pulls davey 0.1.5 → openmls 0.8.3, opus2 0.4.0, libopus_sys 0.3.3 bundled via cmake, tokio-websockets 0.11.4) |
| symphonia | `0.5.5`, `default-features=false`, features `ogg,wav,pcm` | yes (0.5.5) |
| axum | `0.8` (0.8.9), features `multipart` | axum yes; **multer new** |
| tower-http | `0.6` (0.6.11), features `trace,limit,set-header` | yes |
| **askama** | `0.16.1` | **no** |
| rusqlite | `0.31`, features `bundled` (FTS5 enabled) | yes (0.31.0 / libsqlite3-sys 0.28.0) |
| clap | 4 (4.6.7), `derive,env` | yes |
| tracing / tracing-subscriber | 0.1.44 / 0.3.23 `env-filter` | yes |
| sha2 0.10.9, hmac 0.12.1, rand 0.8.8, data-encoding 2.11.1, subtle 2.6.1, aes-gcm 0.10 | — | yes |
| futures-util 0.3.34, bytes 1.12.1, thiserror 2.0.21, time 0.3.55, async-trait 0.1.92 | — | yes |
| image 0.25.10 | `default-features=false`, `jpeg,png,webp` | yes |
| dev: tower 0.5 `util`, http-body-util 0.1, tempfile 3 | — | yes |

**`crates/vidcue-linkresolve`** uses vidcue-core, vidcue-providers, reqwest (rustls), serde/serde_json, tokio, url, thiserror 2, async-trait, unicode-normalization 0.1.26, strsim 0.11.1, regex 1.13.1, data-encoding and time. **All are already locked.**

**Not used:** vidcue-services, governor, sqlx, lavalink-rs (DC2 fallback only), jsonwebtoken/p256 (MusicKit only if ever needed).

**Advisories:** the repo has no cargo-deny or audit, so CI is unaffected. Record RUSTSEC-2026-0387/0330/0331 (openmls/libcrux via davey) in the change note as known.

### Node: `apps/discord-bot/golive/package.json` (private, `"type":"module"`, plain `.ts` run by Node 24 type stripping, no build step)

| Package | Version | Notes |
|---|---|---|
| node | **24.24.0** (official tarball, SHASUMS256-verified) | Debian's node is 20.19, too old. node-av needs ≥22.18. |
| @dank074/discord-video-stream | `file:vendor/dank074-discord-video-stream-7.0.0-b9a4df2.tgz` | Built by `golive/tools/build-dvs.sh`: clone, check out the full SHA, `git apply patches/max-bitrate.patch`, `npm ci && npm run build && npm pack`, then `vendor/SHA256SUMS`. |
| @lng2004/discord.js-selfbot-v13 | `3.7.2` (exact) | Peer dependency. Uses impit TLS impersonation. |
| node-av | 6.2.0 (lock + `overrides`) | Native prebuilt |
| @lng2004/node-datachannel | 0.33.2-20260921 (lock + `overrides`) | Native prebuilt |
| @snazzah/davey | ^0.1.12, exact in the lockfile | — |
| sharp | ^0.35.5 (transitive), exact in the lockfile | The prebuilt needs SSE4.2, which Ivy Bridge has. |

**The patch** (`golive/patches/max-bitrate.patch`) changes two things:
- Op 12 `max_bitrate: 10_000_000` comes from a `maxBitrateKbps` option instead.
- The pacer's initial rate becomes the same value.

**Fallback:** npm `7.0.0`. It restarts the Go Live session on every item and seek; mark it degraded.

### System packages (the bot container, Debian 13)

| Source | Packages / binaries |
|---|---|
| apt | `ffmpeg` (7:7.1.6-0+deb13u1; libx264-164, libopus0, libdav1d7, vp9 decode, ffprobe), `ca-certificates`, `sqlite3` (backup `.backup`), `nftables`, `unattended-upgrades`, `curl`, `xz-utils` |
| `/usr/local/bin/yt-dlp` | Standalone `yt-dlp_linux` **2026.12.06**, verified with SHA2-256SUMS, always called with `--js-runtimes node` (to be verified at DC3; Deno 2.9.7 only if that fails) |
| Build host (devbox, Debian 13) | `build-essential cmake pkg-config` (libopus is built bundled and statically) |

---

## 3. Commands and components

### Registration and permissions

- **Registration:** `register_in_guild` for each allowlisted guild at startup.
- **Global check:**
  - The guild must be allowlisted.
  - The `text_channel_id` restriction applies; elsewhere the bot answers with an ephemeral refusal.
  - The user must be in the bot's voice channel for anything that controls playback, except `/join` and dashboard links.
- **Role check functions:** `is_dj` and `is_manager`, with the definitions in §6.

### Music commands

| Command | Options | Who |
|---|---|---|
| `/play` | `query` (str, autocomplete: YTM songs + library + recent), `source` (auto/youtube/ytmusic/soundcloud/library/radio), `position` (end/next/now), `shuffle` (bool, for playlists) | member (`max_user_queue`, default 50); `now` is DJ-only |
| `/search` | `query`, `source` | member. Ephemeral select menu with up to 25 results and "Add" / "Play next" buttons |
| `/pause`, `/resume` | — | DJ |
| `/skip` | `to` (int, optional) | DJ or requester skips at once; otherwise it counts as a vote |
| `/voteskip` | — | member in channel |
| `/previous`, `/replay` | — | DJ |
| `/stop` | `leave` (bool) | DJ |
| `/seek` | `position` (str: `1:23`, `83`, `+30`, `-10`) | DJ. Refused for live sources. |
| `/volume` | `level` (0–200) | DJ |
| `/loop` | `mode` (off/track/queue) | DJ |
| `/shuffle` | — | DJ |
| `/nowplaying` | — | member. Reposts the controls message. |
| `/queue` | `page` | member. Ephemeral, with page buttons. |
| `/remove` | `index` | DJ, or the requester for their own entry |
| `/move` | `from`, `to` | DJ |
| `/clear` | `scope` (upcoming/mine/all) | `mine`: member; otherwise DJ |
| `/autoplay` | `enabled` | DJ. YT Music radio continuation. |
| `/lyrics` | `query` (optional) | member. Uses `music_lyrics`, then LRCLIB; synced lines when available. |
| `/history` | `page` | member |
| `/join` | `channel` (optional) | member |
| `/leave` | — | DJ |
| `/grab` | — | member. DMs the current track link. |

### Radio commands

| Command | Options |
|---|---|
| `/radio ytm` | `seed` (str, optional; default: current track). Starts an `RDAMVM<id>` radio. |
| `/radio station` | `query` (autocomplete from Radio Browser and cliamp) |
| `/radio country` | `code` (ISO-3166, autocomplete) |
| `/radio tag` | `tag` |
| `/radio cliamp` | — |
| `/radio stop` | — |

### Library commands

| Command | Options | Who |
|---|---|---|
| `/library search` | `query` (FTS5) | member |
| `/library play` | `query` (autocomplete), `position` | member |
| `/library upload` | `file` (attachment, ≤ Discord's limit; same ingest pipeline as the web) | per `upload_policy` |
| `/library delete` | `track` (autocomplete) | uploader or manager |

### Playlist commands (saved per guild)

| Command | Options |
|---|---|
| `/playlist create` | `name` |
| `/playlist add` | `name`, `query` \| `current` \| `queue` (bool) |
| `/playlist remove` | `name`, `index` |
| `/playlist play` | `name`, `shuffle`, `position` |
| `/playlist list` | — |
| `/playlist show` | `name` |
| `/playlist delete` | `name` |
| `/playlist import` | `url` (Spotify/Apple/Deezer/Tidal/SoundCloud/YouTube playlist), `name` |

Who can do what: create, add and import are open to members per `web_queue_policy`; deleting someone else's playlist is DJ-only.

### Video commands

| Command | Options |
|---|---|
| `/video play` | `query` (URL or YouTube search), `quality` (720p30/720p60/1080p30/1080p60/1440p30/4k; default from guild settings, normally 1080p60), `position` (end/now) |
| `/video pause`, `/video resume`, `/video skip`, `/video stop` | — |
| `/video seek` | `position` |
| `/video quality` | `quality` (restarts at the current position) |
| `/video queue` | — |
| `/video status` | — (profile, encoder speed, viewers) |

DJ-only by default; the guild setting `video_policy` can open it to members.

### Settings, info and admin commands

- **`/settings`** (manager): subcommands `view`, `dj-role role|none`, `vote-skip ratio min`, `text-channel channel|none`, `video-quality`, `video-autodowngrade`, `autoplay`, `sponsorblock enabled categories`, `stay-24-7 channel|off`, `idle-leave seconds`, `normalize`, `upload-policy`, `queue-policy`.
- **`/dashboard`**: an ephemeral link to `https://dcbot.example.org/g/<gid>`.
- **`/admin`** (bot owner): `sidecar` (status, restart-stream), `bench` (runs the encoder calibration), `allow guild`, `versions` (yt-dlp/ffmpeg/node/dvs commit).

### Components

All long-lived components use a global `InteractionCreate` router. The custom_id format is `v1:<area>:<guild>:<gen>:<action>`. A stale `gen` gives an ephemeral "outdated" reply and a refreshed message.

- **Music now-playing message:** one embed that is edited in place. Edits are throttled to one per 5 s plus state changes.
  - Row 1 buttons: Previous, Pause/Resume, Skip (or Vote 2/3 for non-DJs), Stop, Loop (cycles off/track/queue).
  - Row 2 buttons: Shuffle, Queue (ephemeral), Lyrics (ephemeral), Autoplay toggle, Play as video (sends the current YouTube track to Go Live; DJ only).
- **Video now-playing message:**
  - Row 1 buttons: Pause/Resume, −10 s, +30 s, Skip, Stop.
  - Row 2: a quality string-select (720p30 … 4k) plus a status line in the embed (`1080p60 · speed 1.02x · 3 viewers`, with "downgraded from 4k" when it applies).
- **`/search` and `/playlist import` previews:** string-select plus Add all / Play next. For imports the embed shows "38/40 matched" and a low-confidence count.
- **Modal:** "Seek to…" (from the Seek button, input `mm:ss`).

---

## 4. Video pipeline

### Per-rung format selectors (yt-dlp-rs `playback_format`)

| Rung | Selector |
|---|---|
| 2160p30 | `bestvideo[height<=?2160][fps<=?30][vcodec^=vp09]+bestaudio[acodec^=opus]/bestvideo[height<=?2160][vcodec^=vp09]+bestaudio[acodec^=opus]/bestvideo[height<=?1440][vcodec^=vp09]+bestaudio/bestvideo[height<=?1080][vcodec^=avc1]+bestaudio/best` |
| 1440p30 | `bestvideo[height<=?1440][fps<=?30][vcodec^=vp09]+bestaudio[acodec^=opus]/bestvideo[height<=?1440][vcodec^=vp09]+bestaudio/bestvideo[height<=?1080][vcodec^=avc1]+bestaudio/best` |
| 1080p60 / 1080p30 | `bestvideo[height<=?1080][fps<=?F][vcodec^=avc1]+bestaudio[acodec^=opus]/bestvideo[height<=?1080][fps<=?F][vcodec^=vp09]+bestaudio/bestvideo[height<=?1080]+bestaudio/best[height<=?1080]` |
| 720p60 / 720p30 | Same as 1080p with `720`. |

Notes:
- A custom selector drops the visionos pin, so Node is required for these extractions (vidcue-backend). This is acceptable because Node 24 is installed.
- The output fps is `min(rung_fps, source_fps)`. A 24/30 fps source is never duplicated up to 60.
- Each rung re-resolves at its own height, so swscale rarely has to downscale 4K.
- The H.264 passthrough of YouTube avc1 is **not used**: YouTube's avc1 has B-frames, and the library requires `maxBFrames:0`. Video is always re-encoded.
- Non-YouTube URLs go through yt-dlp-rs generic, then external yt-dlp, with `best[height<=?H]`.
- Live sources use a single muxed HLS input.

### ffmpeg, 1080p60 (default rung "1080p60/veryfast")

```
nice -n 5 ffmpeg -hide_banner -nostdin -loglevel warning -progress pipe:2 -stats_period 1 \
  -threads 4 -reconnect 1 -reconnect_streamed 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 \
  -user_agent "<extractor UA>" -headers "Referer: <..>\r\nOrigin: <..>\r\n" -ss <pos_s> -i "<video_url>" \
  -reconnect 1 -reconnect_streamed 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 \
  -user_agent "<extractor UA>" -headers "..." -ss <pos_s> -i "<audio_url>" \
  -map 0:v:0 -map 1:a:0 -sn -dn -max_muxing_queue_size 1024 \
  -vf "scale=w=-2:h='min(1080,ih)':flags=bicubic,fps=<F>,format=yuv420p" \
  -c:v libx264 -preset veryfast -profile:v high -level:v 4.2 -bf 0 -g <F> -keyint_min <F> \
  -threads 12 -x264-params "scenecut=0:rc-lookahead=10:repeat-headers=1:nal-hrd=none" \
  -b:v 8000k -maxrate 10000k -bufsize 10000k \
  -af "aresample=async=1000:first_pts=0" -c:a libopus -b:a 160k -ar 48000 -ac 2 -frame_duration 20 -application audio \
  -f nut pipe:1
```

### ffmpeg, 2160p30 (rung "2160p30/superfast")

Same structure, with these changes:
- Video input: `-threads 6`.
- `-vf "scale=w=-2:h='min(2160,ih)':flags=bicubic,fps=30,format=yuv420p"`.
- `-preset superfast -level:v 5.1 -g 30 -keyint_min 30 -threads 18 -x264-params "scenecut=0:rc-lookahead=5:repeat-headers=1:nal-hrd=none"`.
- `-b:v 14000k -maxrate 18000k -bufsize 18000k`.
- Sidecar `v_max_kbps=18000`.

### Live sources (YouTube live, HLS radio-video)

- No `-ss`.
- A single input with `-live_start_index -3`, mapped `0:v:0 0:a:0`.
- Add `-tune zerolatency`, which gives sliced threads and no lookahead.

### Notes

- **No `-re`.** The library paces by PTS, and socket backpressure throttles ffmpeg.
- **`-threads` is always explicit**, because ffmpeg inside an LXC sees all 24 host CPUs.
- The URL and headers come only from the extractor. The full argv is never logged; the URL query is redacted.

### Bitrate and rung table (initial; DC6/DC7 calibration overwrites the preset per rung)

| Rung | Preset | Target / max | Pixel rate |
|---|---|---|---|
| 2160p30-sf | superfast | 14 / 18 M | 249 Mpx/s |
| 2160p30-uf | ultrafast | 16 / 20 M | 249 Mpx/s |
| 1440p30 | veryfast | 10 / 12 M | 111 Mpx/s |
| 1080p60-vf | veryfast | 8 / 10 M | 124 Mpx/s |
| 1080p60-sf | superfast | 9 / 11 M | 124 Mpx/s |
| 1080p30 | veryfast | 6 / 7.5 M | 62 Mpx/s |
| 720p60 | veryfast | 5 / 6 M | 55 Mpx/s |
| 720p30 | veryfast | 4 / 5 M | 28 Mpx/s |

**Downgrade ladders.** Each step strictly reduces CPU load. Note that 1440p30 sits *below* 1080p60 in load, so it never follows 1080p60.
- 4k: 2160p30-sf → 2160p30-uf → 1440p30 → 1080p30 → 720p30
- 1440p30 → 1080p30 → 720p30
- 1080p60: 1080p60-vf → 1080p60-sf → 1080p30 → 720p30
- 1080p30 → 720p30
- 720p60 → 720p30

**Upload:** 20 Mbit/s at the 4K peak is well inside the measured 155 Mbit/s upload. Discord's SFU fans out to viewers, so viewer count does not multiply upload.

### Calibration and auto-downgrade (Rust `video::controller`, pure and unit-tested)

**Calibration (`dcbot bench-encoder`):**
- Runs each rung's full decode+encode chain for 60 s to `-f null` against cached reference sources (a 4K VP9 and a 1080p60 avc1 YouTube video, fetched by the resolver at run time and never committed).
- Stores `encoder_calibration(rung, fps_achieved, cpu_pct, host_load, measured_at)`.
- **Start rule:** begin at the highest rung ≤ the requested one whose calibrated fps ≥ 1.10 × target. If that is below the request, say so: "4K not sustainable here → 1440p30".

**Runtime trigger.** Inputs per 1 s sample: ffmpeg `speed`, `fps`, `out_time_us`, and the sidecar `pacer.lag_ms`/`underruns`.
- **Warm-up:** ignore samples until 8 s have passed *and* `out_time ≥ 5 s`.
- **Trigger** on any of:
  - EWMA(α=0.3) of speed < 0.97 for 10 consecutive samples;
  - speed < 0.85 for 4 consecutive samples;
  - ≥3 sidecar underruns within 10 s.
- **Action:**
  1. Step to the next rung.
  2. If the rung's height changed, re-resolve formats. Also re-resolve if URL TTL < 60 s.
  3. Kill ffmpeg (SIGTERM, then SIGKILL after 2 s) and send `stream_stop`.
  4. Spawn the new ffmpeg at the sidecar's last `position_ms`, then `stream_play`.
  5. Emit the `downgraded` toast and SSE event.
- **Limits:**
  - 30 s cooldown after a downgrade.
  - At most 4 steps per item.
  - At the bottom rung with speed < 0.95: stop the video with an error.
- **No automatic upgrade within an item.** The guild's ceiling is the downgraded rung for 20 minutes, until `/video quality` or `/video stop`. The next item starts at `min(requested, ceiling)`.

### A/V sync

- One ffmpeg process and one NUT mux with a shared timebase.
- `aresample=async=1000:first_pts=0` absorbs audio gaps.
- Both inputs take the same input-side `-ss`; accurate seek is on by default when re-encoding.
- The library's `syncStream` pairs audio and video.
- Acceptance is a clap/sync test video with offset within ±80 ms (DC6).

### Seek, pause and stop

- **Seek:** kill ffmpeg, `stream_stop`, respawn at the target, `stream_play`, on the **same Go Live session** (#243), so viewers stay attached. The expected gap is 1–3 s. Live sources refuse seek.
- **Pause:** record `position_ms`, kill ffmpeg, RPC `pause` (op 22 paused:true).
- **Resume:** RPC `resume`, respawn at the saved position.
- **SponsorBlock on video:** the controller watches `position` events and issues an internal seek past each segment.
- **Stop:** `stream_close` + `leave`. Music resumes if it was paused for the video.

---

## 5. Link-import layer (`crates/vidcue-linkresolve`)

I adopt link-import's design in full, with these changes.

**API**

```rust
pub enum Source { Youtube, Spotify, Apple, Deezer, Tidal, SoundCloud, Bandcamp, Direct }
pub struct TrackMeta { source, source_id, title, artists: Vec<String>, album: Option<String>,
                       duration_ms: Option<u64>, isrc: Option<String>, artwork: Option<String>, url: String }
pub struct Collection { kind: Track|Album|Playlist|ArtistTop, title, tracks: Vec<TrackMeta>, truncated: bool, total: Option<u32> }
pub enum Matched { Youtube { video_id, score: f32, low_confidence: bool }, Direct(PlayableRef), Unresolved(reason) }
#[async_trait] pub trait LinkCache { get/put collection, isrc_map, query_map, overrides, tokens }
pub struct Resolver { browser: vidcue_providers::Browser, http: reqwest::Client, cache: Arc<dyn LinkCache>, cfg: SourcesConfig }
impl Resolver { pub async fn import(&self, url:&Url) -> Result<Collection, LinkError>;
                pub async fn match_track(&self, guild: Option<u64>, t:&TrackMeta) -> Matched; }
```

**Error handling.** `LinkError` has `NotFound | Unavailable | RateLimited{retry_after} | Unauthorized | Unsupported`. Each source is an ordered chain of fetchers: it advances on Unavailable, RateLimited or Unauthorized, and stops on NotFound.

**Fetcher chains**
- **YouTube/YTM:** `Browser::fetch(Collection/Details/Related)`, link classification copied from `apps/desktop/src/links.rs`, and `watch::collect_playable` for full playlists.
- **Spotify:**
  1. Embed page `__NEXT_DATA__`: tracks, albums, playlists (≤100) and artist (top 10).
  2. Official API: only if `SPOTIFY_*` is configured **and** `spotify_official_enabled=true`, set by the owner after seeing the policy note in `/admin`.
  3. Otherwise accept the truncation and show a "first 100 of N" notice.
  4. oEmbed for the title only.
  5. ISRC backfill from Deezer `search?q=artist:"…" track:"…"`, keeping only results within 3 s.
- **Apple Music:** scrape the web-player token from `music.apple.com` `/assets/index~*.js`, then amp-api with `Origin: https://music.apple.com`. Re-scrape on 401/403 or when within 7 days of `exp`. Fallback: iTunes Lookup (songs and albums).
- **Deezer:** public API. Follow `link.deezer.com` redirects manually: the providers client has redirects disabled, so linkresolve builds its own client with a limited redirect policy. Check the body for `error.code==4`.
- **Tidal:** v2 client credentials if `TIDAL_*` is set; otherwise `Unsupported` with a clear message.
- **SoundCloud, Bandcamp, Mixcloud and others:** external yt-dlp first for metadata (`--flat-playlist -J`) and for playback, because the vendored extractors' currency after SoundCloud's HLS-AAC change is unverified. Reject `*preview*` formats. DRM gives a clear error.
- **Amazon Music:** `Unsupported` in v1.
- **Odesli, MusicBrainz, spotify-tokener:** not used in v1.

**Matching to YouTube (lazy)**
- Collections load their metadata at once.
- Each queue entry stores `TrackMeta` and is matched when it is within the next 2 positions or is the current track.
- Steps 0–4 are exactly as in link-import:
  0. Override table.
  1. `isrc_map`.
  2. `"<ISRC>"` YouTube search: top 3, accept within `max(5 s, 3%)`, hard cap 10 s, token overlap ≥ 0.5.
  3. YTM `MusicSearch{songs}` scoring: title 0.45, artist 0.30, duration 0.25, +0.05 for Topic/song, −0.35 for a one-sided rendition word. ≥0.80 accept; 0.65–0.80 accept and flag `low_confidence`.
  4. Plain YouTube search, or mark Unresolved and skip with a message.
- Normalisation uses unicode-normalization (NFKC) and strsim (Jaro-Winkler).
- **Eviction:** a failed playback or an unavailable video evicts the `isrc_map`/`query_map` entry.

**Limiter.** `HostLimiter` is a token bucket plus a Semaphore plus a circuit breaker per host. It honours Retry-After and gives up when Retry-After exceeds 30 s.

| Host | Limit |
|---|---|
| Deezer | 40/5 s |
| Spotify embed | 1/s |
| Spotify official | 2/s, serial; `QUOTA_EXCEEDED` disables the source until Retry-After |
| Apple | 2/s |
| Tidal | 2/s |
| YT search | 2/s, concurrency 2 |
| yt-dlp processes | 1 at a time |

Breaker state is shown on the dashboard's `/admin` "sources" card.

**Cache TTLs** (tables in the bot DB, §6):

| Item | TTL |
|---|---|
| Tracks, albums | 30 d |
| Playlists | 1 h |
| Artist top tracks | 24 h |
| `isrc_map` | 90 d |
| `query_map` | 30 d |
| Tokens | until `exp` |
| Overrides | none |

**Tests**
- Sanitised synthetic fixtures under `crates/vidcue-linkresolve/tests/fixtures/`: embed HTML with fake ids, amp-api JSON, Deezer JSON, Tidal JSON:API, and yt-dlp JSON.
- Loopback HTTP server: the copied `test_http` helper, which asserts there is no Cookie header.
- Scorer table tests with 40 hand-built cases (remaster, feat., Topic, live/remix traps, duration edges).
- Limiter tests use `tokio::time::pause`.
- Live tests are `#[ignore = "live network"]`.

---

## 6. Web dashboard

**Stack.** axum 0.8 is served from the same process and shares `Arc<BotState>`. It uses:
- askama templates in `templates/`;
- vendored htmx 2.0.11 and htmx-ext-sse 2.2.4, plus one `app.js` ES module of about 150 lines, with SHA-256 checksums in THIRD_PARTY_NOTICES.md;
- `include_bytes!` assets at `/static/{hash}/{name}`, immutable;
- the strict CSP, htmx config (`allowEval:false`, `selfRequestsOnly:true`, never `hx-on`), and security headers from web-dashboard §0;
- artwork proxied through `/img/{hash}` so `img-src 'self'` holds and the server computes the wash colour.

**Auth.** Discord OAuth2 Authorization Code with PKCE S256:
- scopes `identify guilds`; redirect `https://dcbot.example.org/auth/callback`;
- state bound to the `__Host-dcb_oauth` cookie (Lax, 10 min, single use); `iss` checked;
- form-encoded token exchange with client_secret_basic, then `/users/@me` and `/users/@me/guilds`, then **immediate revoke**.

Sessions and request protection:
- **Sessions:** sha256-hashed token in `__Host-dcb_session` (Secure, HttpOnly, Lax); 14 d idle / 30 d absolute; rotated at login.
- **CSRF:** a per-session token, sent as the `X-CSRF-Token` header or a form field, compared with `subtle`; plus `same_origin()` on Origin/Sec-Fetch-Site. Logic is copied from `apps/server/src/admin_web.rs`.
- **Live permissions:** checked from the gateway cache, or REST member lookup cached 60 s. Non-members get 404.
  - **Manager** = owner, `ADMINISTRATOR`, or `MANAGE_GUILD`.
  - **DJ** = manager, or has `dj_role_id`, or no DJ role is set, or alone with the bot in its voice channel.
  - **Bot owner** = config ids.
- **Rate limits** (in memory):
  - 30 player actions / 10 s
  - 10 searches / 10 s
  - 20 uploads / h
  - 10 `/login` / min / IP
- `X-Forwarded-For` is trusted only from <proxy-ip>.

**Routes:** exactly web-dashboard §5, plus:
- `GET /healthz`: public, minimal (C12).
- `GET /img/{hash}`.
- `GET /g/{gid}/playlists`, `POST /g/{gid}/playlists`, `POST /g/{gid}/playlists/{id}/{add|remove|play|delete}`, `POST /g/{gid}/playlists/import`.
- `POST /g/{gid}/match/{entry}/override` (fix a wrong match; DJ).
- `GET /admin/sources` (breaker state and versions).

**Live updates:** SSE `GET /g/{gid}/events`:
- events `player|queue|video|votes|toast|library`;
- KeepAlive 15 s; `X-Accel-Buffering: no`;
- a broadcast channel (capacity 64) per guild; a lagging client gets a fresh snapshot;
- built with `futures_util::stream::unfold` (no tokio-stream needed).

**Uploads** follow web-dashboard §3 exactly:
- 95 MB per file; stream to temp with SHA-256; magic-byte allowlist;
- ffprobe under `prlimit --as=1G --cpu=20 nice -n 10`, with format and codec allowlists, 1 s – 3 h;
- content-addressed store `/var/lib/dcbot/library/objects/ab/cd/<sha>.<ext>`;
- background job: tags, cover re-encoded through `image`, wash colour, EBU R128 `loudness_lufs`;
- quotas: 10 GB per guild, 100 GB total, 5 GB free disk.

The ingest service is shared with `/library upload` in Discord.

**Global library** (owner music folder):
- Bind-mount it read-only into the CT as `mp1` → `/srv/music`, if the owner has one on the host site. Otherwise use only owner uploads.
- Scan nightly and via `/admin/library/rescan`.

**Schema.** Migrations are `apps/discord-bot/migrations/NNNN_*.sql`, applied with `PRAGMA user_version`; WAL, `foreign_keys=ON`, `busy_timeout=5000`; one writer actor plus a read pool. I adopt web-dashboard §4's schema verbatim: users, sessions, oauth_pending, guilds, user_guilds, guild_settings, tracks + tracks_fts + triggers, queue_entries, player_state, history, audit_log. Changes:
- `guild_settings`: add `video_policy TEXT NOT NULL DEFAULT 'dj' CHECK (video_policy IN ('member','dj'))`, `resume_music_after_video INTEGER NOT NULL DEFAULT 1`, `max_user_queue INTEGER NOT NULL DEFAULT 50`. The sponsorblock default becomes `["sponsor","selfpromo","interaction","music_offtopic"]`.
- `queue_entries.source_ref` JSON may hold a serialised `TrackMeta` and a nullable `matched_video_id`.

New tables:

```sql
CREATE TABLE playlists (id INTEGER PRIMARY KEY, guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
  name TEXT NOT NULL, created_by INTEGER, source_url TEXT, created_at INTEGER NOT NULL, UNIQUE (guild_id, name));
CREATE TABLE playlist_items (id INTEGER PRIMARY KEY, playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  pos REAL NOT NULL, kind TEXT NOT NULL, source_ref TEXT NOT NULL, title TEXT NOT NULL, artist TEXT, duration_ms INTEGER);
CREATE INDEX playlist_items_order ON playlist_items(playlist_id, pos);
CREATE TABLE link_collection_cache (url TEXT PRIMARY KEY, json TEXT NOT NULL, expires_at INTEGER NOT NULL);
CREATE TABLE link_isrc_map (isrc TEXT PRIMARY KEY, video_id TEXT NOT NULL, score REAL NOT NULL, checked_at INTEGER NOT NULL);
CREATE TABLE link_query_map (key TEXT PRIMARY KEY, video_id TEXT NOT NULL, score REAL NOT NULL, checked_at INTEGER NOT NULL);
CREATE TABLE link_overrides (guild_id INTEGER, source TEXT NOT NULL, source_id TEXT NOT NULL, video_id TEXT NOT NULL,
  set_by INTEGER, set_at INTEGER NOT NULL, PRIMARY KEY (guild_id, source, source_id));  -- guild_id NULL = global
CREATE TABLE link_tokens (name TEXT PRIMARY KEY, sealed BLOB NOT NULL, expires_at INTEGER);  -- AES-GCM with secret.key
CREATE TABLE encoder_calibration (rung TEXT PRIMARY KEY, fps REAL NOT NULL, speed REAL NOT NULL, cpu_pct REAL,
  host_load REAL, source_codec TEXT, measured_at INTEGER NOT NULL);
CREATE TABLE video_sessions (id TEXT PRIMARY KEY, guild_id INTEGER NOT NULL, started_at INTEGER NOT NULL, ended_at INTEGER,
  requested TEXT NOT NULL, final_rung TEXT, downgrades INTEGER NOT NULL DEFAULT 0, min_speed REAL, end_reason TEXT);
```

**UI.** As web-dashboard §7: floating sidebar, capsule player, colour wash, low text, artwork-led. The owner reviews 2–3 HTML mockups before DC8 builds the full UI (per memory).

---

## 7. Repository layout, tests and CI

### Layout

```
Cargo.toml                         # add members "apps/discord-bot", "crates/vidcue-linkresolve" (allowed; no version line change)
crates/vidcue-linkresolve/
  src/{lib.rs,types.rs,error.rs,limiter.rs,normalize.rs,matcher.rs,youtube.rs,spotify.rs,apple.rs,deezer.rs,tidal.rs,ytdlp.rs}
  tests/{fixtures/**,import.rs,matcher.rs,live.rs(#[ignore])}
apps/discord-bot/
  Cargo.toml  build.rs(none)  migrations/0001_init.sql …  templates/*.html  static/{htmx-2.0.11.min.js,htmx-ext-sse-2.2.4.js,app.js,app.css,THIRD_PARTY_NOTICES.md}
  src/main.rs            # clap: serve | migrate | gen-key | bench-encoder | soak-voice | video-soak | resolve-debug | register
  src/config.rs  src/state.rs
  src/db/{mod.rs,migrate.rs,settings.rs,queue.rs,library.rs,playlists.rs,sessions.rs,linkcache.rs,calibration.rs}
  src/discord/{mod.rs,perms.rs,components.rs,nowplaying.rs,autocomplete.rs,commands/{music,radio,library,playlist,video,settings,admin}.rs}
  src/player/{mod.rs(GuildPlayer actor),queue.rs,votes.rs,backend.rs(AudioBackend trait + songbird impl),source.rs(FfmpegSource),
              resolve.rs(yt-dlp-rs + external yt-dlp + fallback_eligible + node detect),watchdog.rs,autoplay.rs,sponsor.rs,timeparse.rs}
  src/video/{mod.rs,profile.rs(rungs/ladders),formats.rs(selectors),ffmpeg.rs(argv builder),progress.rs(-progress parser),
             controller.rs(downgrade FSM),ipc.rs(JSON-RPC client),media.rs(media.sock copier),lock.rs}
  src/library/{ingest.rs,probe.rs,scan.rs,art.rs}
  src/web/{mod.rs,auth.rs,csrf.rs,perms.rs,sse.rs,assets.rs,img.rs,routes/{home,search,queue,player,video,library,playlists,settings,admin}.rs}
  tests/{ipc_fake_sidecar.rs,web_auth.rs,web_routes.rs,ingest.rs,live_voice.rs(#[ignore]),live_video.rs(#[ignore])}
  golive/  package.json package-lock.json  src/{main.ts,rpc.ts,media.ts,session.ts,opcodes.ts}  test/{rpc.test.ts,session.test.ts}
           vendor/{dank074-discord-video-stream-7.0.0-b9a4df2.tgz,SHA256SUMS}  patches/max-bitrate.patch  tools/build-dvs.sh
  deploy/{install.sh,install-golive.sh,dcbot.service,dcbot-golive.service,dcbot-backup,dcbot-backup.service,dcbot-backup.timer,
          nftables.conf,dcbot.env.example,versions.env}
docs/discord-bot/PLAN.md           # new track doc (DC0)
docs/changes/<date>-<slug>.md      # one per feat/fix PR
```

### Tests (offline and deterministic)

- **Pure logic:**
  - queue: move, remove, loop, shuffle, persistence round-trip
  - votes and DJ resolution
  - `timeparse`
  - format selectors per rung
  - ffmpeg argv golden tests for every rung, live and seek
  - `-progress` parser
  - downgrade FSM driven by synthetic sample sequences: warm-up, sustained slow, fast fail, cooldown, bottom-rung stop, ladder never increasing load
  - `fallback_eligible` table, mirrored from vidcue-services tests
  - permission bitfield math
- **IPC:** `tests/ipc_fake_sidecar.rs` runs a fake sidecar on a temp Unix socket. It covers hello, join, stream_open, stream_play with the media token handshake, disconnect and reconnect, re-issue after restart, and error codes.
- **Resolver:** a loopback HTTP fixture (the copied `test_http`, asserting no Cookie) and a fake `yt-dlp` script written to a tempdir that prints sanitised JSON.
- **DB:** in-memory migrations to latest, FTS triggers, CHECK constraints.
- **Web:** `tower::ServiceExt::oneshot` against the router with a fake Discord OAuth/REST server on loopback (configurable base URL):
  - state mismatch, PKCE, CSRF missing or wrong, wrong Origin, 404 for non-member guilds, role matrix, `next` sanitising, upload size cap and magic-byte rejection.
- **Ingest:** ffprobe tests generate 1 s fixtures with `ffmpeg -f lavfi`. CI's test job already installs ffmpeg.
- **Synthetic values only:**
  - Guild/user ids such as `100000000000000001`.
  - Tokens are `test-token`. Never use strings shaped like real Discord tokens, which would trip gitleaks.
  - Hosts: `media.test`, `*.invalid`.
- **Live tests:** `#[ignore = "live Discord"]` / `#[ignore = "live network"]`, driven by `dcbot soak-voice` and `dcbot video-soak`. They are never run in CI.
- **Sidecar:** `node --test` with an injected fake Streamer. Run locally and by `install-golive.sh` before a restart.

### CI implications

- **No workflow edit is required.** The new members fall under the Rust gate:
  - fmt, `clippy --workspace --all-targets --locked -D warnings`
  - `cargo test --workspace --locked`
  - release-build (whole workspace)
- `Cargo.lock` is committed with every dependency change.
- libopus is built bundled with cmake, which ubuntu-24.04 runner images ship. **Verify this in the DC1 PR's CI.** If cmake were missing, the fix is a `ci-change`-labelled edit to `tools/ci-install-media.sh` (adding `cmake`), and only the owner can approve that.
- **Flag for the owner, optional:** the sidecar's `node --test` does not run in CI. Adding a small `golive` job needs the `ci-change` label. Recommended but not blocking.
- **PR hygiene:**
  - Title `type(DCn): …`, at most 72 characters.
  - The template's sections and change note.
  - About 400 non-test lines per PR, so each milestone becomes 2–5 PRs.
  - Never edit `version =` lines, workflows, or shared plan/parity/validation docs.
- **Branches:** start from latest `origin/main`, never from `feat/m9-desktop-ui-grading`.

---

## 8. Deployment on the host site (the bot container)

1. **Create the CT** (on the Proxmox node):
   ```
   pct create 114 local:vztmpl/debian-13-standard_13.6-1_amd64.tar.zst --hostname dcbot \
     --description "Discord music/video bot + dashboard dcbot.example.org" \
     --unprivileged 1 --features nesting=1 --onboot 1 --ostype debian --timezone Europe/Berlin \
     --cores 20 --cpuunits 50 --memory 4096 --swap 2048 --rootfs <zfs-storage>:24 \
     --mp0 <zfs-storage>:60,mp=/var/lib/dcbot/library,backup=0 \
     --net0 name=eth0,bridge=vmbr0,ip=<bot-ip>/24,gw=<gateway> --nameserver <gateway> \
     --ssh-public-keys /etc/the Proxmox node/priv/authorized_keys && pct start 114
   ```
   Optional `--mp1 <owner music path>,mp=/srv/music,ro=1,backup=0`. Do not use a cpulimit (C6).
2. **Base setup:**
   - `apt full-upgrade`, then install `ffmpeg sqlite3 nftables unattended-upgrades curl xz-utils ca-certificates`.
   - `/etc/gai.conf`: `precedence ::ffff:0:0/96 100`.
   - Create users and group:
     ```
     useradd -r -s /usr/sbin/nologin dcbot
     useradd -r -s /usr/sbin/nologin dcbot-golive
     groupadd dcbot-ipc
     usermod -aG dcbot-ipc dcbot
     usermod -aG dcbot-ipc dcbot-golive
     ```
   - Directories: `/var/lib/dcbot` (dcbot, 0700), `/var/lib/dcbot/library`, `/var/lib/dcbot/tmp`, `/var/lib/dcbot-golive` (dcbot-golive, 0700; the selfbot cache), `/etc/dcbot` (root, 0750).
3. **Pinned runtimes** from `deploy/versions.env`, all checksum-verified:
   - Node 24.24.0 to `/opt/node-v24.24.0`, symlinked as `/usr/local/bin/node`.
   - `yt-dlp_linux` 2026.12.06 to `/usr/local/bin/yt-dlp` (0755).
4. **Build on devbox and push:**
   - `cargo build --release --locked -p vidcue-discord-bot`. Default x86-64; never `target-cpu=native`.
   - `pct push 114 target/release/dcbot /usr/local/bin/dcbot.new`, then `install.sh` swaps it atomically.
   - Sidecar: rsync `apps/discord-bot/golive/` to `/opt/dcbot-golive`, then `npm ci --omit=dev` and `node --test` in the CT. node-av, node-datachannel and sharp prebuilts are x86-64-v2, which this CPU supports.
5. **Secrets and config:**
   - Secrets go in `/etc/dcbot/` (root, 0600) and are passed with `LoadCredential=`:
     - `discord-bot-token`, `discord-oauth-client-secret`, `secret.key` (from `dcbot gen-key`) → dcbot.service
     - `golive-user-token` → dcbot-golive.service only
     - optional `tidal-client-secret`, `spotify-client-secret`
   - `/etc/dcbot/dcbot.env` (root:dcbot 0640):
     ```
     DCBOT_PUBLIC_URL=https://dcbot.example.org
     DCBOT_BIND=0.0.0.0:8080
     DCBOT_TRUSTED_PROXIES=<proxy-ip>
     DCBOT_DISCORD_CLIENT_ID=…
     DCBOT_GUILD_ALLOWLIST=…
     DCBOT_OWNER_IDS=…
     DCBOT_DB=/var/lib/dcbot/dcbot.db
     DCBOT_LIBRARY=/var/lib/dcbot/library
     DCBOT_GOLIVE_CTL=/run/dcbot-golive/ctl.sock
     DCBOT_GOLIVE_MEDIA=/run/dcbot-golive/media.sock
     DCBOT_NODE=/usr/local/bin/node
     DCBOT_YTDLP=/usr/local/bin/yt-dlp
     DCBOT_FFMPEG=/usr/bin/ffmpeg
     DCBOT_ENCODER_THREADS_1080=12
     DCBOT_ENCODER_THREADS_2160=18
     RUST_LOG=info
     ```
6. **Units:**
   - **`dcbot.service`:**
     - `User=dcbot`, `EnvironmentFile`, `LoadCredential`s, `ExecStart=/usr/local/bin/dcbot serve`, `Restart=on-failure`.
     - Resources: `MemoryMax=3G`, `TasksMax=512`, `LimitNOFILE=8192`, `UMask=0077`.
     - Sandboxing: `ProtectSystem=strict`, `ReadWritePaths=/var/lib/dcbot`, `PrivateTmp`, `PrivateDevices`, `NoNewPrivileges`, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`, `SystemCallFilter=@system-service ~@privileged`, **`MemoryDenyWriteExecute=no`**, `SupplementaryGroups=dcbot-ipc`.
   - **`dcbot-golive.service`:**
     - `User=dcbot-golive`, `SupplementaryGroups=dcbot-ipc`, `RuntimeDirectory=dcbot-golive`, `RuntimeDirectoryMode=0750`.
     - `ExecStart=/usr/local/bin/node --disable-proto=throw /opt/dcbot-golive/src/main.ts`.
     - `LoadCredential=golive-user-token:/etc/dcbot/golive-user-token`, `MemoryMax=1G`, the same hardening with `MemoryDenyWriteExecute=no`, `ReadWritePaths=/var/lib/dcbot-golive`.
     - The sidecar chgrps its sockets to dcbot-ipc and sets mode 0660.
7. **Firewall:** nftables table `inet dcbot`:
   - tcp/8080 accepted only from 127.0.0.1 and <proxy-ip>;
   - ssh only from <lan>/24 and <vpn>/24;
   - everything outbound allowed. Voice and WebRTC are outbound UDP, so no port forwards are needed.
8. **Run order:**
   1. `systemctl enable --now dcbot-golive dcbot`
   2. `dcbot migrate`
   3. `dcbot register` (guild commands)
   4. `dcbot bench-encoder --all` while the game servers run normally, which stores calibration.
9. **Subdomain:** `add a reverse-proxy host for dcbot.example.org → <bot-ip>:8080` (wildcard cert, WebSockets, no body limit, 1 h timeouts). Check whether Cloudflare proxies the record; if it is orange-cloud, uploads stay ≤95 MB.
10. **Kuma:**
    ```
    kuma add http "Discord bot (dcbot.example.org)" https://dcbot.example.org/healthz --group Apps
    kuma page-sync
    ```
    The job is done only when the monitor shows up. Optionally add a keyword monitor on `"golive":"ready"` if the tool supports it.
11. **Backups:**
    - `dcbot-backup.timer` at 03:30 with a random delay: `sqlite3 .backup`, gzip, keep 7 days in `/var/backups/dcbot`.
    - Optional PVE job `dcbot-ct114` at 03:55, keep-last=3. `mp0` is excluded, so uploads are not in vzdump: say so in the docs.
12. **Operator docs:** host-specific details (container id, addresses, proxy host, monitor names, secret locations) live in the operator's private infrastructure notes, not in this public repo.
13. **Benchmarks:** run the DC7 benchmarks only when no host maintenance (kernel reboot) is pending, so results reflect the steady state.

---

## 9. Credentials and milestones

### Credentials the user must supply

1. **Discord application + bot token** (required):
   1. discord.com/developers → New Application "dcbot".
   2. Bot tab: Reset Token and copy it to `discord-bot-token`. Leave Public Bot off. No privileged intents are needed (GUILDS and GUILD_VOICE_STATES only).
   3. Installation: guild install, scopes `bot applications.commands`, permissions integer **3263488** (View Channel, Send Messages, Embed Links, Attach Files, Read Message History, Connect, Speak).
   4. Invite the bot to each private server.
2. **OAuth2 client secret** (required), same application:
   1. OAuth2 tab: copy the Client ID into the env file and the Client Secret to `discord-oauth-client-secret`.
   2. Add redirect `https://dcbot.example.org/auth/callback`.
3. **Guild IDs and the owner's Discord user ID** (required). Enable Developer Mode, then right-click → Copy ID.
4. **Alt user account token** (required for video). You accept the ToS risk.
   1. Create a fresh Discord account with its own email. Verify email and phone, and enable 2FA. Age it as long as practical before first use.
   2. Join each server with it. Give it a role with Connect and Video in the target voice channels.
   3. **Log in once through a browser routed via the CT's IP** (`ssh -D 1080 root@<bot-ip>`, then a browser using SOCKS5 localhost:1080, in a private window) so login and streaming come from the same IP.
   4. Open DevTools → Network, take the `authorization` header from any `/api/v9` request, and store it in `golive-user-token`. Close the window **without logging out**, since logout invalidates the token.
   5. Never use the alt for chat, never sign in to the dashboard with it, and never log into it on the main account's devices.
5. **`secret.key`:** generated on the CT with `dcbot gen-key`. Nothing for the user to do.
6. **Optional: Tidal app.** developer.tidal.com → Dashboard → Create App, giving `TIDAL_CLIENT_ID` and `tidal-client-secret`.
7. **Optional and not recommended: Spotify Personal-tier app.** Needs Premium, and the use conflicts with Spotify's Developer Policy.
   1. developer.spotify.com → Create app, with redirect `https://dcbot.example.org/oauth/spotify/callback` and Web API ticked.
   2. Add the owner under User Management.
   3. Run the one-time PKCE login in `/admin` with scopes `playlist-read-private playlist-read-collaborative`.
   4. The refresh token is stored AES-GCM-sealed.
8. **Not needed:** Deezer arl, Odesli key, MusicBrainz key, YouTube API key. YouTube cookies are optional for age-restricted videos only: a burner Google account's cookies file on the CT, never committed.

### Milestones (each closes with a `docs/changes/<date>-dc<n>-<slug>.md` evidence note)

| ID | Scope | Acceptance checks |
|---|---|---|
| **DC0** | `docs/discord-bot/PLAN.md`, which is this design (docs-only PR) | PR hygiene passes; owner approves. |
| **DC1** | Workspace member skeleton: config, clap, migrations, poise guild registration, `/ping`, `/healthz`, the bot container provisioning, units, nftables, NPM, Kuma | fmt/clippy/test green in CI, and cmake/libopus builds on the runner. Bot online in one guild and `/ping` answers. `curl https://dcbot.example.org/healthz` returns 200. Kuma is up. `nft list ruleset` shows the 8080 restriction (verified from another LAN host). |
| **DC2** | **DAVE audio gate:** `AudioBackend` + songbird, `FfmpegSource` (local Ogg), join watchdog, `dcbot soak-voice` | Live in the private guild: 50 scripted join → play 30 s → leave cycles plus 10 cycles where a second human joins mid-track. A human listener logs audibility. **Pass: 0 silent cycles after the watchdog, and ≤2 cycles that needed a rejoin.** **Fail: switch to Lavalink 4.2.2 + lavalink-rs 0.15 behind the same trait (DC2b) before any further audio work.** |
| **DC3** | YouTube/YTM playback: resolver (yt-dlp-rs + external yt-dlp fallback), guild queue persistence, all music commands, now-playing buttons, DJ/vote rules, autoplay (Related/RDAMVM), SponsorBlock, lyrics | Offline tests green. Live: a 25-track session mixing YouTube and YTM with seek ±, loop modes, a vote-skip with 3 members, a DJ-role denial, autoplay continuing 5 tracks, and SponsorBlock skipping a known segment. Restart the bot mid-track: the queue and position resume. A forced 403 (expired URL) re-resolves and continues within 3 s. `yt-dlp --js-runtimes node` fallback proven on one forced native failure. |
| **DC4** | Radio (Radio Browser, cliamp, `.pls`/`.m3u`, HLS), local library scan, Discord attachment upload, ingest pipeline | Ingest fixture tests (lavfi-generated). Live: 3 stations of different codecs (MP3, AAC, HLS) play for 10 min each. Upload of FLAC, MP3, M4A and a disguised `.exe` renamed `.mp3`: three are accepted and the fake is rejected with a reason. Loudness gain applied. |
| **DC5** | `crates/vidcue-linkresolve` + `/play` and `/playlist import` integration | Fixture and scorer tests green. Ignored live run over a fixed manifest: 100-track Deezer playlist, 100-track Apple playlist, Spotify album, playlist (100-cap notice) and track, plus a Tidal track if credentials exist. **Pass: ≥90% matched, and ≤2% wrong in a 50-track manual spot check.** The low-confidence flag shows on the dashboard. A source breaker trips and reports in `/admin/sources`. |
| **DC6** | Sidecar (vendored DVS b9a4df2 + patch), IPC, VideoController, 1080p60 rung ladder, `dcbot bench-encoder`, `dcbot video-soak` | IPC fake-sidecar tests and `node --test` green. Bench records 1080p60 fps and CPU% with the game servers running. **Live 1080p60** (real voice channel, two viewers, desktop plus one mobile or web): 10 min with Stream Info / debug overlay showing 1920×1080 at ≥58 fps for ≥95% of samples. ffmpeg speed median ≥1.00 and p5 ≥0.98, no downgrade events. Packet loss <1%. Clap-test A/V offset within ±80 ms. Seek and pause/resume complete in ≤3 s without viewers re-clicking Watch. Next queue item starts on the same session. Upload measured from `tx_bytes` (≤11 Mbit/s). Saved as `video-soak` JSON plus overlay screenshots. |
| **DC7** | 4K rungs, downgrade FSM live, patched `max_bitrate`, calibration-based start | Bench records 2160p30 superfast/ultrafast fps (VP9 4K source decode included). **Live 2160p30:** 10 min, with an overlay showing 3840×2160 at ≥29 fps if bench fps ≥33. Otherwise a documented start at the calibrated rung with the user-facing notice. Speed median/p5 and loss recorded. **Downgrade test:** `stress-ng --cpu 12` during 4K makes the controller step down within 15 s, with no viewer re-click and ≤3 s freeze. A 20-min ceiling is observed. All numbers go in the change note. |
| **DC8** | Web dashboard (OAuth, picker, home + SSE, search/resolve, queue, player, video panel, library + upload, playlists, settings, audit, admin), after the owner approves mockups | Web tests green (role matrix, CSRF/Origin, OAuth state/PKCE, 404 for non-members, upload caps). Live: log in as manager and as plain member. A DJ-only action is refused for the member. A setting saved on the web takes effect on the next slash command. SSE updates within 1 s of a slash-command skip. A 90 MB upload succeeds through NPM. Mobile-width check. |
| **DC9** | Hardening, backups, operator docs, 7-day soak | Backup timer ran and a restore was tested to a temp DB. Operator infrastructure notes updated. A 7-day soak with daily use: no crash loops (`systemctl show -p NRestarts`), memory below MemoryMax, no unexplained 4017s. yt-dlp update runbook rehearsed. |

---

## 10. Top risks and mitigations

1. **Alt account ban (ToS).**
   - **Mitigations:**
     - impit TLS fingerprint fork (fixes #224); aged, phone-verified account;
     - login IP equals the streaming IP; zero chat activity;
     - one stream at a time; only the necessary guilds;
     - no OAuth or dashboard use with the alt; never linked to the main account's devices.
   - **Containment:** a ban only disables video, and music keeps working on the official bot. To recover, replace the token in `/etc/dcbot/golive-user-token` and restart the sidecar. Document that the owner's main account owns the bot application and must never log into the alt.
2. **DAVE breakage.**
   - **Bot:** songbird #310 silent sends. Mitigated by the DC2 gate, the join settle and readiness wait, the 3-try rejoin watchdog, and the pre-planned Lavalink 4.2.2 fallback (official libdave). songbird is pinned at `=0.6.1`; PR #319 is adopted only after DC2 passes again.
   - **Sidecar:** the DVS commit is pinned with v7.0.0 as fallback. 4017 rates are counted in `video_sessions` and `/admin`. Watch Discord-RE releases and #215.
   - **Discord protocol bumps** (`max_dave_protocol_version`) mean upgrading in lockstep; the `dcbot versions` output makes the drift visible.
3. **YouTube extraction breakage.**
   - **Mitigations:**
     - yt-dlp-rs native first, external yt-dlp 2026.12.06 fallback for eligible errors;
     - Node 24 for challenges, detected and never auto-installed;
     - 429 never triggers fallback; the bot backs off and tells the user;
     - URLs are cached in memory only, with TTL `min(expire−30 s, 300 s)`, and re-resolved on restart, 403 or seek;
     - a yt-dlp update is a one-command explicit deploy (`versions.env` bump + `install.sh`);
     - optional burner cookies for age-restricted videos;
     - SoundCloud and others go through yt-dlp, which is updated quickly.
4. **CPU limits (Ivy Bridge, no AVX2, shared with game servers).**
   - **Mitigations:**
     - 20 cores with cpuunits 50, so the games win under contention;
     - calibration-based start rung and the auto-downgrade FSM;
     - VP9 ≤30 fps sources for 4K, never AV1 at 4K;
     - fps capped at the source fps;
     - per-rung re-resolve so no 4K→lower downscale;
     - `nice -n 5` for the encoder so music and the songbird mixer keep priority;
     - one global video stream;
     - 4K is documented as best-effort, and DC7 records the real numbers.
5. **Upload bandwidth.**
   - 155 Mbit/s measured once and shared with the host site. Video peaks at 20 Mbit/s and music at about 0.15 Mbit/s per guild. SFU fan-out means viewers don't multiply it.
   - **Mitigations:**
     - bitrate caps per rung;
     - the sidecar `pacer` underrun signal also triggers downgrade;
     - `tx_bytes` sampling in `video-soak` and `/admin`;
     - raise above 18 M only after a loss-free test.
6. **Secondary risks:**
   - **Spotify policy/API churn:** embed-only by default, the official path opt-in, and a truncation notice.
   - **Apple token scrape breakage:** auto re-scrape, with iTunes Lookup as fallback.
   - **Deezer silent rate limits:** body checked for `error.code==4`.
   - **RAM on the overcommitted host:** 4 GB CT, `MemoryMax` 3 G + 1 G, no tokener, no ClamAV.
   - **Firefox web viewers with OpenH264:** a per-guild `video_h264_profile` (high/main) setting if a black screen is reported.
   - **openmls/libcrux RUSTSEC advisories:** unfixable until davey moves to openmls 0.10; tracked in the change note.
