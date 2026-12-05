CREATE TABLE local_audio_links (
    recording_id TEXT PRIMARY KEY NOT NULL,
    windows_path BLOB NOT NULL CHECK (length(windows_path) BETWEEN 2 AND 65536 AND length(windows_path) % 2 = 0)
) STRICT;
