# DC8 Stats: show when listening time starts

Listening time is recorded only since schema 3 (deployed 2026-12-17). On the live
server, 13 of 879 plays have it. The Stats headline showed 39 minutes next to about
800 plays, and the small grey note below it was easy to miss.

When the selected period begins before recording started, the headline now shows a
"since <date>" pill next to "listened". It also hides the comparison with the
previous period, because that period has no listening time. Play counts are not
affected.

Older plays are not given estimated durations. Only 72 of the 479 older unskipped
plays have a duration stored in the database. The rest would have to be looked up
on YouTube.

## Verification
- `node --check apps/discord-bot/web/app.js` passed.
- `cargo test -p vidcue-discord-bot --locked web` passed.
- In the headless dashboard harness, the Stats shots at 1440×900 and 390×844 had no
  console errors, CSP violations or overflow. The Year check now requires the pill
  and the hidden comparison.
- Not checked: the live guild signed in.
