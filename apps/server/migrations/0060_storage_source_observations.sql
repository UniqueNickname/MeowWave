-- Observations describe the exact provider item actually downloaded by a client.
-- They are not a grant of rights or a replacement for canonical metadata.
CREATE TABLE storage_source_observations (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES recording_sources(id) ON DELETE CASCADE,
    duration_ms INTEGER NOT NULL CHECK (duration_ms BETWEEN 1 AND 1205000),
    observed_at INTEGER NOT NULL
) STRICT;
