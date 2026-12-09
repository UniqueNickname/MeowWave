CREATE TABLE release_credits (
    release_id TEXT NOT NULL REFERENCES releases(id),
    position INTEGER NOT NULL CHECK (position >= 1),
    artist_id TEXT NOT NULL REFERENCES artists(id),
    credited_name TEXT NOT NULL,
    joinphrase TEXT NOT NULL,
    PRIMARY KEY (release_id, position)
) STRICT;
CREATE INDEX release_credits_artist_idx ON release_credits (artist_id, release_id);

CREATE TABLE release_track_metadata (
    release_id TEXT NOT NULL,
    disc INTEGER NOT NULL,
    position INTEGER NOT NULL,
    external_track_id TEXT NOT NULL,
    title TEXT NOT NULL,
    number TEXT NOT NULL,
    PRIMARY KEY (release_id, disc, position),
    FOREIGN KEY (release_id, disc, position)
        REFERENCES release_tracks (release_id, disc, position) ON DELETE CASCADE
) STRICT;
