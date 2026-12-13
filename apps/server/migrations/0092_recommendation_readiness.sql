-- Eligibility is evaluated for both scheduled and on-demand snapshots.
CREATE VIEW recommendation_readiness AS
SELECT u.id, u.created_at,
    ((SELECT count(*) FROM likes l WHERE l.user_id=u.id AND l.active=1) >= 3
     OR (SELECT count(DISTINCT p.recording_id) FROM playback_attempts p
         WHERE p.user_id=u.id AND p.qualified=1 AND p.terminal IS NOT 'skip') >= 3
     OR (SELECT count(DISTINCT a.recording_id) FROM device_availability a
         WHERE a.user_id=u.id AND a.state='available') >= 3
     OR EXISTS(SELECT 1 FROM followed_artists f WHERE f.user_id=u.id AND f.active=1)
     OR EXISTS(SELECT 1 FROM recommendation_runs r WHERE r.user_id=u.id
         AND r.kind IN ('daily_mix','weekly_releases') AND r.state IN ('ready','partial'))) AS has_signals
FROM users u;

-- Re-align old discovery deadlines to the server's daily boundary.
UPDATE recommendation_release_artist_refresh SET refresh_after=0;
