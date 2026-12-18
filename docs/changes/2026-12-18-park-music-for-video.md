# Park music while a video plays (M9)

- **Date:** 2026-12-18
- **PR:** #<number>
- **Milestone:** M9
- **Platforms:** Android, shared engine
- **Status:** fixture/unit verified

## What it does
When a video with sound starts while a song or radio station is loaded, the music is parked instead
of being dropped. Vidcue keeps the track, the position, the manual queue, the playlist, album or
radio context (including which radio items already played) and the shuffle/repeat modes, and the
video starts with an empty queue and neither mode. A notice offers Resume.

On phones the parked session is a second card tucked behind the mini player (the "card deck"
mockup the owner chose on 2026-12-18). Its top edge shows the cover and the queue size. Tap it or
pull it down to swap the two sessions: the music continues where it stopped and the video becomes
the parked card, so the user can switch back and forth. Swipe it sideways to put it away, with
Undo. With nothing else playing, the parked session takes the mini player's place, paused, and
resumes on tap.

The session is saved in `library.json`, so it survives closing the app. There is one parked slot:
parking new music replaces the previous parked session.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Engine park/swap/discard ops | `cargo test -p vidcue-mobile parked` (5 tests: queue and context move, restart persistence, swap both ways, resume with nothing playing, discard/undo, descriptor size cap) | pass | fixture/unit verified |
| Workspace | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` | pass (851 tests) | unit |
| When music parks | `ParkedSessionsTest` (Robolectric): video parks a song with position and modes; music, queued items, previews, recovered state and video-to-video never park; resume swaps with what is loaded | pass | unit |
| Android compile | `:app:compileDebugKotlin :app:compileDebugAndroidTestKotlin` | pass | compile |

## Not verified and limits
- Not run on an emulator or a physical device here, and not against live YouTube/YouTube Music
  playback. The gestures, the deck animation and the swap timing on a real player are unverified.
- The tablet layout (side player panel) shows no deck. Parking and the Resume notice still work
  there, but the parked session has no visible card on tablets yet.
- If resuming fails to resolve, both sessions stay as they were and the error shows as usual.
- Only one session can be parked. A second parked session replaces the first without asking.
- Videos started from the queue or Up next, and muted previews, do not park music.

## For the plan and parity tables
- Android: "Park music for a video: starting a video with sound parks the loaded song or station
  with its position, queue, playlist/radio context and shuffle/repeat; a deck card behind the mini
  player swaps the sessions (tap or pull down) or removes the parked one (swipe, Undo). Unit and
  fixture verified; emulator and device checks open; tablet panel has no deck card."
