-- Device-local explicit playlist downloads; never part of server sync.
CREATE TABLE playlist_download_intents (
    device_id TEXT NOT NULL,
    playlist_id TEXT NOT NULL,
    PRIMARY KEY (device_id, playlist_id)
) STRICT;

-- Use the same offline projection as playlist playback, including pending edits
-- and canonical redirects. An absent/deleted playlist has no download reasons.
CREATE VIEW playlist_download_tracks AS
WITH RECURSIVE linked(device_id, playlist_id, recording_id) AS (
    SELECT i.device_id, i.playlist_id, json_extract(v.payload, '$.recording_id')
    FROM playlist_download_intents i
    JOIN playlist_cards p ON p.entity_id = i.playlist_id
    JOIN visible_playlist_items v ON json_extract(v.payload, '$.playlist_id') = i.playlist_id
    WHERE json_extract(v.payload, '$.recording_id') IS NOT NULL
    UNION
    SELECT l.device_id, l.playlist_id, json_extract(r.payload, '$.recording_id')
    FROM linked l JOIN cached_entities r
      ON r.kind = 'recording_redirect' AND r.entity_id = l.recording_id
)
SELECT DISTINCT l.device_id, l.playlist_id, l.recording_id
FROM linked l
JOIN cached_entities r ON r.kind = 'recording' AND r.entity_id = l.recording_id
WHERE NOT EXISTS (SELECT 1 FROM cached_entities d
                  WHERE d.kind = 'recording_redirect' AND d.entity_id = l.recording_id);
