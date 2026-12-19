# Short coded playback errors on Android (M9)

- **Date:** 2026-12-19
- **PR:** see the PR that adds this note
- **Milestone:** M9
- **Platforms:** Android / shared engine
- **Status:** fixture/unit verified

## What it does
Android no longer shows raw extractor diagnostics as error text. The engine's
`mobile_error` reply (`crates/vidcue-mobile/src/user_error.rs`) classifies the cleaned error
and returns a short fixed message with a stable code:

| Code | Message | Retryable |
| --- | --- | --- |
| `extraction_solver` | This video couldn't be unlocked. Try again, or update Android System WebView. | yes |
| `extraction_formats` | YouTube didn't offer a playable stream. Try again later. | yes |
| `network` | Network problem. Check your connection and try again. | yes |
| `unavailable` | This video isn't available. | no |
| `provider_rejected` | YouTube rate limit. Wait a few minutes, then try again. / YouTube blocked this network. Try again later, or sign in. | no (unless the provider sent a `FeedRetry`) |
| `native_failed` | Native operation failed (panic in an engine task) | no |
| `anonymous_home_empty`, `auth_required`, `consent_required` | unchanged | unchanged |

Anything else keeps the code `provider_error` and the cleaned text, as before. This
includes the extractor's own short playability messages such as "This video is private…".
The cleaned original text is now in a new `detail` field of the error reply, so it stays
available for diagnostics. Health reports still classify the raw error in
`sync_bridge::health_resolve`, which does not change.

A panic in the extractor's blocking task (a tokio `JoinError` with "task N panicked with
message …") now returns "Native operation failed" with no `detail`. This matches the
request-thread panic path and the panic hook's redaction. Consent detection now matches the
provider's real consent/redirect phrases ("requires browser consent", consent hosts, "F2 →
Account", "vidcue auth"). An "F2" inside an ID or a title no longer sends the user to sign in.

Kotlin is unchanged. Feed loads (`RustRepository.navigate`) now auto-retry `network` and
extraction errors up to 3 times with the existing 2/4/8 s backoff. Playback resolve
(`PlaybackService.rpc`) shows the short message. The rate-limit message keeps the phrase
"rate limit", because `PreparationPolicy.rateLimited` matches it for cooldowns in
`PlaybackService` and `PrepareWorker`.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Classifier tests: beta.17 solver text, formats without solver wording, timeout/reset/DNS, removed video, panic `JoinError`, "F2" in an ID, real consent redirect, rate limit vs IP block | `cargo test -p vidcue-mobile --locked -j2` | see PR | fixture/unit |

## Not verified and limits
- Not checked on an emulator or a device. The beta.17 notice was not reproduced live.
- Messages are matched by text. A new extractor wording falls back to `provider_error` with the cleaned text.
- Kotlin does not read `detail` yet. It is in the reply for diagnostics, but no screen shows it.

## For the plan and parity tables
- docs/android/PARITY.md, error handling: "Engine errors reach Android as short fixed messages
  with stable codes (`extraction_solver`, `extraction_formats`, `network`, `unavailable`,
  `provider_rejected`, `native_failed`, plus the account codes). Raw diagnostics stay in
  `detail`. Fixture/unit verified 2026-12-19."
