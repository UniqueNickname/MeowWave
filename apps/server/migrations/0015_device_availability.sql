CREATE TABLE device_availability (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    state TEXT NOT NULL CHECK (state IN ('available', 'missing', 'removed')),
    version INTEGER NOT NULL CHECK (version > 0),
    checked_at INTEGER NOT NULL,
    PRIMARY KEY (device_id, recording_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

CREATE INDEX device_availability_owner_idx ON device_availability (user_id, device_id, recording_id);
