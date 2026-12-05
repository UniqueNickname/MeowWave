CREATE INDEX outbox_playlist_edit_idx ON outbox (entity_id, local_seq) WHERE kind = 'playlist_edit';

CREATE VIEW local_playlist_edits AS
SELECT entity_id, max(local_seq) AS local_seq,
       CASE WHEN max(state = 'conflict') THEN 'conflict' ELSE 'pending' END AS metadata_status
FROM outbox WHERE kind = 'playlist_edit' GROUP BY entity_id;

CREATE VIEW playlist_cards AS
SELECT p.entity_id, json_set(p.payload,
    '$.title', coalesce(CASE WHEN e.metadata_status = 'pending' THEN json_extract(o.payload, '$.title') END,
                        json_extract(p.payload, '$.title')),
    '$.metadata_status', e.metadata_status) AS payload
FROM projected_playlists p
LEFT JOIN local_playlist_edits e USING (entity_id)
LEFT JOIN outbox o ON o.local_seq = e.local_seq;
