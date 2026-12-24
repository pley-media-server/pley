-- Sessions begun by signing in with Tailscale (src/sign_in/tailscale.rs),
-- those switched to from one, the apps allowed from one and the tokens for
-- other apps made in one: whoever reaches a linked device is signed in as
-- its owner, so none of them acts as an administrator. They don't switch to
-- an administrator's profile, and end when their account is made one.
ALTER TABLE sessions ADD COLUMN by_tailscale INTEGER NOT NULL DEFAULT 0;
ALTER TABLE app_grants ADD COLUMN by_tailscale INTEGER NOT NULL DEFAULT 0;
ALTER TABLE compatibility_tokens ADD COLUMN by_tailscale INTEGER NOT NULL DEFAULT 0;
