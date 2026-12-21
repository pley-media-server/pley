-- Whether a session's last confirmation (sessions.confirmed_at) was only
-- the word of a provider reached over plain HTTP, with the account's code
-- or not: anyone on the provider's network can give it, so it adds no
-- passkey and sets no PIN (src/api/sign_in.rs).
ALTER TABLE sessions ADD COLUMN confirmed_by_plain_provider INTEGER NOT NULL DEFAULT 0;
