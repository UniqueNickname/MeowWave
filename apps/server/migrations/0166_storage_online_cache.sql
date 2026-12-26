-- Online-only demand is short-lived and never becomes collection authorization.
CREATE TABLE storage_online_requests (
    device_id TEXT PRIMARY KEY NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    last_seen INTEGER NOT NULL
) STRICT;
CREATE INDEX storage_online_requests_recording ON storage_online_requests(recording_id,last_seen);

CREATE TABLE storage_cache_policy (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>0),
    limit_bytes INTEGER NOT NULL DEFAULT 2000000000 CHECK(limit_bytes>=0),
    ttl_ms INTEGER NOT NULL DEFAULT 86400000 CHECK(ttl_ms BETWEEN 60000 AND 2592000000)
) STRICT;
INSERT INTO storage_cache_policy(singleton,limit_bytes)
SELECT 1,min(disk_budget_bytes,2000000000) FROM storage_policy WHERE singleton=1;

-- Cache assets are deliberately not audio_assets/storage_objects/permissions:
-- the permanent inventory and mutation guards must never see online-only data.
CREATE TABLE storage_cache_entries (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    source_id TEXT NOT NULL REFERENCES recording_sources(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES storage_nodes(id) ON DELETE CASCADE,
    generation INTEGER NOT NULL CHECK(generation>0),
    digest TEXT NOT NULL CHECK(length(digest)=64 AND digest NOT GLOB '*[^0-9a-f]*'),
    size_bytes INTEGER NOT NULL CHECK(size_bytes>0),
    mime_type TEXT NOT NULL,
    duration_ms INTEGER NOT NULL CHECK(duration_ms>0),
    last_accessed_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    protected_until INTEGER NOT NULL,
    UNIQUE(recording_id,node_id,digest)
) STRICT;
CREATE INDEX storage_cache_entries_recording ON storage_cache_entries(recording_id,expires_at);
CREATE INDEX storage_cache_entries_node_digest ON storage_cache_entries(node_id,digest);
