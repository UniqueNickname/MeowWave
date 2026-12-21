-- Personal library and availability do not grant a shared audio download.
DROP TRIGGER storage_like_insert;
DROP TRIGGER storage_like_update;
DROP TRIGGER storage_availability_insert;
DROP TRIGGER storage_availability_update;
DROP TRIGGER storage_playlist_insert;
DROP TRIGGER storage_playlist_update;
DROP TRIGGER storage_album_insert;
DROP TRIGGER storage_album_update;

CREATE TRIGGER storage_album_insert AFTER INSERT ON saved_albums
WHEN NEW.active = 1
BEGIN
    INSERT INTO storage_release_intents
    SELECT id, NEW.changed_at FROM releases WHERE group_id = NEW.entity_id
    ON CONFLICT(release_id) DO NOTHING;
END;

CREATE TRIGGER storage_album_update AFTER UPDATE OF active ON saved_albums
WHEN NEW.active = 1 AND OLD.active = 0
BEGIN
    INSERT INTO storage_release_intents
    SELECT id, NEW.changed_at FROM releases WHERE group_id = NEW.entity_id
    ON CONFLICT(release_id) DO NOTHING;
END;

CREATE TEMP TABLE storage_verified_repair_targets (recording_id TEXT PRIMARY KEY);
INSERT INTO storage_verified_repair_targets
SELECT DISTINCT a.recording_id FROM storage_audio_objects x
JOIN audio_assets a ON a.id = x.asset_id
JOIN storage_objects o ON (o.node_id, o.object_key) = (x.node_id, x.object_key)
JOIN storage_nodes n ON n.id = o.node_id
WHERE a.verification_state = 'verified' AND o.verified_at IS NOT NULL
AND o.status IN ('missing', 'corrupt') AND n.enabled = 1 AND n.revoked_at IS NULL
AND NOT EXISTS (SELECT 1 FROM storage_deletions d
    WHERE (d.node_id, d.object_key) = (o.node_id, o.object_key));

CREATE TABLE storage_unconfirmed_intents (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id),
    created_at INTEGER NOT NULL
) STRICT;
INSERT INTO storage_unconfirmed_intents SELECT recording_id, created_at FROM storage_recording_intents;
DELETE FROM storage_recording_intents
WHERE recording_id NOT IN (SELECT recording_id FROM storage_verified_repair_targets);

CREATE TABLE storage_unconfirmed_job_history (
    job_id TEXT PRIMARY KEY NOT NULL REFERENCES storage_jobs(id) ON DELETE CASCADE,
    prior_status TEXT NOT NULL,
    prior_error_code TEXT
) STRICT;
INSERT INTO storage_unconfirmed_job_history
SELECT id, status, error_code FROM storage_jobs
WHERE kind IN ('resolve', 'audio') AND status IN ('queued', 'running', 'retry', 'failed')
AND recording_id NOT IN (SELECT recording_id FROM storage_verified_repair_targets);
UPDATE storage_jobs SET status = 'cancelled', error_code = 'UNCONFIRMED_DOWNLOAD_INTENT',
    node_id = NULL, lease_generation = NULL, lease_until = NULL, next_attempt_at = 0
WHERE id IN (SELECT job_id FROM storage_unconfirmed_job_history);
DROP TABLE storage_verified_repair_targets;

-- Keep inventory recovery distinct from explicit client requests.
CREATE TABLE storage_manual_requests (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id),
    created_at INTEGER NOT NULL
) STRICT;

-- A liked request retains its owner, device and exact opt-in generation.
CREATE TABLE storage_liked_policy (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK (generation > 0),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    PRIMARY KEY (user_id, device_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices(user_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE storage_liked_requests (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings(id),
    generation INTEGER NOT NULL CHECK (generation > 0),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, device_id, recording_id),
    FOREIGN KEY (user_id, device_id) REFERENCES storage_liked_policy(user_id,device_id) ON DELETE CASCADE
) STRICT;
CREATE INDEX storage_liked_requests_recording ON storage_liked_requests(recording_id);

CREATE VIEW storage_authorized_audio AS
WITH RECURSIVE
    like_targets(user_id, source, id, active, changed_at) AS (
        SELECT user_id,entity_id,entity_id,active,changed_at FROM likes l
        WHERE EXISTS (SELECT 1 FROM storage_liked_policy p WHERE p.user_id=l.user_id AND p.enabled=1)
        UNION SELECT l.user_id,l.source,r.merged_to,l.active,l.changed_at FROM like_targets l
        JOIN recordings r ON r.id=l.id WHERE r.merged_to IS NOT NULL
    ),
    ranked_likes AS (
        SELECT user_id,id,active,row_number() OVER (
            PARTITION BY user_id,id ORDER BY changed_at DESC,(id=source) DESC,source DESC
        ) AS preference
        FROM like_targets
    ),
    liked_requests(user_id, id, created_at) AS (
        SELECT a.user_id, a.recording_id, a.created_at FROM storage_liked_requests a
        JOIN storage_liked_policy p ON p.user_id=a.user_id AND p.device_id=a.device_id
        JOIN devices d ON d.user_id=a.user_id AND d.id=a.device_id AND d.revoked_at IS NULL
        JOIN users u ON u.id=a.user_id AND u.status='active'
        WHERE p.enabled=1 AND p.generation=a.generation
        UNION SELECT a.user_id, r.merged_to, a.created_at FROM liked_requests a
        JOIN recordings r ON r.id=a.id WHERE r.merged_to IS NOT NULL
    ),
    requested(recording_id, created_at) AS (
        SELECT recording_id, created_at FROM storage_recording_intents
        UNION SELECT recording_id, created_at FROM storage_manual_requests
        UNION SELECT r.merged_to, a.created_at FROM requested a
        JOIN recordings r ON r.id=a.recording_id WHERE r.merged_to IS NOT NULL
    ),
    eligible(recording_id, created_at) AS (
        SELECT recording_id, created_at FROM requested
        UNION ALL
        SELECT a.id, a.created_at FROM liked_requests a
        JOIN ranked_likes l ON l.user_id=a.user_id AND l.id=a.id AND l.preference=1 AND l.active=1
    )
SELECT e.recording_id, min(e.created_at) AS created_at FROM eligible e
JOIN recordings r ON r.id=e.recording_id WHERE r.merged_to IS NULL
GROUP BY e.recording_id;
