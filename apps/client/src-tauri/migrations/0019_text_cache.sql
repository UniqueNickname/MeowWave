CREATE TABLE text_cache (
    recording_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    locale TEXT NOT NULL,
    version TEXT NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    expires_at INTEGER,
    offset_ms INTEGER NOT NULL,
    PRIMARY KEY (recording_id, provider, locale, version)
) STRICT;

CREATE INDEX text_cache_expiry ON text_cache (expires_at);