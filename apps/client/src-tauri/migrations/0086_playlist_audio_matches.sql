CREATE INDEX playlist_provider_placement ON cached_entities(
    json_extract(payload,'$.metadata.discovery_id'),
    json_extract(payload,'$.metadata.discovery_album_id')
) WHERE kind='recording';

-- Only a unique managed copy of the exact provider placement can supply playlist audio.
CREATE VIEW playlist_audio_matches AS
SELECT source.entity_id AS requested_id, target.entity_id AS local_id, target.payload AS payload
FROM managed_audio file
JOIN cached_entities target ON target.kind='recording' AND target.entity_id=file.recording_id
CROSS JOIN cached_entities source INDEXED BY playlist_provider_placement ON source.kind='recording'
 AND json_extract(source.payload,'$.metadata.discovery_id')=json_extract(target.payload,'$.metadata.discovery_id')
 AND json_extract(source.payload,'$.metadata.discovery_album_id')=json_extract(target.payload,'$.metadata.discovery_album_id')
WHERE json_extract(target.payload,'$.metadata.discovery_id') <> ''
 AND json_extract(target.payload,'$.metadata.discovery_album_id') <> ''
 AND NOT EXISTS (SELECT 1 FROM managed_audio own WHERE own.recording_id=source.entity_id)
 AND NOT EXISTS (SELECT 1 FROM cached_entities d WHERE d.kind='recording_redirect' AND d.entity_id=target.entity_id)
GROUP BY source.entity_id HAVING count(*)=1;

DROP VIEW playlist_download_tracks;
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
SELECT DISTINCT l.device_id, l.playlist_id, coalesce(m.local_id, l.recording_id) AS recording_id
FROM linked l
JOIN cached_entities r ON r.kind = 'recording' AND r.entity_id = l.recording_id
LEFT JOIN playlist_audio_matches m ON m.requested_id=l.recording_id
WHERE NOT EXISTS (SELECT 1 FROM cached_entities d
                  WHERE d.kind = 'recording_redirect' AND d.entity_id = l.recording_id);
