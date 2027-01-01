-- Probes took a video's picture and sound to end too early now and then, or
-- didn't find where, when ffprobe stopped reading before the file's end: a
-- stream ended there. The next scan probes again the videos that one of
-- these may be wrong for, as it isn't within half a second of how long the
-- file is.
UPDATE media_files SET probed = 0
WHERE probed = 1 AND video_codec IS NOT NULL AND link_key IS NULL AND container IS NOT 'strm'
  AND CASE WHEN json_valid(media_info) THEN
    json_extract(media_info, '$.ends_read') = 1 AND EXISTS (
      SELECT 1 FROM json_each(media_info, '$.streams') AS stream
      WHERE json_extract(stream.value, '$.kind') IN ('video', 'audio')
        AND coalesce(json_extract(stream.value, '$.ends_ms'), 0)
          < json_extract(media_info, '$.duration_ms') - 500
    )
  END;
