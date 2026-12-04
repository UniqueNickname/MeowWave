CREATE TABLE sync_snapshots (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    epoch TEXT NOT NULL,
    watermark INTEGER NOT NULL,
    pull_cursor TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id),
    UNIQUE (user_id, device_id, request_id)
) STRICT;

CREATE INDEX sync_snapshots_expiry_idx ON sync_snapshots (expires_at);

CREATE TABLE sync_snapshot_entries (
    snapshot_id TEXT NOT NULL REFERENCES sync_snapshots (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    scope TEXT NOT NULL,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    PRIMARY KEY (snapshot_id, seq)
) STRICT;
