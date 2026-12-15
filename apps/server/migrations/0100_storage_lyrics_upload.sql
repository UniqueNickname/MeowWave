-- Local lyric upload presence and temporary per-device deferrals; no text bytes.
CREATE TABLE storage_lyrics_upload_presence (
    device_id TEXT PRIMARY KEY NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    last_seen INTEGER NOT NULL
) STRICT;
CREATE TABLE storage_lyrics_upload_skips (
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL,
    asset_id TEXT NOT NULL,
    until_ms INTEGER NOT NULL,
    PRIMARY KEY (device_id, node_id, asset_id),
    FOREIGN KEY (asset_id, node_id) REFERENCES storage_audio_objects(asset_id, node_id) ON DELETE CASCADE
) STRICT;
CREATE INDEX storage_lyrics_upload_skips_expiry ON storage_lyrics_upload_skips(until_ms);
