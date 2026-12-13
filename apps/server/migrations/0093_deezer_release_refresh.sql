CREATE TABLE recommendation_deezer_release_refresh (
    artist_id TEXT PRIMARY KEY NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    refresh_after INTEGER NOT NULL
) STRICT;
