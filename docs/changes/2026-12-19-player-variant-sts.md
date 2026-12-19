# Solve the player variant YouTube encrypts stream URLs for (M9)

- **Date:** 2026-12-19
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** shared engine (Android and desktop native extraction)
- **Status:** fixture/unit verified; host live check (stream byte fetch)

## What it does
YouTube's watch page now names an 8-digit-STS player (`player_es6_tcl`, STS `20802001`).
The extractor always solved challenges with the 5-digit `player_ias` variant while sending
the page's 8-digit STS. The two variants of one player give different n/signature
solutions, so every URL that needed JS came back **HTTP 403**, even after the EJS 0.9.0
update (#210). The extractor now follows upstream yt-dlp 2026.12.12's default variant
choice for 8-digit players (`tcl`; `tv_tcl` for player `75013312`). It sends an STS from
the same family as the solved player, reading it from that player's JS when the configured
STS doesn't match. 5-digit players keep this crate's `main` variant (upstream uses `tv`
there). Unknown variants are kept as served.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Before (main `d290368`) | `yt-dlp-rs --js-runtimes node -g -f bestaudio`, then `curl -r 0-199999` on the URL | HTTP 403 (default and `tv_samsung` clients) | host live |
| Upstream reference | yt-dlp 2026.12.12, same video and fetch | HTTP 206 | host live |
| After | same fetch, default/`tv_samsung` clients, audio and ≤1080 video, three videos | HTTP 206 wherever the CDN host was reachable; two hosts timed out on connect from this VM, as they also did for upstream yt-dlp | host live |
| Node heap check, `ias_tcl` player | `node --max-old-space-size=N` on the EJS batch | fails at 96/128, solves at 160/192/256 | host |
| Variant mapping and STS family | `cargo test --lib player_variant` | 2 tests pass | unit |
| yt-dlp-rs suite | `cargo test --no-fail-fast` | all pass except the two Firefox-cookie tests that fail on `main` too | unit |

## Not verified and limits
- Not run on Android or an emulator. The AndroidX sandbox isolate heap cap is raised from
  128 to 256 MiB (`ScriptRuntime.java`): in Node, solving the current `ias_tcl` player
  (about 3.4 MB) runs out of heap at 128 MiB old-space and succeeds at 160 MiB. Device
  memory use and solve time are not measured.
- One player URL is still used per extraction; upstream keeps one per client and forces
  `tcl` for `tv`/`tv_downgraded`/`tv_simply`, which are not default clients here.

## For the plan and parity tables
- VALIDATION: "Native extraction solves the STS family YouTube encrypts URLs for
  (`tcl` for 8-digit STS); host live byte fetch 206, Android pending."
