# Watch screen: Up next or Comments (M9)

- **Date:** 2026-12-16
- **PR:** #<number> <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android / shared engine
- **Status:** fixture/unit verified

## What it does
Under the inline video, two chips switch the list between **Up next** and **Comments**. This works in
portrait and in wide windows (tablet landscape). Wide windows had no Up next list before; they now
show the capped details above the chosen list, beside the video. Comments are only offered for
video. They load only when the Comments chip is chosen, at most once per video, and never offline.
Each comment shows the avatar, the author and age, the text (timestamps seek, links behave as they
do in the description), then the likes and replies. The next page loads as the end of the list
comes into view. When YouTube turns comments off, its notice is shown, and a failed load offers
Try again.

The shared engine adds a `comments` op (`crates/vidcue-mobile`) and `Browser::comments`
(`crates/vidcue-providers/src/browse.rs`), with a parser in the new
`crates/vidcue-providers/src/comments.rs`. The parser reads both the current
`commentViewModel` + `frameworkUpdates` format and the older `commentRenderer`, plus the header
count, the Top/Newest sort tokens (parsed, not yet shown) and the reply tokens (parsed, not yet
shown). `watch_details` now also returns `comments_token`, or `comments_notice` when comments are
turned off, taken from the `next` response it already fetches. With that token, the first page
costs one extra POST. Without the token, or when it is refused, the watch response is fetched
again. Comments do not use `parse_page`, whose first continuation in a WEB `next` response can be
the comments token rather than the Related feed's.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Rust format | `cargo fmt --all -- --check` | pass | unit |
| Rust lint | `cargo clippy -j2 -p vidcue-providers -p vidcue-mobile --all-targets --locked -- -D warnings` | pass | unit |
| Provider tests | `cargo test -j2 -p vidcue-providers --locked` | 153 passed, 4 ignored | unit/fixture |
| Mobile engine tests | `cargo test -j2 -p vidcue-mobile --locked` | 58 + 17 + 1 + 13 passed, 2 ignored | unit |
| Parser fixtures | `comments::tests::*` (view-model page with header/sort/replies, legacy append page with dedupe, disabled notice, token precedence over the Related token, bounds) | pass | fixture |
| Loopback fetch | `browse::request_tests::comments_use_a_given_token_or_fetch_one_and_fall_back_when_it_is_refused` | pass | loopback |
| Engine guard | `comments_need_a_youtube_video_or_a_continuation_before_any_request` | pass | unit |
| Kotlin compile | `gradlew :app:compileDebugKotlin :app:compileDebugAndroidTestKotlin` | pass | build |
| Kotlin unit | `gradlew :app:testDebugUnitTest --tests dev.ytui.android.CommentsTest --tests dev.ytui.android.WatchDetailsTest` | 5 + 8 passed | Robolectric |
| Instrumented UI | `CommentsUiTest` (switch toggles `up-next`/`comments`, notice/error/retry/loading, next-page request) | compiled only, not run | none |

## Not verified and limits
- No emulator or physical-device run. `CommentsUiTest` has been compiled but not executed, and the
  real Watch screen layout (phone portrait, Galaxy Tab S9 landscape) has not been looked at.
- No live YouTube request was made. The response shapes come from outside knowledge and synthetic
  `json!` fixtures, not from a captured response. Live comments still need device evidence.
- Not built yet: sorting (Top/Newest), reply threads, comment counts on the chip, and comments in
  the fullscreen options panel. An account session is sent as for other `next` requests; signed-in
  behaviour is unverified.
- The pane resets to Up next for each new video, so autoplay never loads comments on its own.

## For the plan and parity tables
- docs/android/PARITY.md: "Watch comments: Up next | Comments switch on the Watch screen (portrait
  and wide), first page and infinite scroll, disabled-comments notice. Fixture/unit verified
  2026-12-16; emulator, device and live evidence pending. Sort and replies not implemented."
- docs/android/VALIDATION.md: "2026-12-16 comments: providers 153 passed, mobile 89 passed,
  CommentsTest 5 passed; CommentsUiTest compiled only."
