-- Accounts linked to a person on the server's tailnet (src/sign_in/tailscale.rs),
-- by the numeric id Tailscale's `whois` gives their user profile, never by a
-- login name, which is only shown. One person per account, one account per
-- person.
CREATE TABLE tailscale_links (
    id             INTEGER PRIMARY KEY,
    user_id        INTEGER NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    tailscale_user INTEGER NOT NULL UNIQUE,
    login_name     TEXT,
    created_at     INTEGER NOT NULL,
    last_used_at   INTEGER
);
