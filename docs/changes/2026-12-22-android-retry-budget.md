# Android: radio and long videos keep recovering (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android
- **Status:** unit verified

## What it does
A radio station or live stream got three reconnects for as long as it played, and a video three renewed
addresses plus one full refresh. After a few drops, even hours apart, playback stopped for good. Five
minutes of playback now restore the reconnects and the refresh, and address renewals are counted per
10 minutes. Streams that fail again at once still stop as quickly as before.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| Renewal window, healthy-run rule | `:app:testDebugUnitTest --tests '*StreamRenewalTest' --tests '*PlaybackPolicyTest'` | pass (in the full unit test run) | unit |
| Android build and unit tests | `:app:compileDebugKotlin :app:compileDebugAndroidTestKotlin :app:testDebugUnitTest` | build successful; 410 total, 0 failed, 7 skipped | unit |

## Not verified and limits
- The counter resets inside `PlaybackService` were compiled, not exercised on an emulator or phone.

## For the plan and parity tables
- docs/android/VALIDATION.md: "2026-12-22 retry budgets renew after 5 min of playback; stream renewals are limited per 10 min (unit verified)."
