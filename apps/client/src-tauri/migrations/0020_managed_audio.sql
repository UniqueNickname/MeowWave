CREATE TABLE managed_audio (
    recording_id TEXT PRIMARY KEY NOT NULL,
    asset_id TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes BETWEEN 1 AND 41943040),
    sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
    duration_ms INTEGER NOT NULL CHECK (duration_ms > 0),
    saved_at INTEGER NOT NULL
) STRICT;
