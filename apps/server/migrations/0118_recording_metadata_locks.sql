-- A lock is independent of the lifetime of its author account. Values and
-- prior edits remain in existing provenance; nothing rewrites the catalog.
CREATE TABLE recording_metadata_locks (
    recording_id TEXT NOT NULL REFERENCES recordings(id),
    field TEXT NOT NULL CHECK(field IN ('title','duration_ms','version_kind','explicit')),
    revision INTEGER NOT NULL CHECK(revision > 0),
    PRIMARY KEY(recording_id,field)
) STRICT;
-- Extend the existing receipt action whitelist while preserving existing receipts.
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
        'storage_object_delete', 'storage_history_clear', 'storage_job_cancel', 'storage_node_forget',
        'recommendation_settings', 'recommendation_job_create', 'recommendation_job_cancel',
        'source_policy', 'recording_metadata'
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
