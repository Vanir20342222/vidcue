# Make the YouTube solver work in Android's sandbox (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android; shared extractor (the prepared player is reused on desktop too)
- **Status:** emulator verified, including live songs; no physical device yet

## What it does
Songs and videos whose stream links must be unlocked play again on Android. The owner reported
"This video couldn't be unlocked. Try again, or update Android System WebView." for many songs on
0.3.0-beta.19, on every retry. No WebView update is needed.

## Cause
The EJS 0.9.0 solver (#210, first shipped in beta.18) calls `structuredClone`. Android's isolated
sandbox is bare V8 without it. The bundled stand-in was a function declared inside an `if` block,
after the library that uses it. That form is visible outside its block only in sloppy mode. In
strict mode it is not, and Android's isolate behaves that way: every player failed with
`ReferenceError: structuredClone is not defined`. The same script in Node 22.12 and 24.22 works in
sloppy mode and fails with this error in strict mode, so the V8 version is not the difference. #210
was checked with Node only, which also has the function built in.

Songs still played when the quick route, or a fallback client whose links need no unlocking, served
them. The failed attempt cost 4.5 s in the song measured on beta.19. Renewing a refused stream
(#216) always takes the full route, so it met the same failure.

## Changes
- The stand-in is defined on `globalThis` before the library loads.
- A player version is reduced once, not for every song. EJS returns the reduced player on request
  (`output_preprocessed`, as upstream yt-dlp uses it). `prepared.rs` keeps it in memory and beside
  the stored player scripts for up to 14 days, keyed by player URL and solver version. Concurrent
  songs share one preparation. A damaged copy is prepared again, and a runtime that cannot return
  the large result solves as before.
- The Android deadline is 60 s (was 15 s), because reducing a new player is slow on a phone. A tap
  still stops waiting after 30 s. An isolate that runs out of its 256 MiB heap is tried once more
  with 512 MiB.
- Running out of time or memory has its own message, instead of the advice to update WebView.
- The device test of the saved player vectors used its own copy of the script without a stand-in,
  so it could not run in the sandbox. It now uses the engine's form.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Reproduced | beta.19 commit (99832a0), debug build, emulator (API 35, WebView 124): three public songs resolved with `fresh` (full route) | the solver failed with the ReferenceError for each attempt that reached it; one song played through a fallback client, two were refused by YouTube's sign-in check | emulator, live |
| Fixed | the same songs with this change | all three played; time in the solver 6868 ms for the first, then 1085 and 1598 ms | emulator, live |
| Current player in the sandbox | `SolverReuseTest` with player `f07f413d` (`tcl`, 2964 KiB) | reduced in 4970 ms, reused in 1590 ms with equal answers; needs more than 64 MiB and at most 96 MiB of heap | emulator |
| Branch build on Android | `SolverReuseTest`, `RuntimeTest`, `PlaybackNavigationTest`, `PlaybackSkipTest`, `BackgroundPlaybackTest` | 21 passed, 0 failed; current player reduced in 7592 ms and reused in 1584 ms, saved player 3195 and 1553 ms | emulator |
| Extractor unit tests | `cargo test --lib --locked` in `vendor/yt-dlp-rs` with Node | 413 passed; `saved_firefox_profiles_match_upstream` fails, as on `main`, because its `*.sqlite` fixture is not in the repository | unit |
| Workspace | `cargo fmt`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` | pass; 870 tests, 0 failed | unit |
| Android | `:app:assembleDebug :app:assembleDebugAndroidTest :app:testDebugUnitTest :app:lintDebug` | pass; 409 unit tests, 0 failed, 7 skipped | unit |

## Not verified and limits
- Not run on the owner's phone. Its WebView is newer than the emulator's 124.
- The first song that needs a new player version still waits for the preparation: 5-7 s on the
  emulator, unknown on a phone. YouTube changes the player every few days.
- YouTube asks this machine's network to sign in for some songs, including the one in #137.

## For the plan and parity tables
- docs/android/VALIDATION.md: "2026-12-22: the EJS 0.9.0 solver runs in Android's isolated sandbox
  (global `structuredClone` stand-in) and reduces each player version once; emulator and live
  verified, physical device open."
