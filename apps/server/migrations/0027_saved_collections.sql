CREATE TABLE saved_albums (
    user_id TEXT NOT NULL REFERENCES users (id),
    entity_id TEXT NOT NULL REFERENCES release_groups (id),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    version INTEGER NOT NULL CHECK (version > 0),
    changed_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, entity_id)
) STRICT;

CREATE INDEX saved_albums_active_idx ON saved_albums (user_id, changed_at DESC, entity_id DESC) WHERE active = 1;

CREATE TABLE saved_album_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, entity_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

CREATE TABLE followed_artists (
    user_id TEXT NOT NULL REFERENCES users (id),
    entity_id TEXT NOT NULL REFERENCES artists (id),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    version INTEGER NOT NULL CHECK (version > 0),
    changed_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, entity_id)
) STRICT;

CREATE INDEX followed_artists_active_idx ON followed_artists (user_id, changed_at DESC, entity_id DESC) WHERE active = 1;

CREATE TABLE followed_artist_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, entity_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;
