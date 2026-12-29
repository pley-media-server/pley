-- Probes now read where a video's picture and each sound end, which may be
-- before the file says it does (a late subtitle makes it longer): a stream
-- ends with the last of them. The next scan probes videos again to find that.
-- (Not `.strm` files, whose media is looked at when they are opened.)
UPDATE media_files SET probed = 0
WHERE probed = 1 AND media_info IS NOT NULL AND video_codec IS NOT NULL
  AND link_key IS NULL AND container IS NOT 'strm';
