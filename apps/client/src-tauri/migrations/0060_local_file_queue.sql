-- Local selections are durable intents, not external provider observations.
CREATE TABLE local_file_queue (
    operation_id TEXT PRIMARY KEY NOT NULL,
    device_id TEXT NOT NULL,
    recording_id TEXT,
    discovery_id TEXT,
    source_path TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT,
    album TEXT,
    duration_ms INTEGER,
    processing INTEGER NOT NULL DEFAULT 0 CHECK (processing IN (0,1)),
    error TEXT,
    CHECK (recording_id IS NOT NULL OR discovery_id IS NOT NULL)
) STRICT;
CREATE INDEX local_file_queue_device ON local_file_queue(device_id,error,processing);
