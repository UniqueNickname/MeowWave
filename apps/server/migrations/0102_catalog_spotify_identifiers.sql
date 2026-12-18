-- Keep the existing catalog namespace and all MusicBrainz mappings.
ALTER TABLE catalog_external_ids RENAME TO catalog_external_ids_v1;
CREATE TABLE catalog_external_ids (
    provider TEXT NOT NULL,
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('artist', 'recording', 'release_group', 'release')),
    external_id TEXT NOT NULL,
    artist_id TEXT REFERENCES artists(id),
    recording_id TEXT REFERENCES recordings(id),
    release_group_id TEXT REFERENCES release_groups(id),
    release_id TEXT REFERENCES releases(id),
    verified INTEGER NOT NULL DEFAULT 1 CHECK (verified IN (0, 1)),
    CHECK ((provider = 'musicbrainz' AND length(external_id) = 36 AND verified = 1)
        OR (provider = 'spotify' AND entity_kind = 'recording' AND length(external_id) = 22
            AND external_id NOT GLOB '*[^A-Za-z0-9]*')),
    CHECK ((artist_id IS NOT NULL) + (recording_id IS NOT NULL) +
           (release_group_id IS NOT NULL) + (release_id IS NOT NULL) = 1),
    CHECK ((entity_kind = 'artist' AND artist_id IS NOT NULL) OR
           (entity_kind = 'recording' AND recording_id IS NOT NULL) OR
           (entity_kind = 'release_group' AND release_group_id IS NOT NULL) OR
           (entity_kind = 'release' AND release_id IS NOT NULL)),
    PRIMARY KEY (provider, entity_kind, external_id)
) STRICT;

INSERT INTO catalog_external_ids
    (provider, entity_kind, external_id, artist_id, recording_id, release_group_id, release_id)
SELECT provider, entity_kind, external_id, artist_id, recording_id, release_group_id, release_id
FROM catalog_external_ids_v1;
DROP TABLE catalog_external_ids_v1;

CREATE UNIQUE INDEX catalog_external_artist_idx ON catalog_external_ids (provider, artist_id) WHERE artist_id IS NOT NULL;
CREATE INDEX catalog_external_recording_idx ON catalog_external_ids (provider, recording_id) WHERE recording_id IS NOT NULL;
CREATE UNIQUE INDEX catalog_external_recording_mbid_idx ON catalog_external_ids (recording_id)
WHERE provider = 'musicbrainz' AND recording_id IS NOT NULL;
CREATE UNIQUE INDEX catalog_external_group_idx ON catalog_external_ids (provider, release_group_id) WHERE release_group_id IS NOT NULL;
CREATE UNIQUE INDEX catalog_external_release_idx ON catalog_external_ids (provider, release_id) WHERE release_id IS NOT NULL;

-- Index the legacy URI without rewriting import receipts or the Base62 ID.
CREATE INDEX import_links_spotify_track_idx ON import_links (user_id, substr(provider_ref, 15))
WHERE lower(substr(provider_ref, 1, 14)) = 'spotify:track:';
