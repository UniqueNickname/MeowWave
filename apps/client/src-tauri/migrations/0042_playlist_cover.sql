DROP VIEW playlist_cards;
DROP VIEW local_playlist_metadata;

CREATE VIEW local_playlist_metadata AS
WITH ranked_fields AS (
    SELECT e.entity_id, field.key, field.value,
           row_number() OVER (PARTITION BY e.entity_id, field.key ORDER BY o.local_seq DESC) AS rank
    FROM local_playlist_edits e
    JOIN outbox o ON o.entity_id = e.entity_id AND o.kind = 'playlist_edit'
    JOIN json_each(o.payload) field ON field.key IN ('title', 'description', 'cover')
    WHERE e.metadata_status = 'pending' OR o.state IN ('pending', 'conflict')
)
SELECT entity_id, json_group_object(key, value) AS payload
FROM ranked_fields WHERE rank = 1 GROUP BY entity_id;

CREATE VIEW playlist_cards AS
SELECT p.entity_id, json_set(
    json_patch(p.payload, coalesce(CASE WHEN e.metadata_status = 'pending' THEN m.payload END, '{}')),
    '$.metadata_status', e.metadata_status,
    '$.cover_tracks', json((SELECT json_group_array(recording_id) FROM (
        SELECT json_extract(v.payload, '$.recording_id') AS recording_id
        FROM visible_playlist_items v
        WHERE json_extract(v.payload, '$.playlist_id') = p.entity_id
        GROUP BY recording_id ORDER BY min(v.sort_position), recording_id LIMIT 4
    )))
) AS payload
FROM projected_playlists p
LEFT JOIN local_playlist_edits e USING (entity_id)
LEFT JOIN local_playlist_metadata m USING (entity_id)
WHERE NOT EXISTS (SELECT 1 FROM local_playlist_deletions d WHERE d.entity_id = p.entity_id);
