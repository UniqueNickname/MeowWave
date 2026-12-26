-- The same durable transfer queue accepts catalog recordings without requiring
-- a fabricated discovery identifier. Preserve existing pending operations.
ALTER TABLE storage_discovery_downloads RENAME TO storage_discovery_downloads_old;
CREATE TABLE storage_discovery_downloads (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    operation_id TEXT NOT NULL UNIQUE,
    sync_op_id TEXT NOT NULL,
    discovery_id TEXT,
    title TEXT NOT NULL,
    artist TEXT,
    duration_ms INTEGER,
    youtube_id TEXT,
    ignore_duration INTEGER NOT NULL DEFAULT 0 CHECK(ignore_duration IN (0,1)),
    error TEXT,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(device_id,recording_id)
) STRICT;
INSERT INTO storage_discovery_downloads SELECT * FROM storage_discovery_downloads_old;
DROP TABLE storage_discovery_downloads_old;
