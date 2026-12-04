-- What a library's episodes and movies hide of themselves: as Settings →
-- Spoilers says of new titles ('default'), only those hidden by hand
-- ('never'), new ones ('new'), or every one ('always').
ALTER TABLE libraries ADD COLUMN spoilers TEXT NOT NULL DEFAULT 'default'
    CHECK (spoilers IN ('default', 'never', 'new', 'always'));
