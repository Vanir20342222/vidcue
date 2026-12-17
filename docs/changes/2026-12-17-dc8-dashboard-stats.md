# DC8 dashboard statistics

The dashboard has a new Stats tab (`/g/<guild>/stats`). It covers the last 30 days,
90 days, year or all time:

- Listening time, songs played, different songs, listeners and skip rate. Each figure
  except the skip rate shows its change from the previous period of the same length.
- A timeline with bars by day (up to about three months), Monday-start week (up to
  400 days) or calendar month. It can show hours or songs, has hover and keyboard
  tooltips, and has a table view.
- Rankings for top songs (select one to queue it again), top artists (YouTube
  "Artist - Topic" channels merged with the artist), who added the music (autoplay
  counted separately) and where it came from.
- A weekday × hour heatmap with the busiest time.

The browser sends its UTC offset, so days, weeks and hours use the viewer's local time.
`GET /api/g/{guild}/stats?range=30d|90d|365d|all&tz=<minutes>` uses the same
membership check as the other reads.

Schema 3 adds `history.listened_ms`, which records how far each finished or skipped
item played, capped at its length. Older rows count as plays only. The view says
from which date listening time is counted. Stats need no new tables.

## Verification

- Bot tests: 199 passed, 1 ignored. New tests cover totals, the previous
  period, tie-breaking in rankings, Topic-channel merging, gap-filled day, week and
  month buckets, a UTC+1 viewer whose day and heatmap hour differ from UTC, the
  calendar helpers, range parsing and the unauthenticated stats route.
- Clippy with `-D warnings`, `cargo fmt` and `node --check web/app.js` passed.
- Headless Chromium rendered the view at 1440 px and 390 px against a mock API
  with synthetic data: 30 days, a year, all time, the tooltip and the empty state.
  The first phone render overflowed because of the heatmap's minimum width. That is
  fixed.
- Deployed to Fabian CT 114 on 2026-12-17. First the database (db, WAL and SHM)
  was backed up to `/var/lib/dcbot-backup/*.pre-schema3-20261217-202455` and the
  old binary was kept as `/usr/local/bin/dcbot.prev-20261217`. `dcbot migrate`
  then applied schema 3, and the service restarted and resumed the playing song.
  The live database holds 866 plays from 2026-12-11 on. None of them has
  listening time yet. Public checks: `/healthz` ok with voice ok, the
  `/g/<guild>/stats` shell returns 200, the stats API returns 401 without a
  session, and the deployed `app.js` and `app.css` contain the Stats view.
- Not checked: the Stats view signed in to the live guild through the proxy.
  No Discord account session was available to the agent.
