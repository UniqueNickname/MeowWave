-- A verified external artist is mapped to a distinct canonical UUID.
-- Names alone must never merge artist identities.
CREATE TABLE discovery_artist_identities (
    discovery_id TEXT PRIMARY KEY NOT NULL,
    artist_id TEXT NOT NULL UNIQUE REFERENCES artists(id),
    artwork TEXT
) STRICT;

-- Existing library snapshots omitted followed artists; refresh them once.
UPDATE sync_state SET epoch = lower(hex(randomblob(16))) WHERE singleton = 1;
