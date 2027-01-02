-- When an album without a cover is asked for one at the Cover Art Archive
-- again. NULL: at the next scan of its library, as for the albums whose
-- download failed before this was kept.
ALTER TABLE items ADD COLUMN cover_due_at INTEGER;
