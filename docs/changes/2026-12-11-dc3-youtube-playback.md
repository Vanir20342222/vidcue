# Discord bot YouTube playback, guild queue and music commands (DC3)

- **Date:** 2026-12-11
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC3
- **Platforms:** `apps/discord-bot` (server, Linux)
- **Status:** fixture/unit verified; **all live checks of the DC3 row pending**
- **Depends on:** DC2 (`feat/dc2-voice-audio`, commit 154bb29; this branch is stacked on it).
  The DC2 note says DC3 audio work waits for the live DAVE gate. That gate has not been run,
  so this code sits on an audio engine that is not yet qualified. It uses only the
  `AudioBackend` trait, so a DC2b switch to Lavalink would not change it.

## What it does
`/play` takes a song name, a YouTube or YouTube Music link, a playlist or channel link, or a
library file. Each guild has a persistent queue: it survives a restart, and the bot rejoins
the saved channel and resumes at the saved position. The music command set from plan §3 is in
place, with DJ and vote rules and a now-playing message that has buttons.

Structure (plan §1 audio flow, §3, §7):
- `player/resolve.rs`: plan C4 Path B. `yt_dlp_rs::YoutubeDl` runs in `spawn_blocking`,
  limited by `Semaphore(3)` and a 30 s timeout.
  - Selector: `bestaudio[acodec^=opus]/bestaudio/best`. The trailing `/best` is a deviation,
    explained below.
  - `js_runtime` is the detected Node.js 22+ (`DCBOT_NODE`, default `node` on PATH). The
    resolver runs `--version`, then `-p process.execPath`. It never installs anything.
  - `playback_visitor_data` comes from the anonymous vidcue `Browser`.
  - Only the extractor's User-Agent, Referer, Origin, Accept and Accept-Language headers are
    forwarded.
  - A `Range: bytes=0-0` probe checks the chosen URL. A 403, 404 or 410 there is
    fallback-eligible.
  - These copy vidcue-services: `fallback_eligible` and `rate_limited` (with their test
    tables), the external `yt-dlp` argv from `playback_extract.rs` plus
    `--js-runtimes node[:<path>]`, its 60 s timeout and JSON parsing.
  - One divergence: the bot's `fallback_eligible` also accepts `http error 410`.
    vidcue-services retries other formats after a 410 inside its native probe; this
    resolver probes the chosen URL itself, so a 410 there goes to yt-dlp.
  - A 429 never falls back.
  - URLs are cached in memory only, for `min(expire − 30 s, 300 s)` (query or `/expire/<t>/`
    path). Error texts have their URLs redacted.
  - The crate does not depend on vidcue-services.
- `player/links.rs`: YouTube / YouTube Music link classification, copied from
  `apps/desktop/src/links.rs` (no dependency on it).
- `player/sources.rs`: the `Sources` trait the actor uses: playable spec, autoplay
  continuation, SponsorBlock segments. `LiveSources` wraps the resolver, the anonymous
  `Browser` and the library. `Catalog` handles:
  - `Search`, `MusicSearch{songs}`, `Details`, and `Collection` with continuations (at most
    200 items);
  - `Related` (`RDAMVM<id>` YouTube Music radio for songs);
  - lyrics: vidcue `music_lyrics`, then LRCLIB through `vidcue_providers::lyrics`.
- `player/queue.rs`: the guild queue.
  - Fields: current item, upcoming items, history (50), loop off/track/queue.
  - Operations: add at end/next/now, a per-user cap (`max_user_queue`), the queue length cap
    (`max_queue_len`), advance (loop-track repeats only on a natural end), skip-to, previous,
    shuffle, move, remove, and clear for upcoming, mine or all.
  - Entries hold `SourceRef` JSON (`youtube{video_id,music}` or `local{name}`), never a
    stream URL.
- `db/{store,queue,settings}.rs`:
  - One writer thread runs jobs in submission order, so the async runtime never blocks on
    SQLite.
  - Snapshots of `queue_entries` and `player_state` (current item, position, paused, volume,
    loop, voice channel) are saved on every queue change and every 10 s while playing.
  - Played items go to `history`.
  - `resumable()` lists guilds to restore.
  - `guild_settings` is read with the schema defaults, and `/autoplay` writes it.
