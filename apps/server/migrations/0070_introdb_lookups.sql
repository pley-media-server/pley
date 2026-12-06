-- What TheIntroDB answered for a file's episode (docs/API.md, "Intro and
-- credits detection"): its segments are the episode's rather than the file's,
-- so a file analyzed again after a newer detection, or a changed one, reuses
-- the answer instead of asking again. Kept a month, then asked again.
CREATE TABLE introdb_lookups (
    file_id          INTEGER PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    fetched_at       INTEGER NOT NULL,
    -- 'found': it has segments; 'none': it knows the episode and has none;
    -- 'unknown': it doesn't know it (404), which another id might.
    status           TEXT    NOT NULL CHECK (status IN ('found', 'none', 'unknown')),
    intro_start_ms   INTEGER,
    intro_end_ms     INTEGER,
    credits_start_ms INTEGER,
    -- NULL: the credits run to the end of the file.
    credits_end_ms   INTEGER
);
