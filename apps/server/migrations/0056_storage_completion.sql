-- Completion receipts are keyed by the lease fence. Metadata only.
CREATE TABLE storage_job_completions (
    job_id TEXT NOT NULL REFERENCES storage_jobs(id),
    fence INTEGER NOT NULL CHECK (fence > 0),
    node_id TEXT NOT NULL REFERENCES storage_nodes(id),
    generation INTEGER NOT NULL CHECK (generation > 0),
    payload_hash BLOB NOT NULL CHECK (length(payload_hash) = 32),
    asset_id TEXT NOT NULL,
    PRIMARY KEY (job_id, fence)
) STRICT;

CREATE TABLE storage_asset_permissions (
    asset_id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('audio', 'artwork')),
    provenance TEXT NOT NULL CHECK (length(provenance) BETWEEN 1 AND 512),
    recorded_at INTEGER NOT NULL
) STRICT;
