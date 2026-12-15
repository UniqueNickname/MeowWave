-- Metadata only: live uploaders, temporary per-device deferrals, and media
-- properties bound to a specific fenced client upload. Never store file paths.
CREATE TABLE storage_client_upload_presence (
    device_id TEXT PRIMARY KEY NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    last_seen INTEGER NOT NULL
) STRICT;

CREATE TABLE storage_client_upload_skips (
    job_id TEXT NOT NULL REFERENCES storage_jobs(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    until_ms INTEGER NOT NULL,
    PRIMARY KEY (job_id, device_id)
) STRICT;
CREATE INDEX storage_client_upload_skips_expiry ON storage_client_upload_skips(until_ms);

CREATE TABLE storage_client_upload_leases (
    job_id TEXT PRIMARY KEY NOT NULL REFERENCES storage_jobs(id) ON DELETE CASCADE,
    fence INTEGER NOT NULL CHECK (fence > 0),
    digest TEXT NOT NULL CHECK (length(digest) = 64 AND digest NOT GLOB '*[^0-9a-f]*'),
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms BETWEEN 1 AND 1205000)
) STRICT;
