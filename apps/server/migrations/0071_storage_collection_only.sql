-- Listening history is not a request to store shared audio.
DROP TRIGGER IF EXISTS storage_playback_insert;
DROP TRIGGER IF EXISTS storage_playback_update;

CREATE TEMP TABLE playback_only_storage_intents (recording_id TEXT PRIMARY KEY);
INSERT INTO playback_only_storage_intents
SELECT i.recording_id FROM storage_recording_intents i
WHERE EXISTS (SELECT 1 FROM playback_attempts p
    WHERE p.recording_id = i.recording_id AND p.listened_ms > 0 AND p.terminal IS NOT 'error')
AND NOT EXISTS (SELECT 1 FROM likes l WHERE l.entity_id = i.recording_id)
AND NOT EXISTS (SELECT 1 FROM playlist_items p WHERE p.recording_id = i.recording_id)
AND NOT EXISTS (SELECT 1 FROM device_availability d WHERE d.recording_id = i.recording_id)
AND NOT EXISTS (SELECT 1 FROM recording_sources s JOIN storage_source_observations o ON o.source_id = s.id
    WHERE s.recording_id = i.recording_id)
AND NOT EXISTS (SELECT 1 FROM release_tracks t JOIN releases r ON r.id = t.release_id
    JOIN saved_albums a ON a.entity_id = r.group_id WHERE t.recording_id = i.recording_id);

UPDATE storage_jobs SET status = 'cancelled', error_code = 'PLAYBACK_ONLY',
    node_id = NULL, lease_until = NULL, lease_generation = NULL, next_attempt_at = 0
WHERE recording_id IN (SELECT recording_id FROM playback_only_storage_intents)
AND status IN ('queued', 'running', 'retry', 'failed');

DELETE FROM storage_recording_intents
WHERE recording_id IN (SELECT recording_id FROM playback_only_storage_intents);
DROP TABLE playback_only_storage_intents;

CREATE TABLE admin_action_receipts_new (
    actor_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN (
        'create', 'update', 'reset', 'revoke_device',
        'job_create', 'job_retry', 'schedule_update',
        'backup_create', 'restore_plan', 'restore_commit',
        'delete', 'storage_policy_update', 'storage_pairing_create', 'storage_node_revoke',
        'storage_batch_create', 'storage_batch_cancel', 'storage_job_retry',
        'storage_object_delete', 'storage_history_clear', 'storage_job_cancel'
    )),
    target_id TEXT NOT NULL,
    digest BLOB NOT NULL,
    sealed_response BLOB,
    status_code INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (actor_id, device_id, request_id),
    FOREIGN KEY (actor_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

INSERT INTO admin_action_receipts_new
    SELECT actor_id, device_id, request_id, action, target_id, digest,
           sealed_response, status_code, created_at
    FROM admin_action_receipts;
DROP TABLE admin_action_receipts;
ALTER TABLE admin_action_receipts_new RENAME TO admin_action_receipts;
CREATE INDEX admin_action_receipts_target ON admin_action_receipts(target_id);
