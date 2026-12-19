# Pending state for audio taps, repeat taps ignored (M9)

- **Date:** 2026-12-19
- **PR:** added once the PR exists
- **Milestone:** M9
- **Platforms:** Android
- **Status:** fixture/unit verified

## What it does
Tapping a song or other audio item now shows the mini player at once with the tapped item's cover,
title and a spinner, and puts a spinner on the tapped song row's cover (or number), until the
playback service publishes a player snapshot carrying that tap's startup timing token. Before
this, audio showed nothing until handoff, which can take seconds, so people tapped again and each
retap cancelled the play and started over. A repeat tap on the same item while it is still
resolving is now ignored; a tap on a different item still supersedes it. Video's preparing flow
and its timing semantics are unchanged.

The pending state is keyed by the startup timing token, as `PreparingVideo` is. It is cleared on
handoff (snapshot token match, or after 5 s), on failure, on cancellation (a newer play, a
preview or a video tap), on `stop` and on account invalidation. Each clear names its own token,
so an older request cannot clear a newer one. The logic is in `AudioTapPending.kt`;
`RustRepository.kt`, `ComposeHost.kt` (one CompositionLocal), `Shell.kt` and `BrowseRows.kt`
only wire it in. Retries (`recovery`) always restart.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Pending and duplicate-tap decision | `apps/android/gradlew -p apps/android :app:testDebugUnitTest --tests 'dev.ytui.android.AudioTapPendingTest'` | passed, 6 tests, 0 failures | fixture/unit |
| App and test APK compile | `apps/android/gradlew -p apps/android :app:compileDebugKotlin :app:compileDebugAndroidTestKotlin` | BUILD SUCCESSFUL | compile |
| Lint | `apps/android/gradlew -p apps/android :app:lintDebug` | 0 errors; warnings only on lines this change does not touch | static |

## Not verified and limits
- Not run on an emulator or a physical device; the spinner's look and the startup-timing effect
  (fewer cancelled audio taps) are not measured.
- The spinner rides the song rows (`SongRow`, also used by Quick picks). Shelf covers, station
  tiles and other card layouts do not show it; the mini player does in every case.
- A tap on the same song after handoff still restarts it, as before.

## For the plan and parity tables
- Android M9: audio and music taps show a pending mini player and row spinner keyed by the
  startup token until handoff; a repeat tap on the resolving item is ignored (fixture/unit verified).
