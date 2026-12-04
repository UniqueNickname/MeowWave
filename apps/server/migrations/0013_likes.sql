CREATE TABLE likes (
    user_id TEXT NOT NULL REFERENCES users (id),
    entity_id TEXT NOT NULL REFERENCES recordings (id),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    version INTEGER NOT NULL CHECK (version > 0),
    changed_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, entity_id)
) STRICT;

CREATE INDEX likes_active_idx ON likes (user_id, changed_at DESC, entity_id DESC) WHERE active = 1;

CREATE TABLE like_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, recording_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;
