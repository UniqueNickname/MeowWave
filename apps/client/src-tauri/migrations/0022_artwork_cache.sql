CREATE TABLE local_artwork_cache (
    cache_key TEXT PRIMARY KEY NOT NULL,
    bytes BLOB NOT NULL CHECK (length(bytes) BETWEEN 12 AND 262144),
    etag TEXT,
    expires_at INTEGER NOT NULL,
    observed_at INTEGER NOT NULL
) STRICT;
CREATE INDEX local_artwork_cache_age ON local_artwork_cache (observed_at);
