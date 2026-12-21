-- A token for other apps carries how the session it was made in began:
-- with Tailscale, or with a provider reached over plain HTTP
-- (sessions.by_tailscale and by_plain_provider). Such a token ends when
-- its account is made an administrator.
ALTER TABLE compatibility_tokens ADD COLUMN by_tailscale INTEGER NOT NULL DEFAULT 0;
ALTER TABLE compatibility_tokens ADD COLUMN by_plain_provider INTEGER NOT NULL DEFAULT 0;
