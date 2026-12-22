# Wait for stream links that YouTube holds back (M9)

- **Date:** 2026-12-22
- **PR:** #234
- **Milestone:** M9
- **Platforms:** Android
- **Status:** emulator verified, live

## What it does
Some songs that had to be unlocked took 12 seconds and longer to start. YouTube answers HTTP 403 for
some brand-new links and serves the very same link a moment later. The app treated that as a used-up
link and asked for a replacement, which YouTube held back as well. Now a new link is asked again every
0.4 s for up to 8 s before it is replaced. A link that has served, or is older than that, is still
replaced at once. This also helps the renewal of a stream that is refused midway (#216), because its
replacement is a new link.

## Evidence
`LiveSessionTest` is part of the change that makes songs follow each other without a gap (#235). The
live runs used a build with both changes.

| Check | Command or procedure | Result | Level |
| --- | --- | --- | --- |
| The same link starts to work | `LiveSessionTest#songsUnlockThroughTheSolver`, a refused link requested once a second | worked after 1774 and 2760 ms; the app was still not playing 20 s later | emulator, live |
| With the wait | the same test, ten requests | six unlocked, three of them held back for 1280-2365 ms; those played 2.4-3.6 s after the first request. YouTube asked for a sign-in for the other four | emulator, live |
| Unit tests | `StreamRenewalTest`: held-back link, link that stays refused, link that served before, cancelled loader | pass | unit |
| Android build | `:app:compileDebugAndroidTestKotlin :app:testDebugUnitTest :app:lintDebug` | pass; 412 unit tests, 0 failed, 7 skipped | unit |

## Not verified and limits
- Not run on a phone. How often YouTube holds links back there is unknown.
- Why YouTube holds a link back is not established. The extractor marks every link as available at
  once, where upstream yt-dlp computes a time.

## For the plan and parity tables
- docs/android/VALIDATION.md: "New stream links that YouTube refuses for a moment are asked again for
  up to 8 s before they are renewed. Emulator and live verified 2026-12-22."
