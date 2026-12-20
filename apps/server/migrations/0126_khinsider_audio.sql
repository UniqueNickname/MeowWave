-- Keep existing source IDs, observations and links to assets. Foreign keys stay on.
CREATE TEMP TABLE prior_playback AS SELECT * FROM playback_source_observations;
CREATE TEMP TABLE prior_storage AS SELECT * FROM storage_source_observations;
CREATE TEMP TABLE prior_origin (asset TEXT PRIMARY KEY, source TEXT NOT NULL);
INSERT INTO prior_origin SELECT id, originating_source_id FROM audio_assets WHERE originating_source_id IS NOT NULL;
UPDATE audio_assets SET originating_source_id = NULL WHERE originating_source_id IS NOT NULL;
DELETE FROM playback_source_observations;
DELETE FROM storage_source_observations;

CREATE TABLE recording_sources_next (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    provider TEXT NOT NULL CHECK (provider IN ('youtube', 'soundcloud', 'hitmos_fm', 'bandcamp', 'netease', 'khinsider')),
    external_key TEXT NOT NULL CHECK (
        (provider = 'youtube' AND length(external_key) = 11 AND external_key NOT GLOB '*[^A-Za-z0-9_-]*')
        OR (provider IN ('soundcloud', 'hitmos_fm', 'netease') AND length(external_key) BETWEEN 1 AND 20
            AND external_key NOT GLOB '*[^0-9]*' AND substr(external_key, 1, 1) BETWEEN '1' AND '9')
        OR (provider = 'bandcamp' AND external_key GLOB '[1-9]*:[a-z0-9]*/[a-z0-9]*'
            AND external_key NOT GLOB '*[^a-z0-9:/-]*'
            AND instr(external_key, ':') BETWEEN 2 AND 21
            AND substr(external_key, 1, instr(external_key, ':') - 1) NOT GLOB '*[^0-9]*'
            AND substr(external_key, instr(external_key, ':') + 1) NOT GLOB '*:*'
            AND instr(external_key, '/') - instr(external_key, ':') BETWEEN 2 AND 64
            AND length(external_key) - instr(external_key, '/') BETWEEN 1 AND 128
            AND external_key NOT GLOB '*/*/*' AND external_key NOT GLOB '*-/*' AND external_key NOT GLOB '*-')
        OR (provider = 'khinsider' AND length(external_key) BETWEEN 6 AND 213
            AND external_key GLOB '[A-Za-z0-9]*/*.*' AND external_key NOT GLOB '*/*/*'
            AND instr(external_key,'?')=0 AND instr(external_key,'#')=0
            AND instr(external_key,char(92))=0 AND instr(external_key,char(0))=0)
    ),
    UNIQUE (provider, external_key)
) STRICT;
INSERT INTO recording_sources_next SELECT * FROM recording_sources;
DROP TABLE recording_sources;
ALTER TABLE recording_sources_next RENAME TO recording_sources;
CREATE INDEX recording_sources_recording_idx ON recording_sources (recording_id, id);
INSERT INTO playback_source_observations SELECT * FROM prior_playback;
INSERT INTO storage_source_observations SELECT * FROM prior_storage;
UPDATE audio_assets SET originating_source_id = prior_origin.source
FROM prior_origin WHERE audio_assets.id = prior_origin.asset;
DROP TABLE prior_origin;
DROP TABLE prior_playback;
DROP TABLE prior_storage;

CREATE TABLE storage_source_samples_next (
    operation_key TEXT NOT NULL CHECK (length(operation_key) = 36),
    provider TEXT NOT NULL CHECK (provider IN ('youtube','soundcloud','hitmos_fm','bandcamp','netease','khinsider')),
    outcome TEXT NOT NULL CHECK (outcome IN ('success','canceled','disabled','unsupported','timeout','mismatch','unavailable','authentication','local_failure')),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms BETWEEN 0 AND 900000),
    observed_at_ms INTEGER NOT NULL,
    UNIQUE(operation_key, provider)
) STRICT;
INSERT INTO storage_source_samples_next SELECT * FROM storage_source_samples ORDER BY rowid;
DROP TABLE storage_source_samples;
ALTER TABLE storage_source_samples_next RENAME TO storage_source_samples;
CREATE INDEX storage_source_samples_recent ON storage_source_samples (observed_at_ms DESC);
