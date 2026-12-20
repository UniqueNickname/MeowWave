-- Canonicalize exact redirects only. A same-work variant suppresses discovery
-- and repeats, but it never inherits the positive history of another recording.
WITH RECURSIVE
events(id, positive, rejected, plays, last_play) AS (
    SELECT entity_id, 1, 0, 0, NULL FROM likes WHERE user_id=?1 AND active=1
    UNION ALL
    SELECT t.recording_id, 1, 0, 0, NULL FROM saved_albums s
       JOIN releases r ON r.group_id=s.entity_id
       JOIN release_tracks t ON t.release_id=r.id WHERE s.user_id=?1 AND s.active=1
    UNION ALL
    SELECT i.recording_id, 1, 0, 0, NULL FROM playlist_items i
       JOIN playlists p ON p.user_id=i.user_id AND p.id=i.playlist_id
       WHERE i.user_id=?1 AND i.deleted_at IS NULL AND p.deleted_at IS NULL
    UNION ALL
    SELECT recording_id, 0, 1, 0, NULL FROM taste_recording_feedback WHERE user_id=?1
    UNION ALL
    SELECT recording_id, 0, 0, count(*), max(started_at)
       FROM playback_attempts
       WHERE user_id=?1 AND qualified=1 AND terminal IS NOT 'skip' AND started_at <= ?2
       GROUP BY recording_id
    UNION ALL
    SELECT a.recording_id, 0, 0, 0, NULL FROM device_availability a
       JOIN devices d ON d.user_id=a.user_id AND d.id=a.device_id
       WHERE a.user_id=?1 AND a.state='available' AND d.revoked_at IS NULL
),
redirect(origin, id) AS (
    SELECT id, id FROM events UNION
    SELECT a.origin, r.merged_to FROM redirect a JOIN recordings r ON r.id=a.id
       WHERE r.merged_to IS NOT NULL
)
SELECT r.id, coalesce(r.work_id,r.id) AS work_id, max(e.positive) AS positive,
    max(e.rejected) AS rejected, sum(e.plays) AS plays, max(e.last_play) AS last_play
FROM events e JOIN redirect a ON a.origin=e.id
JOIN recordings r ON r.id=a.id AND r.merged_to IS NULL
GROUP BY r.id
