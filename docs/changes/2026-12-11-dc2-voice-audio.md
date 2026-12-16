# Discord bot DAVE voice: songbird, FfmpegSource, join watchdog, soak (DC2)

- **Date:** 2026-12-11
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC2
- **Platforms:** `apps/discord-bot` (server, Linux)
- **Status:** fixture/unit verified; **live DAVE gate pending**
- **Depends on:** the DC1 skeleton (commit fa9c32b; this branch is stacked on it) and the DC0 plan.

## What it does
The official bot account can now join a voice channel and play audio with Discord's
end-to-end encryption (DAVE), through songbird `=0.6.1` (davey 0.1.5) wired into the
serenity/poise client. Slash commands: `/join [channel]`, `/leave`, `/stop`, `/pause`,
`/resume`, `/volume level` (0–200) and the DC2-only `/play-file query`, which autocompletes
audio files under `<DCBOT_LIBRARY>/global`. Playback controls need the caller in the bot's
voice channel, or in some voice channel when the bot is not connected. Stage channels are
refused. `/healthz` reports `"voice":"degraded"` while the gateway is down or any guild's
voice watchdog is recovering or has given up (a count only; no guild id is exposed).

Structure (plan §1, §7):
- `player/backend.rs`: the `AudioBackend` trait (`join` returning once the driver is
  connected, `leave`, `play(SourceSpec, volume)`, `control` pause/resume/stop/volume,
  `connected_channel` (the gateway's view of the bot's channel, never a mixer round trip),
  plus driver and track events tagged with a session or track id), and `SongbirdBackend`. A
  Lavalink backend (DC2b) can implement the same five methods. songbird is built with its own
  connect retries cut to one 250 ms retry and 4 s driver / 5 s gateway timeouts, so a failed
  connect reaches the watchdog with its real cause (4017, I/O) inside the 10 s timeout instead
  of being reported as a timeout. Leaving stops the track before removing the Call, so a
  failed gateway leave never keeps an ffmpeg child alive.
- `player/source.rs`: `FfmpegSource`. One ffmpeg per playing guild, `-ss` input seek,
  `-map 0:a:0 -vn -sn -dn`, Ogg/Opus to stdout; `-c:a copy` when the input is Opus and no gain
  applies, otherwise `libopus 128k 48 kHz stereo`. Request headers and the user agent go to
  ffmpeg but never into logs (header values with CR/LF are dropped); logged URLs keep only
  scheme, host and path, and ffmpeg's stderr is logged with the input URL redacted. Wrapped as
  a songbird `ChildContainer` (killed when the track is dropped).
