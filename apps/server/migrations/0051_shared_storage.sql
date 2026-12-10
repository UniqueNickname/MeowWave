-- Registry only. Audio bytes and filesystem paths belong to the separate Storage.
CREATE TABLE storage_policy (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    auto_fill_enabled INTEGER NOT NULL DEFAULT 0 CHECK (auto_fill_enabled IN (0, 1)),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    disk_budget_bytes INTEGER NOT NULL DEFAULT 80000000000 CHECK (disk_budget_bytes > 0),
    max_concurrent_jobs INTEGER NOT NULL DEFAULT 1 CHECK (max_concurrent_jobs BETWEEN 1 AND 16)
) STRICT;
INSERT INTO storage_policy (singleton) VALUES (1);

CREATE TABLE storage_nodes (
    id TEXT PRIMARY KEY NOT NULL,
    credential_hash BLOB NOT NULL UNIQUE CHECK (length(credential_hash) = 32),
    endpoint TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK (generation > 0),
    last_heartbeat INTEGER,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    revoked_at INTEGER,
    disk_total_bytes INTEGER CHECK (disk_total_bytes >= 0),
    disk_free_bytes INTEGER CHECK (disk_free_bytes >= 0 AND disk_free_bytes <= disk_total_bytes),
    UNIQUE (id, generation)
) STRICT;

CREATE TABLE storage_pairings (
    token_hash BLOB PRIMARY KEY NOT NULL CHECK (length(token_hash) = 32),
    expires_at INTEGER NOT NULL,
    used_at INTEGER,
    CHECK (used_at IS NULL OR used_at < expires_at)
) STRICT;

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

CREATE TABLE artwork_assets (
    id TEXT PRIMARY KEY NOT NULL,
    release_id TEXT REFERENCES releases(id),
    artist_id TEXT REFERENCES artists(id),
    recording_id TEXT REFERENCES recordings(id),
    provenance TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
    mime_type TEXT NOT NULL,
    width INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0),
    variant TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    CHECK ((release_id IS NOT NULL) + (artist_id IS NOT NULL) + (recording_id IS NOT NULL) = 1)
) STRICT;

-- A node may retain its inventory while offline or while a newer generation
-- is being reconciled. Physical status is independent of heartbeat freshness.
CREATE TABLE storage_objects (
    node_id TEXT NOT NULL REFERENCES storage_nodes(id),
    object_key TEXT NOT NULL CHECK (length(object_key) = 64 AND object_key NOT GLOB '*[^0-9a-f]*'),
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
    generation INTEGER NOT NULL CHECK (generation > 0),
    status TEXT NOT NULL CHECK (status IN ('pending', 'ready', 'missing', 'corrupt')),
    verified_at INTEGER,
    PRIMARY KEY (node_id, object_key),
    CHECK (status <> 'ready' OR verified_at IS NOT NULL)
) STRICT;

CREATE TABLE storage_audio_objects (
    asset_id TEXT NOT NULL REFERENCES audio_assets(id),
    node_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    PRIMARY KEY (asset_id, node_id),
    FOREIGN KEY (node_id, object_key) REFERENCES storage_objects(node_id, object_key)
) STRICT;

CREATE TABLE storage_artwork_objects (
    asset_id TEXT NOT NULL REFERENCES artwork_assets(id),
    node_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    PRIMARY KEY (asset_id, node_id),
    FOREIGN KEY (node_id, object_key) REFERENCES storage_objects(node_id, object_key)
) STRICT;

CREATE TABLE storage_batches (
    id TEXT PRIMARY KEY NOT NULL,
    scope TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    cancelled_at INTEGER
) STRICT;

CREATE TABLE storage_jobs (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT REFERENCES recordings(id),
    release_id TEXT REFERENCES releases(id),
    kind TEXT NOT NULL CHECK (kind IN ('resolve', 'audio', 'artwork')),
    quality_profile TEXT NOT NULL DEFAULT 'original',
    priority INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'retry', 'failed', 'completed', 'cancelled')),
    attempt INTEGER NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    node_id TEXT REFERENCES storage_nodes(id),
    lease_until INTEGER,
    fence INTEGER NOT NULL DEFAULT 0 CHECK (fence >= 0),
    error_code TEXT,
    batch_id TEXT REFERENCES storage_batches(id),
    created_at INTEGER NOT NULL,
    CHECK ((kind IN ('resolve', 'audio') AND recording_id IS NOT NULL AND release_id IS NULL)
        OR (kind = 'artwork' AND recording_id IS NULL AND release_id IS NOT NULL)),
    CHECK ((status = 'running' AND node_id IS NOT NULL AND lease_until IS NOT NULL)
        OR (status <> 'running' AND node_id IS NULL AND lease_until IS NULL))
) STRICT;

CREATE UNIQUE INDEX storage_jobs_recording_intent ON storage_jobs (recording_id, kind, quality_profile)
    WHERE recording_id IS NOT NULL AND status IN ('queued', 'running', 'retry');
CREATE UNIQUE INDEX storage_jobs_release_intent ON storage_jobs (release_id, kind, quality_profile)
    WHERE release_id IS NOT NULL AND status IN ('queued', 'running', 'retry');
CREATE INDEX storage_jobs_due ON storage_jobs (status, next_attempt_at, priority DESC, id);
CREATE INDEX storage_objects_digest ON storage_objects (object_key);
