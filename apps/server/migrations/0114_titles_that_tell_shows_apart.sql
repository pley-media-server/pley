-- The titles that a source gave a show with an id (`tvdb:123456`) and that end
-- in what it tells them apart by, like "The Lantern (US)". Two shows kept apart
-- by that stay so when another source or metadata language leaves it out (see
-- `library::shows`).
CREATE TABLE source_titles (
    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    id      TEXT    NOT NULL,
    title   TEXT    NOT NULL,
    PRIMARY KEY (item_id, id, title)
) WITHOUT ROWID;

-- Those the shows have now, before a refresh can replace them: what the source
-- gave under an edit, where that is known, and none that an NFO file gives.
-- TheTVDB is the source that has most of them.
INSERT OR IGNORE INTO source_titles (item_id, id, title)
SELECT show, id, title FROM (
    SELECT i.id AS show,
           COALESCE('tvdb:' || i.tvdb_id, 'tvmaze:' || i.tvmaze_id, 'tmdb:' || i.tmdb_id) AS id,
           CASE WHEN o.item_id IS NOT NULL THEN d.value
                WHEN c.value = 'title' THEN i.title
                ELSE i.original_title END AS title,
           CASE WHEN json_valid(n.fields) THEN json_extract(n.fields, '$.' || c.value) END AS nfo
    FROM items i JOIN json_each('["title", "original_title"]') c
    LEFT JOIN item_overrides o ON o.item_id = i.id AND o.field = c.value
    LEFT JOIN item_defaults d ON d.item_id = i.id AND d.field = c.value
    LEFT JOIN item_nfo n ON n.item_id = i.id
    WHERE i.kind = 'show' AND i.metadata_at > 0
)
WHERE id IS NOT NULL AND nfo IS NULL AND length(title) <= 500 AND (title LIKE '%(%)' OR title LIKE '%（%）');
