# DC5: every song in a playlist plays

The owner reported on 2026-12-16 that "Sweater Weather" was skipped with *"Sign in to confirm you're not a bot"*, and asked that every song play, including songs that are only on Spotify and Apple Music. The test set is 250 songs from the owner's Apple Music playlist "Musik" (124 songs) and a Spotify playlist (126 more after removing duplicates).

## Causes found on the bot host
1. **Some videos are refused from the host's IP while others play.** Every player client failed for the matched "Sweater Weather" upload; other uploads of the same song played.
2. **Bursts get the IP flagged.**
   - A first unpaced check (3 songs at a time) played 15 songs, then got HTTP 403 on nearly every stream for the rest of the run.
   - Afterwards even yt-dlp's default client (`c=TVHTML`) links returned 403 for every byte range.
3. **The probe was too weak.** A one-byte range could pass while ffmpeg's read was refused, so the bot only failed once the song was already starting.
4. **A matcher bug rejected the normal release.** "Radio Edit" in a title counted as a different recording, so "Cooler Than Me (Radio Edit)" found no match although a plain upload of the same length existed.
5. **A second matcher bug accepted wrong songs.** Another song by the same artist with the same length could pass as a low-confidence match, because nothing enforced title similarity.

## Changes
- **Another upload when one fails** (`LiveSources::play_track`, `Resolver::match_track_excluding`).
  - Linked songs and plain YouTube entries both get this.
  - When a video cannot be resolved or played, the bot marks it bad for 12 h, evicts its cached match, and matches again while excluding it, up to 5 alternatives.
  - The order is the plan §5 chain, then a full-length SoundCloud upload (`scsearch8`, length-checked so 30 s previews are rejected).
  - The working match is cached in the database.
- **Refused streams after start.**
  - After the existing 2 fresh-URL retries, the player now asks the source to avoid that upload (`Sources::avoid`) and loads another one once, before skipping.
  - `Playable::resolved` keeps the working upload in the queue.
- **PO tokens.**
  - `DCBOT_YTDLP_FIRST=1` runs external yt-dlp first and yt-dlp-rs as the fallback. yt-dlp-rs has no PO token support (`po_token` is always `None`).
  - `DCBOT_YOUTUBE_COOKIES` optionally passes account cookies.
  - The external format selector gains `18`, the one web-client format YouTube still serves outside SABR.
- **Pacing and probe.** Extractions are spaced at least 1.5 s apart. The probe now reads `bytes=0-16383`.
- **Matcher.**
  - Titles must reach a similarity of 0.6.
  - The first of equal scores wins.
  - "Radio edit/version", "single/album/original/remastered/<year> version" no longer count as another rendition.
- **`dcbot check-songs`.**
  - Imports links like `/play` and runs each song through the player's own path, including ffmpeg producing about 2 s of Opus.
  - On refusal it retries like the actor does (2 fresh URLs, then one switch).
  - It is paced (`--pace 3`, one song at a time) and exits non-zero on any failure.

## Host setup (bot container)
- `/opt/yt-dlp-pot`: a Python venv with `yt-dlp[default]==2026.12.12` and `bgutil-ytdlp-pot-provider==2.0.2`.
- `bgutil-pot.service`:
  - Node server from the `2.0.2` tag, on `127.0.0.1:4416` only.
  - Runs as user `dcbot-pot`, with `ProtectSystem=strict`, `ProtectHome` and `MemoryMax=512M`.
- `dcbot.env` settings: `DCBOT_YTDLP=/opt/yt-dlp-pot/bin/yt-dlp` and `DCBOT_YTDLP_FIRST=1`.

## Checks

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy -p vidcue-discord-bot -p vidcue-linkresolve --all-targets --locked -- -D warnings` | pass |
| `cargo test -p vidcue-discord-bot -p vidcue-linkresolve --locked` | bot 188 passed, 1 ignored; linkresolve 28 passed |
| `dcbot check-songs` on the bot host, 250 songs, run 2 | 249 of 250 played. The miss was "Cooler Than Me (Radio Edit)", cause 4 above |
| `dcbot check-songs` on the bot host, 250 songs, run 3 (after the fix) | **250 of 250 played** in 1,709 s. One match (Wavin' Flag) hit the sign-in wall during the run and the fallback played another upload |

New tests:
- excluded videos fall through to the next best;
- a wrong song or a wrong length is rejected;
- SoundCloud previews lose to full uploads;
- release labels are not renditions;
- yt-dlp-first passes `--cookies` and skips the native extractor;
- the player switches upload once before skipping.

## Follow-up: account cookies (same day)
- The owner created a throwaway YouTube account. Its session is installed as `DCBOT_YOUTUBE_COOKIES` on the host.
- With cookies, yt-dlp passes the sign-in wall. Its stream links are still refused for some videos from this IP, so the native extractor goes first again (`DCBOT_YTDLP_FIRST=0`) and yt-dlp (PO tokens + account) is the fallback.
- **Fix:** the native "requires sign-in" / "Sign in to confirm" / age-wall errors were not fallback-eligible, so the account never got used. They are now eligible. This was found when "Martin Garrix – Animals" failed in run 4 (249/250).
- **Fix:** a SoundCloud fallback page that cannot play (DRM) is now excluded and the next option is tried, instead of giving up.
- **Run 5, final setup:** 250 of 250 played in 915 s. Median 0.4 s per song, p95 1.9 s. "Animals" plays its original video through the account.

## Not verified
- How long the IP flag lasts, and whether heavy use triggers it again. The account cookies expire if the account is logged out elsewhere or banned; the session then has to be exported again.
- The SoundCloud fallback was not needed by any of the 250 songs.
