-- Live TV sources of kind 'stalker': a Stalker (Ministra) portal, which knows
-- an account by the MAC address of its box. Empty for other kinds.
ALTER TABLE live_sources ADD COLUMN mac TEXT NOT NULL DEFAULT '';
