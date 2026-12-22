# M4/M5/M9 desktop autoplay after playback ends

The desktop player stored the current load generation as handled before the
file played. mpv assigned that same generation to completion and failure
notifications, so the player skipped both. Notifications now have their own
sequence. The player only acts on notifications for the current playback
request, and a pending Next response expires when the selection changes.

The regression test uses generated local media, embedded libmpv and null audio.
It checks that a finished video starts the manual queue entry first and that
the finished song then starts the next item from the active list.

`cargo test --locked --offline -p vidcue-desktop` passed with 137 tests and
four ignored. Live YouTube recommendations were outside this offline check.