- `player/actor.rs`: the DC2 guild actor, extended.
  - Resolution runs off the actor and comes back as generation-tagged internal events, so
    `/skip` works during a slow resolve.
  - The next item plays on a natural end.
  - A track error is retried: so is an end more than 10 s before the known duration (an
    expired URL, a 403) and any end of a live stream. The retry re-resolves with a fresh URL
    and restarts at the position songbird reports (track events now carry it).
  - Live streams always restart at the live edge (retry, voice recovery, resume, restore);
    their saved position is 0.
  - After 2 retries the item is skipped with a message. An unresolvable item is skipped with
    its reason. A skipped failing item is never sent to the back by loop-queue.
  - A rate limit stops playback, keeps the item and asks for `/resume` later.
  - Seek restarts ffmpeg with `-ss`. The old track plays until the new one starts. A paused
    song stays paused. Live streams refuse seek.
  - Volume uses `TrackHandle::set_volume`.
  - The idle-leave timer uses the guild's `idle_leave_seconds`. `stay_24_7` disables it.
  - Autoplay: when the queue ends, the bot adds up to 5 new songs from Related / RDAMVM,
    skipping items that are queued or were played recently.
  - SponsorBlock checks the position once a second against the guild's categories, through
    `vidcue_providers::sponsorblock`. A manual seek into a segment is respected. A segment
    that runs to the end ends the song.
  - Restore runs on startup: rejoin, then resume at the saved position with a fresh URL.
    Only an idle player takes the saved queue, so a `/play` during startup is never
    replaced.
  - An autoplay lookup that returns after the bot left voice is dropped.
  - Loop-queue keeps its cycle order on `/skip to:` and `/previous` does not duplicate the
    song.
- `player/votes.rs`, `discord/perms.rs`: pure rules.
  - Manager: the guild owner, ADMINISTRATOR or MANAGE_GUILD.
  - DJ: a manager, a member with the DJ role, anyone when no DJ role is set, or a member
    alone with the bot.
  - Votes needed: `max(min, ceil(listeners × ratio))`, capped at the listener count.
  - A requester may skip their own track. Votes from people who left are dropped.
- `discord/music.rs`: `/play`, `/search`, `/pause`, `/resume`, `/skip [to]`, `/voteskip`,
  `/previous`, `/replay`, `/stop [leave]`, `/seek`, `/volume`, `/loop`, `/shuffle`,
  `/nowplaying`, `/queue [page]`, `/remove`, `/move`, `/clear [scope]`, `/autoplay`,
  `/lyrics [query]`, `/history [page]` and `/grab`. `/leave` is now DJ-only.
  - `/join` obeys the music text channel. Moving the bot away from listeners needs a DJ
    who is with them; an empty channel can be taken by anyone.
  - Searches and lyrics lookups (`/play` autocomplete and searches, `/search`, `/lyrics`,
    the Lyrics button) are limited in memory to 10 per user and 30 in all per 10 s (plan
    §6). Over the limit, autocomplete offers only cached, recent and library choices.
  - YouTube titles, artists, lyrics and skip reasons are Markdown-escaped, so uploader
    text cannot form masked links, mentions or formatting in bot messages.
  - `/play` autocomplete combines:
    - YouTube Music songs (2 s budget, 5-minute cache);
    - recent history (500 ms);
    - library file names (500 ms), offered as `library:<name>`.
  - The guild's `text_channel_id` restriction is enforced.
  - `/play position:now` is DJ-only.
  - `/play-file` is replaced by `/play source:library` (or a `library:` value). The soak tool
    keeps the direct `play_file` path.
- `discord/components.rs`, `router.rs`, `nowplaying.rs`, `views.rs`:
  - Component ids have the form `v1:<area>:<guild>:<gen>:<action>` and go through one global
    `InteractionCreate` router.
  - Now-playing message: one embed per guild, edited in place. State changes are shown at
    once, at most one per second; progress is refreshed at most every 5 s.
  - Button row 1: Previous, Pause/Resume, Skip (shows "n/m" while a vote runs), Stop, Loop.
  - Button row 2: Shuffle, Queue, Lyrics, Autoplay.
  - Buttons acknowledge before they wait on the player; refusals come as ephemeral
    follow-ups.
  - A stale generation (needs the music text channel) loses its buttons, and a fresh
    message is posted only while something plays.
  - `/search` shows an ephemeral select of up to 25 results, with Add and Play next.
  - `/queue` has page buttons.
  - Player announcements (skips, rate limit, idle leave) go to the now-playing channel.

