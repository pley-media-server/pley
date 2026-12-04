-- Transcoders on other computers, which convert video beside the server's
-- own (src/transcoders.rs). `token` is sealed with a key derived from the
-- server's secret.key, for its row: a copy of the database opens none.
-- `position` is the order new video conversions are offered in.
-- `max_streams` 0 means as many as the transcoder takes itself. `paths` is
-- a JSON list of {from, to}: the server's folders as the transcoder's
-- computer names them. An id is never given twice: streams and sealed
-- tokens are a transcoder's by its id.
CREATE TABLE transcoders (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL,
    url         TEXT    NOT NULL UNIQUE,
    token       TEXT    NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1,
    position    INTEGER NOT NULL,
    max_streams INTEGER NOT NULL DEFAULT 0,
    hwaccel     TEXT    NOT NULL DEFAULT 'auto',
    paths       TEXT    NOT NULL DEFAULT '[]',
    created_at  INTEGER NOT NULL
);
