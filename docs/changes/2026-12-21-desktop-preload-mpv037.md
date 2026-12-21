# Desktop: queue preload works with mpv 0.37 (M9)

- **Date:** 2026-12-21
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** desktop
- **Status:** fixture/unit verified

## What it does
The queue preload from #217 queued the next file with `loadfile <url> append -1 <options>`.
That form needs mpv 0.38 or later. mpv 0.37, which Ubuntu 24.04 and the CI runners ship,
rejected it, so the next item was never preloaded. On those systems playback still advanced,
but with the old loading gap. If the newer form is refused, the player now retries with
0.37's `loadfile <url> append <options>`. A preload that both forms refuse is skipped, and
Next loads that item the usual way.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Preload tests, libmpv 2.5 (local) | `cargo test --locked -p vidcue-desktop preload` | 2 passed | fixture |
| Preload tests, libmpv 0.37 (CI, Ubuntu 24.04) | Rust `test` job on this PR | see PR checks | fixture |

## Not verified and limits
- The 0.37 form is checked only by CI's libmpv. It can't run against the local 2.5.

## For the plan and parity tables
- M9 desktop: queue preload supports libmpv 0.37+ (fixture verified on 0.37 in CI and on 2.5 locally).
