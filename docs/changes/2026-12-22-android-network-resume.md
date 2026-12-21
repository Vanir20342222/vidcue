# Android: music continues when the network returns (M9)

- **Date:** 2026-12-22
- **PR:** <!-- add once the PR exists -->
- **Milestone:** M9
- **Platforms:** Android
- **Status:** unit verified

## What it does
When the network was gone for more than a few seconds (a tunnel, a lift, a slow change from Wi-Fi to
mobile data), playback stopped with an error until someone tapped Play. It now continues by itself at
the same position when a network returns within 10 minutes. Live streams rejoin at the live edge. It
only happens for network failures of something that was playing, once per failure, and never after a
pause, a stop or another choice.

## Evidence
| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| When playback continues | `:app:testDebugUnitTest --tests '*NetworkResumeTest'` | pass (in the full unit test run) | unit |
| Android build and unit tests | `:app:compileDebugKotlin :app:compileDebugAndroidTestKotlin :app:testDebugUnitTest` | build successful; 412 total, 0 failed, 7 skipped | unit |

## Not verified and limits
- Not run on an emulator or phone. With the app in the background, Android may still end the stopped service before the network returns.

## For the plan and parity tables
- docs/android/VALIDATION.md: "2026-12-22 playback stopped by a lost network continues when one returns within 10 min (unit verified; no device run)."
