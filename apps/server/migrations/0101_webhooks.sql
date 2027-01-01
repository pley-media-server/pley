-- Webhooks: addresses Pley tells what happens on it (src/webhooks). The
-- address, the signing secret and the extra headers are sealed with a key
-- derived from secret.key, as two-step sign-in's secrets are: services put
-- their key in the address (Discord, Slack), and a copy of the database or
-- its backups mustn't hand those out.
--
-- AUTOINCREMENT: an id is never used again, so what was sealed for a webhook
-- removed can't be opened as another's, and the log's order is the order of
-- what happened.
CREATE TABLE webhooks (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    name            TEXT    NOT NULL,
    -- pley, discord, slack, telegram, ntfy or gotify: what the body is.
    format          TEXT    NOT NULL,
    -- The whole address, host included: some services put their key in
    -- the host name (a Pipedream endpoint's).
    url             TEXT    NOT NULL,
    secret          TEXT    NOT NULL,
    -- The secret before the last rotation, which signs too until
    -- `previous_until` (unix seconds), so a receiver can be moved over.
    previous_secret TEXT,
    previous_until  INTEGER,
    -- Sealed JSON: [[name, value], …]. NULL: none.
    headers         TEXT,
    -- JSON arrays: the events it is sent, and the libraries and accounts it
    -- is limited to (NULL: all of them).
    events          TEXT    NOT NULL,
    library_ids     TEXT,
    user_ids        TEXT,
    enabled         INTEGER NOT NULL DEFAULT 1,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

-- What was sent to each webhook, and what waits to be: the queue and the
-- log the settings show. A webhook keeps its last deliveries only.
CREATE TABLE webhook_deliveries (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    webhook_id  INTEGER NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    -- The `webhook-id` header: the same at every attempt.
    message_id  TEXT    NOT NULL,
    event       TEXT    NOT NULL,
    -- The webhook's format the body was made for, and whose and which
    -- library's it is (none: no one's, no library's): one the webhook no
    -- longer takes once it is changed isn't sent.
    format      TEXT    NOT NULL,
    user_id     INTEGER,
    library_id  INTEGER,
    -- One line saying what happened, for the log.
    summary     TEXT    NOT NULL,
    body        TEXT    NOT NULL,
    test        INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    -- pending, delivered or failed.
    state       TEXT    NOT NULL,
    attempts    INTEGER NOT NULL DEFAULT 0,
    -- When a pending one is sent next (unix seconds).
    next_at     INTEGER,
    -- The last attempt: its HTTP status, what went wrong (JSON) and how
    -- long it took.
    status      INTEGER,
    error       TEXT,
    duration_ms INTEGER,
    done_at     INTEGER
);
-- How far each library's titles were told of: the last ids given to items and
-- files then. Titles a scan had added when the server stopped are told of by
-- the next one.
CREATE TABLE webhook_marks (
    library_id INTEGER PRIMARY KEY REFERENCES libraries(id) ON DELETE CASCADE,
    item       INTEGER NOT NULL,
    file       INTEGER NOT NULL
);
CREATE INDEX webhook_deliveries_due ON webhook_deliveries(next_at) WHERE state = 'pending';
CREATE INDEX webhook_deliveries_of ON webhook_deliveries(webhook_id, id);
