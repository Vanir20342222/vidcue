# Music search paging test uses the list that pages (M9)

- **Date:** 2026-12-17
- **Milestone:** M9
- **Platforms:** Android (instrumentation only)
- **Status:** emulator (CI)

## What changed
`NativeUiTest.musicSearchLoadsMoreAutomaticallyNearTheBottom` now opens a filtered Music search
("Songs"). Since #170 (2026-11-17), the "All" Music search is grouped: up to four results per kind,
and "Show all" opens that kind's own filtered results. The grouped view has only a handful of grid
items and does not page by design, so scrolling it to row 59 threw `Can't scroll to index 59, it is
out of bounds [0, 4)`. That failed the nightly emulator run on 7 of the last 9 nights. The
filtered list is the one that loads more as it scrolls, so the test keeps its original assertions
there: no fetch far from the end, one fetch near it, and no retry after a failed continuation.

## Evidence
| Check | Result | Level |
| --- | --- | --- |
| `android.yml` dispatched on this branch with the emulator suite | see PR | emulator |

## Not verified
- Physical device.
