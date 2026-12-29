-- Title logos: a movie's or show's title drawn as a picture (a see-through
-- PNG or WebP), shown in place of the plain title. `logo` is a stored
-- reference as `poster` is; `logo_aspect` its width over its height, so that
-- apps make room for it before it loads; `logo_at` when one was last looked
-- for, so that items matched before logos were fetched are looked up once.
ALTER TABLE items ADD COLUMN logo TEXT;
ALTER TABLE items ADD COLUMN logo_aspect REAL;
ALTER TABLE items ADD COLUMN logo_at INTEGER;

-- A new logo is measured again (logos::measure), whichever way it came: a
-- scan, a hand edit or a local file.
CREATE TRIGGER items_logo_changed AFTER UPDATE OF logo ON items
WHEN NEW.logo IS NOT OLD.logo
BEGIN
    UPDATE items SET logo_aspect = NULL WHERE id = NEW.id;
END;

CREATE INDEX items_logo_unmeasured ON items (id) WHERE logo IS NOT NULL AND logo_aspect IS NULL;
