-- What `.plexmatch` files say (src/library/plexmatch.rs). `hinted` is the
-- season and episode they give a file (`S01E02`) when its names alone would
-- make it another: a scan that finds them saying something else puts the file
-- where it belongs without reading it again. `item_nfo.plexmatch` is which
-- show they say a show is, as JSON; its ids are among `ids`, over the NFO
-- file's.
ALTER TABLE media_files ADD COLUMN hinted TEXT;
ALTER TABLE item_nfo ADD COLUMN plexmatch TEXT;
