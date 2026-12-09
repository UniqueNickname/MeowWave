CREATE TABLE artwork_blobs (
    digest TEXT PRIMARY KEY NOT NULL CHECK (length(digest) = 64 AND digest NOT GLOB '*[^0-9a-f]*'),
    size_bytes INTEGER NOT NULL CHECK (size_bytes BETWEEN 1 AND 262144)
) STRICT;

CREATE TABLE artwork_cache (
    release_id TEXT PRIMARY KEY NOT NULL REFERENCES releases(id),
    digest TEXT REFERENCES artwork_blobs(digest),
    source_kind TEXT CHECK (source_kind IN ('release','release-group')),
    source_mbid TEXT,
    observed_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL CHECK (expires_at >= observed_at),
    CHECK ((digest IS NULL AND source_kind IS NULL AND source_mbid IS NULL) OR
           (digest IS NOT NULL AND source_kind IS NOT NULL AND source_mbid IS NOT NULL AND length(source_mbid) = 36))
) STRICT;
