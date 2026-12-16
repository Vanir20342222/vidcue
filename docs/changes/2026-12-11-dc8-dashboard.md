# DC8 Discord dashboard

`/dashboard` opens the guild's web player. Discord sign-in requests `identify`
and uses PKCE with a single-use login state. The bot checks guild membership
and roles. The dashboard shares the bot's player and queue and streams updates
with server-sent events. It provides search, queue controls, library browsing,
audio uploads for DJs and settings for guild managers.

The dashboard is audio-only. Uploads are staged in the library and published
after FFprobe validation. Two uploads with the same name receive separate
filenames. Closing the service also closes any open dashboard event streams.

## Verification

- The bot test suite passed 181 tests with one ignored. Coverage includes OAuth
  against a fixture server, CSRF, invalid and replayed login state, session
  expiry, upload validation and duplicate filenames.
- Clippy with `-D warnings`, the release build and the JavaScript syntax check
  passed on Rust stable and the installed Node.js.
- Deployed to Fabian CT 114. The running service connected to the Discord
  gateway and registered the guild commands. The public HTTPS smoke check
  confirmed the dashboard and guild shell, matching release assets, healthy
  gateway status, Discord OAuth redirect, rejection of an invalid callback
  and authentication on the API. The service user can write to the library.
- Live acceptance still needs a Discord account to complete authorization and
  exercise guild roles, playback, event delivery and uploads through the
  reverse proxy.

## UI fixes (2026-12-12)
Checked every view at 1440×900 and 390×844 with headless Chromium against a mock API fed
with the live queue's real data (182 songs, real artwork URLs). Fixed:
- The artwork colour wash flooded the whole page; it is now a faint tint at the top.
- Hero artwork used 120 px images scaled to 300 px; the server now sends a 544 px
  (`artwork_large`) URL, and YouTube frames use bar-free `mqdefault`/`hq720` instead of the
  letterboxed `hqdefault`.
- The empty queue header showed the text "nullnull".
- The server picker stacked its tiles in one narrow column.
- Queue row buttons were misaligned; on phones the move buttons are hidden so titles fit.
- Every update rebuilt all queue rows and the capsule (sliders jumped back while dragging);
  parts now rebuild only when their content changes.
- Phones had no way to reach loop, autoplay, stop or volume; they now sit under the progress
  bar. Logout moved out of the phone dock into Settings.
- The upload progress bar was visible while idle.
- Server-sent events now carry `X-Accel-Buffering: no` so the reverse proxy passes live
  updates through immediately (not verified through the proxy with a signed-in session).
