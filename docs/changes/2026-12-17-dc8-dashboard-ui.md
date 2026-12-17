# DC8: dashboard UI overhaul, pass 1 (foundation)

The owner asked for a bolder dashboard UI with fewer words. Pass 1 rebuilds the visual
foundation. Behaviour and API usage are unchanged. Only `apps/discord-bot/web/app.css` and
`app.js` changed. No Rust, dependency or CSP changes.

## Changes
- **Design tokens in `app.css`.** The palette is monochrome on near-black, and the artwork is the
  only colour. The tokens also cover a type scale, 4 px spacing steps, a radius scale, three
  elevation levels and motion durations and easings.
- **Shell.** On desktop the sidebar floats as a rounded rail. Selected sections show a solid white
  icon and the others a grey outline, with no indicator pill. On phones it becomes an icon-only
  floating dock with the capsule player above it.
- **Capsule player.** Square artwork, a thin white progress line and one white play button.
  Tapping the artwork or title, or the chevron, opens Now playing.
- **Now playing.** Large artwork with the title, seek bar and transport on the left (sticky);
  Up next on the right. It stacks on narrow screens. On phones it hides the capsule because it
  carries its own transport.
- **Artwork wash.** The wash at the top of the page is stronger. An open playlist tints the page
  with its own cover.
- **Icons.** One SVG icon set: 2 px round strokes for actions, solid shapes for transport, and
  outline/solid pairs for navigation.
- **Less text.**
  - Rows show title and artist only. The duration has its own column. "Added by" moved to the
    tooltip, and autoplay picks show a small icon instead of a label.
  - The text buttons for playlists and the playlist page are now icon buttons, with a big white
    play button.
- **Focus and motion.** Every control shows a visible `:focus-visible` ring. Range sliders fill in
  white. `prefers-reduced-motion` turns off transitions and animations.
- **Phone server switch.** On phones the dock has no server icon, so Settings now has a
  server-switch button.

## Checks
| Check | Result |
| --- | --- |
| `node --check apps/discord-bot/web/app.js` | pass |
| `cargo test -p vidcue-discord-bot --locked web` | 24 passed |
| Headless Chromium against a mock API, 20 views at 1440×900 and 390×844 | no console errors, CSP violations or horizontal overflow |
| Harness behaviour checks | pass: queue drag moves row 1 down three rows; the capsule toggles pause and play; the capsule opens Now playing |

## Not verified
- Not checked on a real phone or with a signed-in Discord session.

# Pass 2 (content views)

## Changes
- **Listeners.** Listeners no longer see greyed-out DJ controls. Now playing shows a vote-skip
  button with a vote-count badge, plus read-only loop and autoplay marks. The capsule shows only
  vote-skip, or Join when the bot is idle. Queue rows have no drag handle or Play next button,
  and Remove appears only on the listener's own songs. `EntryJson` gains `requester_id` for
  this, and the server already enforces the same rule. Read-only settings show plain values
  ("DJ", "On", "5 min") with a lock icon in the header instead of disabled controls.
- **Capsule.** It is hidden on Now playing on desktop too, because that view has the full transport.
- **Nothing playing.** A search pill and a Join button, then artwork shelves for Recently played
  and Playlists. One tap queues a song or plays a playlist. The wash takes the colour of the
  first recent cover.
- **Search.** When the search is empty, Recently played is a horizontal shelf with arrows on desktop.
  Results open with a top-result card (large artwork, white play button, add to queue) next
  to the next four songs. The rest follow as rows. The source chips are pills. "No results"
  shows a centred icon, the query and chips for the other sources.
- **Library.** It has a header with a file count, a compact filter and A–Z or Artist sorting, with
  letter or artist sections. Each file shows a generated cover (a hue from its name), its
  title with the "Artist - " prefix or folder split off, and a format badge. The dashed box is
  gone. Upload is a white icon button. Dragging files onto the view shows a full-view drop
  overlay, and a floating tray shows the current file, its count and progress.

## Checks
| Check | Result |
| --- | --- |
| `node --check apps/discord-bot/web/app.js` | pass |
| `cargo test -p vidcue-discord-bot --locked web` | 24 passed |
| `cargo clippy -p vidcue-discord-bot --locked --all-targets -- -D warnings` | clean |
| Harness, 26 shots at 1440×900 and 390×844 | no console errors, CSP violations or overflow |
| New harness behaviour checks | pass: listeners get vote-skip only and Remove on their own songs only; read-only settings have no disabled controls; the library groups by artist; dragging files in shows the overlay; dropping a file uploads it |