Dependencies (all already in `Cargo.lock`; **0 new lock packages**, 1038 before and after):
`vidcue-core`, `vidcue-providers` (path), `reqwest` (workspace, `rustls-tls`), `yt-dlp-rs`
(git rev `f67d96bd…`, patched to `vendor/yt-dlp-rs`), and serenity's `collector` feature.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Formatting | `cargo fmt --all -- --check` | pass | unit |
| Lints | `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass | unit |
| Bot tests (167, 1 ignored live) | `cargo test -p vidcue-discord-bot --locked` | pass | unit/fixture |
| Resolver | Scripted native extractor; fake `yt-dlp` script in a tempdir printing sanitised JSON; loopback media host that asserts no Cookie. Covers: native success probed with only forwarded headers (no Authorization or Cookie) and the Node path passed; URL cache hit and `fresh` bypass; an expired `expire` is never cached; native 403, 404 and 410 → external yt-dlp, compared with the argv spelled out as a literal (including `--js-runtimes node:<path>`); 429 never calls yt-dlp; ineligible errors are not retried; a failed fallback's URL is redacted; invalid ids are refused | pass | fixture |
| `fallback_eligible` / `rate_limited` | the vidcue-services tables (7 rate-limit phrasings, eligible and ineligible messages), plus the bot's 410 probe message | pass | unit |
| TTL, parsing, Node | query and path `expire`, the 300 s cap, past expiry; audio entry of `requested_formats`, unsafe header and `file://` refused, HLS not copied; Node version table and fake-node detection (`--version`, `-p process.execPath`) | pass | unit |
| Links | watch, `youtu.be`, shorts, live, music, playlist (`VL`), `@handle`, `/channel/`, words, foreign hosts, credentials, bad ids | pass | unit |
| Queue | add positions, per-user and total caps, loop off/track/queue cycles, skip-to with loop (cycle order kept), previous (no loop-queue duplicate), a dropped item is not looped, move, remove, clear scopes, shuffle keeps entries, bounded history, `SourceRef` JSON | pass | unit |
| Persistence | snapshot round trip on an in-memory DB (replace, not append; local and YouTube entries; loop, volume, paused, channel); resumable rules; history pages and autocomplete matches (LIKE-escaped); settings defaults equal the schema and autoplay toggles; writer runs jobs in order | pass | fixture |
| Votes / DJ / permissions | needed-votes table (ratio, minimum, cap, NaN); voting sequence; manager and DJ tables; listeners exclude bots and other channels; `/join` move rule (a non-DJ, or a DJ elsewhere, can't pull the bot from listeners) | pass | unit |
| Search limits | 10 per user per 10 s with refill, the global bucket, refusals spend nothing, idle users pruned (paused clock); only real searches spend; suggest cache and `/search` sets evict the oldest entry | pass | unit |
| Seek parsing | `1:23`, `83`, `1:02:03`, `+30`, `-10`, `-1:30`, malformed values, clamping, formatting | pass | unit |
| Component ids | round trip for every area, foreign and malformed ids refused, length cap | pass | unit |
| Views | uploader titles and artists can't form `](` links or mentions, newlines removed; now-playing embed (title, link, requester, progress, footer) and button ids carrying guild and generation; vote label; idle message without buttons; progress excluded from the state key; search select (25 options) and buttons; queue pages; lyrics window around the active line; search sets are per user and single use | pass | unit |
| Actor flows (fake backend and sources, paused clock) | Covers: track end → next item and a history row; 403 → fresh resolve at 30 s, early end → fresh resolve at 90 s, third failure → skip with a message; unresolvable → skip, rate limit → halt, `/resume` → fresh; autoplay adds radio songs without the played or duplicate ones, and off ends the queue; loop-track restarts from 0 without a fresh URL; `position:now` skips; seek ±, past the end refused, pause kept, stale end ignored; SponsorBlock 10–25 s → restart at 25 s once; votes 1/2 → skip, votes reset, requester skips at once; remove / move / skip-to / previous / clear / stop; idle leave after the guild timeout with an announcement; restart with the same DB → Join, then Play at 83 s with volume 70 %, loop queue, 1 upcoming, fresh URL; loop-queue never re-queues an unresolvable or always-failing item; a live stream restarts at the live edge and saves position 0; an autoplay lookup after `/leave` is dropped; restore refuses an active queue | pass | unit |
| DC2 behaviour | every DC2 actor test still passes. The track-error test now expects two restarts, then a skip (DC3 semantics) | pass | unit |

## Not verified and limits
- **Live checks from the DC3 row (none run).** They need the bot token, a private guild,
  three members, Node 22+ and yt-dlp on the bot host:
  - a 25-track session mixing YouTube and YTM, with seek in both directions and all loop modes;
  - a vote-skip with 3 members and a DJ-role denial;
  - autoplay continuing for 5 tracks;
  - SponsorBlock skipping a known segment;
  - a restart mid-track, which must resume the queue and position;
  - a forced 403 (expired URL), which must re-resolve and continue within 3 s;
  - the `yt-dlp --js-runtimes node` fallback on one forced native failure.

  An ignored live resolver test exists:
  `DCBOT_LIVE_VIDEO_ID=<id> cargo test -p vidcue-discord-bot -- --ignored live_resolves`.
- The DC2 live DAVE gate is still pending (see Depends on).
- Selector deviation: `bestaudio[acodec^=opus]/bestaudio/best`. The added `/best` lets YouTube
  live streams play, because they offer only muxed HLS. ffmpeg maps the first audio stream.
- Expiry and 403 detection: ffmpeg ends its stream on a refused or expired URL, and songbird
  reports this as a normal end. The actor treats an end more than 10 s before the known
  duration as a failure. Items with no known duration (some library files) are never retried
  on a clean end.
- A native extractor timeout (30 s) counts as fallback-eligible. Its message uses
  `fallback_eligible`'s "native extractor did not supply" phrase, so a hung extraction still
  tries yt-dlp. The worst case is 30 s + 60 s.
- After a restart the now-playing channel is unknown until someone uses a music command in a
  channel. Until then, announcements and the now-playing message are not posted, but playback
  resumes.
- Saved positions are at most 10 s old after a crash. A clean SIGTERM does not write a final
  snapshot.
- `stay_24_7` only disables idle leave. Rejoining `stay_channel_id` with an empty queue is not
  implemented.
- Library search is file-name only (`<DCBOT_LIBRARY>/global`). FTS ingest is DC4.
- Not done: the optional seek modal, the "Play as video" button (DC6), `/play source:radio`
  and `soundcloud` (DC4/DC5), the `/radio` commands, and the web dashboard.
- Errors after a non-ephemeral defer appear as normal replies (the DC2 pattern).
- **Size:** about 4,800 non-test lines added (with doc comments and rustfmt line breaks);
  tests add about 1,900. This is well over the ~1,500 guideline and the plan's ~400 per PR.
  The milestone combines four separable parts:
  1. the resolver (`resolve`, `links`, `sources`);
  2. queue and persistence (`queue`, `db/*`);
  3. the actor (`actor.rs`);
  4. the commands and components (`discord/*`).

  It lands as one local commit because the milestone workflow asks for one commit per
  milestone. The parts are separable; split it into 3–4 stacked PRs along those lines
  for review.

## For the plan and parity tables
- DC3 is fixture/unit verified:
  - resolver: yt-dlp-rs, then the external yt-dlp fallback with `--js-runtimes node`, Node
    detection, and a URL TTL cache;
  - persistent guild queue with restore;
  - all music commands;
  - now-playing buttons with a generation-checked router;
  - DJ and vote rules;
  - autoplay (Related / RDAMVM);
  - SponsorBlock;
  - lyrics (YT Music, then LRCLIB).
- Live DC3 checks are pending.
