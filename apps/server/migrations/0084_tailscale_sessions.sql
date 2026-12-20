-- Sessions begun by signing in with Tailscale (src/sign_in/tailscale.rs),
-- and those switched to from one: whoever reaches a linked device is
-- signed in as its owner, so such a session doesn't switch to an
-- administrator's profile with only its PIN, and goes when its account is
-- made an administrator.
ALTER TABLE sessions ADD COLUMN by_tailscale INTEGER NOT NULL DEFAULT 0;
