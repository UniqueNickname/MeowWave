-- Provider identities represent verified external editions, not audio matches.
CREATE TABLE discovery_album_identities (
    discovery_id TEXT PRIMARY KEY NOT NULL,
    release_id TEXT NOT NULL UNIQUE REFERENCES releases(id),
    artwork TEXT
) STRICT;
