# DC3 and DC8 queue size

Removed the 50-track per-requester and 500-track per-guild queue caps from the
shared player. The dashboard now shows and can operate on every queued song
and no longer offers the per-requester limit setting. The existing SQLite
schema keeps the legacy limit columns for compatibility.

The queue regression test adds 501 songs from a single requester in one batch
and checks that all of them are present. Playlist import still loads up to 200
tracks per link.

Deployed to Fabian CT 114. The Discord gateway reconnected and the public
dashboard smoke check verified the deployed assets. The bot suite passed
181 tests with one ignored.
