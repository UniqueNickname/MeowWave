DROP VIEW playlist_cards;
CREATE VIEW playlist_cards AS
SELECT p.entity_id, json_set(
    json_patch(p.payload, coalesce(CASE WHEN e.metadata_status = 'pending' THEN m.payload END, '{}')),
    '$.metadata_status', e.metadata_status,
    '$.cover_tracks', json((SELECT json_group_array(recording_id) FROM (
        SELECT json_extract(v.payload, '$.recording_id') AS recording_id
        FROM visible_playlist_items v
        LEFT JOIN pending_playlist_insertions pending ON pending.item_id = v.entity_id
        WHERE json_extract(v.payload, '$.playlist_id') = p.entity_id
        GROUP BY recording_id ORDER BY min(CASE WHEN pending.item_id IS NOT NULL THEN 1000000000 + pending.local_seq
            ELSE coalesce(json_extract(v.payload, '$.added_order'),
                (SELECT cast(key AS INTEGER) + 1 FROM json_each(p.payload, '$.cover_tracks')
                 WHERE value = json_extract(v.payload, '$.recording_id')), v.sort_position + 1) END),
            recording_id LIMIT 50
    )))
) AS payload
FROM projected_playlists p
LEFT JOIN local_playlist_edits e USING (entity_id)
LEFT JOIN local_playlist_metadata m USING (entity_id)
WHERE NOT EXISTS (SELECT 1 FROM local_playlist_deletions d WHERE d.entity_id = p.entity_id);
