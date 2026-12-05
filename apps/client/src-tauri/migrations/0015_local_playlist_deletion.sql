CREATE UNIQUE INDEX outbox_playlist_delete_idx ON outbox (entity_id) WHERE kind = 'playlist_delete';

CREATE VIEW local_playlist_deletions AS
SELECT entity_id, op_id FROM outbox
WHERE kind = 'playlist_delete' AND state IN ('pending', 'acknowledged');

DROP VIEW playlist_cards;

CREATE VIEW playlist_cards AS
SELECT p.entity_id, json_set(p.payload,
    '$.title', coalesce(CASE WHEN e.metadata_status = 'pending' THEN json_extract(o.payload, '$.title') END,
                        json_extract(p.payload, '$.title')),
    '$.metadata_status', e.metadata_status) AS payload
FROM projected_playlists p
LEFT JOIN local_playlist_edits e USING (entity_id)
LEFT JOIN outbox o ON o.local_seq = e.local_seq
WHERE NOT EXISTS (SELECT 1 FROM local_playlist_deletions d WHERE d.entity_id = p.entity_id);
