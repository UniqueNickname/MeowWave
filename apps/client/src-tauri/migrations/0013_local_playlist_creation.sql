CREATE UNIQUE INDEX outbox_playlist_creation_idx ON outbox (entity_id) WHERE kind = 'playlist_create';

CREATE VIEW local_playlist_creations AS
SELECT entity_id, op_id,
       CASE WHEN state = 'conflict' THEN 'conflict' ELSE 'pending' END AS creation_status,
       json_object('id', entity_id, 'title', json_extract(payload, '$.title'),
                   'revision', 1) AS payload
FROM outbox WHERE kind = 'playlist_create';

DROP VIEW projected_playlists;
CREATE VIEW projected_playlists AS
WITH base AS (
    SELECT entity_id, payload FROM cached_entities WHERE kind = 'playlist'
    UNION ALL
    SELECT entity_id, payload FROM local_playlist_creations c
    WHERE NOT EXISTS (SELECT 1 FROM cached_entities WHERE kind = 'playlist' AND entity_id = c.entity_id)
)
SELECT p.entity_id, json_set(p.payload,
    '$.item_count', (SELECT count(*) FROM visible_playlist_items v WHERE json_extract(v.payload, '$.playlist_id') = p.entity_id),
    '$.pending_removals', (SELECT count(*) FROM pending_playlist_removals r WHERE r.playlist_id = p.entity_id),
    '$.pending_insertions', (SELECT count(*) FROM pending_playlist_insertions i WHERE i.playlist_id = p.entity_id),
    '$.creation_status', c.creation_status) AS payload
FROM base p LEFT JOIN local_playlist_creations c USING (entity_id);
