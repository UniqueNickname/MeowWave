CREATE TABLE outbox (
    local_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    base_version INTEGER NOT NULL CHECK (base_version >= 0),
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    state TEXT NOT NULL DEFAULT 'pending'
) STRICT;

CREATE UNIQUE INDEX outbox_pending_playlist_removal_idx ON outbox (
    entity_id, json_extract(payload, '$.item_id')
) WHERE kind = 'playlist_item' AND state = 'pending' AND json_extract(payload, '$.action') = 'remove';

CREATE VIEW pending_playlist_removals AS
SELECT entity_id AS playlist_id, json_extract(payload, '$.item_id') AS item_id
FROM outbox
WHERE kind = 'playlist_item' AND state = 'pending' AND json_extract(payload, '$.action') = 'remove';

CREATE VIEW visible_playlist_items AS
SELECT p.entity_id, p.payload
FROM cached_entities p
WHERE p.kind = 'playlist_item' AND NOT EXISTS (
    SELECT 1 FROM pending_playlist_removals o
    WHERE o.playlist_id = json_extract(p.payload, '$.playlist_id') AND o.item_id = p.entity_id
);

CREATE VIEW projected_playlists AS
SELECT p.entity_id, json_set(p.payload,
    '$.item_count', (SELECT count(*) FROM visible_playlist_items v WHERE json_extract(v.payload, '$.playlist_id') = p.entity_id),
    '$.pending_removals', (SELECT count(*) FROM pending_playlist_removals r WHERE r.playlist_id = p.entity_id)
) AS payload
FROM cached_entities p WHERE p.kind = 'playlist';
