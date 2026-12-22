-- Admin chooses an OpenAI-compatible endpoint. The API key never leaves the database unmasked.
CREATE TABLE ai_settings (
    id INTEGER PRIMARY KEY NOT NULL CHECK(id=1),
    version INTEGER NOT NULL DEFAULT 1 CHECK(version BETWEEN 1 AND 9007199254740991),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0,1)),
    base_url TEXT CHECK (base_url IS NULL OR trim(base_url) <> ''),
    api_key TEXT,
    model TEXT CHECK (model IS NULL OR trim(model) <> '')
) STRICT;
INSERT INTO ai_settings(id) VALUES (1);

-- Bounded cache of AI metadata decisions. Same shape as discovery_search_aliases.
CREATE TABLE ai_decisions (
    cache_key TEXT PRIMARY KEY NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(CAST(payload AS BLOB)) <= 65536),
    observed_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL CHECK (expires_at >= observed_at)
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
        'source_policy', 'recording_metadata', 'catalog_artwork', 'catalog_mutation',
        'ai_settings'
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