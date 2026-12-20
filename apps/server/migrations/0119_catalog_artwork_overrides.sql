-- References only. Verified custom bytes are stored on a paired Storage node.
CREATE TABLE catalog_artwork_overrides (
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('artist','release')),
    entity_id TEXT NOT NULL,
    artist_id TEXT REFERENCES artists(id) ON DELETE CASCADE,
    release_id TEXT REFERENCES releases(id) ON DELETE CASCADE,
    source TEXT CHECK (source IN ('caa_edition','caa_group','deezer_edition','deezer_artist','upload')),
    external_id TEXT,
    remote_url TEXT,
    asset_id TEXT REFERENCES artwork_assets(id),
    locked INTEGER NOT NULL CHECK (locked IN (0,1)),
    revision INTEGER NOT NULL CHECK (revision > 0),
    PRIMARY KEY (entity_kind,entity_id),
    CHECK ((entity_kind='artist' AND artist_id IS NOT NULL AND artist_id=entity_id AND release_id IS NULL)
        OR (entity_kind='release' AND release_id IS NOT NULL AND release_id=entity_id AND artist_id IS NULL)),
    CHECK (CASE
        WHEN source IS NULL THEN external_id IS NULL AND remote_url IS NULL AND asset_id IS NULL
        WHEN source='upload' THEN external_id IS NULL AND remote_url IS NULL AND asset_id IS NOT NULL
        WHEN source IN ('caa_edition','caa_group') THEN entity_kind='release'
            AND external_id IS NOT NULL AND remote_url IS NULL AND asset_id IS NULL
        ELSE ((source='deezer_artist' AND entity_kind='artist') OR
              (source='deezer_edition' AND entity_kind='release'))
            AND external_id IS NOT NULL AND remote_url IS NOT NULL AND asset_id IS NULL
    END)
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
        'source_policy', 'recording_metadata', 'catalog_artwork'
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
