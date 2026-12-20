-- One database per profile. Native source paths never leave this database
-- through a serialized status response or a sync outbox entry.
CREATE TABLE local_audio_import_jobs (
    id TEXT PRIMARY KEY NOT NULL,
    scan_id TEXT NOT NULL,
    scan_revision INTEGER NOT NULL CHECK (scan_revision >= 0),
    revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0),
    device_id TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'active', 'paused', 'canceled', 'finished')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE (device_id, scan_id, scan_revision)
) STRICT;

CREATE TABLE local_audio_import_files (
    job_id TEXT NOT NULL REFERENCES local_audio_import_jobs(id) ON DELETE CASCADE,
    file_key TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
    recording_id TEXT NOT NULL,
    source_path BLOB NOT NULL CHECK (length(source_path) BETWEEN 2 AND 65536 AND length(source_path) % 2 = 0),
    selection_root BLOB NOT NULL CHECK (length(selection_root) BETWEEN 2 AND 65536 AND length(selection_root) % 2 = 0),
    size_bytes INTEGER NOT NULL CHECK (size_bytes BETWEEN 1 AND 536870912),
    sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
    duration_ms INTEGER NOT NULL CHECK (duration_ms > 0),
    declared_origin TEXT CHECK (declared_origin IS NULL OR length(declared_origin) BETWEEN 1 AND 80),
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'preparing', 'copying', 'committing', 'done', 'failed', 'canceled')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    bytes_committed INTEGER NOT NULL DEFAULT 0 CHECK (bytes_committed BETWEEN 0 AND size_bytes),
    asset_id TEXT,
    staging_id TEXT,
    error TEXT,
    pending_path TEXT,
    pending_extension TEXT,
    pending_file_id BLOB CHECK (pending_file_id IS NULL OR length(pending_file_id) = 24),
    CHECK ((pending_path IS NULL AND pending_extension IS NULL AND pending_file_id IS NULL)
        OR (pending_path IS NOT NULL AND pending_extension IS NOT NULL AND pending_file_id IS NOT NULL)),
    PRIMARY KEY (job_id, file_key),
    UNIQUE (job_id, ordinal),
    UNIQUE (job_id, recording_id),
    CHECK (
       (state = 'done' AND asset_id IS NOT NULL AND bytes_committed = size_bytes AND error IS NULL)
       OR (state <> 'done' AND asset_id IS NULL AND bytes_committed = 0)
    )
) STRICT;

CREATE INDEX local_audio_import_runnable ON local_audio_import_jobs(device_id, state, created_at, id);
CREATE INDEX local_audio_import_next_file ON local_audio_import_files(job_id, state, ordinal);

-- A manually declared label is not a provider identity. Keep it on the
-- asset, separate from verified provenance and the local_import channel.
ALTER TABLE managed_audio ADD COLUMN declared_import_origin TEXT
    CHECK (declared_import_origin IS NULL OR length(declared_import_origin) BETWEEN 1 AND 80);

-- Keep active and paused work visible together; a new batch cannot hide a
-- paused batch (or race for the same managed asset).
CREATE UNIQUE INDEX local_audio_import_one_open_batch ON local_audio_import_jobs(device_id)
    WHERE state IN ('queued', 'active', 'paused');
