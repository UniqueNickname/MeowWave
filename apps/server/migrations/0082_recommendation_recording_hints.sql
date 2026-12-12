CREATE TABLE recommendation_recording_hints (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    discovery_id TEXT NOT NULL,
    artist_id TEXT NOT NULL REFERENCES artists(id),
    observed_at INTEGER NOT NULL
) STRICT;

CREATE INDEX recommendation_hints_artist ON recommendation_recording_hints(artist_id);

-- Provider metadata is a discovery hint, not a canonical identity or audio binding.
CREATE VIEW recommendation_credits AS
SELECT recording_id, position, artist_id, role FROM recording_credits
UNION ALL
SELECT h.recording_id, 1, h.artist_id, 'credited'
FROM recommendation_recording_hints h
WHERE NOT EXISTS (
    SELECT 1 FROM recording_credits c WHERE c.recording_id = h.recording_id AND c.role = 'credited'
);
