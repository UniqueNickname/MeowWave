-- Shared, bounded metadata cache. Never contains audio URLs or provider credentials.
CREATE TABLE discovery_search_aliases (
    discovery_id TEXT PRIMARY KEY NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(CAST(payload AS BLOB)) <= 65536),
    observed_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL CHECK (expires_at >= observed_at)
) STRICT;
