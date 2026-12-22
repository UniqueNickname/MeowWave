-- Shared derived artwork keeps the original and the background-only variant
-- separate. Bytes are never stored in the server database.
CREATE TABLE background_artwork_requests (
    source_digest TEXT PRIMARY KEY NOT NULL CHECK(length(source_digest)=64 AND source_digest NOT GLOB '*[^0-9a-f]*'),
    requested_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    requested_at INTEGER NOT NULL,
    lease_device TEXT,
    lease_until INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE background_artwork_objects (
    source_digest TEXT NOT NULL REFERENCES background_artwork_requests(source_digest) ON DELETE CASCADE,
    variant TEXT NOT NULL CHECK(variant IN ('original','upscaled')),
    node_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    mime_type TEXT NOT NULL CHECK(mime_type IN ('image/jpeg','image/png','image/webp')),
    width INTEGER NOT NULL CHECK(width BETWEEN 1 AND 2048),
    height INTEGER NOT NULL CHECK(height BETWEEN 1 AND 2048),
    PRIMARY KEY(source_digest,variant,node_id),
    FOREIGN KEY(node_id,object_key) REFERENCES storage_objects(node_id,object_key)
) STRICT;
CREATE INDEX background_artwork_object_lookup ON background_artwork_objects(node_id,object_key);
