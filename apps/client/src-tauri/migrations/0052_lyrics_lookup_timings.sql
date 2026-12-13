-- Local performance history only; do not modify existing lyrics or checks.
CREATE TABLE lyrics_lookup_timings (
    sample_id INTEGER PRIMARY KEY,
    device_id TEXT NOT NULL,
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms > 0),
    cycle_ms INTEGER NOT NULL CHECK (cycle_ms >= elapsed_ms),
    finished_at INTEGER NOT NULL
) STRICT;
CREATE INDEX lyrics_lookup_timings_device
    ON lyrics_lookup_timings(device_id, sample_id DESC);
