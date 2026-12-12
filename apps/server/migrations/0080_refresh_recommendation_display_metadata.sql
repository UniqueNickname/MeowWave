UPDATE recommendation_artist_relation_refresh
SET refresh_after = 0
WHERE artist_id IN (
    SELECT c.artist_id
    FROM metadata_evidence e
    JOIN recording_credits c ON c.recording_id = e.entity_id AND c.role = 'credited'
    WHERE e.kind = 'recording' AND e.field = 'metadata' AND e.origin = 'deezer'
      AND json_type(e.value, '$.album_id') = 'text'
      AND json_type(e.value, '$.album_title') IS NULL
);
