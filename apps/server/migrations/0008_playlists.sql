CREATE TABLE playlists (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id),
    title TEXT NOT NULL,
    description TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    deleted_at INTEGER,
    UNIQUE (user_id, id)
) STRICT;
CREATE INDEX playlists_owner_idx ON playlists (user_id, deleted_at, id);

CREATE TABLE playlist_items (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL,
    playlist_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    order_key INTEGER NOT NULL,
    deleted_at INTEGER,
    FOREIGN KEY (user_id, playlist_id) REFERENCES playlists (user_id, id)
) STRICT;
CREATE INDEX playlist_items_owner_idx ON playlist_items (user_id, playlist_id);
CREATE INDEX playlist_items_recording_idx ON playlist_items (recording_id);
CREATE UNIQUE INDEX playlist_items_active_order_idx ON playlist_items (playlist_id, order_key) WHERE deleted_at IS NULL;

CREATE TABLE playlist_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    playlist_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id),
    FOREIGN KEY (user_id, playlist_id) REFERENCES playlists (user_id, id)
) STRICT;
CREATE INDEX playlist_receipts_playlist_idx ON playlist_receipts (user_id, playlist_id);

CREATE TABLE change_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    audience_id TEXT REFERENCES users (id),
    scope TEXT NOT NULL,
    kind TEXT NOT NULL,
    entity_key TEXT NOT NULL,
    version INTEGER NOT NULL,
    payload TEXT CHECK (json_valid(payload)),
    operation TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX change_log_audience_idx ON change_log (audience_id, seq);
