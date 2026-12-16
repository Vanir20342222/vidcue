-- Saved playlists show cover art like the queue does.
ALTER TABLE playlist_items ADD COLUMN artwork_url TEXT;
