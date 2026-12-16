# Android UI consistency pass (M9)

- **Date:** 2026-12-16
- **PR:** #<number> <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android
- **Status:** fixture/unit verified

## What it does
Screens that showed the same thing in different ways now share one treatment, using the design
tokens instead of numbers repeated on each screen. Text stays minimal and in sentence case.

- **Artwork.** Feed, shelf, Now Playing, Jam, Devices, Stats, Social and For you artwork use one
  radius (`MediaTokens.feedArt`). Row thumbnails use `MediaTokens.thumb` and one size pair
  (`rowThumbVideo` 104dp / `rowThumbSquare` 56dp), so queue, history and list rows match.
  Bottom scrims over artwork use `MediaTokens.artScrim`.
- **Headings.** Movie and Downloads section titles use `ShelfHeading`. The "PLAYING FROM …"
  caption and the "SERIES" badge are sentence case; the badge is the shared `ArtworkBadge`.
  Up next and the shell titles are marked as headings for accessibility.
- **Actions.** Main actions use the page-ink `Inverse` fill everywhere: movies, the movie link
  sheet, the app update card and the player. Over video, the new `OnVideo` style keeps white on
  black in every theme. Accent `Primary` is kept for onboarding. Retry is "Try again" with the
  refresh glyph on every screen (it was "Retry title" and "Retry search"). Secondary and
  destructive movie actions use `SecondaryAction` and `QuietAction`.
- **Errors and empty states.**
  - Inline errors use one `ErrorLine` (moved to `DesignSystem.kt`) with stable test tags:
    `player-error`, `movie-error`, `movie-title-error`, `movie-search-error`,
    `movie-link-error`.
  - Empty states keep their icon and title but drop the explanatory sentence; for example,
    "Nothing queued" replaces "Nothing queued yet. Add videos from the menu on any card."
  - The offline "no matches" state is the shared `EmptyMediaState`.
  - Movie loading shows a spinner instead of the "Loading seasons and title details…" text.
- **Search fields.** The offline library filter now matches the main `SearchField`: the same
  filled shape and focus fill, with no outline.
- **Floating bars.** The dock, mini player, notices and the offline selection bar share one
  elevation (`MediaTokens.floatingShadow`). The selection bar uses the bottom-bar radius.
- **Tablet sidebar.** "YOUR ACTIVITY" is now "Your activity" in `titleSmall`. Activity rows use
  the same icon size, gutter and spacing as the destinations above them. The row radius is the
  `medium` token (still 12dp). Transfer retry and restart use the refresh glyph, not repeat.
- **Stats.** The big number uses `displaySmall`, which is defined in the app type scale; the old
  `displayMedium` fell back to the platform face.
- **Tokens.**
  - Icon sizes: `iconXs`, `iconSm`, `icon`, `iconLg`.
  - `listEnd` for the space after the last row.
  - `chromeWash`, replacing a hard-coded violet.
  - The app bar mark no longer overrides `titleLarge`'s size and weight.
  - The 16dp page gutter uses `MediaTokens.textInset` everywhere.

No layout structure, navigation, test tag or Rust code changed.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Kotlin compile | `gradlew :app:compileDebugKotlin :app:compileDebugAndroidTestKotlin` | pass | build |
| Unit tests | `gradlew :app:testDebugUnitTest` | 368 passed, 7 skipped, 0 failures | Robolectric |
| Text used by tests | searched `androidTest/` and `test/` for every changed or removed string | no matches | review |

## Not verified and limits
- Nothing has been checked visually. No emulator or device screenshots have been taken, and
  `ContrastUiTest`, `NativeUiTest` and `CardInformationUiTest` have been compiled but not run.
  The `OnVideo` pill and the shorter empty states need a look in light and dark themes and on a
  tablet.
- Follow-up audit items not done here: icon-size tokens are not yet used in every file, the
  remaining hard-coded font sizes in the player overlays are unchanged.

## For the plan and parity tables
- docs/android/VALIDATION.md: "2026-12-16 UI consistency pass: shared artwork radii, headings,
  action fills, retry, inline errors, empty states, search field and floating-bar elevation;
  compile and 368 unit tests pass; visual/emulator review pending."
