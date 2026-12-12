CREATE TABLE recording_tags (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    tag TEXT NOT NULL CHECK (length(tag) BETWEEN 1 AND 100),
    weight REAL NOT NULL CHECK (weight > 0),
    PRIMARY KEY (recording_id, tag)
) STRICT;

CREATE INDEX recording_tags_tag_idx ON recording_tags (tag, recording_id);

CREATE TABLE artist_tags (
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    tag TEXT NOT NULL CHECK (length(tag) BETWEEN 1 AND 100),
    weight REAL NOT NULL CHECK (weight BETWEEN 0.000001 AND 1),
    PRIMARY KEY (artist_id, tag)
) STRICT;

CREATE INDEX artist_tags_tag_idx ON artist_tags (tag, artist_id);

CREATE TABLE recommendation_artist_metadata (
    artist_id TEXT PRIMARY KEY NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    refresh_after INTEGER NOT NULL
) STRICT;

CREATE TABLE recommendation_artist_relations (
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    related_artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    PRIMARY KEY (artist_id, related_artist_id),
    CHECK (artist_id <> related_artist_id)
) STRICT;

CREATE TABLE recommendation_artist_relation_refresh (
    artist_id TEXT PRIMARY KEY NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    refresh_after INTEGER NOT NULL
) STRICT;
