# Songs follow each other without a gap, and music keeps going (M9)

- **Date:** 2026-12-22
- **PR:** #235
- **Milestone:** M9
- **Platforms:** Android
- **Status:** emulator verified, including live songs and videos; no physical device yet

## What it does
Songs play on without silence between them, with the app open or in the background, streamed or
downloaded. Music no longer stops because one song cannot play, a server or the network is away for
a while, or the phone sleeps between two songs. The owner asked for playback reliable enough to
replace other music apps (2026-12-22).

## How it works
- **Gapless.** The service held one item in the player and looked the next one up after the end. Now
  the prepared next song is appended to the player's playlist. On the transition `adoptNext` does the
  bookkeeping: history, queue entry, position, timers. Videos keep the old path, because they need a
  saved position and other audio attributes.
- **The queue decides.** A queue edit, shuffle, the end-of-track timer or a lookup drops the lined-up
  song. Next uses it only if the queue still names it.
- **Moving on by itself** follows `AdvancePolicy`. A network error is retried for up to 10 minutes. An
  item that cannot play is skipped, at most five in a row. Without a network playback waits for one. A
  rate limit stops. A deliberate Next still shows its error and keeps the queue entry.
- **Pause wins.** A pause, the sleep timer, unplugged headphones or another app's sound during an
  automatic lookup is kept: the next song is loaded but stays quiet.
- **Awake between songs.** Media3 releases its wake lock when an item ends or fails. `PlaybackWake`
  holds one while the next item is looked up or a failed one recovers, two minutes per try.
- **Preparing ahead.** The next song is prepared on mobile data too. "Preload on mobile data" is now
  about videos and visible songs. A failed preparation is tried again, and a playlist that failed to
  load is loaded again instead of being replaced by related music.
- Includes [network resume](2026-12-22-android-network-resume.md) (#220) and
  [retry budgets](2026-12-22-android-retry-budget.md) (#221), which change the same functions.

## Evidence
`MusicContinuityTest` also runs against older builds. "Before" is the beta.19 commit (99832a0). "After"
is a build that also has the wait for held-back links (#234).

| Check | Before | After | Level |
| --- | --- | --- | --- |
| Three songs in a row | 938 ms of silence | 0 ms | emulator |
| The same in the background | 390 ms | 0 ms | emulator |
| Server away for 12 s | stops for good | continues by itself | emulator |
| An unplayable song comes up | stops | skipped after about 0.8 s | emulator |
| Wake lock during a lookup | none | held | emulator |
| Six public songs queued, one of them nonexistent, background | stopped after the second | whole queue; 0 ms at three changes, 1.1-1.3 s after the nonexistent one | emulator, live |
| Nine changes between four public songs, background | not run | 0 ms at every change | emulator, live |
| Six minutes of songs, untouched | not run | 0 ms of silence, at least 30 s buffered | emulator, live |
| Five minutes of videos, untouched | not run | no stalls, 1.2 s between two videos | emulator, live |
| Network cut during a song, then restored | not run | playing after about 4 s | emulator, live |

| Check | Result | Level |
| --- | --- | --- |
| `:app:testDebugUnitTest :app:lintDebug` | 425 tests with #234 and 422 without it, 0 failed, 7 skipped; lint passes | unit |
| 39 device tests: continuity, navigation, skip, background, source preparation, notification, radio, media runtime, indexed and offline playback | 39 passed | emulator |

`BackgroundPlaybackTest.lateBridgeHandoffIsRejectedBeforeStartingAForegroundService` failed once and
then passed five times on this change and five times on `main`: the app drains the event it waits for
once a second.

An independent review of the change found 14 defects; 13 are fixed. The continuity tests now also
cover a pause, the sleep timer and another app's sound during a lookup, and Next during a retry.

## Not verified and limits
- Not run on a phone. Screen-off playback, unplugged headphones, Bluetooth and a real change between
  Wi-Fi and mobile data are open.
- Unplugged headphones and a network that is lost twice within 20 s have no test of their own.
- A song whose download is deleted while it is lined up is skipped, not streamed.
- 14 UI tests fail on the emulator used here, on `main` as well (`CatalogUiTest`, `CommentsUiTest`,
  `NativeUiTest`, `ScrollPerformanceTest`, `StartupUiTest`).

## For the plan and parity tables
- docs/android/PARITY.md: "Songs play gapless, streamed and downloaded; automatic playback retries,
  skips and waits for a network. Emulator and live verified 2026-12-22; physical device open."
