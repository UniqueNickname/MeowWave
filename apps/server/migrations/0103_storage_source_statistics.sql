-- Bounded, coarse diagnostics. The opaque key identifies one lease reporting
-- operation for deduplication; no source ID, query, title or user is stored.
CREATE TABLE storage_source_samples (
    operation_key TEXT NOT NULL CHECK (length(operation_key) = 36),
    provider TEXT NOT NULL CHECK (provider IN ('youtube','soundcloud','hitmos_fm')),
    outcome TEXT NOT NULL CHECK (outcome IN ('success','canceled','disabled','unsupported','timeout','mismatch','unavailable','authentication','local_failure')),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms BETWEEN 0 AND 900000),
    observed_at_ms INTEGER NOT NULL,
    UNIQUE(operation_key, provider)
) STRICT;
CREATE INDEX storage_source_samples_recent ON storage_source_samples (observed_at_ms DESC);
