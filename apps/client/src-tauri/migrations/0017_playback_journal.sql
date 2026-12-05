CREATE TABLE playback_journal (
    event_id TEXT PRIMARY KEY NOT NULL,
    attempt_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq > 0),
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    pending INTEGER NOT NULL DEFAULT 1 CHECK (pending IN (0, 1)),
    wall_at INTEGER NOT NULL,
    UNIQUE (attempt_id, seq)
) STRICT;

CREATE INDEX playback_journal_pending ON playback_journal (pending, wall_at);
