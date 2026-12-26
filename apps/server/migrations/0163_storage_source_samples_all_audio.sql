-- Keep bounded diagnostics for every active native audio provider.
CREATE TABLE storage_source_samples_next (
    operation_key TEXT NOT NULL CHECK (length(operation_key) = 36),
    provider TEXT NOT NULL CHECK (provider IN ('youtube','soundcloud','hitmos_fm','bandcamp','netease','flacora','monochrome')),
    outcome TEXT NOT NULL CHECK (outcome IN ('success','canceled','disabled','unsupported','timeout','mismatch','unavailable','authentication','local_failure')),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms BETWEEN 0 AND 900000),
    observed_at_ms INTEGER NOT NULL,
    UNIQUE(operation_key, provider)
) STRICT;
INSERT INTO storage_source_samples_next SELECT * FROM storage_source_samples ORDER BY rowid;
DROP TABLE storage_source_samples;
ALTER TABLE storage_source_samples_next RENAME TO storage_source_samples;
CREATE INDEX storage_source_samples_recent ON storage_source_samples (observed_at_ms DESC);
