-- Dashboard statistics: how far each finished item played, so listening time can be summed.
-- NULL for rows written before this migration and for items that never started.
ALTER TABLE history ADD COLUMN listened_ms INTEGER;
