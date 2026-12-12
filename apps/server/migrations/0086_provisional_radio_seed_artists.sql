CREATE TABLE recommendation_seed_artist_hints (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE
) STRICT;

DROP VIEW recommendation_credits;
CREATE VIEW recommendation_credits AS
SELECT recording_id, position, artist_id, role FROM recording_credits
UNION ALL
SELECT h.recording_id, 1, h.artist_id, 'credited'
FROM recommendation_recording_hints h
WHERE NOT EXISTS (
    SELECT 1 FROM recording_credits c WHERE c.recording_id = h.recording_id AND c.role = 'credited'
)
UNION ALL
SELECT h.recording_id, 1, h.artist_id, 'credited'
FROM recommendation_seed_artist_hints h
WHERE NOT EXISTS (
    SELECT 1 FROM recording_credits c WHERE c.recording_id = h.recording_id AND c.role = 'credited'
)
AND NOT EXISTS (
    SELECT 1 FROM recommendation_recording_hints v WHERE v.recording_id = h.recording_id
);
