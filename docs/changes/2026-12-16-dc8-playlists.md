# DC8: saved playlists, queue drag and drop, recently played, /upload

## Saved playlists
Playlists are kept per server and work both in Discord and on the dashboard. Anyone in the server can create and play one; only its creator and DJs can change or delete it.

- **Discord:** `/playlist list | show | play | save | create | add | import | remove | rename | delete`.
  - `save` keeps the current song and the whole queue.
  - `import` takes a Spotify, Apple Music, Deezer or YouTube playlist or album link (DC5).
  - `add` takes a song, a link or, when left empty, the current song.
  - Names autocomplete.
- **Dashboard:** a new Playlists tab with cover cards, plus "Import", "Save queue" and "New".
  - A playlist page offers Play, Shuffle, Play next, add songs, rename, delete, and remove per song.
  - The queue header has a "Save as playlist" button.
- **Storage:** items keep their `SourceRef`, so an imported Spotify song stays one until it plays. Migration 0002 adds `playlist_items.artwork_url`.

## Queue
- DJs reorder the queue by dragging a row's handle, with mouse or touch. The other rows slide apart, and the drop sends one `move`.
- "Play next" moves a song to the top of the queue.
- These replace the up/down buttons.
- An imported song plays as its YouTube match from then on, so autoplay, loop, history and `/grab` work after it.

## Recently played
With an empty search box, the Search tab lists recently played songs, each once (`GET /api/g/{guild}/history`). Tap one to queue it again.

## Uploads from Discord
`/upload file:<attachment> [play]` (DJs only) runs the same checks as a dashboard upload: allowed extensions, the 95 MB cap and ffprobe. The upload is recorded in the audit log.

## Installable page
The page now ships a web app manifest with 192/512 px icons and Apple touch meta tags, so phones can add it to the home screen. The CSP now also allows cover images from:
- Spotify: `i.scdn.co`, `mosaic.scdn.co`, `*.spotifycdn.com`
- Apple: `*.mzstatic.com`
- Deezer: `*.dzcdn.net`
- SoundCloud: `*.sndcdn.com`
- Bandcamp: `*.bcbits.com`

## Checks

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy -p vidcue-discord-bot -p vidcue-linkresolve --all-targets --locked -- -D warnings` | pass |
| `cargo test -p vidcue-discord-bot -p vidcue-linkresolve --locked` | bot 186 passed, 1 ignored; linkresolve 24 passed |
| Headless Chromium against a mock API (1440×900 and 390×844) | playlists grid, empty state, playlist page, save dialog and recently played render; no console errors, no horizontal overflow |
| Drag test (Playwright pointer drag, desktop and phone size) | dragging the first row down 3 rows sends `move [1,4]` and redraws in the new order |

New tests:
- playlist create/append/list/remove/rename/delete, including case-insensitive unique names and guild scoping;
- creator/DJ edit rule;
- playlist API requires a session and CSRF;
- manifest and icon assets are served;
- `/playlist` and `/upload` appear in the command set.

## Not verified
- None of this has been used by a real Discord member yet. Untested: `/playlist`, `/upload` with a real attachment, and dragging on a real phone.
- The library is still a flat file list; grouping by artist and album needs tag reading and is not done.
