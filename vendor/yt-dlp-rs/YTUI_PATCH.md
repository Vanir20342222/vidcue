# ytui Android runtime adapter

Upstream: https://github.com/aagedal/yt-dlp-rs at
`f67d96bdf98c5b821d0c9bf6175d328a0fa8ceab`, under its Unlicense.
Production source, EJS licenses and upstream tests are retained.

The runtime adapter adds `set_embedded_js_evaluator` and the explicit
`ytui-android-js` runtime sentinel. An Android caller runs the original bounded
EJS batch in AndroidX JavaScriptSandbox, without network, cookie or host APIs.
The original batch validation still enforces response identity and size limits.
Desktop Node/Deno execution and explicit-runtime validation stay unchanged.

The callback must impose a deadline and isolate teardown. Android's bridge uses
15-second deadlines and a 256 MiB heap limit (128 MiB until 2026-12-19). This hook is not runtime discovery
and does not install any executable. Rebase/remove the patch when upstream
accepts an equivalent embeddable runtime API.

Fixture-only sanitization replaces Google's two public client keys in both saved
player scripts with inert, equal-length placeholders. This avoids publishing API
key matches in test assets; challenge algorithms and exact solution maps remain
unchanged. See `docs/SECURITY_REVIEW_2026-10-27.md` at the repository root for the
provenance review and precise historical scanner baseline.

M9 playback-latency follow-up also retains public, versioned HTTPS
`/s/player/` JavaScript in a bounded in-memory cache (three versions, 8 MiB,
six-hour lifetime, four MiB per response). Duplicate requests coalesce per URL;
independent versions never hold a global lock during HTTP I/O. Account/player
API replies, cookies and signed stream URLs are not stored in this cache.
Challenge algorithms and validation remain unchanged.

M9 live-playback follow-up permits on-air YouTube broadcasts only in the opt-in
playback extractor. It selects rolling HLS variants and leaves playlist refreshes
and segment loading to Media3. Live HTTPS sequence URLs are excluded, and their
advertised quality does not trigger VOD direct-format recovery. Initial playback,
audio playback, full reacquisition and alternative-client recovery are covered by
the offline `mobile_playback` suite. Upcoming/post-live processing and live
downloads remain unsupported; ordinary VOD/download extraction is unchanged.

M9 VPN-latency follow-up (2026-12-16): `HttpOptions::connect_timeout` (library
only) bounds DNS, TCP and TLS setup separately from `socket_timeout`, so a
blackholed route fails fast while slow but live reads keep their budget. When a
playback quick-path visionos response is answered but not playable, full
acquisition skips visionos instead of asking it again (never emptying the client
list). Playback reports per-step timings (`ytui_webpage_ms`, `ytui_clients_ms`,
`ytui_js_ms`, `ytui_fallback_ms`) and the extraction request count
(`ytui_requests`). `set_player_asset_cache_dir` adds an optional bounded disk copy
of the same public, versioned `/s/player/` JavaScript (three files, 4 MiB each,
six hours, atomic writes, URL re-checked on read). CLI/download behaviour is
unchanged when these options are unset.

M9 solver update (2026-12-19): the bundled EJS solver moves from 0.8.0 to 0.9.0
(hashes verified against yt-dlp 2026.12.12 `_builtin/vendor/_info.py`). 0.8.0
could not solve YouTube's current `tcl` player variants. The 0.9.0 esbuild bundles
resolve `meriyah`/`astring` via `require` and export `default`, so the batch
script uses upstream's `require` shim and `jsc.default(...)`. Batch validation
and limits are unchanged.

M9 player-variant follow-up (2026-12-19): `_construct_player_url`'s default
overrides for 8-digit STS players (`tcl`, `tv_tcl` for player 75013312) and an
STS matched to the solved player's family. Previously the 5-digit `main` player
was solved while the page's 8-digit STS was sent, and YouTube returned 403 for
every JS-dependent URL. 5-digit players keep `main` (upstream: `tv`).
