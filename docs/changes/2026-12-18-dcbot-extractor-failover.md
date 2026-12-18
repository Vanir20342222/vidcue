# Discord bot: switch extractor when YouTube refuses a stream, stop instead of skipping the queue (DC5)

- **Date:** 2026-12-18
- **PR:** #<number>
- **Milestone:** DC5
- **Platforms:** Discord bot (`apps/discord-bot`)
- **Status:** fixture/unit verified; live deploy on the bot host

## What it does
On 2026-12-18 the bot (native extractor first) got HTTP 403 from YouTube in ffmpeg for every
song, although each URL passed the 16 KiB probe. Each retry asked the native extractor again, so
the player skipped about 65 songs in five minutes. Now:

- A song whose stream fails in playback gets its retry URL from the **other** extractor
  (yt-dlp ↔ yt-dlp-rs). The resolver remembers which extractor served each song.
- Three such failures within 10 minutes for URLs from one extractor demote it for 30 minutes:
  the other extractor goes first for every song. Logged as a warning.
- The extractor that takes over always falls back on an error; the configured native-first order
  keeps the existing "only extractor limitations fall back" rule.
- After 3 songs in a row could not play (load failed, or skipped after the retries), the player
  stops, keeps the rest of the queue and says so in the channel; `/resume` continues. A track that
  plays at least 5 s or to its end resets the count.
- Every resolved stream logs which extractor served it (`stream resolved via=…`).

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Format | `cargo fmt --all -- --check` | pass | unit |
| Lints | `cargo clippy -p vidcue-discord-bot --all-targets --locked -- -D warnings` | pass | unit |
| Tests | `cargo test -p vidcue-discord-bot --locked` | 206 passed, 1 ignored | unit |
| New tests | refused URL → other extractor; takeover falls back on any error; demotion after 3 strikes in 10 min, back after 30 min; player stops after 3 failed songs and `/resume` continues; a played song resets the count | pass | unit |
| Stop test catches the old behaviour | same test with the limit set to 100 | fails | unit |

## Not verified and limits
- The 403 pattern could not be reproduced on demand: an hour later native URLs played again in a
  fresh process. The failover is tested with fixtures, not against a live refusal.
- A deleted-video-heavy playlist with 3 unavailable songs in a row now stops and needs `/resume`.

## For the plan and parity tables
- DC5: a stream refused in playback is retried through the other extractor; an extractor whose
  streams keep failing goes second for 30 min; 3 unplayable songs in a row stop playback and keep
  the queue.
