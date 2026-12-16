# DC3: pause and leave an empty voice channel, come back when someone joins

On 2026-12-16 the owner asked that the bot pause its music when nobody is left in its voice channel, leave the channel, and join again when someone comes back, to save compute.

## Behaviour
- **The channel empties** (no humans left; other bots do not count). The song pauses at once.
- **Nobody returns within 30 s** (`ALONE_GRACE`). The bot leaves the channel and keeps the queue and the position.
  - Leaving stops the track, so no ffmpeg or voice connection keeps running.
  - The now-playing channel gets one message: "Everyone left, so I paused and left the voice channel. I'll be back when someone joins."
- **Someone returns within the grace.** The song resumes without a rejoin. A short connection drop never triggers a rejoin.
- **Someone joins the channel the bot left.** The bot rejoins it and continues the song where it paused. Joining another channel does not bring the bot back.
- **A song a listener paused** before everyone left stays paused after the rejoin.
- **Nothing queued.** The bot leaves after the grace without a message and does not come back.
- **24/7 guilds** (`stay_24_7`). The bot pauses and resumes but never leaves.
- **An explicit `/join`, `/leave`, `/stop` or restore** while the bot is away cancels the automatic return.

## Implementation
- `Players::set_audience` takes a function that counts the humans in a channel. The Discord layer sets it at gateway ready from serenity's cache, using the same rule as `perms::listeners`.
- Without an audience (tests that do not set one, or an uncached guild) the player never acts on an empty channel.
- The guild actor runs `check_audience` after every event. It owns the alone timer, the pause it made itself, and the channel it left (`Away`).

## Checks run
- `cargo test -p vidcue-discord-bot`: 194 passed, 1 ignored. This includes 6 new actor tests in `player/tests_dc3.rs` using paused time and the scripted backend:
  - pause, leave and resume at the position
  - return within the grace
  - a listener's own pause is kept
  - an empty queue is left for good
  - 24/7 stays
  - `/join` elsewhere cancels the return
- `cargo clippy -p vidcue-discord-bot --all-targets -- -D warnings`: clean.
- `cargo fmt`: applied.

## Not yet verified
- No live check yet on a real Discord server with real members.
- **Other bots may count as listeners.** Voice states that arrive in `GUILD_CREATE` carry no member object, so serenity's cache cannot tell that they belong to bots. Another bot sitting in the channel since before the gateway connected counts as a listener until its voice state changes. The privileged member intent would fix this, but the bot does not use it.
- **After a process restart while the bot is away,** the queue is kept but the bot does not return on its own. Use `/join` or `/play`.
