-- Shows a person marked watched, whole or a season of them, until they play
-- an episode again: they are done with it, so no episode seen before comes
-- next (docs/API.md, "Continue Watching"). The episodes' dates don't tell,
-- since those watched before keep theirs.
CREATE TABLE shows_marked_watched (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, item_id)
) WITHOUT ROWID;
CREATE INDEX shows_marked_watched_item ON shows_marked_watched(item_id);

-- Marking gave every episode the same date until now. Where two share a
-- show's latest, that is what was done last.
INSERT INTO shows_marked_watched (user_id, item_id)
SELECT s.user_id, e.grandparent_id
FROM user_item_state s
JOIN items e ON e.id = s.item_id AND e.kind = 'episode' AND e.grandparent_id IS NOT NULL
JOIN (SELECT l.user_id, i.grandparent_id AS show_id, MAX(l.last_played_at) AS latest
      FROM user_item_state l JOIN items i ON i.id = l.item_id
      WHERE i.kind = 'episode' AND i.grandparent_id IS NOT NULL
      GROUP BY l.user_id, i.grandparent_id) d
  ON d.user_id = s.user_id AND d.show_id = e.grandparent_id AND d.latest = s.last_played_at
WHERE s.watched = 1
GROUP BY s.user_id, e.grandparent_id
HAVING COUNT(*) > 1;
