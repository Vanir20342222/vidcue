# Discord bot: the next song is ready before the current one ends (DC3)

- **Date:** 2026-12-21
- **PR:** <!-- add once the PR exists -->
- **Milestone:** DC3
- **Platforms:** Discord bot
- **Status:** fixture/unit verified

## What it does
When a track starts, the guild player resolves the item that would play after it, off the
actor like any load. In the last 20 s of the track, the songbird backend starts that item's
ffmpeg and parses its first Ogg/Opus packets (`AudioBackend::prepare`). When the track ends,
the next one starts from that ready input, with no wait on YouTube, ffmpeg's connect or the
probe. Before this change, all three happened after the end.

What counts as next is the front of the queue. Loop-track and live items are skipped. If a
queue edit puts a different song next, that song is prefetched instead and any warmed ffmpeg
for the old one is dropped. `play` uses a prepared input only for exactly the same spec.
Stop and leave discard it. A rate-limited prefetch is never cached, so the real start asks
again. A resolution older than 2 h is redone. Retries, seeks and restores still resolve
fresh, as before.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Next song resolved early, warmed in the last 20 s, started without a second resolve | `cargo test -p vidcue-discord-bot the_next_song_is_resolved_early` (paused time, scripted backend and sources) | pass | fixture |
| Queue edit retargets the prefetch and discards the warmed one | `cargo test -p vidcue-discord-bot a_queue_change_retargets_the_prefetch` | pass | fixture |
| Bot suite | `cargo test --locked -p vidcue-discord-bot` | 209 passed, 1 ignored | fixture |
| Lint | `cargo fmt --all -- --check`, `cargo clippy --locked -p vidcue-discord-bot --all-targets -- -D warnings` | clean | — |

Three existing tests asserted the full list of `playable` calls. They now check the calls
for the song under test, and one also checks that the next song was resolved once ahead.
Their checks on retries using fresh URLs and on restores never trusting a cache are
unchanged.

## Not verified and limits
- No live Discord voice run. The real gap between songs and the songbird prepared-input path
  have not been measured. The probe uses the same `make_playable_async` path that
  `songbird_parses_the_ogg_opus_stream` covers.
- Each upcoming song now costs one resolve while the previous one plays. A song that is
  skipped before it plays wastes that resolve.

## For the plan and parity tables
- DC3: the next queue item is resolved during playback and its ffmpeg is warmed in the last
  20 s, so songs follow each other without a load gap (fixture verified; live gap not measured).
