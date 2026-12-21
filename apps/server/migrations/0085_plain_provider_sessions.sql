-- Sessions begun by signing in with a provider reached over plain HTTP
-- (src/sign_in/provider.rs), and those switched to from one: anyone on the
-- provider's network can answer for it, so such a session doesn't switch to
-- an administrator's profile, and goes when its account is made an
-- administrator.
ALTER TABLE sessions ADD COLUMN by_plain_provider INTEGER NOT NULL DEFAULT 0;
