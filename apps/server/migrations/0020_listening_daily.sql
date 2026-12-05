CREATE TABLE listening_intervals (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    seq INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER NOT NULL CHECK (ended_at >= started_at),
    PRIMARY KEY (device_id, attempt_id, seq),
    FOREIGN KEY (device_id, attempt_id, seq) REFERENCES listening_events (device_id, attempt_id, seq),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

CREATE INDEX listening_intervals_owner_end ON listening_intervals (user_id, ended_at);

CREATE TABLE listening_daily (
    user_id TEXT NOT NULL REFERENCES users (id),
    day TEXT NOT NULL,
    dimension TEXT NOT NULL,
    bucket TEXT NOT NULL,
    listened_ms INTEGER NOT NULL CHECK (listened_ms >= 0),
    qualified INTEGER NOT NULL CHECK (qualified >= 0),
    skips INTEGER NOT NULL CHECK (skips >= 0),
    full INTEGER NOT NULL CHECK (full >= 0),
    repeats INTEGER NOT NULL CHECK (repeats >= 0),
    PRIMARY KEY (user_id, day, dimension, bucket)
) STRICT;
