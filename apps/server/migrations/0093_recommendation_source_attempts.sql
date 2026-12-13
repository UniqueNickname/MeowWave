CREATE TABLE recommendation_source_attempts (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    retry_after INTEGER NOT NULL
) STRICT;
