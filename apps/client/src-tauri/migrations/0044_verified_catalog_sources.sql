CREATE TABLE verified_catalog_sources (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT,
    duration_ms INTEGER NOT NULL CHECK(duration_ms BETWEEN 1 AND 1205000),
    provider TEXT NOT NULL,
    external_key TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    pending INTEGER NOT NULL DEFAULT 1 CHECK(pending IN (0,1)),
    retry_after INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (device_id, recording_id)
) STRICT;
