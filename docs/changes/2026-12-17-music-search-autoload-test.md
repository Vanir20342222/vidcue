# Filtered searches stay a list; Music search paging test fixed (M9)

- **Date:** 2026-12-17
- **Milestone:** M9
- **Platforms:** Android
- **Status:** emulator (local)

## What changed
- **Filtered searches always show a list.** A filtered Music search (for example "Songs", a
  `MusicSearch` request) now shows a plain list, as every other search does. Before, if its results
  carried provider sections, it became titled shelves: the shelf rule only recognised plain
  `Search` requests. Every request `SearchRequests.isSearch` accepts now counts. Home topic feeds are
  not searches and are unchanged.
- **The paging test uses the list that pages.**
  `NativeUiTest.musicSearchLoadsMoreAutomaticallyNearTheBottom` now opens the filtered "Songs"
  search. Since #170 (2026-11-17), the "All" Music search shows a few results per kind and does not
  page, so scrolling it to row 59 threw `Can't scroll to index 59, it is out of bounds [0, 4)`. That
  failed the nightly emulator run on 7 of the 9 nights from Dec 7 to Dec 16.

## Evidence
| Check | Result | Level |
| --- | --- | --- |
| `:app:testDebugUnitTest` | pass | unit |
| Local emulator (API 35 AVD, x86_64 debug): `musicSearchLoadsMore…`, `musicShelvesLoadMore…`, `focusedSearchBackRestoresHeader…`, `tabletSearchUsesRows…` | 4 pass | emulator |
| Local emulator: all of `BackgroundPlaybackTest`, `videoWatchDetailsFollowTheFrameAndCollapseKeepsPlayback` | pass | emulator |
| Local emulator: `searchAndFilterGeometryStaysUsableInPortraitAndLandscape` | fails where it failed in the Dec 11 and Dec 16 nightly runs: a Home filter chip is missing after leaving search. Separate from this change | emulator |

## Not verified
- Physical device.
- The full four-shard CI suite. Two dispatched runs had shards freeze for 13 minutes (on hosted runners only), and I couldn't reproduce that locally.
