-- Administrative changes touch the writable catalog only. Archived UUIDs remain resolvable.
CREATE TABLE admin_catalog_entities (
    kind TEXT NOT NULL CHECK (kind IN ('artist','release_group','release','recording')),
    entity_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    created_manually INTEGER NOT NULL CHECK (created_manually IN (0,1)),
    archived_at INTEGER,
    updated_at INTEGER NOT NULL,
    updated_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    PRIMARY KEY (kind,entity_id)
) STRICT;

CREATE INDEX admin_catalog_archived ON admin_catalog_entities(kind,entity_id) WHERE archived_at IS NOT NULL;

CREATE TABLE admin_catalog_archive_plans (
    id TEXT PRIMARY KEY NOT NULL,
    actor TEXT NOT NULL,
    device TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('artist','release_group','release','recording')),
    entity_id TEXT NOT NULL,
    revision TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    validated INTEGER NOT NULL DEFAULT 0 CHECK (validated IN (0,1)),
    FOREIGN KEY (actor,device) REFERENCES devices(user_id,id) ON DELETE CASCADE
) STRICT;

CREATE INDEX admin_catalog_archive_expiry ON admin_catalog_archive_plans(expires_at);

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
        'source_policy', 'recording_metadata', 'catalog_artwork', 'catalog_mutation'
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
