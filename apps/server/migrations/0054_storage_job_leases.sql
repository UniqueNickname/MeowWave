-- A lease is scoped to a node credential generation and a monotonically
-- increasing fence. Receipts survive lost acknowledgements.
ALTER TABLE storage_jobs ADD COLUMN lease_generation INTEGER
    CHECK (lease_generation IS NULL OR lease_generation > 0);

CREATE TABLE storage_job_reports (
    job_id TEXT NOT NULL REFERENCES storage_jobs(id),
    fence INTEGER NOT NULL CHECK (fence > 0),
    node_id TEXT NOT NULL REFERENCES storage_nodes(id),
    generation INTEGER NOT NULL CHECK (generation > 0),
    error_code TEXT NOT NULL,
    retryable INTEGER NOT NULL CHECK (retryable IN (0, 1)),
    status TEXT NOT NULL CHECK (status IN ('retry', 'failed')),
    next_attempt_at INTEGER NOT NULL,
    PRIMARY KEY (job_id, fence)
) STRICT;

CREATE INDEX storage_jobs_node_lease ON storage_jobs (node_id, lease_until)
    WHERE status = 'running';
