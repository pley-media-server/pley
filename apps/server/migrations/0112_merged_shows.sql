-- Shows matched to the same title are one show now, as movies are (see
-- `library::merge`), and those that fixing its match let go are kept apart
-- from it in the same table.
ALTER TABLE movies_apart RENAME TO titles_apart;
DROP INDEX movies_apart_item;
CREATE INDEX titles_apart_item ON titles_apart(item_id);

-- The ids that the folders of the shows merged into a show had then
-- (`tvdb:123456`), and those of their matches. A folder whose ids since say
-- that it is another title leaves the show (see `library::shows`).
CREATE TABLE merged_ids (
    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    id      TEXT    NOT NULL,
    PRIMARY KEY (item_id, id)
) WITHOUT ROWID;
