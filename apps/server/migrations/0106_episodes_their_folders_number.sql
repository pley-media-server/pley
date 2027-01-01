-- An episode whose file has a short name now takes the number its own folder
-- gives (`Show.S01E02.720p-GROUP/show.102.mkv`). A `hinted` that no
-- `.plexmatch` file gives has the next scan put the files of episodes without
-- a number, and those below a folder that may have an episode's number in its
-- name, where they belong now, without reading them again, and clear it.
UPDATE media_files SET hinted = ''
WHERE hinted IS NULL AND EXISTS (
    SELECT 1 FROM items WHERE items.id = media_files.item_id AND items.kind = 'episode'
    AND (items.key LIKE 'episode:%:title:%'
         OR media_files.path GLOB '*[0-9][eExX][0-9]*[/\]*'
         OR media_files.path GLOB '*[0-9][ ._-]*[eE][0-9]*[/\]*'
         OR media_files.path GLOB '*[eE]pisode*[0-9]*[/\]*'));
