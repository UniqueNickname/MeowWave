-- Artist-discography overlay only. Original catalog entities/URLs/credits are never changed.
CREATE TABLE artist_release_decisions (
    artist_id TEXT NOT NULL REFERENCES artists(id),
    first_release_id TEXT NOT NULL,
    second_release_id TEXT NOT NULL,
    first_artist_key TEXT NOT NULL REFERENCES discovery_artist_identities(discovery_id),
    second_artist_key TEXT NOT NULL REFERENCES discovery_artist_identities(discovery_id),
    provenance TEXT NOT NULL CHECK(provenance IN ('verified','admin')),
    active INTEGER NOT NULL CHECK(active IN (0,1)),
    revision INTEGER NOT NULL CHECK(revision >= 0),
    retained_title_release_id TEXT,
    retained_title TEXT,
    decided_at INTEGER NOT NULL,
    CHECK(first_release_id < second_release_id),
    CHECK(first_artist_key <> second_artist_key),
    CHECK((provenance='verified' AND revision=0 AND active=1
           AND retained_title_release_id IS NULL AND retained_title IS NULL)
       OR (provenance='admin' AND revision>0 AND retained_title IS NOT NULL
           AND retained_title_release_id IN (first_release_id, second_release_id))),
    PRIMARY KEY(artist_id, first_release_id, second_release_id)
) STRICT;
