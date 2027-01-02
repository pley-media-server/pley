-- A part after the show's name now numbers an episode (`Show.Part05.mkv`,
-- `Show.Pt.IV.mkv`). As in 0106, a `hinted` that no `.plexmatch` file gives
-- has the next scan put the files of such episodes where they belong, without
-- reading them again, and clear it.
UPDATE media_files SET hinted = ''
WHERE hinted IS NULL
  AND (path LIKE '%part%' OR path LIKE '%pt%')
  AND EXISTS (
    SELECT 1 FROM items WHERE items.id = media_files.item_id AND items.kind = 'episode'
    AND items.key LIKE 'episode:%:title:%');
