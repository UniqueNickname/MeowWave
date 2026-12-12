CREATE TABLE recommendation_cache (
    request_key TEXT PRIMARY KEY NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    updated_at INTEGER NOT NULL
) STRICT;
