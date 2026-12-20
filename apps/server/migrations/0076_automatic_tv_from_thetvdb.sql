-- Automatic takes TV shows from TheTVDB, with Pley's own key, where it took
-- them from TVmaze: when no TMDB or TheTVDB key was set. On such a server
-- every show is fetched again at the next scan, as when an administrator
-- changes the source. Settings that can't be read are the defaults, which
-- were TVmaze's too.
UPDATE items SET metadata_at = NULL
WHERE kind = 'show' AND metadata_locked = 0
  AND NOT EXISTS (
    SELECT 1 FROM settings
    WHERE key = 'server' AND json_valid(value)
      AND NOT (
        COALESCE(json_extract(value, '$.tv_metadata'), 'auto') = 'auto'
        AND trim(COALESCE(json_extract(value, '$.tmdb_api_key'), '')) = ''
        AND trim(COALESCE(json_extract(value, '$.tvdb_api_key'), '')) = ''
      )
  );
