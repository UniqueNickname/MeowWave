CREATE TABLE external_playlist_intents (
    operation_id TEXT PRIMARY KEY NOT NULL,
    device_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    external_key TEXT NOT NULL,
    playlist_id TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'queued', 'conflict'))
) STRICT;
CREATE INDEX external_playlist_pending ON external_playlist_intents (device_id, state);
