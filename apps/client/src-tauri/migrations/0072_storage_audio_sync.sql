-- Synchronization state only; the preference still lives in auto_download_policy.
CREATE TABLE storage_audio_sync_policy (
    device_id TEXT PRIMARY KEY NOT NULL,
    generation INTEGER NOT NULL CHECK (generation > 0),
    enabled INTEGER NOT NULL CHECK (enabled IN (0,1))
) STRICT;
CREATE TABLE storage_audio_sync_sent (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK (generation >= 0),
    PRIMARY KEY (device_id, recording_id, generation)
) STRICT;
