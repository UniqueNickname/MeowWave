CREATE TABLE pending_source_events (
    event_id TEXT PRIMARY KEY NOT NULL,
    attempt_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    external_key TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq > 0),
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    wall_at INTEGER NOT NULL,
    UNIQUE (attempt_id, seq)
) STRICT;
CREATE INDEX pending_source_events_lookup ON pending_source_events (device_id, provider, external_key);
