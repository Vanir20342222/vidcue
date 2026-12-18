# DC8: dashboard UI overhaul (passes 1–5)

The owner asked for a bolder dashboard UI with fewer words ("mach die ui besser full send"):
icons, chevrons and artwork over labels, in the style of YouTube Music and Spotify. The work
landed in five passes on `feat/dc8-dashboard-ui`. Most changes are in
`apps/discord-bot/web/app.css` and `app.js`. The Rust changes are listed under each pass. No
dependencies were added and the CSP is unchanged.

# Pass 1 (foundation)

Behaviour and API usage are unchanged.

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

# Pass 2 (content views)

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

# Pass 3 (playlists, Now playing, adding, settings)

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

# Pass 4 (playlist edits by id, phone Now playing, dialogs, outside pages)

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

# Pass 5 (leftovers, polish and QA sweep)

- **Phone Now playing with a video.** The 16:9 stage runs edge to edge and sits directly above
  the title. The spare height now goes above the video instead of into a band between the
  picture and the title.
- **Video top result.** The title sits on a stronger fade with a blurred strip behind it, and
  it is clamped to one line, so text burned into the frame no longer clashes with it.
- **Phone Up next bar.** The pane switch is clear over the wash at the top. Once rows scroll
  under it, it turns solid and gets a hairline.
- **Dialogs and the on-screen keyboard.** The dialog backdrop follows `visualViewport` (top and
  height), the sheet scrolls inside itself, and the focused field is kept in view. The shell's
  viewport meta adds `interactive-widget=resizes-content` (`page.rs`). Browser Back now closes
  an open dialog or action sheet instead of leaving it over the next page. After a playlist is
  deleted, focus lands on the new view rather than being lost.
- **Server icons.** Discord CDN icons (`cdn.discordapp.com`, already in the CSP's `img-src`)
  render in the picker and the sidebar. An icon or avatar that fails to load falls back to the
  generated tile or letter.
- **Clear queue** (and a listener's "Remove my songs") asks first, using the red dialog.
- **Playlist tiles.** "Gym" was not blank. Its only cover is a 16:9 frame, and the square crop
  showed just the frame's green-screen middle. A single video cover now shows the whole frame
  over a blurred copy of itself. Empty playlists get their own quiet tile with a dashed plus.
  An empty playlist grid shows the import and new-playlist buttons instead of a sentence.
- **Search sections.** The rows beside the top result and the rows below it both have
  headings in one style: Songs or Videos or Files, then More songs, More videos or More files.
- **Polish sweep.**
  - Skeletons replace the spinner for shelves, rows, the playlist grid, the playlist header and
    settings.
  - A new view rises in. Inside a server, navigation uses view transitions where the browser
    supports them, and the capsule cover grows into the Now playing artwork. The wash
    cross-fades between covers instead of snapping. Reduced motion turns all of this off.
  - One screen-reader live region announces a new song, skip votes, and loop or autoplay
    changes made by someone else. The whole-app `aria-live` on `#app` is gone (`page.rs`), so
    redraws are no longer read out.
  - Arrow keys, Home and End move between shelf cards. Focus stays on the sidebar link, or
    moves to the new view, when a view redraws.
  - There are press states on cards, nav icons, the pane switch, sheet items and server tiles,
    and a hover state on shelf arrows. `--text-3` is raised to at least 4.5:1 on the page
    background.
- **Dead code removed.** From `app.js`: the spinner and its icon, `S.view`, `largeArt` and the
  one-line `capsule()` helper. From `app.css`: the `.votes`, `.form-actions`, `.field small`
  and `.row .acts .move` rules, a duplicate `.guild-tile` rule, and `.hero-card .logo.sm`.

# Checks (final state, after pass 5)

| Check | Result |
| --- | --- |
| `node --check apps/discord-bot/web/app.js` | pass |
| `cargo test -p vidcue-discord-bot --locked` | 196 passed, 1 ignored |
| `cargo clippy -p vidcue-discord-bot --all-targets -- -D warnings` | clean |
| `cargo fmt --check` | clean |
| Harness: 44 desktop and 41 phone shots against a mock API, with the real CSP | no console errors, CSP violations or horizontal overflow |
| Harness behaviour checks, all passing | queue drag; capsule play/pause and open; listener controls; read-only settings; library grouping, drop overlay and upload; hover-only row actions and touch sheets; add confirmation; playlist drag, collages, remove by item id; settings groups, Save bar and its room; phone panes, transport above the dock, Back to top, 44 px drag area, 16:9 stage; search sections; dialog form, focus trap, Escape and Enter; delete confirmation. Pass 5 adds: CDN server icons load under the CSP; Clear queue asks and cancelling keeps the queue; phone video directly above its title; solid Up next bar over scrolled rows; a new song is announced through one live region; shelf arrow keys and Home; matching "More songs" heading; whole-frame single video cover and the empty-playlist tile; dialog follows the visual viewport and browser Back closes it; after a delete, focus lands on the view |

Harness changes made along the way, kept outside the repository:
- Pass 3: Chromium runs with a mouse pointer, so desktop shots no longer show every row action.
- Pass 4: the mock addresses playlist rows by item id, with a gap in the ids, and its "All"
  search returns songs and videos.
- Pass 5: the mock servers have icon hashes. The harness answers `cdn.discordapp.com`
  requests from local fixtures after the page's CSP has allowed them. Hover checks wait 500 ms,
  because software rendering slows hover transitions while the wash cross-fades.

# Stats restyled (after rebasing onto the Stats tab, #205)

- **Stats restyled** into this design: a sidebar/dock entry with an outline/solid bar-chart pair,
  period chips, a headline card washed in the top song's cover with four icon tiles and change
  pills, the timeline on a card with white bars (an icon button swaps in the table), ranked top
  songs with artwork in two columns, artists and requesters with round covers or generated tiles,
  sources with icons, the weekday × hour card in white steps with the busiest hour ringed, a
  skeleton while loading, an icon empty state and a one-column phone layout. Bar heights and
  widths now go through CSSOM, because the CSP drops inline `style` attributes. The harness mocks
  `/api/g/{guild}/stats` and adds stats shots and checks (`22*`) at both sizes.

# Not verified

- Only mock data was used. There was no live Discord login and no real guild, CDN or voice
  session.
- Nothing was checked on a real phone. The on-screen keyboard behaviour is covered only by the
  visual-viewport wiring and a headless check, not by an actual iOS or Android keyboard.
- View transitions were exercised only in Chromium. Other browsers use the plain fade-in.
