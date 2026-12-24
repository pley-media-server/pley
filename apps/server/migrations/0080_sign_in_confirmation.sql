-- When the person using a session last confirmed who they are (their
-- password and code, or a passkey): adding or removing a way to sign in
-- takes one within the last minutes (src/sign_in).
ALTER TABLE sessions ADD COLUMN confirmed_at INTEGER;
