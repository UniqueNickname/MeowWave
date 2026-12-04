CREATE UNIQUE INDEX outbox_playlist_insertions_idx ON outbox (json_extract(payload, '$.item_id'))
WHERE kind = 'playlist_item' AND json_extract(payload, '$.action') = 'insert';

CREATE VIEW pending_playlist_insertions AS
SELECT entity_id AS playlist_id, json_extract(payload, '$.item_id') AS item_id,
       json_extract(payload, '$.recording_id') AS recording_id, local_seq
FROM outbox
WHERE kind = 'playlist_item' AND state IN ('pending', 'acknowledged')
  AND json_extract(payload, '$.action') = 'insert';

DROP VIEW projected_playlists;
DROP VIEW visible_playlist_items;
CREATE VIEW visible_playlist_items AS
SELECT p.entity_id, p.payload, json_extract(p.payload, '$.position') AS sort_position
FROM cached_entities p
WHERE p.kind = 'playlist_item' AND NOT EXISTS (
    SELECT 1 FROM pending_playlist_removals o
    WHERE o.playlist_id = json_extract(p.payload, '$.playlist_id') AND o.item_id = p.entity_id
)
UNION ALL
SELECT o.item_id, json_object('id', o.item_id, 'playlist_id', o.playlist_id,
    'recording_id', o.recording_id, 'position', 0, 'pending_insertion', json('true')), -o.local_seq
FROM pending_playlist_insertions o
WHERE NOT EXISTS (
    SELECT 1 FROM cached_entities p WHERE p.kind = 'playlist_item' AND p.entity_id = o.item_id
);

CREATE VIEW projected_playlists AS
SELECT p.entity_id, json_set(p.payload,
    '$.item_count', (SELECT count(*) FROM visible_playlist_items v WHERE json_extract(v.payload, '$.playlist_id') = p.entity_id),
    '$.pending_removals', (SELECT count(*) FROM pending_playlist_removals r WHERE r.playlist_id = p.entity_id),
    '$.pending_insertions', (SELECT count(*) FROM pending_playlist_insertions i WHERE i.playlist_id = p.entity_id)
) AS payload
FROM cached_entities p WHERE p.kind = 'playlist';
