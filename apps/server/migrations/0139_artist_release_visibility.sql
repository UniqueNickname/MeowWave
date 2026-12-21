CREATE TABLE hidden_artist_releases (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    release_id TEXT NOT NULL CHECK (length(release_id) BETWEEN 1 AND 256),
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 1024),
    release_type TEXT CHECK (length(release_type) <= 32),
    release_date TEXT CHECK (length(release_date) <= 16),
    PRIMARY KEY (user_id, artist_id, release_id)
) STRICT;
