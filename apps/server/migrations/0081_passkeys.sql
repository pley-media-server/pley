-- Passkeys (src/sign_in/passkeys.rs): a credential's id, unique across the
-- server, its public key as COSE, the host it was made at (its RP ID), its
-- counter and backup flags.
CREATE TABLE passkeys (
    id              INTEGER PRIMARY KEY,
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    credential_id   BLOB NOT NULL UNIQUE,
    public_key      BLOB NOT NULL,
    algorithm       INTEGER NOT NULL,
    rp_id           TEXT NOT NULL,
    sign_count      INTEGER NOT NULL DEFAULT 0,
    backup_eligible INTEGER NOT NULL,
    backed_up       INTEGER NOT NULL,
    name            TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    last_used_at    INTEGER
);
CREATE INDEX passkeys_user ON passkeys (user_id);

-- What a passkey names its account by (32 random bytes), made when the
-- first one is added.
ALTER TABLE users ADD COLUMN passkey_handle BLOB;
