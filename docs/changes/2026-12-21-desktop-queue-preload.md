# Desktop: the next queue item is preloaded and starts without a gap (M9)

- **Date:** 2026-12-21
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** desktop
- **Status:** fixture/unit verified

## What it does
When the playing item has started and the engine has taken its queue commit, the desktop player
asks the engine what Next would play. It resolves that item in the background with a
speculative resolve, which uses a background extractor slot and leaves resolve health stats
alone. The item, or its downloaded file, then goes to mpv as the next playlist entry with its
own per-file options: headers, user agent, external audio, resume position, video on or off,
and title. mpv opens and buffers it before the current file ends (`prefetch-playlist`). At the
end it switches straight to that entry (`gapless-audio=weak`) and the session takes it over
without loading anything. Next also uses the preload when one is ready (`playlist-next`).

The preload is redone or dropped when what Next would pick may have changed: a queue or
Up next edit, shuffle, a reload of the current item (retry, quality or language change), Repeat
One, or the end-of-track sleep timer. With shuffle, the earlier pick is kept
(`preferred_url`). A preload older than two hours is resolved again so its signed URL does
not expire. The "Preload next" setting (`preload_next`, on by default) turns all of this off.
Live items, stations, collections and movies are never preloaded. A failed preload is silent,
and Next then resolves the item the usual way.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| mpv takeover with per-file options | `cargo test -p vidcue-desktop a_preloaded_file_takes_over` (generated clips: a header containing a comma, an external audio path containing `:` and `,`) | pass: no EOF stop, options intact, playlist trimmed | fixture |
| Session preload, takeover and Next | `cargo test -p vidcue-desktop desktop_queue_preloads_the_next_item` (three generated songs, null audio) | pass: each switch is a single mpv file change and EOF is never reached | fixture |
| Desktop suite | `cargo test --locked -p vidcue-desktop` | 104 passed, 4 ignored | fixture |
| Lint | `cargo fmt --all -- --check`, `cargo clippy -p vidcue-desktop --all-targets --locked -- -D warnings` | clean | — |

## Not verified and limits
- No live YouTube or YouTube Music run. The gap with real streams and the effect of prefetch
  on bandwidth were not measured.
- mpv prefetches only the main stream. An external audio track for a split video stream still
  opens when the switch happens, so that case is fast but may not be perfectly gapless.
- mpv starts prefetching once the current file is fully in its demuxer cache. For long
  videos that is near the end.

## For the plan and parity tables
- M9 desktop: the next queue/context item is resolved during playback and prefetched by mpv;
  automatic advance and Next switch without a reload (fixture verified; live gap not measured).
