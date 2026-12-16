# Library playlists open as Music or YouTube (M9)

- **Date:** 2026-12-16
- **PR:** #<number> <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** shared engine, Android
- **Status:** fixture/unit verified

## What it does
Before this change, every playlist in the Library opened as a YouTube video playlist. Now each one is either a YouTube Music playlist or a video playlist.
- Music playlists and saved albums have square covers and open through YouTube Music. Their rows are songs and play in the music player.
- Video playlists keep 16:9 covers and open the same way as before.
- When the account has both kinds, the Library "YouTube playlists" section shows a "Music" shelf and a "Videos" shelf.
- "Liked music" (`LM`) now sits next to "Liked videos" (`LL`) as its own section and overview tile.

How it works:
- **Classifier.** A pure rule set in `vidcue-core` (`playlist_catalog.rs`) classifies each playlist from its list id and YouTube Music's `pageType`.
- **Probe for `PL…` playlists.** A user playlist id has the same shape whether it was made in YouTube Music or on YouTube. For these, the engine fetches the first page once through the Music client (WEB_REMIX). It calls the playlist Music when most rows have the `musicVideoType` ATV or OMV. The probe is bounded to 24 playlists per call, 3 at a time, with a 15 s timeout each. Verdicts are cached in `playlist_catalogs.json` in the engine state folder. A failed probe leaves the playlist as a video playlist.
- **Storage.** The catalog is carried on the URL host (`music.youtube.com`). There is no new `MediaKind` variant and no new `Media` field, so stored queue, history and offline state stay compatible.
- **Routing.** The `browse` RPC accepts an optional `music` override. Kotlin `play()` and `navigate()` use it for Music collections opened outside the Music tab. The override is kept for continuations, retry and pull-to-refresh.

Classifier rules, in order:
1. Album: `MUSIC_PAGE_TYPE_ALBUM`/`AUDIOBOOK` page type, an `MPRE…` id or an `OLAK5uy_…` id.
2. Music: `LM`, `RDCLAK5uy_…`, `RDAMPL…` or `RDAMVM…`.
3. Video: `LL`, `WL`, `UU…` or `FL…`.
4. Music: any other `MUSIC_PAGE_TYPE_*` page type.
5. Otherwise: the client that listed the playlist decides.

`RDTMAK5uy_` and `RDAO` are deliberately left ambiguous until a captured fixture confirms them. Podcast `MPSP…` shows keep their previous handling.

The change rejects one signal: merging the ids from `FEmusic_liked_playlists`. Being listed in YouTube Music's library does not show where a playlist was made, because YouTube Music lists YouTube-made playlists too. Using it would also add a second library request on every visit.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Rust format | `cargo fmt --all -- --check` | pass | unit |
| Clippy | `cargo clippy -p vidcue-core/-p vidcue-providers/-p vidcue-mobile --all-targets --locked -- -D warnings` | pass | unit |
| Classifier table, URLs, row majority | `cargo test -p vidcue-core --locked` (`playlist_catalog::tests`, 3 tests) | pass | unit |
| Lockup and `musicTwoRowItemRenderer` fixtures (kind and host, page type on two link paths) | `cargo test -p vidcue-providers --locked` (`library_playlists_carry_their_catalog_on_kind_and_host`) | pass (148 passed, 4 ignored) | fixture |
| Probe through WEB_REMIX on a loopback server: verdicts, no retry after a failure, persistence, corrupt file | `playlist_catalogs::tests` (2 tests) | pass | fixture |
| Engine reads cached verdicts from the state folder without network | `cargo test -p vidcue-mobile --locked` (`library_playlist_verdicts_are_read_from_the_state_folder_without_network`) | pass | unit |
| Kotlin compile | `gradlew :app:compileDebugKotlin :app:compileDebugAndroidTestKotlin` | pass | build |
| Routing, shelves, verdict patching (Robolectric) | `gradlew :app:testDebugUnitTest` (incl. `PlaylistCatalogsTest`, 4 tests) | pass (372 tests, 7 skipped, 0 failures) | unit |

## Not verified and limits
- **No live account checks.** Nothing has been run against a live signed-in account, an emulator or a physical device.
- **Probe heuristic not confirmed on real data.** The ATV/OMV majority comes from how YouTube Music labels rows. It has not been checked against a captured, sanitized `FEplaylist_aggregation` or WEB_REMIX playlist response.
- **Music videos can count as Music.** A YouTube-made playlist made mostly of official music videos is classified as Music.
- **Unconfirmed id coverage.** It is not known whether `FEplaylist_aggregation` lists `LM` or `OLAK5uy_` albums. If it does, the rules cover them.
- **Probed playlists can move on first visit.** A playlist judged by the probe first appears under "Videos" and moves to "Music" when its verdict arrives. This happens once; later visits read the cache.
- **Probe needs the account.** The probe uses the account session through the Music client. Private playlists that YouTube Music refuses fall back to video.
- **Desktop not updated.** `apps/desktop/src/ui/library_local.rs` still opens library feeds with `music=false`. Desktop parity is optional and was left out. Desktop gets the classifier through the shared parser, so Music-classified cards now carry `music.youtube.com` URLs there too.

## For the plan and parity tables
- PARITY (Android Library): "YouTube playlists are split into Music and Videos. Music playlists and albums open through YouTube Music and play as songs. Liked music sits next to Liked videos. Fixture/unit verified on 2026-12-16; live account check pending."
- VALIDATION: "Playlist catalog classifier, WEB_REMIX probe and verdict cache: fixture verified (`playlist_catalog`, `playlist_catalogs`, `PlaylistCatalogsTest`)."
