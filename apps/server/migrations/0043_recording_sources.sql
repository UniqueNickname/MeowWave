CREATE TABLE recording_sources (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    provider TEXT NOT NULL CHECK (provider IN ('youtube')),
    external_key TEXT NOT NULL CHECK (length(external_key) = 11 AND external_key NOT GLOB '*[^A-Za-z0-9_-]*'),
    UNIQUE (provider, external_key)
) STRICT;

CREATE INDEX recording_sources_recording_idx ON recording_sources (recording_id, id);
