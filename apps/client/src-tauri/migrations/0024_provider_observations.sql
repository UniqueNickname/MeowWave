CREATE TABLE provider_observations (
    device_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    external_key TEXT NOT NULL,
    operation_id TEXT NOT NULL UNIQUE,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    recording_id TEXT,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (device_id, provider, external_key)
) STRICT;
