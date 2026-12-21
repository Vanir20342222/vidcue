# DC8: save a playlist link for later and update it from its source

- **Date:** 2026-12-21
- **PR:** #<number>
- **Milestone:** DC8
- **Platforms:** Discord bot dashboard
- **Status:** fixture/unit verified

## What it does
You can save a playlist or album link from YouTube, YT Music, Spotify, Apple Music, Deezer,
SoundCloud or Bandcamp on the dashboard without queueing it or downloading anything. Pasting the
link into Search now offers **Save for later** next to Play next and Add to queue. Anyone in the
server can save one, even outside a voice channel. Saving asks for a name and stores the link with
a snapshot of its songs. Each song keeps its own source, as with Import.

A playlist saved from a link shows that link's site as a source chip on its page. The chip
opens the link in a new tab. Its creator and DJs also get an **Update from the link** button,
which asks first. It replaces the saved songs with the source's current list in one
transaction and reports the new and old counts. If the source fails or returns no songs, the
saved songs stay as they were. Updates are recorded in the audit log as `playlist.refresh`.

API: `POST /api/g/{guild}/playlists/{id}/refresh` (session, CSRF, creator or DJ, the shared
per-user rate limit). An import now stores `source_url` only when the text is an http(s) link,
so a search phrase is never kept as a source to refresh from.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Format | `cargo fmt --all -- --check` | pass | unit |
| Lint | `cargo clippy -p vidcue-discord-bot --all-targets --locked -- -D warnings` | pass | unit |
| Tests | `cargo test -p vidcue-discord-bot --locked` | 207 passed, 1 ignored | unit |
| Script syntax | `node --check apps/discord-bot/web/app.js` | pass | unit |

New tests:
- `db::playlists::tests::replace_items_swaps_the_snapshot_and_keeps_the_source_link`
- The CSRF test now also covers the refresh route.

## Not verified and limits
- The page was not rendered in a browser for this change. The headless mock-API harness used for
  the DC8 UI passes lives outside the repository and was not run.
- Nothing was tried against a live Discord guild or a real Spotify, Apple, Deezer or YouTube
  link.
- Imported playlists are cached for 1 hour (`collection_ttl`), so an update within an hour of the
  last import can return the same list.
- Updating replaces any songs added, removed or moved by hand since the playlist was saved.
- No `/playlist refresh` slash command yet. Updating is dashboard only.
- Playlists imported before this change keep whatever `source_url` they had. Those from
  `/playlist import` and dashboard imports already stored the link.

## For the plan and parity tables
- DC8 saved playlists: a pasted link can be saved for later from Search. A playlist saved from a
  link shows its source and can be updated from it on the dashboard (fixture/unit verified).
