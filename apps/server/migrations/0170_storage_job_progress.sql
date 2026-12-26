-- Current acquisition telemetry belongs to the exact active job fence, not
-- to a caller's local queue or to the global provider statistics.
CREATE TABLE storage_job_progress (
    job_id TEXT PRIMARY KEY NOT NULL REFERENCES storage_jobs(id) ON DELETE CASCADE,
    fence INTEGER NOT NULL CHECK(fence>=0),
    provider TEXT NOT NULL CHECK(provider IN ('youtube','soundcloud','hitmos_fm','bandcamp','netease','flacora','monochrome')),
    stage TEXT NOT NULL CHECK(stage IN ('searching','downloading','verifying','transferring')),
    bytes INTEGER CHECK(bytes IS NULL OR bytes>=0),
    updated_at INTEGER NOT NULL
) STRICT;
