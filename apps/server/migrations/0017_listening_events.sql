CREATE TABLE listening_events (
    device_id TEXT NOT NULL,
    event_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    seq INTEGER NOT NULL CHECK (seq > 0),
    wall_at INTEGER NOT NULL,
    received_at INTEGER NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload) AND json_type(payload) = 'object'),
    PRIMARY KEY (device_id, event_id),
    UNIQUE (device_id, attempt_id, seq),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

CREATE INDEX listening_events_owner_wall ON listening_events (user_id, wall_at);
