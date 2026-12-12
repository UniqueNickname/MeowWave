-- Remove the retired provider without deleting recordings or existing audio objects.
DELETE FROM storage_source_observations WHERE source_id IN (SELECT id FROM recording_sources WHERE provider = 'hitmoz');
UPDATE audio_assets SET originating_source_id = NULL WHERE originating_source_id IN (SELECT id FROM recording_sources WHERE provider = 'hitmoz');
DELETE FROM recording_sources WHERE provider = 'hitmoz';
CREATE TEMP TABLE saved_source_observations AS SELECT * FROM storage_source_observations;
DROP TABLE storage_source_observations;
CREATE TEMP TABLE saved_sources AS SELECT * FROM recording_sources;
CREATE TEMP TABLE saved_audio_assets AS SELECT * FROM audio_assets;
CREATE TEMP TABLE saved_audio_links AS SELECT * FROM storage_audio_objects;
DROP TABLE storage_audio_objects;
DROP TABLE audio_assets;
DROP TABLE recording_sources;

CREATE TABLE recording_sources (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    provider TEXT NOT NULL CHECK (provider IN ('youtube', 'soundcloud', 'hitmos_fm')),
    external_key TEXT NOT NULL CHECK (
        (provider = 'youtube' AND length(external_key) = 11 AND external_key NOT GLOB '*[^A-Za-z0-9_-]*')
        OR (provider IN ('soundcloud', 'hitmos_fm') AND length(external_key) BETWEEN 1 AND 20
            AND external_key NOT GLOB '*[^0-9]*' AND substr(external_key, 1, 1) BETWEEN '1' AND '9')
    ),
    UNIQUE (provider, external_key)
) STRICT;
CREATE INDEX recording_sources_recording_idx ON recording_sources (recording_id, id);

CREATE TABLE audio_assets (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings(id),
    originating_source_id TEXT REFERENCES recording_sources(id),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
    container TEXT NOT NULL,
    codec TEXT NOT NULL,
    bitrate INTEGER CHECK (bitrate > 0),
    sample_rate INTEGER CHECK (sample_rate > 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms > 0),
    fingerprint TEXT,
    verification_state TEXT NOT NULL CHECK (verification_state IN ('pending', 'verified', 'rejected')),
    UNIQUE (recording_id, sha256)
) STRICT;

CREATE TABLE storage_audio_objects (
    asset_id TEXT NOT NULL REFERENCES audio_assets(id),
    node_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    PRIMARY KEY (asset_id, node_id),
    FOREIGN KEY (node_id, object_key) REFERENCES storage_objects(node_id, object_key)
) STRICT;

INSERT INTO recording_sources SELECT * FROM saved_sources;
INSERT INTO audio_assets SELECT * FROM saved_audio_assets;
INSERT INTO storage_audio_objects SELECT * FROM saved_audio_links;
DROP TABLE saved_audio_links;
DROP TABLE saved_audio_assets;
DROP TABLE saved_sources;

CREATE TABLE storage_source_observations (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES recording_sources(id) ON DELETE CASCADE,
    duration_ms INTEGER NOT NULL CHECK (duration_ms BETWEEN 1 AND 1205000),
    observed_at INTEGER NOT NULL,
    placement TEXT CHECK (placement IS NULL OR json_valid(placement))
) STRICT;
INSERT INTO storage_source_observations SELECT * FROM saved_source_observations;
DROP TABLE saved_source_observations;
UPDATE sync_state SET epoch = lower(hex(randomblob(16))) WHERE singleton = 1;
