# Play from the backup edge node when YouTube's primary node does not answer (M9)

- **Date:** 2026-12-20
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android
- **Status:** unit verified; host live check of the real OkHttp client; emulator live playback

## What it does
The owner's 0.3.0-beta.18 timings showed songs that never started: cached (`cache=ready`) and cold
taps waited 1.3–28 s with no network response at all and were then abandoned. Every YouTube stream
URL names one edge node (`rr3---sn-abc.googlevideo.com`). Some networks cannot reach a whole edge
site. From this development machine, 7 of 36 resolved songs had such a primary, on IPv4 and IPv6
alike. The player then waited out the 4 s connect timeout per address and per Media3 retry, with
no error shown.

- **Backup edge node.** The URL names its own backup: `mn=<primary>,<secondary>` and `fvip=<n>` give
  `rr<n>---<secondary>.googlevideo.com`, which accepts the same signed URL (query or HLS path form).
  `MediaHostFailover`, an OkHttp interceptor on the media client, starts a request on the primary.
  If no response has arrived after 600 ms, or the primary fails, it also starts the same request on
  the backup, and the first response wins. A node that lost is skipped for 10 minutes on that route.
  A node that answered is used directly, with a 1.5 s connect budget before it falls back. Only GET
  and HEAD on YouTube stream URLs are affected. An HTTP answer (even 403/429) is never retried on the
  other node, and the memory is reset whenever the route or account changes.
- **Matching address family.** A stream URL is issued for the address the extractor reached YouTube
  from (`ip=`). Over the other address family, backup nodes redirect to the primary (all 7 backups
  here did so over IPv4), and some primaries were reachable only over IPv6. Media connections now
  start with the family of the stream URL's `ip=`. Everything else keeps IPv4 first (2026-12-16 VPN
  change): an extractor that reached YouTube over IPv6 shows that IPv6 works on this route.
- **Connect ahead of a tap.** When settled rows are resolved ahead of a tap, their edge nodes are
  connected (`/generate_204`, no media bytes). A dead primary is then known before anyone taps.
  Rows are now also resolved and connected while something plays, so picking the next song gets the
  same head start. Only when nothing plays does the first row also preload bytes, so the playing
  item keeps its next-item preload.
- **Audio output timing.** `audio_track_ms` was clamped to the moment Media3 raised its "audio
  advancing" event. Media3 raises that only once the device's AudioTrack timestamp advances, or
  after it gave up waiting (500 ms). That clamp is why every beta.18 song showed output 424–556 ms
  after "playing". The playout start Media3 derives from the played position is used now, bounded
  by the handoff.
- **Output kept awake.** The silent stream that keeps the speaker path awake now runs on every page
  except Movies (it was Music and Radio only). It also starts at an audio tap, for at most 15 s.
- **Diagnostics.** The timings report adds `webpage_ms`, `clients_ms`, `js_ms` and `fallback_ms`
  (already sent by the engine) and `edge=backup` when the backup node served the bytes.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Dead primaries | 36 songs from three searches resolved with yt-dlp 2026.12.12 on this host; `curl` 4 KiB range on the primary, `rr<fvip>---<mn[1]>`, `rr<n>---<mn[1]>` and the redirector | 7 primaries unreachable (all in one `sn-2oh0j5-*` site); `rr<fvip>---<mn[1]>` returned 206 in 45–80 ms for all 7, over IPv6; redirector sent all 7 back to the dead primary | host live |
| Real client, before/after | Temporary JVM test (not committed): `PlaybackHttp.newClient` with the failover vs. the same OkHttp settings without it, 64 KiB `range=` fetch of the 7 dead and 5 healthy URLs | Before: all 7 dead failed after 8.0 s (`SocketTimeoutException`), and one "healthy" node was dead over IPv4. After: all 7 served by the backup in 134–972 ms; the IPv4-dead node 94 ms; healthy nodes 32–96 ms (before 131–400 ms) | host live |
| In the app | Emulator (API 35 x86_64), debug build of this branch, opt-in `LiveMediaLoadingTest#liveSongsStartWithinAHundredMilliseconds` (`-e vidcue_live measure`) with dQw4w9WgXcQ and two dead-primary songs | 5Ti0YTES5uM (prefetched) played from the backup: the report shows `edge=backup`, and playback continued past 3 s. dQw4w9WgXcQ played (cold 5021 ms, prefetched 616 ms on the software emulator). Media3's `AudioStart` debug log put the playout start 200–430 ms before the event's raise time | emulator live |
| Unit tests | `./gradlew :app:testDebugUnitTest` | 400 tests, 0 failures, 7 skipped; new `MediaHostFailoverTest` (10), `PlaybackHttpTest` family cases, `StartupTimingsTest` edge/phase case | unit |
| Build | `:app:compileDebugAndroidTestKotlin :app:lintDebug` | pass | build |

## Not verified and limits
- Not measured on the owner's phone or network. Whether their stalls were dead primaries is
  inferred from the timings (no network response for 7–28 s) and the share seen here (19%). The
  next report shows `edge=backup` where the backup served.
- On the emulator, YouTube asked for sign-in on most other songs (the host's IPv4 exit is
  bot-checked), so the in-app sample is two songs, one of them over the backup.
- The output-wake saving and the corrected `audio_track_ms` were not measured on a device.
- A cold tap still pays for the extraction (`player_ms` 110–320 ms in beta.18) and one connection
  setup. Only rows resolved ahead of the tap skip both.
- The 3.9 s between `ready` and `playing` in one beta.18 sample is not explained.
- Rust extractor requests are unchanged, as are downloads, which use their own transport.

## For the plan and parity tables
- docs/android/VALIDATION.md: "2026-12-20 edge failover: backup edge node from the stream URL's
  `mn`/`fvip` after a 600 ms hedge, stream-family address order, connect ahead for prepared rows,
  corrected audio output timing. Unit and host-live verified; no device measurement yet."
