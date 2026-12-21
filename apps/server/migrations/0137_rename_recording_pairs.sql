-- Exact recording IDs verified together with the provider rename. This does
-- not merge recording rows or their edition data.
CREATE TABLE rename_recording_pairs (
    monochrome_track TEXT PRIMARY KEY NOT NULL,
    deezer_track TEXT NOT NULL UNIQUE,
    monochrome_artist TEXT NOT NULL,
    deezer_artist TEXT NOT NULL
) STRICT;
