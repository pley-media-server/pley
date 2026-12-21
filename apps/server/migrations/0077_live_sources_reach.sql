-- The host of this network a Live TV source's address, and its guide's,
-- are on, which Live TV may reach (src/livetv/reach.rs): decided as an
-- administrator saves the source, so a playlist that fills in the guide, or
-- a provider's name that later resolves here, adds none. '' for a host on
-- the internet. NULL for a source saved before, or a name that couldn't be
-- looked up then: decided as the server next starts or the source is saved.
ALTER TABLE live_sources ADD COLUMN url_inside TEXT;
ALTER TABLE live_sources ADD COLUMN guide_inside TEXT;
