# DC5: Spotify, Apple Music, Deezer, SoundCloud and Bandcamp links

`/play` and the dashboard now accept these links:
- Spotify, Apple Music and Deezer: tracks, albums, playlists and artists (top songs).
- SoundCloud and Bandcamp: tracks and sets.

The new crate `crates/vidcue-linkresolve` reads the song list. Each song stays in the queue with its source metadata and is matched to YouTube only when it is about to play. Matches are cached in the bot database.

## How each source is read (no accounts, no keys)

- **Spotify.** The embed page (`/embed/{kind}/{id}`) gives the item and up to 100 tracks, plus an anonymous web-player token. For a playlist with 100 or more tracks, that token is used for two more requests:
  - the web-player playlist service lists every track URI;
  - the metadata service fills in the tracks the embed left out, including their ISRC.

  If the second step fails, the import keeps the first 100 tracks and says so.
- **Apple Music.** The developer token comes from the web player's main script. The catalog API (`amp-api`, with `Origin: https://music.apple.com`) returns songs with ISRCs. The token is cached in memory until 7 days before expiry and scraped again on 401/403. Songs and albums fall back to iTunes Lookup.
- **Deezer.** The public API, following `next` pages. Errors that arrive inside a 200 body are mapped: code 4 means rate limited, code 800 means not found.
- **SoundCloud and Bandcamp.** External `yt-dlp --flat-playlist -J`. They play from their own page through external yt-dlp (`SourceRef::Page`).
- **Tidal and Amazon Music.** Answer with a clear "not supported" message.

Imports are capped at 5,000 tracks. YouTube playlist expansion was raised from 200 to 5,000 entries, following the owner's "as many songs as I want" request.

## Matching

Plan §5 steps, unchanged from the partial crate:
1. Override.
2. ISRC map.
3. `"<ISRC>"` YouTube search.
4. Scored YT Music song search.
5. Plain YouTube search.

Missing ISRCs are backfilled from Deezer search, accepted only within 3 s of the source length. A match that fails to play is evicted so the next play searches again.

## Checks

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy -p vidcue-discord-bot -p vidcue-linkresolve --all-targets --locked -- -D warnings` | pass |
| `cargo test -p vidcue-discord-bot -p vidcue-linkresolve --locked` | bot 184 passed, 1 ignored; linkresolve 24 passed |
| Live import (`tests/live.rs`, ignored by default) | see the table below |

Live import results, on 2026-12-16 from the dev host. Every track checked got a YouTube match:

| Link | Result |
| --- | --- |
| Spotify track | 1 track; top 3 matched |
| Spotify album | 18 tracks |
| Spotify playlist | 150 of 150 tracks, 4.5 s |
| Spotify artist | top 10 tracks |
| Apple Music album | 15 tracks, ISRCs present |
| Apple Music song | 1 track, ISRC present |
| Apple Music playlist | 50 tracks |
| Deezer track | 1 track |
| Deezer album | 14 tracks |
| Deezer playlist | 100 tracks |
| SoundCloud track | 1 track, playable page |

## Not verified

- Playback of an imported track in a voice channel.
- Spotify playlists over a few hundred tracks: the metadata service is limited to 10 requests per second, so about 1,000 extra tracks take roughly 90 s.
- Autoplay does not continue from an imported track, because that entry has no YouTube id until it plays.
- The anonymous Spotify and Apple endpoints are unofficial and can change without notice.
