-- Since migration 0106, bonus material in an episode's own folder
-- (`Show.S01E02.720p-GROUP/Making Of.mkv`) was taken for the episode, and the
-- files in a folder of three episodes (`S01E01-02-03`) for the first. As
-- there, a `hinted` that no `.plexmatch` file gives has the next scan put them
-- where they belong, without reading them again, and clear it. Every file of
-- such an episode is marked, for the episode to have its own file's length.
UPDATE media_files SET hinted = ''
WHERE hinted IS NULL AND item_id IN (
    SELECT files.item_id FROM media_files AS files JOIN items ON items.id = files.item_id
    WHERE items.kind = 'episode'
    AND (files.path LIKE '%making%of%' OR files.path LIKE '%behind%the%scenes%'
         OR files.path LIKE '%deleted%scene%' OR files.path LIKE '%gag%reel%'
         OR files.path LIKE '%featurette%' OR files.path LIKE '%blooper%'
         OR files.path LIKE '%outtake%' OR files.path LIKE '%trailer%'
         OR files.path GLOB '*[0-9][eExX][0-9]*-[0-9][0-9]-[0-9][0-9]*[/\]*'));
