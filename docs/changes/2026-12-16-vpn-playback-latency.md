# Faster playback preparation on slow or flagged networks such as VPNs (M9)

- **Date:** 2026-12-16
- **PR:** #<number> <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android / shared engine (vendored yt-dlp-rs)
- **Status:** fixture/unit verified

## What it does
Videos and music on a VPN could take a long time to start. The full stream lookup asks several
YouTube clients one after another, each with a 12 s budget covering both connection setup and
reads, and there was no overall limit. This change:

- **Fails dead routes fast.** Connection setup (DNS, TCP, TLS) has its own 4 s budget
  (`HttpOptions::connect_timeout`, new and library-only). Slow but live reads get 20 s each, so
  large player scripts no longer time out on a slow link.
- **Caps a tap at 30 s.** A foreground resolve stops waiting after 30 s with a retryable "taking
  too long" error. The detached extraction keeps running and fills the stream cache, so Try
  again usually starts at once. Speculative warming has no deadline.
- **Skips a repeat visionos call.** When the quick visionos request answered "not playable"
  (often a bot check on a flagged VPN exit), full acquisition no longer asks visionos again,
  which saves one round trip. The client list is never emptied.
- **Keeps the player script on disk.** The public, versioned `/s/player/` JavaScript is kept on
  disk (`cache/player-js`, three files, 4 MiB each, six hours, atomic writes, URL re-checked on
  read). The first challenged video after a restart skips a 2–4 MiB download.
- **Reacts to network changes.** When the default network changes (a VPN connects or
  disconnects, or Wi-Fi hands over to mobile data), Android bumps the media route revision,
  cancels preloads and calls the new `network_changed` engine op. That op drops stream leases,
  which can be bound to the old exit IP, and pooled extractor clients. The first callback after
  registration, and the same network returning, do not count as a change.
- **Media requests try IPv4 first.** They use a 4 s connect timeout (was 8 s), and DNS results
  start with IPv4, then alternate families. A VPN that publishes AAAA records but drops IPv6 no
  longer costs a connect timeout per IPv6 address. IPv6-only networks are unchanged.
- **Timings are reported again.** `resolution_visitor_ms`, `resolution_player_ms` and
  `resolution_manifest_ms` were never reported: the engine read `vidcue_*` names while the
  extractor writes `ytui_*`. The full route now also reports `resolution_webpage_ms`,
  `resolution_clients_ms`, `resolution_js_ms`, `resolution_fallback_ms` and
  `resolution_requests`, so slow VPN resolves are visible in diagnostics.

Buffers and the media transport's identity encoding are unchanged
(see 2026-11-17-android-latency-pipelines.md and 2026-11-18-android-latency-experiments.md).

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Rust format | `cargo fmt --all -- --check`; `cargo fmt -- --check` in `vendor/yt-dlp-rs` | pass | unit |
| Engine lint | `cargo clippy -p vidcue-mobile --all-targets --locked -- -D warnings` | pass | unit |
| Engine tests | `cargo test -p vidcue-mobile --locked` | 61 + 17 + 1 + 13 passed, 2 ignored | unit |
| Deadline | `resolve_budget::tests::a_slow_foreground_resolve_fails_retryably_and_still_fills_the_cache` | pass | unit |
| Timing names | `resolve_budget::tests::engine_timings_use_the_names_the_extractor_actually_writes` | pass | unit |
| Network op | `format_tests::a_network_change_drops_stream_leases_and_pooled_clients` | pass | unit |
| Vendor lib tests | `cargo test --locked --lib` in `vendor/yt-dlp-rs` | 406 passed, 1 failed: `browser_cookies::saved_firefox_profiles_match_upstream`, which also fails on unmodified `main` because its `*.sqlite` fixture is gitignored and absent from fresh checkouts | unit |
| Vendor lint | `cargo clippy --all-targets --locked -- -D warnings` in `vendor/yt-dlp-rs` | only the existing `too_many_arguments` on `extract_acquired` (also on `main`; CI lints the workspace, which excludes `vendor/`) | unit |
| Connect budget | `http::tests::short_connect_timeout_ends_a_stalled_handshake_before_the_socket_timeout`, `a_slow_but_live_body_is_not_cut_by_a_short_connect_budget` | pass | loopback |
| visionos skip | `mobile_playback::unplayable_direct_response_does_not_ask_visionos_again_in_full_acquisition` | pass (`mobile_playback` 30 passed) | fixture |
| Disk player cache | `player_disk::tests::*`, `player_assets::tests::a_new_process_reuses_the_stored_player_without_downloading` | pass | unit |
| Android | `:app:compileDebugKotlin :app:compileDebugAndroidTestKotlin`, `PlaybackHttpTest`, `NetworkRoutesTest` | pass; `PlaybackHttpTest` 3, `NetworkRoutesTest` 1 | build/JVM |

## Not verified and limits
- `access_restrictions_report_the_reason_instead_of_retrying_native_clients` now expects 3
  requests instead of 4 for an access-restricted video. That is the visionos repeat this change
  removes; the reason-text assertions are unchanged.
- No VPN, emulator or physical-device measurement. How much faster a real flagged VPN exit gets
  has not been measured; use the new `resolution_*_ms` fields in diagnostics to measure it.
- Not done: running the independent `/player` client calls in parallel (recommendation 5 of the
  investigation). It would cut the full route further but changes request ordering and
  rate-limit exposure, so it is left for a separate change.
- A network change bumps the media revision, which cancels a `play` in flight. This is
  intended, since the old route is gone, but means a tap made during a VPN switch restarts.
- The 30 s deadline frees the screen, not the extractor slot. The blocking extraction still
  holds its slot until it finishes.

## For the plan and parity tables
- docs/android/VALIDATION.md: "2026-12-16 VPN latency: separate 4 s connect budget, 30 s
  retryable foreground resolve deadline, visionos not repeated, on-disk player JS, network
  change clears leases, IPv4-first media DNS, engine step timings restored. Unit/fixture
  verified; no VPN/device measurement yet."
