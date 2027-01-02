-- Libraries whose files were scanned, their titles' details still to fetch:
-- another library's may come first, and a server that stops meanwhile
-- fetches them when it starts again.
ALTER TABLE libraries ADD COLUMN details_pending INTEGER NOT NULL DEFAULT 0;
