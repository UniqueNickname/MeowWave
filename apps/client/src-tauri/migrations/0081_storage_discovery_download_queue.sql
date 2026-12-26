-- A discovery recording can enter the local transfer queue without first
-- finding a provider descriptor on this device. The Server owns acquisition.
CREATE TABLE storage_discovery_downloads (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    operation_id TEXT NOT NULL UNIQUE,
    sync_op_id TEXT NOT NULL,
    discovery_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT,
    duration_ms INTEGER,
    youtube_id TEXT,
    ignore_duration INTEGER NOT NULL DEFAULT 0 CHECK(ignore_duration IN (0,1)),
    error TEXT,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(device_id,recording_id)
) STRICT;