- `player/watchdog.rs`: the plan's join watchdog as a pure state machine: connect timeout
  10 s; a failed or timed-out join, a 4017, or an unrequested runtime `DriverDisconnect` means
  leave, wait 1 s, rejoin, at most 3 joins per episode, then an error. More than 3 runtime
  drops within 60 s also give up, so a connection that drops after every rejoin does not loop
  forever. Giving up forgets the channel. After a connect it waits the settle delay before
  audio starts. `/healthz` stays degraded for the whole recovery, first rejoin included. Every member joining or leaving the bot's channel is
  recorded with the phase it happened in (issue #310 mode 3 measurement point).
- `player/mod.rs`: the `GuildPlayer` actor: one tokio task per guild with an mpsc command
  channel (Join, Leave, PlayFile, Stop, Pause, Resume, Volume, Status, diagnostics), plus an
  unbounded channel for gateway voice states (never dropped, read before queued commands) and
  a `watch` status snapshot that permission checks read without queueing behind a join.
  Commands defer before they wait on the player. Stale driver events from an earlier session
  are ignored. After a runtime drop it rejoins and restarts the file at the position the actor
  tracked (start offset + time played − time paused; songbird parks the mixer of a dropped
  connection and would never answer a position request). A moderator disconnecting the bot
  returns it to idle; the gateway echo of the watchdog's own leave is told apart by the live
  connection state and ignored. A 4014/4022 close waits up to 2 s for the gateway: removed →
  idle, still in voice → rejoin. A moderator move is followed.
  `/join channel:` needs the caller's own View Channel + Connect in that channel.
- `library/mod.rs`: `/play-file` name resolution (relative only, no `..`, canonical path must
  stay inside the canonical root, so symlinks out of the library are refused) and autocomplete
  (audio extensions, hidden entries and symlinks skipped, ≤100-character names, 25 choices).
- `dcbot soak-voice`: the live gate driver (procedure below).

**DAVE readiness (spike result).** I read songbird 0.6.1's source: DAVE state lives in
`driver/tasks/ws.rs` and the mixer (`dave_session.is_ready()` gates `encrypt_opus`), but no
public event, callback or getter exposes it; the public core events are only
`DriverConnect`/`DriverReconnect`/`DriverDisconnect`/`ClientDisconnect`/`SpeakingStateUpdate`.
So the watchdog uses the fallback: a configurable settle after connect,
`DCBOT_VOICE_SETTLE_MS` (default 1500, at most 10000). Close code 4017 is surfaced as
`DisconnectReason::WsClosed(Some(CloseCode::DaveProtocolRequired))` with the `tws` feature and
maps to the watchdog's `dave_required` cause.

**Dependencies.** `songbird = "=0.6.1"` (`default-features = false`, features `driver`,
`gateway`, `serenity`, `rustls`, `tws`; no `builtin-queue`, no `receive`), serenity gains the
`voice` feature, `symphonia 0.5.5` (`ogg`, `wav`, `pcm`: songbird turns symphonia's defaults
off, and without `ogg` it cannot demux ffmpeg's output; a test proves it), `async-trait 0.1`,
and tokio `test-util` for tests. Cargo.lock gains 140 packages and changes no existing
version: davey 0.1.5, openmls 0.8.3, openmls_rust_crypto 0.5.1, opus2 0.4.0, libopus_sys
0.3.3, tokio-websockets 0.11.4, cmake 0.1.58 and their trees. libopus is built from the
crate's vendored source with cmake and linked statically (`dcbot` has no libopus.so
dependency). On a host where `pkg-config` finds a system libopus, libopus_sys links that
instead.

**Known advisories (no fix available).** davey 0.1.5 → openmls 0.8.3 / openmls_rust_crypto
0.5.1 pull in crypto-bigint 0.5.5 via p256 0.13.2 (RUSTSEC-2026-0387, compiled in) and
libcrux-kem 0.0.7 (RUSTSEC-2026-0330 and RUSTSEC-2026-0331; in Cargo.lock through
hpke-rs-rust-crypto but not activated in this feature set, so `cargo audit` reports it
although it is not compiled). They cannot be fixed until openmls 0.10 ships and davey and
songbird move to it (songbird PR #319, davey 0.2, is not adopted until it passes DC2 again).
The repository has no cargo-audit or cargo-deny gate, so CI is unaffected. Neither
`cargo audit` nor `cargo deny` was run here (not installed; nothing was installed).

Size: about 2,200 non-test lines, comments included (actor ~560, watchdog ~350, backend ~340,
soak ~300, commands ~270, source ~250, library ~130), above the 400-line guide. If review
prefers, it splits into (a) dependencies and `FfmpegSource`; (b) watchdog and `AudioBackend`
with songbird; (c) actor, commands and library resolution; (d) `soak-voice` and `/healthz`.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Formatting | `cargo fmt --all -- --check` | pass | unit |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass | unit |
| Bot tests (93) | `cargo test -p vidcue-discord-bot --locked` | pass | unit/fixture |
| ffmpeg argv | golden tests: local file re-encode, Opus file copy with `-ss 83.250`, URL with reconnect flags, user agent, headers, gain and seek; Opus URL without gain copies; CR/LF header injection dropped | pass | unit |
| Log redaction | `describe()` never shows the query, credentials, fragment, header values or user agent | pass | unit |
| ffmpeg integration | `ffmpeg -f lavfi sine` 1 s fixtures: WAV → Ogg/Opus (`OggS`, `OpusHead`, stereo, 48 kHz) and an Opus file copied with a 0.5 s seek | pass | fixture |
| songbird parses the stream | `FfmpegSource` output through `Input::make_playable_async` with songbird's own probe: Opus track at 48 kHz. The test fails when symphonia's `ogg` feature is removed (checked) | pass | fixture |
| Watchdog FSM | happy path with settle; zero settle; timeout → 4017 → success (2 rejoins); third failure gives up; runtime drop gets a fresh 3-join budget and stays degraded through its first rejoin; 4 drops within 60 s give up, spread-out drops do not; removal → idle, move → new channel; requested disconnects and late results ignored; leave during backoff; membership recorded with phase; bounded, serialisable diagnostics | pass | unit |
| Actor with fake backend | paused tokio clock: connect 1500 ms (settle); hang + 4017 + ok = 13 500 ms and Join/Leave sequence; three failures → error naming 4017, `/healthz` degraded until leave; command → control mapping, volume 0–200; stale track end ignored; runtime 4017 → leave, rejoin, replay at 42 s (pause excluded); stale session ignored; member join/leave diagnostics; bot kicked → idle; own-leave echo after a recovery or a retried join ignored; 4014/4022 after a kick → idle without rejoin, 4014 while still in voice → rejoin after 2 s; moderator move followed, stale move ignored; status snapshot readable during a hung join; giving up clears the channel; 4 drops in a row → failed | pass | unit |
| Disconnect mapping | songbird `DisconnectReason`/`JoinError` → watchdog causes (4017 → `dave_required`, 4014 → `ws_closed`; 4014/4022 checked for removal); songbird retry config ends before the 10 s watchdog timeout | pass | unit |
| Path safety | nested file ok; `..`, absolute, NUL, empty refused; symlinked file and directory pointing outside refused; folder and missing root; autocomplete: audio only, no hidden or symlinked entries, ≤100 characters, 25 sorted | pass | unit |
| Commands | listener rule (bot's channel, or any voice when idle), Stage and non-voice refused, `/join channel:` needs the caller's View Channel + Connect, `/play-file` target and join decision; command set registered as guild-only slash commands | pass | unit |
| `/healthz` | `voice` degraded while a guild is degraded, without naming it; ok again after | pass | unit |
| Soak log | records hold no ids; summary counts failed, rejoin and member-join cycles | pass | unit |
| CLI smoke | `dcbot soak-voice --help`; a non-allowlisted guild and `--file ../x.mp3` are refused before connecting; `--channel 0` / `--guild 0` refused by clap (unit test); `DCBOT_VOICE_SETTLE_MS=20000` rejected by `check-config` | ok | local |
| libopus | build script log: "Building Opus via CMake … Linking Opus as static lib"; `nm dcbot` shows `opus_encode*`, `ldd` shows no libopus | ok | local |

## Not verified and limits
- **The live DAVE gate has not been run.** It needs the bot token, a private guild and a human
  listener. Until it passes, songbird is not qualified and DC3 audio work must not start.
- The CI runner's cmake build of libopus is unverified until the PR's CI runs (plan §7: if cmake
  were missing, the fix is a `ci-change`-labelled `tools/ci-install-media.sh` edit by the owner).
- After the watchdog gives up during playback, the failure is only logged and shown on
  `/healthz`. Posting it to the channel needs the now-playing message (DC3).
- No queue: `/play-file` replaces the current file. The DJ role, vote and `/leave` permission
  rules arrive in DC3; for now any member in the bot's channel may control playback.
- `/join` while the bot is in another channel moves it (songbird channel switch) and keeps the
  track. A moderator move updates the bot's channel; it is covered by fake-backend tests only.
- The resume position after a recovery is estimated by the actor and runs ahead of the audio
  by ffmpeg's start-up time (well under a second).

### Live gate procedure (plan §9 DC2 row)
1. Put a 3–5 minute Opus or FLAC file in `/var/lib/dcbot/library/global/` (for example
   `soak.opus`). Stop `dcbot.service` first so only one process holds the bot's voice
   session in that guild. Run the soak with the service's environment and credential, for
   example `systemd-run --pty --uid=dcbot -p EnvironmentFile=/etc/dcbot/dcbot.env
   -p LoadCredential=discord-bot-token:/etc/dcbot/discord-bot-token /usr/local/bin/dcbot soak-voice …`.
2. Run 50 scripted cycles in the private guild's voice channel:
   `dcbot soak-voice --guild <guild> --channel <voice channel> --file soak.opus --cycles 50 --seconds 30 --out soak-dc2-a.jsonl`
   A human listener in the channel notes, per cycle number printed on stderr, whether the
   audio was audible (`audible` / `silent` / `late <s>`).
3. Run 10 more cycles where a second human joins the channel mid-track (about 10 s into each
   cycle): `… --cycles 10 --out soak-dc2-b.jsonl`. The listener again logs audibility,
   especially after the join (issue #310 mode 3). `member_joins` in each JSON line confirms
   the join was seen.
4. Attach both JSON files (they hold no ids or tokens), the listener's log and the summary lines
   to this note.

**Pass:** 0 silent cycles after the watchdog (every cycle that reports `ok` was audible for its
whole 30 s, including after a member joined) **and** at most 2 cycles that needed a rejoin
(`join_rejoins > 0` or `play_rejoins > 0`), across all 60 cycles.
**Fail:** any silent cycle, or more than 2 cycles needing a rejoin. Then DC2b switches the
audio engine to Lavalink 4.2.2 + lavalink-rs 0.15 behind the same `AudioBackend` trait before
any further audio work.

## For the plan and parity tables
- DC2: songbird =0.6.1 behind `AudioBackend`, `FfmpegSource` (Ogg/Opus, copy or libopus 128k),
  join watchdog (10 s, 1 s, 3 joins, 1500 ms settle: songbird 0.6.1 exposes no DAVE-ready
  event), guild player actor, `/join` `/leave` `/stop` `/pause` `/resume` `/volume`
  `/play-file`, `dcbot soak-voice`, `/healthz` voice state: fixture/unit verified. Live DAVE
  gate (50 + 10 cycles, human listener) pending.
- Known advisories via davey/openmls: RUSTSEC-2026-0387 (crypto-bigint 0.5.5),
  RUSTSEC-2026-0330/0331 (libcrux-kem 0.0.7, locked but not compiled); no fix until openmls 0.10.
