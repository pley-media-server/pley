-- The most an account's streams away from home take of the server's upload
-- together, in kbps. None: no limit of its own.
ALTER TABLE users ADD COLUMN remote_limit_kbps INTEGER;
