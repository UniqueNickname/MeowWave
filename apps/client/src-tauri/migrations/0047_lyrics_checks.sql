-- Durable per-profile lookup outcomes. A changed query bypasses its old result.
CREATE TABLE lyrics_checks (
    recording_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    query TEXT NOT NULL CHECK (json_valid(query)),
    status TEXT NOT NULL CHECK (status IN ('missing', 'retry', 'plain')),
    next_attempt_at INTEGER NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures BETWEEN 0 AND 16),
    PRIMARY KEY (recording_id, provider)
) STRICT;
