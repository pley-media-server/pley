-- An app carries how the session that allowed it began: with Tailscale, or
-- with a provider reached over plain HTTP (sessions.by_tailscale and
-- by_plain_provider). Such an app doesn't switch to an administrator's
-- profile either, and ends when the profile it is on, or who allowed it, is
-- made an administrator.
ALTER TABLE app_grants ADD COLUMN by_tailscale INTEGER NOT NULL DEFAULT 0;
ALTER TABLE app_grants ADD COLUMN by_plain_provider INTEGER NOT NULL DEFAULT 0;
