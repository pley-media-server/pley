-- The OpenID Connect provider people may sign in with (src/sign_in/provider.rs):
-- one, its client secret sealed with a key derived from secret.key, NULL for
-- a public client.
CREATE TABLE sign_in_provider (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    name          TEXT NOT NULL,
    issuer        TEXT NOT NULL,
    client_id     TEXT NOT NULL,
    client_secret TEXT,
    enabled       INTEGER NOT NULL DEFAULT 1
);

-- Accounts linked to someone at the provider, by its issuer and the subject
-- it names them by, never by an e-mail address or a name. `shown_as` is what
-- the person is called there, only shown to them.
CREATE TABLE provider_links (
    id           INTEGER PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    issuer       TEXT NOT NULL,
    subject      TEXT NOT NULL,
    shown_as     TEXT,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    UNIQUE (issuer, subject),
    UNIQUE (user_id, issuer)
);
