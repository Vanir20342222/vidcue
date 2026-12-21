# Android playback without mid-video stalls (M9)

- **Date:** 2026-12-21
- **PR:** branch `perf/m9-android-playback-stalls` (number added by the owner when folding notes)
- **Milestone:** M9
- **Platforms:** Android
- **Status:** fixture/unit verified; the CDN failure was reproduced live on the development machine

## What it does
The owner reported that videos and songs on Android pause for a long time a few minutes in, then
play again. Now, when YouTube's CDN refuses a stream URL partway through (HTTP 403/410), the data
source resolves the same item again in the background and repeats the same byte range from the
fresh URL of the same format (`itag` and `xtags`). The player never sees an error, and buffered
media keeps playing meanwhile. The player also keeps 30–60 s buffered instead of 5–20 s, and
resumes after a stall with 1.5 s buffered instead of 0.75 s. Start still waits for only 100 ms.

## Cause
- A live probe from the shared Rust engine (anonymous, public video `aqz-KE-bpKQ`, read as
  Media3 does with sequential bounded `range=` requests) got **403 at the 60 s byte offset of
  both the video (itag 298) and the audio (itag 140) URL** in 2 of 6 runs. Both the `direct` and
  the `full` routes returned these VISIONOS URLs. Starting at 200 s, or reading paced 25 s ahead,
  did not fail in the runs made, so the trigger is intermittent and not a fixed position.
- In the app, that 403 was retried by Media3 with 0/1/2/3 s backoff. Then `onPlayerError` ran
  `refreshStream`: a fresh resolve (about 5 s on the full route), a new media source (buffer
  discarded), and a seek back. That adds up to the 10–15 s pause the owner described.
- With a 20 s buffer cap and a 0.75 s rebuffer threshold, any slow request or network handoff
  also showed up as a stall, and a recovering stall could stall again.

## Changes
- `StreamRenewal`: a per-item registry of the item's CDN URLs (direct and DASH `BaseURL`s).
  It runs one engine `resolve` (`fresh: true`, same quality/audio language as `refreshStream`)
  shared by concurrent loaders, maps old to new URLs by format only, and renews an item at most
  3 times. It times out after 20 s and stops waiting when the loader is interrupted.
- `RenewingDataSource` sits between the stream cache and `IndexedRangeDataSource`. It applies
  renewed URLs to new loads and repeats a refused open on the renewed URL with the same position
  and length. The cache keeps the original URI, so cache identity is unchanged.
- Media3 no longer retries a refreshable googlevideo status with backoff (it has already been
  renewed), so the existing full refresh, the fallback, starts at once.
- Buffer durations live in `PlaybackPolicy` (30 000 / 60 000 / 100 / 1 500 ms).

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| CDN refusal reproduced | Temporary engine example (not committed): resolve, then 5 s `range=` reads | 403 at 60 s on both tracks in 2/6 runs; 0 errors in the other 4 | live (development machine, anonymous) |
| New unit tests | `gradlew :app:testDebugUnitTest --tests dev.ytui.android.StreamRenewalTest` | 8/8 pass (includes a cancelled loader during a shared resolution) | unit |
| Neighbouring tests | `PreparedPlaybackDataSourceTest`, `PlaybackPolicyTest`, `PlaybackHttpTest`, `MediaHostFailoverTest` | 28/28 pass | unit |
| Full unit suite and test APK compile | `gradlew :app:compileDebugAndroidTestKotlin :app:testDebugUnitTest` | 407 tests in 79 suites, 0 failures (7 skipped); then renewal suites rerun after a final lock change: 15/15 | unit |

## Not verified and limits
- Not run on an emulator or the physical Galaxy Tab S9. A seamless renewal during real playback
  was not observed. The live probe exercised the CDN, not the app.
- The 403 trigger is intermittent, and its cause on YouTube's side (PO token enforcement,
  per-session limits) is not established. If a fresh resolution offers no URL of the same format,
  the previous full refresh still runs, with its pause.
- A larger buffer downloads up to 60 s ahead, which costs more data when a video is skipped.

## For the plan and parity tables
- docs/android/VALIDATION.md: "Mid-play CDN 403/410 renews the stream URL inside the data source
  (same format, ≤3 per item) without stopping playback; 30–60 s buffer, 100 ms start. Unit
  verified 2026-12-21; device acceptance pending."
