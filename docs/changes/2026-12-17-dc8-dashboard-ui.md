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

# Pass 3 (playlists, Now playing, adding, settings)

## Changes
- **Playlists.** Covers are a 2×2 collage of the first four distinct covers, or the single cover,
  or a generated tile from the name; the grey placeholder is gone. The grid, the start-page
  shelf and the detail header share one tile. Detail rows have Play next, Add to queue and
  Remove (editors). Editors drag rows to reorder them. The API gains `covers` on each playlist and
  `POST /api/g/{guild}/playlists/{id}/move` (`{from, to}`, 0-based). That route follows the
  other playlist writes: session, CSRF, creator-or-DJ. `db::playlists::{covers, move_item}`
  are unit-tested, and the CSRF test covers the move route.
- **Now playing (desktop).** The left column is as wide as the artwork (its size follows the window
  height), fills the window height and centres its content. 16:9 video frames show whole on a
  square stage over a blurred copy of themselves instead of being cropped.
- **Row actions.** With a mouse, row actions appear on hover or focus, and their room stays
  reserved so durations line up. On touch, one overflow button opens a bottom sheet with the
  song and its actions. Search and library rows keep Add to queue visible.
- **Adding.** Add and play buttons briefly turn into a check once the server accepts the song.
  Song covers in shelves show a check overlay. Shelves and search lists made mostly of videos
  use 16:9 thumbnails; music stays square.
- **Settings.** Settings fall into four groups with icons: Access, Playback, Voting and Voice.
  Hints moved to tooltips. Selects are pills with a chevron. Minimum votes has −/+ steppers.
  Vote share is a percent slider. Leave after idle offers presets, plus the current value if it
  is not one of them. A floating Save/Discard bar appears only after a change. The read-only view
  uses the same groups, with check or dash marks for on/off.

## Checks
| Check | Result |
| --- | --- |
| `node --check apps/discord-bot/web/app.js` | pass |
| `cargo test -p vidcue-discord-bot --locked` | 194 passed, 1 ignored |
| `cargo clippy -p vidcue-discord-bot --locked --all-targets -- -D warnings` | clean |
| Harness, 31 desktop and 29 phone shots | no console errors, CSP violations or overflow |
| New harness behaviour checks | pass: with a mouse, queue actions stay hidden until hover; touch rows open a sheet; adding morphs the button into a check; playlist drag reorders and the order survives a reload; playlists show collages with no placeholders; settings have four groups and Save shows only after a change |

The harness now launches Chromium with a mouse pointer (`--blink-settings` hover and pointer
types). Before this, headless Chromium reported `(hover: none)` on desktop too, so earlier
screenshots showed every row action.

# Pass 4 (playlist edits by id, phone Now playing, dialogs, outside pages)

## Changes
- **Fix: playlist edits address items by id.** The server leaves out playlist items whose
  source kind this build cannot read, so list positions did not match database offsets. Moving
  or removing a song could then hit the wrong one. `GET …/playlists/{id}` now returns each item's
  row id as `item`. `POST …/remove` takes `{item}` and `POST …/move` takes
  `{item, before}` (`before` is the row id it now precedes, or `null` for the end). The old
  position bodies are refused with 422. Session, CSRF and creator-or-DJ checks are unchanged.
  `/playlist remove <n>` now counts only the songs `/playlist show` lists. New tests:
  `db::playlists::tests::unknown_items_do_not_shift_edits` (a playlist holding an unreadable
  item) and a web test that the position bodies are refused.
- **Phone Now playing.** Two icons pinned to the top switch between Now playing and Up next
  (with a count). Videos play on a 16:9 stage without blurred bands, and square covers stay
  square. Controls sit above the dock without scrolling. Up next starts with the current song,
  and tapping it goes back. A long list offers Back to top. Drag handles take touches over
  44 px.
- **Playlist header.** The collage is larger (300 px), and a colour band made from the lead
  cover sits behind it. Count and length are icon stats instead of a sentence.
- **Settings.** The groups fill two columns on wide screens. The Save bar docks above the
  capsule, and the page reserves room under the last row so the bar never covers a setting.
- **Dialogs.** One in-page dialog replaces `confirm()` and the two-step prompts: an icon, a
  title, the fields, one confirm button and a close icon. It is a centred card on wide screens
  and a bottom sheet on phones. Escape and the backdrop cancel, Tab stays inside, and focus
  returns to the button that opened it. Import is one form (link and name). Delete is a red
  confirmation.
- **Outside pages.** Login, the server picker, no servers, and the server-rendered login-error
  page share a backdrop: a tilted wall of generated covers under a vignette. Server tiles are
  large, and servers without an icon get a generated tile. The error page is still static and
  escaped, with no script or inline style. A test covers this.
- **Search "All".** Songs show as rows beside the top result, and videos as a 16:9 shelf below.
  A video top result fills its card, with the title on a dark fade.

## Checks
| Check | Result |
| --- | --- |
| `node --check apps/discord-bot/web/app.js` | pass |
| `cargo test -p vidcue-discord-bot --locked` | 196 passed, 1 ignored |
| `cargo clippy -p vidcue-discord-bot --all-targets -- -D warnings` | clean |
| `cargo fmt --check` | clean |
| Harness, 37 desktop and 35 phone shots | no console errors, CSP violations or overflow |
| New harness behaviour checks | pass: phone panes switch, transport above the dock, current-song row leads back, Back to top, 44 px drag hit area, 16:9 video stage; All splits into Songs and Videos and a video top result fills its card; remove by item id takes the chosen row; import is one two-field form with a focus trap; Escape closes and returns focus; Enter creates; delete uses the in-page dialog; Save bar leaves the last setting uncovered |

The harness mock now addresses playlist rows by item id, with a gap in the ids. Its "All"
search returns songs and videos.
