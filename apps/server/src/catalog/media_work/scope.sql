WITH RECURSIVE like_chain(source,id,active,changed_at) AS (
    SELECT entity_id,entity_id,active,changed_at FROM likes WHERE user_id=?1
    UNION
    SELECT l.source,r.merged_to,l.active,l.changed_at FROM like_chain l
    JOIN recordings r ON r.id=l.id WHERE r.merged_to IS NOT NULL
), ranked_likes AS (
    SELECT id,active,row_number() OVER (
        PARTITION BY id ORDER BY changed_at DESC,(id=source) DESC,source DESC
    ) AS rank
    FROM like_chain
), owned_devices AS (
    SELECT id FROM devices WHERE user_id=?1 AND revoked_at IS NULL
), owned_tracks(id) AS (
    SELECT l.id FROM ranked_likes l JOIN recordings r ON r.id=l.id
    WHERE l.rank=1 AND l.active=1 AND r.merged_to IS NULL
    UNION
    SELECT pi.recording_id FROM playlist_items pi JOIN playlists p
        ON p.id=pi.playlist_id AND p.user_id=pi.user_id
    WHERE pi.user_id=?1 AND pi.deleted_at IS NULL AND p.deleted_at IS NULL
    UNION
    SELECT rt.recording_id FROM saved_albums s JOIN releases rel ON rel.group_id=s.entity_id
    JOIN release_tracks rt ON rt.release_id=rel.id
    WHERE s.user_id=?1 AND s.active=1
    UNION
    SELECT recording_id FROM device_availability
    WHERE user_id=?1 AND device_id IN (SELECT id FROM owned_devices) AND state='available'
    UNION
    SELECT recording_id FROM storage_download_operations
    WHERE user_id=?1 AND device_id IN (SELECT id FROM owned_devices)
    UNION
    SELECT recording_id FROM storage_local_import_uploads
    WHERE user_id=?1 AND device_id IN (SELECT id FROM owned_devices)
    UNION
    SELECT r.merged_to FROM owned_tracks t JOIN recordings r ON r.id=t.id
    WHERE r.merged_to IS NOT NULL
), scoped AS (
    SELECT r.id FROM owned_tracks t JOIN recordings r ON r.id=t.id
    WHERE r.merged_to IS NULL
)
