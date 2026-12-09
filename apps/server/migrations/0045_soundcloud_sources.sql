CREATE TABLE recording_sources_v2 (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    provider TEXT NOT NULL CHECK (provider IN ('youtube', 'soundcloud')),
    external_key TEXT NOT NULL CHECK (
        (provider = 'youtube' AND length(external_key) = 11 AND external_key NOT GLOB '*[^A-Za-z0-9_-]*')
        OR (provider = 'soundcloud' AND length(external_key) BETWEEN 1 AND 20
            AND external_key NOT GLOB '*[^0-9]*' AND substr(external_key, 1, 1) BETWEEN '1' AND '9')
    ),
    UNIQUE (provider, external_key)
) STRICT;

INSERT INTO recording_sources_v2 (id, recording_id, provider, external_key)
SELECT id, recording_id, provider, external_key FROM recording_sources;

DROP TABLE recording_sources;
ALTER TABLE recording_sources_v2 RENAME TO recording_sources;
CREATE INDEX recording_sources_recording_idx ON recording_sources (recording_id, id);
