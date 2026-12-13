-- A source probe is not a successful playback or a download intent.
CREATE TABLE prefetched_catalog_sources (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    duration_ms INTEGER NOT NULL CHECK(duration_ms BETWEEN 1 AND 1205000),
    provider TEXT NOT NULL,
    external_key TEXT NOT NULL,
    PRIMARY KEY (device_id, recording_id)
) STRICT;
